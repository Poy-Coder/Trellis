//! Configuration and per-destination consent for the management assistant.
//! Never return a credential, or an unvalidated legacy endpoint, to the webview.
use super::identity;
use crate::App;
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

#[path = "../../hubd/src/model_endpoint.rs"]
mod model_endpoint;

fn consent(c: &Connection, id: &str, identity: &str) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM model_consent WHERE profile=?1 AND identity=?2)",
        params![id, identity],
        |r| r.get(0),
    )?)
}

fn record_consent(c: &Connection, id: &str, identity: &str, enabled: bool) -> Result<()> {
    if enabled {
        c.execute(
            "INSERT INTO model_consent(profile,identity) VALUES(?1,?2)
            ON CONFLICT(profile) DO UPDATE SET identity=excluded.identity",
            params![id, identity],
        )?;
    } else {
        c.execute(
            "DELETE FROM model_consent WHERE profile=?1 AND identity=?2",
            params![id, identity],
        )?;
    }
    Ok(())
}

fn public_profile(c: &Connection, raw: &Value, shared: bool, ready: bool) -> Result<Value> {
    let id = if shared {
        "hub"
    } else {
        raw["id"].as_str().context("缺少配置编号")?
    };
    let endpoint = raw["base_url"].as_str().unwrap_or("");
    let valid = model_endpoint::base_url(endpoint).is_ok();
    let model = model_endpoint::model(raw["model"].as_str().unwrap_or("")).unwrap_or_default();
    let name = if shared {
        "Hub 共享配置".to_owned()
    } else {
        model_endpoint::name(raw["name"].as_str().unwrap_or(""))?
    };
    let configured = ready && valid && !model.is_empty() && raw["has_key"] == true;
    // Keep the exact saved URL for the Hub's stale-request guard (including
    // trailing slash). Never reflect arbitrary fields or API keys.
    let mut item = json!({
        "id":id,
        "name":name,
        "protocol":raw["protocol"].as_str().unwrap_or("openai"),
        "base_url": if valid {endpoint} else {""},
        "model":model,
        "revision":if shared {""} else {raw["revision"].as_str().context("缺少配置版本")?},
        "has_key":raw["has_key"]==true,
        "configured":configured,
        "legacy":!ready,
    });
    let key = identity(&item);
    item["trusted"] = json!(configured && consent(c, id, &key)?);
    if shared {
        item["revision"] = json!(key);
    }
    item["identity"] = json!(key);
    Ok(item)
}

impl App {
    fn shared_profile(&self, probe: bool) -> Result<Value> {
        let raw = self.hub_request("model/settings", None)?;
        let ready = !probe
            || self
                .manager_request("probe", &Value::Null)
                .is_ok_and(|r| r["version"] == 1);
        public_profile(&self.local.lock().unwrap(), &raw, true, ready)
    }

    fn custom_profiles(&self) -> Result<Vec<Value>> {
        if !self.dir.join("trellis.db").is_file() || !crate::hub_executable()?.is_file() {
            return Ok(vec![]);
        }
        let result = self.manager_once("profiles", &Value::Null)?;
        let rows = result["profiles"].as_array().context("无法读取模型配置")?;
        let c = self.local.lock().unwrap();
        rows.iter()
            .map(|raw| public_profile(&c, raw, false, true))
            .collect()
    }

    pub(super) fn selected_profile(&self, id: &str) -> Result<Value> {
        if id == "hub" {
            return self.shared_profile(false);
        }
        self.custom_profiles()?
            .into_iter()
            .find(|m| m["id"] == id)
            .context("当前模型设置已变更，请重新选择配置")
    }

    fn list_profiles(&self) -> Result<Value> {
        let mut shared = self.shared_profile(true)?;
        let mut all = vec![shared.clone()];
        all.extend(self.custom_profiles()?);
        shared["profiles"] = json!(all);
        Ok(shared)
    }

    fn save_shared(&self, p: &Value) -> Result<()> {
        let current = self.shared_profile(false)?;
        ensure!(
            p["revision"] == current["revision"],
            "模型设置已变更，请重新打开模型配置"
        );
        let base = model_endpoint::base_url(p["base_url"].as_str().unwrap_or(""))?;
        let model = model_endpoint::model(p["model"].as_str().unwrap_or(""))?;
        let api_key = model_endpoint::api_key(p["api_key"].as_str().unwrap_or(""))?;
        ensure!(
            api_key.is_empty()
                || ![&model, &base]
                    .iter()
                    .any(|s| s.as_str() == api_key || (api_key.len() >= 8 && s.contains(api_key))),
            "请仅在 API Key 栏填写密钥"
        );
        let same = current["base_url"]
            .as_str()
            .and_then(|s| model_endpoint::base_url(s).ok())
            .as_ref()
            == Some(&base);
        ensure!(
            !api_key.is_empty() || (same && current["has_key"] == true),
            "首次配置或更换服务地址时，请填写该服务的 API Key"
        );
        let mut next = json!({"protocol":"openai","base_url":base,"model":model,"api_key":""});
        if !api_key.is_empty() {
            next["api_key"] = json!(api_key);
        }
        self.hub_request("model/settings", Some(&next))?;
        if !api_key.is_empty() || current["model"] != model || !same {
            record_consent(
                &self.local.lock().unwrap(),
                "hub",
                current["identity"].as_str().unwrap_or(""),
                false,
            )?;
        }
        Ok(())
    }

    pub(super) fn profile_command(&self, op: &str, p: &Value) -> Result<Value> {
        match op {
            "manager-info" if p["profiles"] != true => return self.shared_profile(true),
            "manager-info" => {}
            "manager-trust" => {
                let list = self.list_profiles()?;
                let enabled = p["trusted"].as_bool().context("请确认授权选项")?;
                let key = p["identity"].as_str().context("请选择模型")?;
                let profile = list["profiles"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|m| m["identity"] == key)
                    .context("当前模型设置已变更，请重新选择配置")?;
                ensure!(
                    !enabled || profile["configured"] == true,
                    "请先完善模型配置"
                );
                record_consent(
                    &self.local.lock().unwrap(),
                    profile["id"].as_str().unwrap(),
                    key,
                    enabled,
                )?;
                if !enabled {
                    self.turns.lock().unwrap().retain(|_, t| t.identity != key);
                }
            }
            "manager-profile-save" if p["id"] == "hub" => self.save_shared(p)?,
            "manager-profile-save" | "manager-profile-remove" => {
                let remove = op == "manager-profile-remove";
                ensure!(p["id"] != "hub", "无法删除 Hub 共享配置");
                self.manager_once(
                    if remove {
                        "profile-remove"
                    } else {
                        "profile-save"
                    },
                    p,
                )?;
                if let Some(id) = p["id"].as_str().filter(|s| !s.is_empty()) {
                    self.local
                        .lock()
                        .unwrap()
                        .execute("DELETE FROM model_consent WHERE profile=?1", [id])?;
                }
            }
            _ => bail!("未知模型操作"),
        }
        self.list_profiles()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn consent_is_scoped_persistent_and_revocable() -> Result<()> {
        let folder = std::env::temp_dir().join(format!("trellis-model-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&folder)?;
        let raw = json!({"id":"a","name":"测试","protocol":"openai","model":"demo","base_url":"https://example.invalid/v1","has_key":true,"api_key":"not-returned","revision":"initial"});
        let c = crate::local::open(&folder, false)?;
        let one = public_profile(&c, &raw, false, true)?;
        assert_eq!(one["trusted"], false);
        assert!(!one.to_string().contains("not-returned"));
        let key = one["identity"].as_str().unwrap();
        record_consent(&c, "a", key, true)?;
        drop(c);
        let c = crate::local::open(&folder, false)?;
        assert_eq!(public_profile(&c, &raw, false, true)?["trusted"], true);
        for k in ["model", "base_url", "id", "revision", "protocol"] {
            let mut changed = raw.clone();
            changed[k] = json!(if k == "base_url" {
                "https://other.invalid"
            } else {
                "other"
            });
            assert_eq!(public_profile(&c, &changed, false, true)?["trusted"], false);
        }
        let mut bad = raw.clone();
        bad["base_url"] = json!("https://demo.invalid/v1?access=do-not-display");
        let view = public_profile(&c, &bad, true, true)?;
        assert_eq!(view["configured"], false);
        assert_eq!(view["base_url"], "");
        record_consent(&c, "a", key, false)?;
        assert_eq!(public_profile(&c, &raw, false, true)?["trusted"], false);
        drop(c);
        std::fs::remove_file(folder.join("desk.db"))?;
        std::fs::remove_dir(folder)?;
        Ok(())
    }
}
