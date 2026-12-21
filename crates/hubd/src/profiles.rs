//! One destination-bound credential and authorization policy for both the
//! default Hub model and named profiles. No model keys are stored in SQLite.
#[path = "project_model.rs"]
pub(super) mod project_model;
use super::Store;
use crate::{api::manager::Turn, credentials, model_endpoint};
use anyhow::{anyhow, bail, ensure, Context, Result};
use hub_core::ModelSettings;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS manager_profiles(
    id TEXT PRIMARY KEY, name TEXT NOT NULL, base_url TEXT NOT NULL, model TEXT NOT NULL,
    revision TEXT NOT NULL, key_slot TEXT NOT NULL
); CREATE TABLE IF NOT EXISTS manager_grants(
    profile TEXT PRIMARY KEY, identity TEXT NOT NULL
);";
const SELECT: &str = "SELECT id,name,base_url,model,revision,key_slot FROM manager_profiles";

trait Vault {
    fn get(&self, slot: &str) -> Result<Option<String>>;
    fn set(&self, slot: &str, key: Option<&str>) -> Result<()>;
}

// The legacy credential was global and had no trustworthy destination.
// Carry over display settings only. The user enrolls a bound key explicitly.
pub(super) fn init(c: &Connection) -> Result<()> {
    c.execute_batch(SCHEMA)?;
    if !c.query_row(
        "SELECT EXISTS(SELECT 1 FROM manager_profiles WHERE id='hub')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        let base = super::get_setting(c, "model.base_url")?.unwrap_or_default();
        let model = super::get_setting(c, "model.model")?.unwrap_or_default();
        c.execute(
            "INSERT OR IGNORE INTO manager_profiles(id,name,base_url,model,revision,key_slot)
            VALUES('hub','Hub 共享配置',?1,?2,?3,'')",
            [
                model_endpoint::base_url(&base).unwrap_or_default(),
                model_endpoint::model(&model).unwrap_or_default(),
                Uuid::new_v4().to_string(),
            ],
        )?;
    }
    Ok(())
}

fn prepare_turn(
    db: &Connection,
    mut body: Value,
    vault: &impl Vault,
) -> Result<(Turn, hub_core::ModelConfig)> {
    let fields = body.as_object_mut().context("模型请求无效")?;
    let id = fields.remove("profile_id").context("缺少配置编号")?;
    let revision = fields.remove("revision").context("缺少配置版本")?;
    let p = Profile::current(
        db,
        id.as_str().context("配置编号无效")?,
        revision.as_str().context("配置版本无效")?,
    )?;
    let request: Turn = serde_json::from_value(body).map_err(|_| anyhow!("模型请求格式无效"))?;
    let mut config = request.checked_config(ModelSettings {
        base_url: model_endpoint::base_url(&p.base_url)?,
        model: model_endpoint::model(&p.model)?,
        protocol: "openai".into(),
        has_key: false,
    })?;
    ensure!(
        !p.key_slot.is_empty() && p.trusted(db)?,
        "请先在管理助手中确认授权此配置"
    );
    config.api_key = vault
        .get(&p.slot())?
        .filter(|k| !k.is_empty())
        .context("请重新填写该配置的 API Key")?;
    Ok((request, config))
}

struct SystemVault;

pub(super) fn learning_profile(db: &Connection, id: &str, revision: &str) -> Result<Value> {
    let p = Profile::current(db, id, revision)?;
    ensure!(
        !p.key_slot.is_empty() && p.trusted(db)?,
        "请在管理助手中授权已配置的模型"
    );
    p.public(db)
}

pub(super) fn learning_config(
    db: &Connection,
    id: &str,
    revision: &str,
) -> Result<hub_core::ModelConfig> {
    let p = Profile::current(db, id, revision)?;
    ensure!(!p.key_slot.is_empty() && p.trusted(db)?, "模型授权已改变");
    Ok(hub_core::ModelConfig {
        protocol: "openai".into(),
        base_url: model_endpoint::base_url(&p.base_url)?,
        model: model_endpoint::model(&p.model)?,
        api_key: SystemVault
            .get(&p.slot())?
            .filter(|s| !s.is_empty())
            .context("模型密钥不可用")?,
    })
}

impl Vault for SystemVault {
    fn get(&self, slot: &str) -> Result<Option<String>> {
        credentials::load(&format!("manager-profile-{slot}"))
    }

    fn set(&self, slot: &str, key: Option<&str>) -> Result<()> {
        credentials::set(&format!("manager-profile-{slot}"), key)
    }
}

struct Profile {
    id: String,
    name: String,
    base_url: String,
    model: String,
    revision: String,
    key_slot: String,
}

impl Profile {
    fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get(0)?,
            name: r.get(1)?,
            base_url: r.get(2)?,
            model: r.get(3)?,
            revision: r.get(4)?,
            key_slot: r.get(5)?,
        })
    }

    fn current(db: &Connection, id: &str, revision: &str) -> Result<Self> {
        db.query_row(
            &format!("{SELECT} WHERE id=?1 AND revision=?2"),
            [id, revision],
            Self::row,
        )
        .optional()?
        .context("配置已更改或移除，请刷新后重试")
    }

    // Bind the credential to the destination, even if a database is edited
    // externally. Changing the model at the same address can preserve the key.
    fn slot(&self) -> String {
        let identity = format!("{}\n{}\n{}", self.id, self.key_slot, self.base_url);
        format!("{:x}", Sha256::digest(identity.as_bytes()))
    }

    fn identity(&self) -> String {
        format!(
            "{:x}",
            Sha256::digest(
                json!([
                    self.id,
                    self.base_url,
                    "openai",
                    self.model,
                    self.revision,
                    self.key_slot
                ])
                .to_string()
            )
        )
    }
    fn trusted(&self, db: &Connection) -> Result<bool> {
        Ok(db.query_row(
            "SELECT EXISTS(SELECT 1 FROM manager_grants WHERE profile=?1 AND identity=?2)",
            [&self.id, &self.identity()],
            |r| r.get(0),
        )?)
    }
    fn public(&self, db: &Connection) -> Result<Value> {
        let has_key = !self.key_slot.is_empty();
        Ok(
            json!({"id":self.id,"name":self.name,"model":self.model,"base_url":self.base_url,
            "protocol":"openai","has_key":has_key,"revision":self.revision,"trusted":has_key && self.trusted(db)?}),
        )
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Save {
    #[serde(default)]
    id: String,
    #[serde(default)]
    revision: String,
    name: String,
    model: String,
    base_url: String,
    #[serde(default)]
    api_key: String,
}

fn save(db: &mut Connection, body: Value, vault: &impl Vault) -> Result<()> {
    let req: Save = serde_json::from_value(body).map_err(|_| anyhow!("模型配置字段无效"))?;
    let key = model_endpoint::api_key(&req.api_key)?;
    let name = if req.id == "hub" {
        "Hub 共享配置".to_owned()
    } else {
        model_endpoint::name(&req.name)?
    };
    let model = model_endpoint::model(&req.model)?;
    let base_url = model_endpoint::base_url(&req.base_url)?;
    ensure!(
        key.is_empty()
            || ![&name, &model, &base_url]
                .iter()
                .any(|v| v.as_str() == key || (key.len() >= 8 && v.contains(key))),
        "请仅在 API Key 栏填写密钥"
    );

    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(SCHEMA)?;
    let previous = if req.id.is_empty() {
        ensure!(req.revision.is_empty(), "新增配置时请勿指定版本");
        None
    } else {
        Some(Profile::current(&tx, &req.id, &req.revision)?)
    };
    let revision = Uuid::new_v4().to_string();
    // An unauthenticated local runtime is only selectable for the
    // separately authorized project feature. Never retain a previous key
    // when a destination changes.
    let key_slot = if key.is_empty()
        && model_endpoint::loopback(&base_url)
        && previous
            .as_ref()
            .is_none_or(|p| p.key_slot.is_empty() || p.base_url != base_url)
    {
        String::new()
    } else if key.is_empty() {
        let old = previous.as_ref().context("请填写 API Key")?;
        ensure!(
            !old.key_slot.is_empty() && old.base_url == base_url,
            "更换模型服务地址后需要重新填写 API Key"
        );
        ensure!(
            vault.get(&old.slot())?.is_some_and(|k| !k.is_empty()),
            "请重新填写 API Key"
        );
        old.key_slot.clone()
    } else {
        revision.clone()
    };
    let id = if req.id.is_empty() {
        Uuid::new_v4().to_string()
    } else {
        req.id
    };
    let next = Profile {
        id,
        name,
        model,
        base_url,
        revision,
        key_slot,
    };
    tx.execute(
        "INSERT INTO manager_profiles(id,name,base_url,model,revision,key_slot)
         VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(id) DO UPDATE SET
         name=excluded.name,base_url=excluded.base_url,model=excluded.model,
         revision=excluded.revision,key_slot=excluded.key_slot",
        [
            &next.id,
            &next.name,
            &next.base_url,
            &next.model,
            &next.revision,
            &next.key_slot,
        ],
    )?;
    tx.execute("DELETE FROM manager_grants WHERE profile=?1", [&next.id])?;
    if key.is_empty() {
        tx.commit()?;
        if let Some(old) = previous.filter(|p| !p.key_slot.is_empty() && next.key_slot.is_empty()) {
            vault
                .set(&old.slot(), None)
                .context("配置已保存，旧凭据清除失败")?;
        }
    } else {
        // Stage a fresh slot. A failed write must leave the previous key usable.
        vault.set(&next.slot(), Some(key))?;
        if let Err(e) = tx.commit() {
            let _ = vault.set(&next.slot(), None);
            return Err(e.into());
        }
        if let Some(old) = previous.filter(|o| !o.key_slot.is_empty()) {
            vault
                .set(&old.slot(), None)
                .context("配置已保存，旧凭据清除失败")?;
        }
    }
    Ok(())
}

fn run(db: &mut Connection, op: &str, body: Value, vault: &impl Vault) -> Result<Value> {
    match op {
        "profiles" => {
            if !db.table_exists(None, "manager_profiles")? {
                return Ok(json!({"profiles":[]}));
            }
        }
        "profile-save" => save(db, body, vault)?,
        "profile-trust" => {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let id = body["id"].as_str().context("缺少配置编号")?;
            let p = Profile::current(&tx, id, body["revision"].as_str().context("缺少配置版本")?)?;
            if body["trusted"].as_bool().context("缺少确认选项")? {
                ensure!(!p.key_slot.is_empty(), "请先填写本服务的模型密钥");
                model_endpoint::base_url(&p.base_url)?;
                model_endpoint::model(&p.model)?;
                tx.execute(
                    "INSERT OR REPLACE INTO manager_grants(profile,identity) VALUES(?1,?2)",
                    [id, &p.identity()],
                )?;
            } else {
                tx.execute("DELETE FROM manager_grants WHERE profile=?1", [id])?;
            }
            tx.commit()?;
        }
        "profile-remove" => {
            ensure!(body["id"] != "hub", "不能删除默认配置");
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let profile = Profile::current(
                &tx,
                body["id"].as_str().context("缺少配置编号")?,
                body["revision"].as_str().context("缺少配置版本")?,
            )?;
            tx.execute("DELETE FROM manager_grants WHERE profile=?1", [&profile.id])?;
            tx.execute("DELETE FROM manager_profiles WHERE id=?1", [&profile.id])?;
            if !profile.key_slot.is_empty() {
                vault.set(&profile.slot(), None)?;
            }
            tx.commit()?;
        }
        #[cfg(test)]
        "profile-turn" => {
            let (request, config) = prepare_turn(db, body, vault)?;
            return request.send(config);
        }
        _ => bail!("不支持的模型配置操作"),
    }
    let mut query = db.prepare(&format!("{SELECT} ORDER BY rowid"))?;
    let mut profiles = Vec::new();
    for profile in query.query_map([], Profile::row)? {
        profiles.push(profile?.public(db)?);
    }
    Ok(json!({"profiles":profiles}))
}

impl Store {
    pub(crate) fn profile_request(&self, op: &str, body: Value) -> Result<Value> {
        ensure!(!self.demo, "演示模式不支持外部模型配置");
        if op == "profile-turn" {
            // Never keep the SQLite mutex while waiting on the provider.
            let (request, config) = prepare_turn(&self.lock(), body, &SystemVault)?;
            request.send(config)
        } else {
            run(&mut self.lock(), op, body, &SystemVault)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        collections::HashMap,
    };

    #[derive(Default)]
    struct TestVault {
        keys: RefCell<HashMap<String, String>>,
        reads: Cell<usize>,
        reject_writes: Cell<bool>,
    }

    impl Vault for TestVault {
        fn get(&self, slot: &str) -> Result<Option<String>> {
            self.reads.set(self.reads.get() + 1);
            Ok(self.keys.borrow().get(slot).cloned())
        }

        fn set(&self, slot: &str, key: Option<&str>) -> Result<()> {
            ensure!(!self.reject_writes.get(), "mock vault unavailable");
            if let Some(key) = key {
                self.keys
                    .borrow_mut()
                    .insert(slot.to_owned(), key.to_owned());
            } else {
                self.keys.borrow_mut().remove(slot);
            }
            Ok(())
        }
    }

    fn fresh() -> Value {
        json!({"name":"测试配置", "base_url":"https://example.invalid/v1/", "model":"v1", "api_key":"demo-value-one"})
    }

    fn trust(db: &mut Connection, p: &Value, trusted: bool, vault: &TestVault) -> Result<Value> {
        run(
            db,
            "profile-trust",
            json!({"id":p["id"],"revision":p["revision"],"trusted":trusted}),
            vault,
        )
    }

    fn request(profile: &Value) -> Value {
        json!({"profile_id":profile["id"], "revision":profile["revision"],
            "base_url":profile["base_url"], "model":profile["model"], "protocol":"openai",
            "messages":[{"role":"user","content":"test"}], "tools":[]})
    }

    #[test]
    fn shared_profile_requires_fresh_enrollment_and_revocable_grants() -> Result<()> {
        let db = &mut Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT);
            INSERT INTO settings VALUES('model.base_url','https://example.invalid/v1'),('model.model','v1');")?;
        init(db)?;
        let vault = &TestVault::default();
        let initial = run(db, "profiles", Value::Null, vault)?;
        let hub = &initial["profiles"][0];
        assert_eq!(hub["id"], "hub");
        assert_eq!(hub["has_key"], false);
        assert!(trust(db, hub, true, vault).is_err());
        assert!(prepare_turn(db, request(hub), vault).is_err());
        assert_eq!(vault.reads.get(), 0);
        let mut enroll = fresh();
        enroll["id"] = json!("hub");
        enroll["revision"] = hub["revision"].clone();
        let saved = run(db, "profile-save", enroll.clone(), vault)?;
        let p = &saved["profiles"][0];
        assert!(prepare_turn(db, request(p), vault).is_err());
        trust(db, p, true, vault)?;
        init(db)?;
        assert!(prepare_turn(db, request(p), vault).is_ok());
        trust(db, p, false, vault)?;
        assert!(prepare_turn(db, request(p), vault).is_err());
        trust(db, p, true, vault)?;
        enroll["revision"] = p["revision"].clone();
        enroll["api_key"] = json!("new-demo-key");
        let changed = run(db, "profile-save", enroll, vault)?;
        assert_eq!(changed["profiles"][0]["trusted"], false);
        assert!(prepare_turn(db, request(p), vault).is_err());
        assert!(prepare_turn(db, request(&changed["profiles"][0]), vault).is_err());
        Ok(())
    }

    #[test]
    fn isolated_profiles_keep_or_replace_credentials_and_reject_stale_writes() -> Result<()> {
        let db = &mut Connection::open_in_memory()?;
        let vault = &TestVault::default();
        assert_eq!(
            run(db, "profiles", Value::Null, vault)?,
            json!({"profiles":[]})
        );
        assert!(!db.table_exists(None, "manager_profiles")?);
        let first = run(db, "profile-save", fresh(), vault)?;
        assert!(!first.to_string().contains("demo-value"));
        let a = &first["profiles"][0];
        assert_eq!(a["has_key"], true);
        assert_eq!(a["base_url"], "https://example.invalid/v1");
        let mut next = fresh();
        next["name"] = json!("第二个配置");
        next["api_key"] = json!("demo-value-two");
        let both = run(db, "profile-save", next, vault)?;
        assert_eq!(both["profiles"][0], *a);
        assert_ne!(a["id"], both["profiles"][1]["id"]);
        assert_eq!(vault.keys.borrow().len(), 2);
        let mut edit = json!({"id":a["id"],"revision":a["revision"],"base_url":a["base_url"],
                              "name":"更名","model":"v2","api_key":""});
        let renamed = run(db, "profile-save", edit.clone(), vault)?;
        assert_eq!(renamed["profiles"][0]["model"], "v2");
        assert!(run(db, "profile-save", edit.clone(), vault).is_err());
        assert!(run(db, "profile-remove", edit.clone(), vault).is_err());
        assert_eq!(vault.keys.borrow().len(), 2);
        edit["revision"] = renamed["profiles"][0]["revision"].clone();
        edit["base_url"] = json!("https://other.invalid");
        assert!(run(db, "profile-save", edit.clone(), vault).is_err());
        edit["api_key"] = json!("replacement");
        vault.reject_writes.set(true);
        assert!(run(db, "profile-save", edit.clone(), vault).is_err());
        vault.reject_writes.set(false);
        assert_eq!(run(db, "profiles", Value::Null, vault)?, renamed);
        let changed = run(db, "profile-save", edit, vault)?;
        assert!(!vault.keys.borrow().values().any(|k| k == "demo-value-one"));
        let left = run(db, "profile-remove", changed["profiles"][0].clone(), vault)?;
        assert_eq!(left["profiles"], json!([both["profiles"][1]]));
        assert_eq!(vault.keys.borrow().len(), 1);
        assert!(vault.keys.borrow().values().any(|k| k == "demo-value-two"));
        Ok(())
    }

    #[test]
    fn stale_routes_and_unsupported_tools_fail_before_reading_a_key() -> Result<()> {
        let db = &mut Connection::open_in_memory()?;
        let vault = &TestVault::default();
        let p = run(db, "profile-save", fresh(), vault)?;
        let turn = request(&p["profiles"][0]);
        vault.reads.set(0);
        for field in [
            "profile_id",
            "revision",
            "base_url",
            "model",
            "protocol",
            "api_key",
        ] {
            let mut changed = turn.clone();
            changed[field] = json!("unexpected");
            assert!(run(db, "profile-turn", changed, vault).is_err());
        }
        let mut edited = turn.clone();
        edited["tools"] = json!([{"type":"function","function":{"name":"execute_task"}}]);
        assert!(run(db, "profile-turn", edited, vault).is_err());
        assert_eq!(vault.reads.get(), 0);
        assert!(prepare_turn(db, turn.clone(), vault).is_err());
        assert_eq!(vault.reads.get(), 0);
        trust(db, &p["profiles"][0], true, vault)?;
        vault.keys.borrow_mut().clear();
        assert!(run(db, "profile-turn", turn, vault).is_err());
        assert_eq!(vault.reads.get(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn sends_only_the_selected_credential_and_never_reflects_it() -> Result<()> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        let handler = |h: axum::http::HeaderMap, axum::Json(body): axum::Json<Value>| async move {
            assert_eq!(h["Authorization"], "Bearer demo-value-two");
            assert!(!body.to_string().contains("demo-value"));
            let content = if body["messages"][0]["content"] == "reflect" {
                "demo-value-two"
            } else {
                "ok"
            };
            axum::Json(json!({"choices":[{"message":{"role":"assistant","content":content}}]}))
        };
        let app = axum::Router::new().route("/chat/completions", axum::routing::post(handler));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        tokio::task::spawn_blocking(move || -> Result<()> {
            let db = &mut Connection::open_in_memory()?;
            let vault = &TestVault::default();
            let mut add = fresh();
            add["base_url"] = json!(url);
            run(db, "profile-save", add.clone(), vault)?;
            add["api_key"] = json!("demo-value-two");
            add["name"] = json!("另外一个");
            let p = run(db, "profile-save", add, vault)?;
            trust(db, &p["profiles"][1], true, vault)?;
            let mut turn = request(&p["profiles"][1]);
            let response = run(db, "profile-turn", turn.clone(), vault)?;
            assert_eq!(response["message"]["content"], "ok");
            turn["messages"][0]["content"] = json!("reflect");
            let error = run(db, "profile-turn", turn, vault).unwrap_err();
            assert!(!error.to_string().contains("demo-value"));
            Ok(())
        })
        .await??;
        server.abort();
        Ok(())
    }
}
