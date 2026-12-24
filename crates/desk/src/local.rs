//! Desk-only state. Never change the hub schema or write into agent workspaces.
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::path::Path;
use uuid::Uuid;

/// A user can anchor either a task or the source session for long-term care.
pub(crate) fn upkeep_reference(local: &Value, agent: &str, session: &str, task: &str) -> bool {
    crate::records::rows(&local["upkeep"])
        .iter()
        .any(|v| matches_upkeep(v, agent, session, task))
}

fn matches_upkeep(v: &Value, agent: &str, session: &str, task: &str) -> bool {
    use crate::records::{field, rows};

    matches!(field(v, "state"), "active" | "paused")
        && rows(&v["refs"]).iter().any(|r| {
            if r["kind"] == "session" {
                !session.is_empty() && r["id"] == session && r["agent"] == agent
            } else {
                !task.is_empty() && r["id"] == task
            }
        })
}

pub(crate) fn maintenance_name<'a>(
    local: &'a Value,
    agent: &str,
    session: &str,
    task: &str,
) -> Option<&'a str> {
    // A session can legitimately serve two ongoing projects. Don't choose
    // one as its owner when the user's references are ambiguous.
    let mut matches = crate::records::rows(&local["upkeep"])
        .iter()
        .filter(|v| matches_upkeep(v, agent, session, task));
    let row = matches.next()?;
    matches
        .next()
        .is_none()
        .then(|| crate::records::field(row, "title"))
}

/// Dismiss one exact finding, not its source or future versions. Keep only
/// opaque hashes and bound the preference history even on a large workspace.
pub(crate) fn set_care_mute(c: &Connection, p: &Value) -> Result<Value> {
    let key = p["key"]
        .as_str()
        .filter(|s| trellis_local::is_sha256(s))
        .context("提示标识无效")?;
    let muted = p["muted"].as_bool().context("请选择提示状态")?;
    let tx = c.unchecked_transaction()?;
    let name = format!("care/{key}");
    if muted {
        tx.execute(
            "INSERT OR REPLACE INTO desktop_preferences(name,value) VALUES(?1,?2)",
            params![name, chrono::Utc::now().timestamp_millis().to_string()],
        )?;
        tx.execute("DELETE FROM desktop_preferences WHERE name IN (SELECT name FROM desktop_preferences WHERE name GLOB 'care/*' ORDER BY value DESC,rowid DESC LIMIT -1 OFFSET 1000)",[])?;
    } else {
        tx.execute("DELETE FROM desktop_preferences WHERE name=?1", [name])?;
    }
    tx.commit()?;
    Ok(json!({"message":if muted {"已收起这条提示，来源变更后会重新核对"} else {"已恢复提示"}}))
}

pub(crate) fn review_interval(c: &Connection) -> Result<u64> {
    let saved: Option<String> = c
        .query_row(
            "SELECT value FROM desktop_preferences WHERE name='review_interval'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(match saved {
        None => crate::review::DEFAULT_INTERVAL,
        Some(value) => value
            .parse::<u64>()
            .ok()
            .filter(|v| crate::review::valid_interval(*v))
            .unwrap_or(0),
    })
}
pub(crate) fn set_review_interval(c: &Connection, seconds: u64) -> Result<()> {
    ensure!(
        crate::review::valid_interval(seconds),
        "请选择支持的复盘频率"
    );
    c.execute(
        "INSERT INTO desktop_preferences(name,value) VALUES('review_interval',?1)
        ON CONFLICT(name) DO UPDATE SET value=excluded.value",
        [seconds.to_string()],
    )?;
    Ok(())
}

pub(crate) fn automatic_updates(c: &Connection) -> Result<bool> {
    Ok(c.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM desktop_preferences WHERE name='no_update_checks')",
        [],
        |r| r.get(0),
    )?)
}

pub(crate) fn set_automatic_updates(c: &Connection, enabled: bool) -> Result<()> {
    c.execute(
        if enabled {
            "DELETE FROM desktop_preferences WHERE name='no_update_checks'"
        } else {
            "INSERT OR IGNORE INTO desktop_preferences(name) VALUES('no_update_checks')"
        },
        [],
    )?;
    Ok(())
}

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

#[cfg(test)]
pub(crate) fn in_memory() -> Result<Connection> {
    let c = Connection::open_in_memory()?;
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
        CREATE TABLE IF NOT EXISTS codex_root_history_v1(root TEXT PRIMARY KEY, selected_at INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS desktop_preferences(name TEXT PRIMARY KEY, value TEXT NOT NULL DEFAULT '');
        CREATE TABLE IF NOT EXISTS classification(id TEXT PRIMARY KEY, state TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS task_cards_v1(
            id TEXT PRIMARY KEY REFERENCES classification(id) ON DELETE CASCADE,
            record TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS mapped_sources(id TEXT PRIMARY KEY, config TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS pauses(id TEXT PRIMARY KEY, record TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS reminders(
            id TEXT PRIMARY KEY, signature TEXT NOT NULL, until_ms INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS focus_history(
            id TEXT PRIMARY KEY, started_ms INTEGER NOT NULL, until_ms INTEGER NOT NULL,
            signature TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS kept_files_v1(reference TEXT PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS artifact_receipts_v1(id TEXT PRIMARY KEY, record TEXT NOT NULL);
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
    // Read-only replay can examine a previous desktop database without upgrading it.
    let mut saved = std::collections::BTreeMap::<String, Value>::new();
    if c.table_exists(None, "task_cards_v1")? {
        let mut query = c.prepare("SELECT id,record FROM task_cards_v1 JOIN classification USING(id) WHERE state!='hidden'")?;
        for v in query.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (id, card) = v?;
            saved.insert(id, serde_json::from_str(&card)?);
        }
    }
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
    for (id, entry) in &pauses {
        if entry["card"].is_object() {
            saved.insert(id.clone(), entry["card"].clone());
        }
    }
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
    let muted = c
        .prepare(
            "SELECT substr(name,6) FROM desktop_preferences WHERE name GLOB 'care/*' LIMIT 1000",
        )?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let reminders = read_timing(c, false, now)?;
    let focus = read_timing(c, true, now)?;
    Ok(
        json!({"marks":marks,"links":links,"notes":notes,"flags":flags,"meta":meta,
        "pauses":pauses,"saved_tasks":saved,"upkeep":upkeep,"kept_files":kept,"muted_care":muted,"reminders":reminders,"focus":focus,
        "review_interval":review_interval(c)?, "tracking":crate::projects::read(c)?}),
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

/// Store a minimal local card for an explicitly retained task. The live source
/// always wins when present. In particular no raw transcript, order reference,
/// workspace path or client-supplied action can be replayed from a saved card.
pub(crate) fn card(t: &Value) -> Value {
    json!({"title":t["title"],"agent":t["agent"],"session":t["session"],"key":t["key"],
        "status":t["status"],"reviewed_item":t["reviewed_item"]==true,"updated_at":t["updated_at"]})
}
fn checked_card(id: &str, source: &Value) -> Result<Value> {
    let record = card(source);
    let title = record["title"].as_str().unwrap_or_default();
    ensure!(
        id.starts_with("auto:")
            && crate::identity::auto_id(&record) == id
            && !title.trim().is_empty()
            && title.chars().count() <= 1000
            && crate::extract::safe_text(title)
            && record.to_string().len() <= 12 * 1024,
        "任务来源已变化，请刷新后重新标记"
    );
    Ok(record)
}

#[cfg(test)]
fn pause(c: &Connection, p: &Value) -> Result<Value> {
    pause_with(c, p, |_, _| anyhow::bail!("unexpected Hub move"))
}

fn archive_pause(c: &Connection, id: &str, at: &Value, content: Option<&str>) -> Result<Value> {
    let raw: String = c
        .query_row("SELECT record FROM pauses WHERE id=?1", [id], |r| r.get(0))
        .context("搁置记录已移除，请刷新")?;
    let prior: Value = serde_json::from_str(&raw)?;
    ensure!(&prior["at"] == at, "搁置记录已更新，请重新查看");
    if let Some(content) = content {
        let name = prior["agent"]
            .as_str()
            .filter(|v| !v.is_empty())
            .unwrap_or("本机");
        let title = format!("接续 · {}", prior["title"].as_str().unwrap_or_default())
            .chars()
            .take(160)
            .collect::<String>();
        ensure!(content.chars().count() <= 1400, "请精简接续内容");
        insert_note(
            c,
            name,
            prior["session"].as_str().unwrap_or_default(),
            &title,
            content,
            id,
        )?;
    }
    c.execute("DELETE FROM pauses WHERE id=?1", [id])?;
    Ok(prior)
}

/// A later explicit board transition on another desktop supersedes a Hub
/// pause. Keep the local note, without moving the task again. Older local-only
/// pauses have no Hub counterpart and remain entirely under the user's control.
pub(crate) fn reconcile_hub_pauses(c: &Connection, hub: &Value) -> Result<Value> {
    use crate::records::{field, rows};
    let view = read(c)?;
    if view["pauses"].as_object().is_none_or(|p| p.is_empty()) {
        return Ok(view);
    }
    let mut updated = false;
    for task in rows(&hub["tasks"]) {
        let id = field(task, "id");
        let pause = &view["pauses"][id];
        let at = crate::follow::stamp(&pause["at"]);
        if !pause["hub_before"].is_string()
            || at <= 0
            || crate::follow::stamp(&task["updated_at"]) <= at
            || task["status"] == "shelved"
            || hub_core::TaskStatus::canonical(field(task, "status")).is_none()
        {
            continue;
        }
        let tx = c.unchecked_transaction()?;
        archive_pause(
            &tx,
            id,
            &pause["at"],
            pause["note"].as_str().filter(|v| !v.trim().is_empty()),
        )?;
        tx.commit()?;
        updated = true;
    }
    if updated {
        read(c)
    } else {
        Ok(view)
    }
}

pub fn pause_with(
    c: &Connection,
    p: &Value,
    move_hub: impl FnOnce(&str, &str) -> Result<()>,
) -> Result<Value> {
    let get = |k: &str| p[k].as_str().unwrap_or("").trim();
    let id = get("id");
    ensure!(!id.is_empty() && id.len() <= 4096, "任务编号无效");
    if p["clear"] == true {
        // Archive the user's note and dismiss the reminder atomically.
        let tx = c.unchecked_transaction()?;
        let prior = archive_pause(&tx, id, &p["at"], (p["keep"] == true).then(|| get("note")))?;
        if p["abandon"] == true {
            if id.starts_with("auto:") {
                check_flag(&tx, id, &p["expected"])?;
                let card = prior.get("card").unwrap_or(&p["card"]);
                ensure!(card.is_object(), "缺少会话任务，请刷新");
                classify(&tx, &json!({"id":id,"state":"abandoned","card":card}))?;
            } else {
                let expected = get("expected");
                ensure!(
                    if prior["hub_before"].is_string() {
                        expected == "shelved"
                    } else {
                        hub_core::TaskStatus::canonical(expected)
                            .is_some_and(hub_core::TaskStatus::is_open)
                    },
                    "任务状态已变化，请刷新"
                );
                move_hub(expected, "abandoned")?;
            }
        } else if let Some(previous) = prior["hub_before"].as_str() {
            ensure!(
                hub_core::TaskStatus::canonical(previous)
                    .is_some_and(hub_core::TaskStatus::is_open),
                "接续状态无效"
            );
            move_hub("shelved", previous)?;
        }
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
        let mut r = json!({"at":chrono::Utc::now().to_rfc3339(),"note":get("note"),"resume":resume,"title":get("title"),"agent":get("agent"),"session":get("session")});
        let tx = c.unchecked_transaction()?;
        if let Some(source) = p.get("card") {
            r["card"] = checked_card(id, source)?;
            check_flag(&tx, id, &p["expected"])?;
        }
        if let Some(previous) = p["hub_before"].as_str() {
            ensure!(
                hub_core::TaskStatus::canonical(previous)
                    .is_some_and(hub_core::TaskStatus::is_open),
                "只能搁置正在跟进的任务"
            );
            r["hub_before"] = json!(previous);
        }
        ensure!(
            tx.execute(
                "INSERT OR IGNORE INTO pauses VALUES(?1,?2)",
                params![id, r.to_string()]
            )? == 1,
            "已有接续记录，请刷新后核对"
        );
        if let Some(previous) = r["hub_before"].as_str() {
            move_hub(previous, "shelved")?;
        }
        tx.commit()?;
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
                hub_core::TaskStatus::canonical(value).is_some()
                    && value != status
                    && current["pauses"][id].is_null(),
                "请选择新的任务状态"
            );
            classify(&tx, &json!({"id":id,"state":value,"card":card(source)}))?;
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

fn check_flag(c: &Connection, id: &str, expected: &Value) -> Result<()> {
    let flag: String = c.query_row(
        "SELECT COALESCE((SELECT state FROM classification WHERE id=?1),'')",
        [id],
        |row| row.get(0),
    )?;
    ensure!(
        expected.as_str() == Some(flag.as_str()),
        "任务标记已变化，请重新核对"
    );
    Ok(())
}

/// A status shortcut may be used just before a refresh, and undo may run
/// after the card has left its list. Never clobber a newer local decision.
pub fn classify_checked(c: &mut Connection, p: &Value) -> Result<Value> {
    let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if let Some(expected) = p.get("expected") {
        check_flag(&tx, p["id"].as_str().unwrap_or_default(), expected)?;
    }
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
        matches!(state, "" | "hidden") || hub_core::TaskStatus::canonical(state).is_some(),
        "不能设置该任务状态"
    );
    ensure!(
        !c.prepare("SELECT 1 FROM pauses WHERE id=?1")?
            .exists([id])?,
        "请先恢复已有的搁置记录"
    );
    if state.is_empty() {
        c.execute("DELETE FROM classification WHERE id=?1", [id])?;
    } else {
        c.execute("INSERT INTO classification VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET state=excluded.state",params![id,state])?;
        if crate::lifecycle::stopped(state) && p["card"].is_object() {
            let record = checked_card(id, &p["card"])?;
            c.execute("INSERT INTO task_cards_v1(id, record) VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET record=excluded.record",
                params![id,record.to_string()])?;
        }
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
    fn maintenance_references_are_explicit_and_scoped() {
        let row = json!({"state":"active","title":"资料归档","refs":[{"kind":"session","id":"s","agent":"codex"}]});
        let mut local = json!({"upkeep":[row]});
        assert_eq!(
            maintenance_name(&local, "codex", "s", "t"),
            Some("资料归档")
        );
        assert_eq!(maintenance_name(&local, "myagents", "s", "t"), None);
        local["upkeep"][0]["state"] = json!("ignored");
        assert!(!upkeep_reference(&local, "codex", "s", "t"));
        local["upkeep"] = json!([row, row]);
        assert_eq!(maintenance_name(&local, "codex", "s", "t"), None);
        assert!(upkeep_reference(&local, "codex", "s", "t"));
    }
    #[test]
    fn care_dismissal_is_local_reversible_and_rejects_arbitrary_text() -> Result<()> {
        let c = Connection::open_in_memory()?;
        init(&c)?;
        let key = "b".repeat(64);
        assert!(set_care_mute(&c, &json!({"key":"do not store","muted":true})).is_err());
        set_care_mute(&c, &json!({"key":key,"muted":true}))?;
        set_care_mute(&c, &json!({"key":key,"muted":true}))?;
        assert_eq!(read(&c)?["muted_care"], json!([key]));
        set_care_mute(&c, &json!({"key":key,"muted":false}))?;
        assert_eq!(read(&c)?["muted_care"], json!([]));
        Ok(())
    }
    #[test]
    fn review_preference_is_persisted_locally_and_invalid_edits_cannot_enable_it() -> Result<()> {
        let c = Connection::open_in_memory()?;
        init(&c)?;
        assert_eq!(review_interval(&c)?, 120);
        for value in [600, 1800, 120, 0] {
            set_review_interval(&c, value)?;
            init(&c)?;
            assert_eq!(read(&c)?["review_interval"], value);
        }
        assert!(set_review_interval(&c, 1).is_err());
        assert_eq!(review_interval(&c)?, 0);
        Ok(())
    }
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
    fn update_checks_can_be_disabled_across_restarts() -> Result<()> {
        let folder = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir(&folder)?;
        assert!(automatic_updates(&open(&folder, false)?)?);
        set_automatic_updates(&open(&folder, false)?, false)?;
        assert!(!automatic_updates(&open(&folder, false)?)?);
        set_automatic_updates(&open(&folder, false)?, true)?;
        assert!(automatic_updates(&open(&folder, false)?)?);
        std::fs::remove_dir_all(folder)?;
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

    #[test]
    fn retained_cards_survive_missing_sources_without_shadowing_live_tasks() -> Result<()> {
        let mut c = Connection::open_in_memory()?;
        init(&c)?;
        let mut task = json!({"key":"q","title":"提交任务草稿","agent":"codex","session":"s",
            "workspace":"private/workspace","summary":"secret text","status":"doing","desk_ref":"opaque"});
        let id = crate::identity::auto_id(&task);
        let mark = |from: &str, to: &str| json!({"id":id,"expected":from,"state":to,"card":task});
        classify_checked(&mut c, &mark("", "shelved"))?;
        let mut invalid = mark("shelved", "abandoned");
        invalid["card"]["session"] = json!("elsewhere");
        assert!(classify_checked(&mut c, &invalid).is_err());
        let mut view = json!({"local":read(&c)?});
        assert_eq!(view["local"]["flags"][&id], "shelved");
        crate::history::project(&mut view);
        let saved = &view["extracted"][0];
        assert_eq!(crate::identity::auto_id(saved), id);
        assert!(
            saved["saved_only"] == true
                && saved["desk_ref"].is_null()
                && saved["workspace"].is_null()
                && saved["summary"].is_null()
        );
        classify_checked(&mut c, &mark("shelved", "abandoned"))?;
        assert!(classify_checked(&mut c, &mark("shelved", "doing")).is_err());
        classify_checked(&mut c, &mark("abandoned", "doing"))?;
        view["local"] = read(&c)?;
        task["title"] = json!("最新的任务名");
        view["extracted"] = json!([task]);
        crate::history::project(&mut view);
        assert_eq!(view["extracted"], json!([task]));
        classify_checked(&mut c, &json!({"id":id,"state":"","expected":"doing"}))?;
        assert_eq!(read(&c)?["saved_tasks"], json!({}));
        Ok(())
    }

    #[test]
    fn note_and_hub_transition_must_agree_before_local_commit() -> Result<()> {
        let c = Connection::open_in_memory()?;
        init(&c)?;
        let form = json!({"id":"t","title":"待接续","note":"做到一半","hub_before":"doing"});
        assert!(pause_with(&c, &form, |_, _| anyhow::bail!("stale")).is_err());
        assert_eq!(read(&c)?["pauses"], json!({}));
        pause_with(&c, &form, |from, to| {
            assert_eq!((from, to), ("doing", "shelved"));
            Ok(())
        })?;
        let before = read(&c)?;
        let resume = json!({"id":"t","clear":true,"keep":true,"at":before["pauses"]["t"]["at"],"note":"做到一半"});
        assert!(pause_with(&c, &resume, |_, _| anyhow::bail!("stale")).is_err());
        assert_eq!(read(&c)?["pauses"], before["pauses"]);
        assert!(read(&c)?["notes"].as_array().unwrap().is_empty());
        pause_with(&c, &resume, |from, to| {
            assert_eq!((from, to), ("shelved", "doing"));
            Ok(())
        })?;
        assert_eq!(read(&c)?["notes"].as_array().unwrap().len(), 1);
        Ok(())
    }

    #[test]
    fn a_shelved_note_can_be_abandoned_without_reopening_or_losing_context() -> Result<()> {
        let c = Connection::open_in_memory()?;
        init(&c)?;
        let local =
            json!({"agent":"codex","key":"q","session":"s","title":"旧稿核对","status":"doing"});
        let id = crate::identity::auto_id(&local);
        pause(
            &c,
            &json!({"id":id,"title":local["title"],"expected":"","card":card(&local),"note":"第二节"}),
        )?;
        let at = read(&c)?["pauses"][&id]["at"].clone();
        let mut action = json!({"id":id,"clear":true,"at":at,"abandon":true,"keep":true,"note":"第二节","expected":"doing"});
        assert!(pause(&c, &action).is_err());
        assert_eq!(read(&c)?["notes"], json!([]));
        action["expected"] = json!("");
        pause(&c, &action)?;
        let state = read(&c)?;
        assert_eq!(state["notes"][0]["task"], id);
        assert_eq!(state["flags"][&id], "abandoned");
        assert_eq!(state["saved_tasks"][&id]["title"], "旧稿核对");
        assert!(pause(&c, &action).is_err());
        let form = json!({"id":"t","title":"当前工作","note":"已对照","hub_before":"doing"});
        pause_with(&c, &form, |_, _| Ok(()))?;
        let action = json!({"id":"t","clear":true,"at":read(&c)?["pauses"]["t"]["at"],"abandon":true,"keep":true,"note":"已对照","expected":"shelved"});
        assert!(pause_with(&c, &action, |_, _| anyhow::bail!("stale")).is_err());
        pause_with(&c, &action, |from, to| {
            assert_eq!((from, to), ("shelved", "abandoned"));
            Ok(())
        })?;
        assert_eq!(read(&c)?["notes"].as_array().unwrap().len(), 2);
        assert_eq!(read(&c)?["pauses"], json!({}));
        Ok(())
    }

    #[test]
    fn newer_hub_action_retains_note_once_without_dismissing_local_holds() -> Result<()> {
        let c = Connection::open_in_memory()?;
        init(&c)?;
        pause(&c, &json!({"id":"legacy","title":"旧工单","note":"待接续"}))?;
        for id in ["moved", "still", "earlier"] {
            pause_with(
                &c,
                &json!({"id":id,"title":"有接续的任务","note":"验证到一半","hub_before":"doing"}),
                |_, _| Ok(()),
            )?;
        }
        let when = (chrono::Utc::now() + chrono::Duration::minutes(1)).to_rfc3339();
        let view = json!({"tasks":[
            {"id":"legacy","status":"doing","updated_at":when},
            {"id":"still","status":"shelved","updated_at":when},
            {"id":"earlier","status":"doing","updated_at":"2000-01-01T00:00:00Z"},
            {"id":"moved","status":"abandoned","updated_at":when}
        ]});
        for _ in 0..2 {
            let state = reconcile_hub_pauses(&c, &view)?;
            assert_eq!(state["pauses"].as_object().unwrap().len(), 3);
            assert!(state["pauses"]["moved"].is_null());
            assert_eq!(state["notes"].as_array().unwrap().len(), 1);
            assert_eq!(state["notes"][0]["content"], "验证到一半");
            assert_eq!(state["notes"][0]["task"], "moved");
        }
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
