//! Desk-only capability inventory. A file on disk is not an invocation.
mod inventory;
#[cfg(test)]
mod tests;
mod usage;

use crate::{cli::directory, extract::safe_text, myagents::regular_path, App};
use anyhow::{bail, ensure, Context, Result};
use chrono::{Local, Utc};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env, fs,
    io::Read,
    path::{Path, PathBuf},
};

pub(crate) fn init(c: &Connection) -> Result<()> {
    c.execute_batch("
        CREATE TABLE IF NOT EXISTS capability_state(source TEXT PRIMARY KEY, snapshot TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS capability_settings(key TEXT PRIMARY KEY, rule TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS capability_projects(id TEXT PRIMARY KEY, path TEXT UNIQUE NOT NULL);
        CREATE TABLE IF NOT EXISTS capability_clock(id INTEGER PRIMARY KEY, revision INTEGER NOT NULL);
        INSERT OR IGNORE INTO capability_clock VALUES(1,0);")?;
    Ok(())
}
fn revision(c: &Connection) -> Result<i64> {
    Ok(c.query_row(
        "SELECT revision FROM capability_clock WHERE id=1",
        [],
        |r| r.get(0),
    )?)
}
fn bump(c: &Connection) -> Result<()> {
    c.execute(
        "UPDATE capability_clock SET revision=revision+1 WHERE id=1",
        [],
    )?;
    Ok(())
}

fn hash(raw: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(raw))
}
fn now() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
fn named(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= 192
        && safe_text(s)
        && !matches!(s, "." | ".." | "__proto__" | "constructor" | "prototype")
        && s.chars()
            .all(|c| c.is_alphanumeric() || " -_@.:+()".contains(c))
}
fn val<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    ensure!(
        path.parent().is_some_and(directory) && regular_path(path, false),
        "不读取链接或特殊文件"
    );
    let f = fs::File::open(path)?;
    let mut b = Vec::new();
    f.take(limit + 1).read_to_end(&mut b)?;
    ensure!(b.len() as u64 <= limit, "文件超过读取限制");
    Ok(b)
}
fn optional(path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
    match path.symlink_metadata() {
        Ok(_) => file(path, limit).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
struct Entry {
    id: String,
    agent: String,
    kind: String,
    name: String,
    scope: String,
    origin: String,
    mode: String,
    description: String,
    version: String,
    parent: String,
    fingerprint: String,
    bytes: u64,
    stamp: String,
    first: String,
    changed: String,
    previous: String,
    expires: String,
    issue: String,
    tools: Vec<String>,
    unverified: bool,
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Source {
    at: String,
    error: String,
    partial: bool,
    agent: String,
    scope: String,
    items: Vec<Entry>,
    events: Vec<usage::Event>,
    cursors: BTreeMap<String, String>,
    coverage: String,
    sampled: usize,
    sweep: String,
    overrides: BTreeMap<String, String>,
    offset: usize,
    indexed: usize,
}
#[derive(Clone)]
struct Profile {
    agent: String,
    home: PathBuf,
    shared: Option<PathBuf>,
    scope: String,
}
impl Profile {
    fn key(&self) -> String {
        hash(json!([self.agent, self.home, self.shared, self.scope]).to_string())
    }
    fn config(&self) -> PathBuf {
        self.home.join(match self.agent.as_str() {
            "codex" => "config.toml",
            "claude-code" if !self.scope.is_empty() => "settings.local.json",
            _ => "settings.json",
        })
    }
}
fn registered(c: &Connection) -> Result<BTreeMap<String, PathBuf>> {
    let mut q = c.prepare("SELECT id,path FROM capability_projects")?;
    let rows = q.query_map([], |r| {
        Ok((r.get(0)?, PathBuf::from(r.get::<_, String>(1)?)))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
fn profiles(roots: &BTreeMap<String, PathBuf>) -> Result<Vec<Profile>> {
    let home = env::home_dir().context("主目录不可用")?;
    use crate::client_dirs as client_paths;
    let mut all = vec![
        Profile {
            agent: "codex".into(),
            home: crate::codex::codex_home()?,
            shared: Some(
                crate::client_dirs::selected("shared").unwrap_or_else(|| home.join(".agents")),
            ),
            scope: String::new(),
        },
        Profile {
            agent: "myagents".into(),
            home: client_paths::myagents()?,
            shared: None,
            scope: String::new(),
        },
        Profile {
            agent: "workbuddy".into(),
            home: client_paths::workbuddy()?,
            shared: None,
            scope: String::new(),
        },
    ];
    if let Some(home) = crate::client_dirs::claude_roots()?.projects_home {
        all.insert(
            1,
            Profile {
                agent: "claude-code".into(),
                home,
                shared: None,
                scope: String::new(),
            },
        );
    }
    for (scope, dir) in roots {
        for (agent, sub) in [("codex", ".codex"), ("claude-code", ".claude")] {
            all.push(Profile {
                agent: agent.into(),
                home: dir.join(sub),
                shared: (agent == "codex").then(|| dir.join(".agents")),
                scope: scope.clone(),
            });
        }
    }
    Ok(all)
}

fn snapshots(c: &Connection) -> Result<BTreeMap<String, Source>> {
    let mut q = c.prepare("SELECT source,snapshot FROM capability_state")?;
    let mut out = BTreeMap::new();
    for row in q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (id, s) = row?;
        out.insert(id, serde_json::from_str(&s)?);
    }
    Ok(out)
}

pub(crate) fn read(c: &Connection, demo: bool, last: &Value) -> Result<Value> {
    if last == "skip" {
        return Ok(Value::Null);
    }
    let tx = c.unchecked_transaction()?;
    read_snapshot(&tx, demo, last)
}

pub(crate) fn read_snapshot(tx: &Connection, demo: bool, last: &Value) -> Result<Value> {
    let rev = revision(tx)?;
    if last.as_i64() == Some(rev) {
        return Ok(Value::Null);
    }
    let mut rules = BTreeMap::new();
    let mut q = tx.prepare("SELECT key,rule FROM capability_settings")?;
    for row in q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (k, v) = row?;
        rules.insert(k, serde_json::from_str::<Value>(&v)?);
    }
    let mut items = Vec::new();
    let mut events = Vec::new();
    let mut sources = Vec::new();
    let mut rows = snapshots(tx)?;
    if demo {
        rows.insert("inventory:demo".into(), demo_source());
    }
    for (key, s) in rows {
        for mut e in s.items {
            e.stamp.clear();
            items.push(e);
        }
        events.extend(s.events);
        sources.push(json!({"agent":s.agent,"scope":s.scope,"at":s.at,"error":s.error,"partial":s.partial,
            "coverage":s.coverage,"through":s.cursors.get("through"),"sampled":s.sampled,"indexed":s.indexed,"overrides":s.overrides,"kind":key.split(':').next()}));
    }
    Ok(
        json!({"revision":rev,"items":items,"events":events,"sources":sources,"rules":rules,
        "roots":registered(tx)?}),
    )
}

fn update_source<F: FnOnce(&Source) -> Result<Source>>(
    old: &BTreeMap<String, Source>,
    new: &mut BTreeMap<String, Source>,
    key: String,
    p: &Profile,
    run: F,
) {
    let empty = Source::default();
    let prior = old.get(&key).unwrap_or(&empty);
    let mut s = match run(prior) {
        Ok(mut s) => {
            s.at = now();
            s.sweep = Local::now().date_naive().to_string();
            s.error.clear();
            s
        }
        Err(_) => {
            // Do not leak parser errors (possibly containing a setting value).
            let mut s = prior.clone();
            s.error = "读取未完成，请检查目录、文件格式和权限。保留上次结果".into();
            s
        }
    };
    s.agent = p.agent.clone();
    s.scope = p.scope.clone();
    new.insert(key, s);
}

pub(crate) fn refresh(app: &App, force: bool) -> Result<()> {
    if app.demo {
        return Ok(());
    }
    let _guard = app.capabilities.lock().unwrap();
    scan(app, force)
}

fn scan(app: &App, force: bool) -> Result<()> {
    scan_with(app, force, &Default::default())
}
pub(crate) fn scan_with(app: &App, force: bool, control: &crate::scan::Control) -> Result<()> {
    let (rev, profiles, old) = {
        let db = app.local.lock().unwrap();
        let tx = db.unchecked_transaction()?;
        (
            revision(&tx)?,
            profiles(&registered(&tx)?)?,
            snapshots(&tx)?,
        )
    };
    let mut next = BTreeMap::new();
    let today = Local::now().date_naive().to_string();
    for (index, p) in profiles.iter().enumerate() {
        control.check()?;
        control.step(
            40 + index * 14 / profiles.len(),
            format!(
                "B · Skill / MCP · {}  ({}/{})",
                p.agent,
                index + 1,
                profiles.len()
            ),
        );
        let key = p.key();
        let user = profiles
            .iter()
            .find(|other| other.agent == p.agent && other.scope.is_empty());
        let profile = p.clone();
        let prior = old
            .get(&format!("inventory:{key}"))
            .cloned()
            .unwrap_or_default();
        let refresh = force || prior.sweep != today;
        let mut inventory =
            control.read(1800, move || inventory::collect(&profile, &prior, refresh));
        if !p.scope.is_empty() {
            if let Some(owner) = user {
                if let Some(global) = next.get(&format!("inventory:{}", owner.key())) {
                    inventory = inventory.and_then(|mut local| {
                        local.overrides = inventory::overrides(p, owner, global)?;
                        Ok(local)
                    });
                }
            }
        }
        update_source(&old, &mut next, format!("inventory:{key}"), p, |_| {
            inventory
        });
        if p.scope.is_empty() {
            update_source(&old, &mut next, format!("usage:{key}"), p, |prev| {
                let profile = p.clone();
                let refresh = force || prev.sweep != today;
                let prior = prev.clone();
                control.read(3200, move || usage::native(&profile, &prior, refresh))
            });
            update_source(&old, &mut next, format!("report:{key}"), p, |prev| {
                let (dir, profile, prior) = (app.dir.clone(), p.clone(), prev.clone());
                control.read(900, move || usage::report(&dir, &profile, &prior))
            });
        }
    }
    control.check()?;
    let mut db = app.local.lock().unwrap();
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    ensure!(revision(&tx)? == rev, "盘点期间设置已更新，请重新核对");
    for id in old.keys().filter(|id| !next.contains_key(*id)) {
        tx.execute("DELETE FROM capability_state WHERE source=?1", [id])?;
    }
    for (id, s) in &next {
        tx.execute(
            "INSERT OR REPLACE INTO capability_state VALUES(?1,?2)",
            params![id, serde_json::to_string(s)?],
        )?;
    }
    bump(&tx)?;
    tx.commit()?;
    Ok(())
}

fn rule(c: &mut Connection, p: &Value, demo: bool) -> Result<()> {
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let id = val(p, "id");
    ensure!(
        id.len() <= 80
            && (demo && demo_source().items.iter().any(|e| e.id == id)
                || snapshots(&tx)?
                    .values()
                    .any(|s| s.items.iter().any(|e| e.id == id))),
        "条目已变化，请重新核对"
    );
    let next = p["rule"].clone();
    let prev = tx
        .query_row(
            "SELECT rule FROM capability_settings WHERE key=?1",
            [id],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .map(|v| serde_json::from_str::<Value>(&v))
        .transpose()?
        .unwrap_or(json!({}));
    ensure!(
        next.is_object() && next.to_string().len() < 16384 && prev == p["expected"],
        "偏好已变化或过长，请刷新后重试"
    );
    for (k, v) in next.as_object().unwrap() {
        let valid = match k.as_str() {
            "feedback" => v.as_array().is_some_and(|items| {
                items.len() <= 64
                    && items.iter().all(|item| {
                        item.as_object().is_some_and(|x| x.len() == 5)
                            && ["phase", "project", "version"].iter().all(|k| {
                                let key = val(item, k);
                                !key.is_empty()
                                    && key.len() <= 64
                                    && key.bytes().all(|b| {
                                        b.is_ascii_alphanumeric() || matches!(b, b'-' | b':')
                                    })
                            })
                            && matches!(val(item, "signal"), "useful" | "skip" | "keep")
                            && val(item, "at").parse::<chrono::DateTime<Utc>>().is_ok()
                    })
            }),
            "protect" | "mute" => v.is_boolean(),
            "aliases" => v.as_str().is_some_and(|s| {
                s.chars().count() <= 180 && safe_text(s) && !s.chars().any(char::is_control)
            }),
            "until" | "due" => v
                .as_str()
                .is_some_and(|s| s.is_empty() || s.parse::<chrono::NaiveDate>().is_ok()),
            "ignored" => v.as_str().is_some_and(|s| s.len() <= 128),
            "projects" | "excluded" | "dismissed" => v.as_array().is_some_and(|a| {
                a.len() <= 100
                    && a.iter().all(|x| {
                        x.as_str().is_some_and(|s| {
                            !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control)
                        })
                    })
            }),
            _ => false,
        };
        ensure!(valid, "偏好内容不受支持，请检查日期或别名");
    }
    tx.execute(
        "INSERT OR REPLACE INTO capability_settings VALUES(?1,?2)",
        params![id, next.to_string()],
    )?;
    bump(&tx)?;
    tx.commit()?;
    Ok(())
}

fn project(c: &mut Connection, p: &Value) -> Result<()> {
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let id = val(p, "id");
    ensure!(
        !id.is_empty() && id.len() <= 160 && !id.chars().any(char::is_control),
        "请选择要关联的项目"
    );
    let roots = registered(&tx)?;
    if p["remove"] == true {
        ensure!(
            roots.get(id).and_then(|p| p.to_str()) == p["path"].as_str(),
            "目录已变化，请刷新"
        );
        tx.execute("DELETE FROM capability_projects WHERE id=?1", [id])?;
        tx.execute(
            "DELETE FROM capability_state WHERE json_extract(snapshot,'$.scope')=?1",
            [id],
        )?;
    } else {
        let path = PathBuf::from(val(p, "path").trim());
        ensure!(
            roots.len() < 12
                && !roots.contains_key(id)
                && directory(&path)
                && path.parent().is_some()
                && Some(&path) != env::home_dir().as_ref(),
            "请选择未登记的本机项目目录，最多登记 12 项"
        );
        ensure!(
            !roots
                .values()
                .any(|r| r.canonicalize().ok() == path.canonicalize().ok()),
            "该目录已经关联了其他项目"
        );
        tx.execute(
            "INSERT INTO capability_projects VALUES(?1,?2)",
            params![id, path.to_str()],
        )?;
    }
    bump(&tx)?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn command(app: &App, op: &str, p: &Value) -> Result<Value> {
    match op {
        "capability-rule" => rule(&mut app.local.lock().unwrap(), p, app.demo)?,
        "capability-scan" => refresh(app, true)?,
        "capability-project" => {
            ensure!(!app.demo, "演示模式不允许读取真实项目");
            let _guard = app.capabilities.lock().unwrap();
            project(&mut app.local.lock().unwrap(), p)?;
            if scan(app, true).is_err() {
                return Ok(json!({"message":"设置已保存，请重新盘点核对最新状态"}));
            }
        }
        _ => bail!("未知盘点操作"),
    }
    Ok(json!({"ok":true}))
}
fn demo_source() -> Source {
    let mut source = Source {
        at: now(),
        agent: "codex".into(),
        ..Default::default()
    };
    for (id, kind, name, desc, mode) in [
        (
            "demo-budget",
            "skill",
            "季度报表",
            "汇总预算与支出，生成 Excel 工作表",
            "enabled",
        ),
        (
            "demo-doc",
            "skill",
            "公文排版",
            "报送稿、正式文件与通知排版",
            "found",
        ),
        (
            "demo-doc2",
            "skill",
            "公文排版",
            "旧版模板与公文排版",
            "found",
        ),
        (
            "demo-cloud",
            "plugin",
            "文档助手",
            "使用共享表格与文档",
            "cache",
        ),
        ("demo-mcp", "mcp", "报表服务", "按需查询报表", "enabled"),
        (
            "demo-hook",
            "hook",
            "SessionStart",
            "会话开始时运行",
            "registered",
        ),
    ] {
        source.items.push(Entry {
            id: id.into(),
            name: name.into(),
            description: desc.into(),
            kind: kind.into(),
            agent: "codex".into(),
            origin: format!("示例/{id}"),
            first: now(),
            fingerprint: hash(id),
            mode: mode.into(),
            ..Default::default()
        });
    }
    for (id, session, name, kind, action, chars) in [
        (
            "demo-1",
            "demo-q1",
            "季度报表",
            "skill",
            "visible",
            Some(30),
        ),
        ("demo-2", "demo-q1", "报表服务", "mcp", "visible", Some(76)),
        ("demo-3", "demo-q1", "季度报表", "skill", "read", Some(1120)),
        (
            "demo-4",
            "demo-q2",
            "季度报表",
            "skill",
            "visible",
            Some(30),
        ),
        ("demo-5", "demo-q2", "季度报表", "skill", "ok", None),
    ] {
        source.events.push(
            serde_json::from_value(json!({"agent":"codex","session":session,
            "id":id,"name":name,"kind":kind,"action":action,"chars":chars,"at":now()}))
            .unwrap(),
        );
    }
    source
}
