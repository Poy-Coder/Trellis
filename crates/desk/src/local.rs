//! Desk-only state. Never change the hub schema or write into agent workspaces.
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::path::Path;
use uuid::Uuid;

pub(crate) fn dark_mode(c: &Connection) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM desktop_preferences WHERE name='dark_mode')",
        [],
        |r| r.get(0),
    )?)
}

pub(crate) fn set_dark_mode(c: &Connection, enabled: bool) -> Result<()> {
    c.execute(
        if enabled {
            "INSERT OR IGNORE INTO desktop_preferences(name) VALUES('dark_mode')"
        } else {
            "DELETE FROM desktop_preferences WHERE name='dark_mode'"
        },
        [],
    )?;
    Ok(())
}

pub(crate) fn display_name(c: &Connection) -> Result<String> {
    Ok(c.query_row(
        "SELECT value FROM desktop_preferences WHERE name='display_name'",
        [],
        |row| row.get(0),
    )
    .optional()?
    .unwrap_or_default())
}

pub(crate) fn set_display_name(c: &Connection, name: &str) -> Result<String> {
    let name = name.trim();
    ensure!(
        name.chars().count() <= 24 && !name.chars().any(|c| c.is_control()),
        "名称最多 24 个字，请使用单行文字"
    );
    if name.is_empty() {
        c.execute(
            "DELETE FROM desktop_preferences WHERE name='display_name'",
            [],
        )?;
    } else {
        c.execute(
            "INSERT INTO desktop_preferences(name,value) VALUES('display_name',?1)
            ON CONFLICT(name) DO UPDATE SET value=excluded.value",
            [name],
        )?;
    }
    Ok(name.to_owned())
}

pub fn open(dir: &Path, demo: bool) -> Result<Connection> {
    let c = Connection::open(dir.join(if demo { "desk-demo.db" } else { "desk.db" }))?;
    c.busy_timeout(std::time::Duration::from_secs(3))?;
    init(&c)?;
    Ok(c)
}

fn init(c: &Connection) -> Result<()> {
    use trellis_local::storage;
    let steps: &[storage::Migration] = &[
        |db| {
            // Consent moved to the Hub. No legacy approval grants network access.
            db.execute_batch("CREATE INDEX IF NOT EXISTS links_task ON links(task)")?;
            Ok(())
        },
        crate::review::migrate,
    ];
    storage::compatible(c, steps)?;
    c.execute_batch(
        "
        PRAGMA foreign_keys = ON;
        CREATE TABLE IF NOT EXISTS client_roots_v1(client TEXT PRIMARY KEY, root TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS desktop_preferences(name TEXT PRIMARY KEY, value TEXT NOT NULL DEFAULT '');
        CREATE TABLE IF NOT EXISTS classification(id TEXT PRIMARY KEY, state TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS mapped_sources(id TEXT PRIMARY KEY, config TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS pauses(id TEXT PRIMARY KEY, record TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS reminders(
            id TEXT PRIMARY KEY, signature TEXT NOT NULL, until_ms INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS focus_history(
            id TEXT PRIMARY KEY, started_ms INTEGER NOT NULL, until_ms INTEGER NOT NULL,
            signature TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS kept_files_v1(reference TEXT PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS upkeep(id TEXT PRIMARY KEY, record TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS task_meta(id TEXT PRIMARY KEY, priority TEXT NOT NULL, labels TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS marks(
            agent TEXT, session TEXT, pinned INTEGER NOT NULL DEFAULT 0,
            seen TEXT NOT NULL DEFAULT '', PRIMARY KEY(agent,session));
        CREATE TABLE IF NOT EXISTS links(
            agent TEXT, session TEXT, task TEXT, PRIMARY KEY(agent,session,task));
        CREATE TABLE IF NOT EXISTS notes(
            id TEXT PRIMARY KEY, agent TEXT NOT NULL, session TEXT NOT NULL,
            title TEXT NOT NULL, body TEXT NOT NULL, stamp TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS note_tasks(
            note TEXT PRIMARY KEY REFERENCES notes(id) ON DELETE CASCADE, task TEXT NOT NULL);",
    )?;
    // Older desks used this table for presence flags only. Existing shortcuts
    // and their decisions must survive the first run with a local profile.
    if !c
        .prepare("SELECT * FROM desktop_preferences LIMIT 0")?
        .column_names()
        .contains(&"value")
    {
        c.execute_batch(
            "ALTER TABLE desktop_preferences ADD COLUMN value TEXT NOT NULL DEFAULT ''",
        )?;
    }
    crate::projects::init(c)?;
    crate::capabilities::init(c)?;
    storage::migrate(c, steps)
}

pub fn read(c: &Connection) -> Result<Value> {
    let mut marks = c.prepare("SELECT agent,session,pinned,seen FROM marks")?;
    let marks = marks
        .query_map([], |row| {
            Ok(json!({
                "agent":row.get::<_,String>(0)?, "session":row.get::<_,String>(1)?,
                "pinned":row.get::<_,bool>(2)?, "seen":row.get::<_,String>(3)?
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut links = c.prepare("SELECT agent,session,task FROM links")?;
    let links = links
        .query_map([], |row| {
            Ok(json!({
                "agent":row.get::<_,String>(0)?, "session":row.get::<_,String>(1)?,
                "task":row.get::<_,String>(2)?
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut notes =
        c.prepare("SELECT id,agent,session,title,body,stamp,task FROM notes LEFT JOIN note_tasks ON note=id ORDER BY stamp DESC")?;
    let notes = notes.query_map([], |row| Ok(json!({
        "id":row.get::<_,String>(0)?, "source_id":row.get::<_,String>(1)?,
        "session":row.get::<_,String>(2)?, "title":row.get::<_,String>(3)?,
        "content":row.get::<_,String>(4)?, "captured_at":row.get::<_,String>(5)?, "kind":"note",
        "task":row.get::<_,Option<String>>(6)?
    })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut rows = c.prepare("SELECT id,state FROM classification")?;
    let flags = rows
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<std::collections::HashMap<_, _>>>()?;
    let mut rows = c.prepare("SELECT id,priority,labels FROM task_meta")?;
    let meta = rows
        .query_map([], |r| {
            let labels: Vec<String> =
                serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default();
            Ok((
                r.get::<_, String>(0)?,
                json!({"priority":r.get::<_,String>(1)?,"labels":labels}),
            ))
        })?
        .collect::<rusqlite::Result<std::collections::HashMap<_, _>>>()?;
    let mut rows = c.prepare("SELECT id,record FROM pauses")?;
    let pauses = rows
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .map(|(k, v)| Ok((k, serde_json::from_str::<Value>(&v)?)))
        .collect::<Result<std::collections::HashMap<_, _>>>()?;
    let mut rows =
        c.prepare("SELECT record FROM upkeep ORDER BY json_extract(record,'$.updated') DESC, id")?;
    let upkeep = rows
        .query_map([], |r| r.get::<_, String>(0))?
        .map(|record| Ok(serde_json::from_str::<Value>(&record?)?))
        .collect::<Result<Vec<_>>>()?;
    let now = chrono::Utc::now().timestamp_millis();
    let kept = c
        .prepare("SELECT reference FROM kept_files_v1 ORDER BY reference")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let reminders = read_timing(c, false, now)?;
    let focus = read_timing(c, true, now)?;
    Ok(
        json!({"marks":marks,"links":links,"notes":notes,"flags":flags,"meta":meta,
        "pauses":pauses,"upkeep":upkeep,"kept_files":kept,"reminders":reminders,"focus":focus,
        "tracking":crate::projects::read(c)?}),
    )
}

// Keep only local identifiers, opaque change fingerprints and timer boundaries.
// A stopped focus session remains a return point, never a timer waiting to restart.
fn read_timing(c: &Connection, focus: bool, now: i64) -> Result<Vec<Value>> {
    let mut stmt = c.prepare(if focus {
        "SELECT id,signature,until_ms,started_ms FROM focus_history
         ORDER BY started_ms DESC, rowid DESC LIMIT 5"
    } else {
        "SELECT id,signature,until_ms,0 FROM reminders WHERE until_ms > ?1 ORDER BY until_ms"
    })?;
    let mut rows = if focus {
        stmt.query([])?
    } else {
        stmt.query([now])?
    };
    let mut result = vec![];
    while let Some(row) = rows.next()? {
        result.push(
            json!({"id":row.get::<_,String>(0)?, "signature":row.get::<_,String>(1)?,
            "until":row.get::<_,i64>(2)?, "at":row.get::<_,i64>(3)?}),
        );
    }
    Ok(result)
}

pub fn attention(c: &mut Connection, p: &Value) -> Result<Value> {
    let now = chrono::Utc::now().timestamp_millis();
    let id = p["id"].as_str().unwrap_or_default();
    let signature = p["signature"].as_str().unwrap_or_default();
    ensure!(
        !id.trim().is_empty() && id.len() <= 4096 && !id.contains('\0'),
        "无效的记录编号"
    );
    ensure!(
        signature.len() <= 5 * 22
            && (signature.split('/').count() == 1
                || (signature.split('/').count() == 5
                    && matches!(p["action"].as_str(), Some("start" | "stop" | "forget"))))
            && signature.split('/').all(|part| part
                .strip_prefix("hint:")
                .is_some_and(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))),
        "缺少变化标记"
    );
    let tx = c.transaction()?;
    tx.execute("DELETE FROM reminders WHERE until_ms <= ?1", [now])?;
    match p["action"].as_str() {
        Some("later") => {
            let until = p["until"].as_i64().context("请选择提醒时间")?;
            ensure!(
                (now + 1..=now + 36 * 3_600_000).contains(&until),
                "请选择未来 36 小时内的时间"
            );
            tx.execute("INSERT INTO reminders VALUES(?1,?2,?3)
                ON CONFLICT(id) DO UPDATE SET signature=excluded.signature, until_ms=excluded.until_ms",
                params![id, signature, until])?;
        }
        Some("restore") => {
            let changed = tx.execute(
                "DELETE FROM reminders WHERE id=?1 AND signature=?2 AND until_ms=?3",
                params![id, signature, p["until"].as_i64()],
            )?;
            ensure!(changed == 1, "提醒已更新，请刷新");
        }
        Some("start") => {
            let minutes = p["minutes"].as_i64().unwrap_or_default();
            ensure!(matches!(minutes, 25 | 50), "请选择 25 或 50 分钟");
            tx.execute("UPDATE focus_history SET until_ms=0 WHERE until_ms>0", [])?;
            tx.execute(
                "INSERT OR REPLACE INTO focus_history VALUES(?1,?2,?3,?4)",
                params![id, now, now + minutes * 60_000, signature],
            )?;
            tx.execute(
                "DELETE FROM focus_history WHERE id NOT IN
                (SELECT id FROM focus_history ORDER BY started_ms DESC, rowid DESC LIMIT 5)",
                [],
            )?;
        }
        Some(action @ ("stop" | "forget")) => {
            let sql = if action == "stop" {
                "UPDATE focus_history SET until_ms=0 WHERE id=?1 AND signature=?2 AND started_ms=?3"
            } else {
                "DELETE FROM focus_history WHERE id=?1 AND signature=?2 AND started_ms=?3"
            };
            let changed = tx.execute(sql, params![id, signature, p["at"].as_i64()])?;
            ensure!(changed == 1, "专注记录已更新，请刷新");
        }
        _ => anyhow::bail!("无法识别的提醒操作"),
    }
    tx.commit()?;
    Ok(json!({"ok":true, "reminders":read_timing(c,false,now)?, "focus":read_timing(c,true,now)?}))
}

// Only these fields come from the form. References are opaque local links,
// never commands, file operations or instructions for an agent.
#[derive(serde::Deserialize, serde::Serialize)]
struct UpkeepForm {
    title: String,
    kind: String,
    #[serde(default)]
    owner: String,
    #[serde(default)]
    agent: String,
    #[serde(default)]
    note: String,
    days: u16,
    #[serde(default)]
    last: String,
    state: String,
    refs: Vec<UpkeepRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    aliases: Vec<String>,
}

#[derive(serde::Deserialize, serde::Serialize)]
struct UpkeepRef {
    kind: String,
    id: String,
    agent: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    workspace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
}

fn upkeep_date(date: &str) -> bool {
    date.len() == 10
        && chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok_and(|d| d.to_string() == date)
}

fn upkeep_form(p: &Value) -> Result<Value> {
    let mut form: UpkeepForm =
        serde::Deserialize::deserialize(p).context("维护记录字段不完整或类型无效")?;
    form.title = form.title.trim().to_owned();
    ensure!(
        !form.title.is_empty() && form.title.chars().count() <= 120,
        "请填写 1 至 120 字的维护名称"
    );
    ensure!(
        matches!(
            form.kind.as_str(),
            "server" | "site" | "service" | "process" | "project" | "other"
        ),
        "维护类型无效"
    );
    ensure!(
        matches!(
            form.state.as_str(),
            "active" | "paused" | "archived" | "ignored"
        ),
        "维护状态无效"
    );
    ensure!(form.note.chars().count() <= 1200, "维护备注最多 1200 字");
    ensure!(
        form.owner.chars().count() <= 80 && form.agent.len() <= 256,
        "请精简负责人或来源"
    );
    ensure!(form.days <= 3650, "复核周期应为 0 至 3650 天");
    ensure!(
        form.last.is_empty() || upkeep_date(&form.last),
        "上次复核日期无效"
    );
    ensure!(
        form.aliases.len() <= 8
            && form
                .aliases
                .iter()
                .all(|a| (2..=60).contains(&a.trim().chars().count())
                    && !a.contains(['/', '\\', '@', '\r', '\n'])),
        "别名最多 8 个，每个 2 至 60 字，不含路径"
    );
    ensure!(form.refs.len() <= 60, "最多关联 60 个来源");
    for link in &form.refs {
        ensure!(
            !link.id.trim().is_empty()
                && matches!(
                    link.kind.as_str(),
                    "memory" | "session" | "task" | "project" | "job"
                ),
            "请核对关联来源的类型和编号"
        );
    }
    Ok(serde_json::to_value(form)?)
}

/// Record an explicit edit or human review. Lock before checking the revision
/// so a stale form cannot overwrite a review, including across connections.
pub fn upkeep(c: &Connection, p: &Value) -> Result<Value> {
    let id = p["id"].as_str().context("缺少维护编号")?;
    ensure!(
        (1..=160).contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-')),
        "维护编号无效"
    );
    let tx = rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate)?;
    let stored = tx
        .query_row("SELECT record FROM upkeep WHERE id=?1", [id], |r| {
            r.get::<_, String>(0)
        })
        .optional()?;
    let current = stored
        .as_deref()
        .map(serde_json::from_str::<Value>)
        .transpose()?;
    let mut now = chrono::Utc::now();
    if let Some(previous) = &current {
        let updated = previous["updated"].as_str().context("维护记录缺少版本")?;
        ensure!(p["updated"] == updated, "维护记录已更新，请刷新后重试");
        // Even rapid consecutive writes or a clock correction must invalidate
        // every outstanding copy of the previous revision.
        let before = chrono::DateTime::parse_from_rfc3339(updated)?.to_utc();
        now = now.max(
            before
                .checked_add_signed(chrono::TimeDelta::nanoseconds(1))
                .context("维护版本时间无效")?,
        );
    } else {
        ensure!(
            p.get("updated").is_none() || p["updated"] == "",
            "原维护记录不存在，请刷新后重试"
        );
    }
    let mut record = match p["action"].as_str() {
        Some("restore") => {
            ensure!(
                id.starts_with("hint:")
                    && current.as_ref().is_some_and(|v| v["state"] == "ignored"
                        && v["history"].as_array().is_some_and(Vec::is_empty)),
                "只能恢复已忽略的维护建议"
            );
            tx.execute("DELETE FROM upkeep WHERE id=?1", [id])?;
            tx.commit()?;
            return Ok(json!({"ok":true}));
        }
        Some("save") => {
            let mut record = upkeep_form(p)?;
            record["id"] = json!(id);
            record["history"] = current.map_or_else(|| json!([]), |mut old| old["history"].take());
            record
        }
        Some("check") => {
            let mut record = current.context("未找到维护记录")?;
            ensure!(record["state"] == "active", "仅维护中的项目可以复核");
            let date = p["date"].as_str().context("请填写复核日期")?;
            ensure!(upkeep_date(date), "复核日期无效");
            let note = p["note"].as_str().context("复核备注格式无效")?;
            ensure!(note.chars().count() <= 1200, "复核备注最多 1200 字");
            let history = record["history"]
                .as_array_mut()
                .context("复核历史格式无效")?;
            history.insert(0, json!({"date":date,"note":note}));
            history.truncate(30);
            record["last"] = json!(date);
            record
        }
        _ => anyhow::bail!("未知的维护操作"),
    };
    let updated = now.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true);
    record["updated"] = json!(updated);
    tx.execute(
        "INSERT INTO upkeep(id,record) VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET record=excluded.record",
        params![id, record.to_string()],
    )?;
    tx.commit()?;
    Ok(json!({"ok":true,"id":id,"updated":updated,"record":record}))
}

pub fn pause(c: &Connection, p: &Value) -> Result<Value> {
    let get = |k: &str| p[k].as_str().unwrap_or("").trim();
    let id = get("id");
    ensure!(!id.is_empty() && id.len() <= 4096, "任务编号无效");
    if p["clear"] == true {
        // Archive the user's note and dismiss the reminder atomically.
        let tx = c.unchecked_transaction()?;
        let prior: String = tx
            .query_row("SELECT record FROM pauses WHERE id=?1", [id], |r| r.get(0))
            .context("暂存已移除，请刷新")?;
        let prior: Value = serde_json::from_str(&prior)?;
        ensure!(prior["at"] == p["at"], "暂存已更新，请重新查看");
        if p["keep"] == true {
            let name = prior["agent"]
                .as_str()
                .filter(|v| !v.is_empty())
                .unwrap_or("本机");
            let title = format!("接续 · {}", prior["title"].as_str().unwrap_or(""))
                .chars()
                .take(160)
                .collect::<String>();
            let content = p["note"].as_str().unwrap_or_default().trim();
            ensure!(content.chars().count() <= 1400, "请精简暂存内容");
            insert_note(
                &tx,
                name,
                prior["session"].as_str().unwrap_or_default(),
                &title,
                content,
                id,
            )?;
        }
        tx.execute("DELETE FROM pauses WHERE id=?1", [id])?;
        tx.commit()?;
    } else {
        let resume = get("resume");
        ensure!(
            resume.is_empty() || chrono::NaiveDate::parse_from_str(resume, "%Y-%m-%d").is_ok(),
            "请选择有效的接续日期"
        );
        ensure!(
            !get("title").is_empty()
                && get("note").chars().count() <= 1400
                && get("title").chars().count() <= 1000,
            "请精简暂存内容"
        );
        let r = json!({"at":chrono::Utc::now().to_rfc3339(),"note":get("note"),"resume":resume,"title":get("title"),"agent":get("agent"),"session":get("session")});
        c.execute(
            "INSERT INTO pauses VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET record=excluded.record",
            params![id, r.to_string()],
        )?;
    }
    Ok(json!({"ok":true}))
}

/// Client tasks can lack an explicit state. The board and the confirmation
/// check must agree about what the user saw before making a change.
pub(crate) fn task_status<'a>(source: &'a Value, flag: &'a str) -> &'a str {
    if !flag.trim().is_empty() {
        return flag;
    }
    source["status"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("unsure")
}

/// Only the human confirmation path reaches here. Check both source revision
/// and the latest local overrides before committing the exact previewed change.
pub fn change(c: &mut Connection, source: &Value, p: &Value) -> Result<Value> {
    let id = p["id"].as_str().context("缺少任务")?;
    ensure!(
        id.starts_with("auto:") && id.len() < 4096,
        "会话任务标识有误"
    );
    let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let current = read(&tx)?;
    let flag = current["flags"][id].as_str().unwrap_or_default();
    let status = task_status(source, flag);
    let mut priority = current["meta"][id]["priority"]
        .as_str()
        .unwrap_or("medium")
        .to_string();
    let mut labels = current["meta"][id]["labels"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    ensure!(
        source == &p["source"]
            && status != "hidden"
            && p["title"] == source["title"]
            && p["updated_at"] == source["updated_at"]
            && p["status"] == status
            && p["priority"] == priority
            && p["labels"] == json!(labels)
            && p["flag"] == flag,
        "任务已发生变化，请重新查询后确认"
    );
    match p["field"].as_str() {
        Some("status") => {
            let value = p["value"].as_str().unwrap_or_default();
            ensure!(
                matches!(value, "todo" | "doing" | "review" | "done") && value != status,
                "请选择新的任务状态"
            );
            classify(&tx, &json!({"id":id,"state":value}))?;
        }
        Some("priority") | Some("labels") => {
            if p["field"] == "priority" {
                let value = p["value"].as_str().unwrap_or_default();
                ensure!(
                    matches!(value, "urgent" | "high" | "medium" | "low") && priority != value,
                    "请选择新的优先级"
                );
                priority = value.to_string();
            } else {
                let items = p["value"].as_array().context("标签格式不正确")?;
                let mut seen = std::collections::HashSet::new();
                ensure!(
                    items.len() <= 12
                        && items != &labels
                        && items
                            .iter()
                            .all(|item| item.as_str().is_some_and(|v| !v.is_empty()
                                && v.trim() == v
                                && v.chars().count() <= 32
                                && !v.chars().any(char::is_control)
                                && seen.insert(v))),
                    "请核对新标签，最多 12 个，每个最多 32 字"
                );
                labels = items.clone();
            }
            tx.execute("INSERT INTO task_meta VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET priority=excluded.priority,labels=excluded.labels",
                params![id,priority,serde_json::to_string(&labels)?])?;
        }
        _ => anyhow::bail!("不支持此变更"),
    }
    tx.commit()?;
    Ok(json!({"ok":true}))
}

/// A status shortcut may be used just before a refresh, and undo may run
/// after the card has left its list. Never clobber a newer local decision.
pub fn classify_checked(c: &mut Connection, p: &Value) -> Result<Value> {
    let Some(expected) = p.get("expected") else {
        return classify(c, p);
    };
    let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let current: Option<String> = tx
        .query_row(
            "SELECT state FROM classification WHERE id=?1",
            [p["id"].as_str().unwrap_or_default()],
            |row| row.get(0),
        )
        .optional()?;
    ensure!(
        expected.as_str() == Some(current.as_deref().unwrap_or_default()),
        "任务标记已变化，请重新核对"
    );
    let result = classify(&tx, p)?;
    tx.commit()?;
    Ok(result)
}

fn classify(c: &Connection, p: &Value) -> Result<Value> {
    let id = p["id"].as_str().unwrap_or_default();
    let state = p["state"].as_str().unwrap_or("invalid");
    ensure!(
        id.starts_with("auto:") && id.len() < 4096,
        "会话任务标识有误"
    );
    ensure!(
        matches!(state, "" | "todo" | "doing" | "review" | "done" | "hidden"),
        "不能设置该任务状态"
    );
    if state.is_empty() {
        c.execute("DELETE FROM classification WHERE id=?1", [id])?;
    } else {
        c.execute("INSERT INTO classification VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET state=excluded.state",params![id,state])?;
    }
    Ok(json!({"ok":true}))
}

fn insert_note(
    c: &Connection,
    agent: &str,
    sid: &str,
    title: &str,
    body: &str,
    task: &str,
) -> Result<String> {
    ensure!(
        !body.trim().is_empty() && task.len() <= 4096,
        "请核对备注内容和任务"
    );
    let id = format!("note-{}", Uuid::new_v4());
    c.execute(
        "INSERT INTO notes VALUES(?1,?2,?3,?4,?5,?6)",
        params![id, agent, sid, title, body, chrono::Utc::now().to_rfc3339()],
    )?;
    if !task.is_empty() {
        c.execute("INSERT INTO note_tasks VALUES(?1,?2)", params![id, task])?;
    }
    Ok(id)
}

pub fn update(c: &Connection, op: &str, p: &Value) -> Result<Value> {
    let get = |k: &str| p[k].as_str().unwrap_or_default().trim();
    let (agent, sid) = (get("agent"), get("session"));
    ensure!(
        !agent.is_empty() && agent.len() <= 128 && sid.len() <= 1024,
        "无效的 Agent 或会话标识"
    );
    ensure!(
        !sid.is_empty() || matches!(op, "note" | "remove-note"),
        "请选择会话"
    );
    match op {
        "pin" => {
            c.execute(
                "INSERT INTO marks(agent,session,pinned,seen) VALUES (?1,?2,?3,?4)
                ON CONFLICT(agent,session) DO UPDATE SET pinned=excluded.pinned,
                seen=CASE WHEN excluded.seen='' THEN marks.seen ELSE excluded.seen END",
                params![
                    agent,
                    sid,
                    p["value"].as_bool().unwrap_or(false),
                    get("baseline")
                ],
            )?;
        }
        "seen" => {
            c.execute(
                "INSERT INTO marks(agent,session,seen) VALUES (?1,?2,?3)
                ON CONFLICT(agent,session) DO UPDATE SET seen=excluded.seen",
                params![agent, sid, get("stamp")],
            )?;
        }
        "link" | "unlink" => {
            let tid = get("task");
            ensure!(!tid.is_empty() && tid.len() <= 256, "缺少任务编号");
            c.execute(
                if op == "link" {
                    "INSERT OR IGNORE INTO links VALUES(?1,?2,?3)"
                } else {
                    "DELETE FROM links WHERE agent=?1 AND session=?2 AND task=?3"
                },
                params![agent, sid, tid],
            )?;
        }
        "note" => {
            let (title, body) = (get("title"), get("content"));
            ensure!(!title.is_empty() && !body.is_empty(), "请填写标题与内容");
            ensure!(
                title.chars().count() <= 160 && body.chars().count() <= 50000,
                "记忆内容过长"
            );
            let stamp = chrono::Utc::now().to_rfc3339();
            let mut id = get("id").to_string();
            if id.is_empty() {
                let tx = c.unchecked_transaction()?;
                id = insert_note(&tx, agent, sid, title, body, get("task"))?;
                tx.commit()?;
            } else {
                ensure!(c.execute("UPDATE notes SET title=?1,body=?2,stamp=?3 WHERE id=?4 AND agent=?5 AND session=?6",
                    params![title,body,stamp,id,agent,sid])? == 1,"未找到这条本地记忆");
            }
            return Ok(json!({"id":id}));
        }
        "remove-note" => {
            ensure!(
                c.execute(
                    "DELETE FROM notes WHERE id=?1 AND agent=?2 AND session=?3",
                    params![get("id"), agent, sid]
                )? == 1,
                "未找到这条本地记忆"
            );
        }
        _ => anyhow::bail!("未知操作"),
    }
    Ok(json!({"ok":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn display_name_survives_upgrade_but_never_joins_shared_data() -> Result<()> {
        let c = Connection::open_in_memory()?;
        c.execute_batch(
            "CREATE TABLE desktop_preferences(name TEXT PRIMARY KEY);
            INSERT INTO desktop_preferences VALUES('shortcut_prompt');",
        )?;
        init(&c)?;
        assert!(display_name(&c)?.is_empty());
        set_display_name(&c, "  星河  ")?;
        init(&c)?;
        assert_eq!(display_name(&c)?, "星河");
        assert!(!read(&c)?.to_string().contains("星河"));
        assert!(set_display_name(&c, "a\nb").is_err());
        assert!(set_display_name(&c, &"长".repeat(25)).is_err());
        set_display_name(&c, "")?;
        assert!(display_name(&c)?.is_empty());
        assert_eq!(
            c.query_row("SELECT name FROM desktop_preferences", [], |row| row
                .get::<_, String>(0))?,
            "shortcut_prompt"
        );
        Ok(())
    }
    #[test]
    fn appearance_survives_reopen_without_affecting_demo_or_shortcuts() -> Result<()> {
        let folder = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir(&folder)?;
        {
            let c = open(&folder, false)?;
            assert!(!dark_mode(&c)?);
            c.execute(
                "INSERT INTO desktop_preferences(name) VALUES('shortcut_prompt')",
                [],
            )?;
            set_dark_mode(&c, true)?;
        }
        {
            let c = open(&folder, false)?;
            assert!(dark_mode(&c)?);
            assert!(!dark_mode(&open(&folder, true)?)?);
            set_dark_mode(&c, false)?;
            assert!(!dark_mode(&c)?);
            let remaining: String =
                c.query_row("SELECT name FROM desktop_preferences", [], |r| r.get(0))?;
            assert_eq!(remaining, "shortcut_prompt");
        }
        std::fs::remove_dir_all(folder)?;
        Ok(())
    }

    #[test]
    fn timers_only_keep_fingerprints_and_stop_stale_clicks() -> Result<()> {
        let mut c = Connection::open_in_memory()?;
        init(&c)?;
        let now = chrono::Utc::now().timestamp_millis();
        let mut p = json!({"action":"later","id":"a","signature":"hint:0123456789abcdef",
            "until":now + 60_000,"note":"Do not store this text"});
        let result = attention(&mut c, &p)?;
        assert!(!result.to_string().contains("Do not store"));
        assert_eq!(result["reminders"][0]["until"], now + 60_000);
        for invalid in [now, now - 1, now + 40 * 3_600_000] {
            p["until"] = json!(invalid);
            assert!(attention(&mut c, &p).is_err());
        }
        p["action"] = json!("restore");
        assert!(attention(&mut c, &p).is_err());
        assert_eq!(read(&c)?["reminders"], result["reminders"]);
        p["until"] = json!(now + 60_000);
        assert_eq!(attention(&mut c, &p)?["reminders"], json!([]));
        p["action"] = json!("start");
        p["minutes"] = json!(25);
        for n in 1..=7 {
            p["id"] = json!(format!("task-{n}"));
            attention(&mut c, &p)?;
        }
        let rows = read(&c)?["focus"].clone();
        let rows = rows.as_array().unwrap();
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0]["id"], "task-7");
        assert_eq!(
            rows[0]["until"].as_i64().unwrap() - rows[0]["at"].as_i64().unwrap(),
            1_500_000
        );
        assert!(rows[1..].iter().all(|r| r["until"] == 0));
        p["minutes"] = json!(24);
        assert!(attention(&mut c, &p).is_err());
        p["action"] = json!("stop");
        assert!(attention(&mut c, &p).is_err());
        p["at"] = rows[0]["at"].clone();
        assert_eq!(attention(&mut c, &p)?["focus"][0]["until"], 0);
        p["action"] = json!("forget");
        assert_eq!(attention(&mut c, &p)?["focus"][0]["id"], "task-6");
        assert!(attention(&mut c, &p).is_err());
        p["action"] = json!("unknown");
        assert!(attention(&mut c, &p).is_err());
        Ok(())
    }

    #[test]
    fn undo_only_reverts_the_latest_classification() -> Result<()> {
        let mut c = Connection::open_in_memory()?;
        init(&c)?;
        let mark = |from: &str, to: &str| json!({"id":"auto:example","expected":from,"state":to});
        classify_checked(&mut c, &mark("", "doing"))?;
        classify_checked(&mut c, &mark("doing", "done"))?;
        assert!(classify_checked(&mut c, &mark("doing", "")).is_err());
        assert_eq!(read(&c)?["flags"]["auto:example"], "done");
        classify_checked(&mut c, &mark("done", "doing"))?;
        classify_checked(&mut c, &mark("doing", ""))?;
        assert_eq!(read(&c)?["flags"], json!({}));
        Ok(())
    }

    fn upkeep_fixture() -> Result<(Connection, Value)> {
        let c = Connection::open_in_memory()?;
        init(&c)?;
        let form = json!({
            "action":"save","id":"site:example_1.cn-2","title":" 网站维护 ","kind":"site",
            "owner":"小组","agent":"demo","note":"每月人工复核","days":30,"last":"","state":"active",
            "refs":[{"kind":"memory","id":"m1","agent":"demo","workspace":"测试","path":"notes/check.md"},
                    {"kind":"task","id":"task-01","agent":""}],
            "history":[{"date":"2026-01-01","note":"伪造历史"}],"command":"untrusted"
        });
        Ok((c, form))
    }

    #[test]
    fn upkeep_restore_only_ignored_suggestions() -> Result<()> {
        let (c, mut save) = upkeep_fixture()?;
        save["id"] = json!("hint:123");
        save["state"] = json!("ignored");
        let saved = upkeep(&c, &save)?;
        let mut restore = json!({"id":"hint:123","updated":"stale","action":"restore"});
        assert!(upkeep(&c, &restore).is_err());
        restore["updated"] = saved["updated"].clone();
        upkeep(&c, &restore)?;
        assert_eq!(read(&c)?["upkeep"], json!([]));
        save["state"] = json!("active");
        restore["updated"] = upkeep(&c, &save)?["updated"].clone();
        assert!(upkeep(&c, &restore).is_err());
        assert_eq!(read(&c)?["upkeep"][0]["state"], "active");
        Ok(())
    }

    #[test]
    fn upkeep_roundtrip_revision_history_and_inactive_states() -> Result<()> {
        let (c, mut save) = upkeep_fixture()?;
        assert_eq!(read(&c)?["upkeep"], json!([]));
        let created = upkeep(&c, &save)?;
        let row = &created["record"];
        assert_eq!(row["title"], "网站维护");
        assert_eq!(row["refs"], save["refs"]);
        assert!(row.get("command").is_none());
        assert_eq!(row["history"], json!([]));
        chrono::DateTime::parse_from_rfc3339(created["updated"].as_str().unwrap())?;
        assert!(upkeep(&c, &save).is_err());
        save["updated"] = created["updated"].clone();
        let check = json!({"action":"check","id":save["id"],"updated":save["updated"],"date":"2024-02-29","note":"核对通过","state":"paused","days":0});
        let checked = upkeep(&c, &check)?;
        assert_ne!(created["updated"], checked["updated"]);
        assert_eq!(checked["record"]["days"], 30);
        assert_eq!(checked["record"]["state"], "active");
        assert_eq!(checked["record"]["last"], "2024-02-29");
        assert!(upkeep(&c, &check).is_err());
        assert!(upkeep(&c, &save).is_err());
        assert_eq!(read(&c)?["upkeep"][0], checked["record"]);
        save["updated"] = checked["updated"].clone();
        save["last"] = checked["record"]["last"].clone();
        for state in ["paused", "archived", "ignored"] {
            save["state"] = json!(state);
            let next = upkeep(&c, &save)?;
            save["updated"] = next["updated"].clone();
            let mut again = check.clone();
            again["updated"] = next["updated"].clone();
            assert!(upkeep(&c, &again).is_err());
            assert_eq!(
                read(&c)?["upkeep"][0]["history"],
                json!([{"date":"2024-02-29","note":"核对通过"}])
            );
        }
        Ok(())
    }

    #[test]
    fn upkeep_keeps_thirty_most_recent_human_checks() -> Result<()> {
        let (c, mut save) = upkeep_fixture()?;
        save["days"] = json!(0);
        save["refs"] = json!([]);
        let first = upkeep(&c, &save)?;
        let mut check = json!({"action":"check","id":save["id"],"updated":first["updated"]});
        for n in 1..=31 {
            check["date"] = json!(format!("2026-01-{n:02}"));
            check["note"] = json!(format!("核对 {n}"));
            let response = upkeep(&c, &check)?;
            assert!(response["updated"].as_str() > check["updated"].as_str());
            check["updated"] = response["updated"].clone();
        }
        let row = &read(&c)?["upkeep"][0];
        assert_eq!(row["history"].as_array().unwrap().len(), 30);
        assert_eq!(row["history"][0]["date"], "2026-01-31");
        assert_eq!(row["history"][29]["note"], "核对 2");
        assert_eq!(row["last"], "2026-01-31");
        assert_eq!(row["days"], 0);
        Ok(())
    }

    #[test]
    fn upkeep_rejects_malformed_or_destructive_actions_atomically() -> Result<()> {
        let (c, mut save) = upkeep_fixture()?;
        for (field, value) in [
            ("action", json!("delete")),
            ("action", json!("run")),
            ("id", json!("a/b")),
            ("id", json!("")),
            ("id", json!("a".repeat(161))),
            ("id", json!("中文")),
            ("title", json!("    ")),
            ("title", json!("文".repeat(121))),
            ("kind", json!("invalid")),
            ("state", json!("done")),
            ("days", json!(-1)),
            ("days", json!(3651)),
            ("days", json!(1.5)),
            ("days", json!("30")),
            ("note", json!("文".repeat(1201))),
            ("last", json!("2026-02-29")),
            ("last", json!("2026-1-1")),
            ("updated", json!("unexpected")),
            ("refs", json!(vec![save["refs"][0].clone(); 61])),
            ("refs", json!([{"kind":"shell","id":"x","agent":""}])),
            ("refs", json!([{"kind":"task","id":"","agent":"demo"}])),
            (
                "refs",
                json!([{"kind":"memory","id":"x","agent":"demo","path":123}]),
            ),
        ] {
            let mut invalid = save.clone();
            invalid[field] = value;
            assert!(
                upkeep(&c, &invalid).is_err(),
                "unexpected acceptance for {field}"
            );
        }
        assert_eq!(read(&c)?["upkeep"], json!([]));
        save["days"] = json!(3650);
        save["id"] = json!("x".repeat(160));
        save["title"] = json!("文".repeat(120));
        save["refs"] = json!(vec![save["refs"][0].clone(); 60]);
        save["note"] = json!("文".repeat(1200));
        save["updated"] = json!("");
        let first = upkeep(&c, &save)?;
        for date in ["", "2026-02-29", "2026-01-1", "2026-01-01T00:00:00Z"] {
            let invalid = json!({"action":"check","id":save["id"],"updated":first["updated"],"date":date,"note":"无效日期"});
            assert!(upkeep(&c, &invalid).is_err());
        }
        assert!(upkeep(
            &c,
            &json!({"id":save["id"],"action":"delete","updated":first["updated"]})
        )
        .is_err());
        assert_eq!(read(&c)?["upkeep"][0], first["record"]);
        Ok(())
    }

    #[test]
    fn resume_retains_approved_note_for_exact_task_or_discards_it() -> Result<()> {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir(&dir)?;
        let c = open(&dir, true)?;
        let saved = json!({"id":"t1","title":"月报","agent":"writer","session":"s1","note":"初稿"});
        pause(&c, &saved)?;
        let mut action = json!({"id":"t1","clear":true,"at":"old","keep":true,"note":"第二稿"});
        assert!(pause(&c, &action).is_err());
        let current = read(&c)?;
        assert_eq!(current["pauses"]["t1"]["note"], "初稿");
        action["at"] = current["pauses"]["t1"]["at"].clone();
        pause(&c, &action)?;
        drop(c);
        let c = open(&dir, true)?;
        let state = read(&c)?;
        assert_eq!(state["pauses"], json!({}));
        let note = &state["notes"][0];
        assert_eq!(note["task"], "t1");
        assert_eq!(note["content"], "第二稿");
        update(
            &c,
            "remove-note",
            &json!({"id":note["id"],"agent":"writer","session":"s1"}),
        )?;
        assert_eq!(
            c.query_row("SELECT count(1) FROM note_tasks", [], |r| r
                .get::<_, i32>(0))?,
            0
        );
        pause(&c, &saved)?;
        action["at"] = read(&c)?["pauses"]["t1"]["at"].clone();
        action["keep"] = json!(false);
        pause(&c, &action)?;
        assert_eq!(read(&c)?["notes"], json!([]));
        drop(c);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
    #[test]
    fn marks_links_notes_are_scoped_and_durable() -> Result<()> {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir(&dir)?;
        let c = open(&dir, true)?;
        let mut p = json!({"agent":"codex","session":"same","task":"t-1","value":true,"stamp":"when","title":"a","content":"b"});
        for op in ["pin", "seen", "link", "link"] {
            update(&c, op, &p)?;
        }
        p["id"] = update(&c, "note", &p)?["id"].clone();
        p["agent"] = json!("dsh");
        assert!(update(&c, "remove-note", &p).is_err());
        update(&c, "link", &p)?;
        drop(c);
        let c = open(&dir, true)?;
        let data = read(&c)?;
        assert_eq!(data["links"].as_array().unwrap().len(), 2);
        assert_eq!(data["marks"][0]["pinned"], true);
        assert_eq!(data["marks"][0]["seen"], "when");
        assert_eq!(data["notes"][0]["content"], "b");
        assert_eq!(read(&open(&dir, false)?)?["notes"], json!([]));
        drop(c);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}
