//! Codex owns the index. Never create or migrate it, and never copy conversations.
use crate::Session;
use anyhow::{Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::Connection;
use serde::Deserialize;
use std::{
    collections::HashMap,
    env, fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

const LIMIT: usize = 300;
const EVENT_LIMIT: usize = 50;
const EVENT_BYTES: u64 = 64 * 1024;

#[path = "codex_tasks.rs"]
mod extract;
pub(crate) use extract::{tasks, WorkSignals};

pub(crate) fn codex_home() -> Result<PathBuf> {
    env::var_os("CODEX_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("USERPROFILE")
                .or_else(|| env::var_os("HOME"))
                .map(|p| PathBuf::from(p).join(".codex"))
        })
        .context("缺少 Codex 主目录")
}

pub(crate) fn database(home: &Path, prefix: &str) -> Result<Option<Connection>> {
    let db = fs::read_dir(home)
        .context("找不到 Codex 本地目录")?
        .flatten()
        .filter_map(|entry| {
            let file = entry.file_name();
            let version = file
                .to_str()?
                .strip_prefix(prefix)?
                .strip_suffix(".sqlite")?
                .parse::<u32>()
                .ok()?;
            entry
                .file_type()
                .ok()?
                .is_file()
                .then(|| (version, entry.path()))
        })
        .max_by_key(|(version, _)| *version);
    let Some((_, path)) = db else { return Ok(None) };
    trellis_local::storage::open_local(&path)
}

pub fn scan() -> Result<Vec<Session>> {
    let home = codex_home()?;
    // JSONL includes stale names for archived threads. Never merge it into an
    // authoritative SQLite result, even if the active list is empty.
    let Some(conn) = database(&home, "state_")? else {
        let path = home.join("session_index.jsonl");
        return crate::file_cache::read(&path, "codex-index", (), || {
            let mut index = trellis_local::storage::open_regular(&path).ok()?;
            Some(from_index(&tail(&mut index, 1024 * 1024).ok()?))
        })
        .context("未找到 Codex 会话索引");
    };
    let records = from_db(&conn)?;
    drop(conn);
    let root = home.join("sessions");
    let now = Utc::now();
    Ok(records
        .into_iter()
        .enumerate()
        .map(|(i, (mut session, rollout))| {
            if i < EVENT_LIMIT {
                if let Some(path) = rollout_path(&root, &rollout, &session.id) {
                    let version = (
                        &session.id,
                        &session.title,
                        &session.workspace,
                        &session.updated_at,
                        EVENT_BYTES,
                    );
                    if let Some(current) = crate::file_cache::timed(
                        path,
                        "codex-status",
                        version,
                        || {
                            let bytes = tail(
                                &mut trellis_local::storage::open_regular(path).ok()?,
                                EVENT_BYTES,
                            )
                            .ok()?;
                            let mut current = session.clone();
                            apply_events(&mut current, &bytes, now);
                            Some(current)
                        },
                        crate::file_cache::session_lifetime,
                    ) {
                        session = current;
                    }
                }
            }
            session
        })
        .collect())
}

pub(crate) fn from_db(conn: &Connection) -> Result<Vec<(Session, String)>> {
    indexed_sessions(conn, LIMIT as i64)
}

// Review rotates over the local, non-archived index without expanding the
// live session list or bulk-loading transcripts.
pub(crate) fn indexed_sessions(conn: &Connection, limit: i64) -> Result<Vec<(Session, String)>> {
    let mut cols = conn.prepare("SELECT name FROM pragma_table_info('threads')")?;
    let cols: Vec<String> = cols
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let has = |col: &str| cols.iter().any(|s| s == col);
    // Some versions use the entire initial prompt as the legacy title.
    // Prefer a named thread and avoid returning long or multi-line prompts.
    let name = if has("name") { "name" } else { "NULL" };
    let nick = if has("agent_nickname") {
        "agent_nickname"
    } else {
        "NULL"
    };
    let stamp = if has("updated_at_ms") {
        "COALESCE(updated_at_ms, CASE WHEN typeof(updated_at) = 'integer' THEN updated_at * 1000 END)"
    } else {
        "CASE WHEN typeof(updated_at) = 'integer' THEN updated_at * 1000 END"
    };
    let rollout = if has("rollout_path") {
        "rollout_path"
    } else {
        "''"
    };
    // A named child can have no nickname. Exclude internal reviews from
    // request inference even when their generated names sound like tasks.
    let origin = if has("thread_source") {
        "thread_source"
    } else {
        "NULL"
    };
    let source = if has("source") { "source" } else { "NULL" };
    let mut query = conn.prepare(&format!(
        "SELECT id, CASE WHEN {origin} IN ('subagent','guardian_review')
                OR {source} LIKE '{{\"subagent\":%' OR NULLIF({nick}, '') IS NOT NULL
                THEN '子 Agent · ' || COALESCE(NULLIF(substr({nick}, 1, 60), ''),
                    NULLIF(substr({name}, 1, 80), ''), substr(id, -6))
                ELSE COALESCE(NULLIF(substr({name}, 1, 120), ''),
                CASE WHEN length(title) <= 80 AND instr(title, char(10)) = 0 THEN title END, '') END,
                cwd, {stamp}, {rollout}, COALESCE({origin} IN ('subagent','guardian_review')
                OR {source} LIKE '{{\"subagent\":%' OR NULLIF({nick}, '') IS NOT NULL,0) FROM threads
         WHERE archived = 0 ORDER BY updated_at DESC, id LIMIT ?1"
    ))?;
    let mut rows = query.query([limit])?;
    let mut sessions = Vec::new();
    while let Some(row) = rows.next()? {
        let Ok(stamp) = row.get::<_, i64>(3) else {
            continue;
        };
        let Some(updated) = DateTime::from_timestamp_millis(stamp) else {
            continue;
        };
        let Ok(id) = row.get::<_, String>(0) else {
            continue;
        };
        if id.is_empty() {
            continue;
        }
        let title = row.get::<_, String>(1).unwrap_or_default();
        let cwd = row.get::<_, String>(2).unwrap_or_default();
        let mut current = session(id, &title, &cwd, updated);
        current.hints.child = row.get(5).unwrap_or(true);
        sessions.push((current, row.get(4).unwrap_or_default()));
    }
    Ok(sessions)
}

fn session(id: String, title: &str, cwd: &str, updated: DateTime<Utc>) -> Session {
    let title = title.lines().next().unwrap_or("").trim();
    let title = if title.is_empty() || title.starts_with('<') || !crate::extract::safe_text(title) {
        let suffix = id.get(id.len().saturating_sub(6)..).unwrap_or(&id);
        format!("Codex 会话 · {suffix}")
    } else {
        title.chars().take(120).collect()
    };
    Session {
        agent: "codex".into(),
        id,
        title,
        workspace: cwd.strip_prefix(r"\\?\").unwrap_or(cwd).to_owned(),
        updated_at: updated.to_rfc3339_opts(SecondsFormat::Millis, true),
        state: "unknown".into(),
        detail: "仅有会话索引".into(),
        messages: None,
        hints: Default::default(),
    }
}

fn from_index(bytes: &[u8]) -> Vec<Session> {
    #[derive(Deserialize)]
    struct Name {
        id: String,
        thread_name: String,
        updated_at: DateTime<Utc>,
    }
    let mut latest = HashMap::new();
    for line in bytes.rsplit(|&b| b == b'\n') {
        if let Ok(row) = serde_json::from_slice::<Name>(line) {
            if !row.id.is_empty() && !latest.contains_key(&row.id) {
                latest.insert(
                    row.id.clone(),
                    session(row.id, &row.thread_name, "", row.updated_at),
                );
            }
            if latest.len() == LIMIT {
                break;
            }
        }
    }
    let mut rows: Vec<_> = latest.into_values().collect();
    rows.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(a.id.cmp(&b.id)));
    rows
}

pub(crate) fn tail(file: &mut (impl Read + Seek), limit: u64) -> std::io::Result<Vec<u8>> {
    let start = file.seek(SeekFrom::End(0))?.saturating_sub(limit);
    file.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::new();
    file.take(limit).read_to_end(&mut buf)?;
    // Never interpret a partial first line as a standalone event.
    if start != 0 {
        let skip = buf
            .iter()
            .position(|&b| b == b'\n')
            .map_or(buf.len(), |p| p + 1);
        buf.drain(..skip);
    }
    Ok(buf)
}

pub(crate) fn rollout_tail(root: &Path, value: &str, id: &str, limit: u64) -> Option<Vec<u8>> {
    tail(&mut open_rollout(root, value, id)?, limit).ok()
}

fn rollout_path<'a>(root: &Path, value: &'a str, id: &str) -> Option<&'a Path> {
    // Only Codex's own sessions/YYYY/MM/DD/rollout-...-ID.jsonl files.
    // Reject foreign paths in the index before opening any file.
    let path = Path::new(value.strip_prefix(r"\\?\").unwrap_or(value));
    let mut parts = path.strip_prefix(root).ok()?.iter();
    for n in [4, 2, 2] {
        let component = parts.next()?.to_str()?;
        if component.len() != n || !component.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    let file = parts.next()?.to_str()?;
    if parts.next().is_some()
        || !file.starts_with("rollout-")
        || !file.ends_with(&format!("-{id}.jsonl"))
        || !file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        || !path
            .canonicalize()
            .ok()?
            .starts_with(root.canonicalize().ok()?)
    {
        return None;
    }
    Some(path)
}
pub(crate) fn open_rollout(root: &Path, value: &str, id: &str) -> Option<fs::File> {
    trellis_local::storage::open_regular(rollout_path(root, value, id)?).ok()
}

// Deserialise only the event header. Message bodies, tool inputs/outputs,
// reasoning and final answers never enter a Session or any persistent store.
#[derive(Deserialize)]
struct Event<'a> {
    timestamp: DateTime<Utc>,
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(alias = "threadId")]
    thread_id: Option<&'a str>,
    #[serde(borrow)]
    payload: Header<'a>,
}

#[derive(Deserialize)]
struct Header<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(alias = "threadId")]
    thread_id: Option<&'a str>,
    #[serde(alias = "turnId")]
    turn_id: Option<&'a str>,
    #[serde(borrow)]
    item: Option<ItemHeader<'a>>,
}

#[derive(Deserialize)]
struct ItemHeader<'a> {
    #[serde(alias = "threadId")]
    thread_id: Option<&'a str>,
}

struct Turn<'a> {
    id: Option<&'a str>,
    state: &'static str,
    detail: &'static str,
    at: DateTime<Utc>,
}

fn latest_turn<'a>(id: &str, bytes: &'a [u8], now: DateTime<Utc>) -> Option<Turn<'a>> {
    for line in bytes.rsplit(|&b| b == b'\n') {
        let Ok(event) = serde_json::from_slice::<Event>(line) else {
            continue;
        };
        if event.kind != "event_msg"
            || event.timestamp > now + chrono::Duration::seconds(30)
            || event.thread_id.is_some_and(|v| v != id)
            || event.payload.thread_id.is_some_and(|v| v != id)
            || event
                .payload
                .item
                .as_ref()
                .and_then(|item| item.thread_id)
                .is_some_and(|v| v != id)
        {
            continue;
        }
        let recent = trellis_local::recent_activity(
            now.timestamp_millis(),
            event.timestamp.timestamp_millis(),
        );
        let (state, detail) = match event.payload.kind {
            "task_complete" | "turn_complete" => ("done", "本轮已结束"),
            "turn_aborted" => ("idle", "本轮已中断"),
            "error" | "turn_failed" => ("failed", "本轮出现错误"),
            "request_user_input" => ("waiting", "等待用户输入"),
            "task_started" | "turn_started" if recent => ("active", "本轮已启动"),
            "item_started" | "item_completed" if event.payload.turn_id.is_some() && recent => {
                ("active", "本轮有执行活动")
            }
            "task_started" | "turn_started" | "item_started" | "item_completed" => {
                ("unknown", "近期未收到执行事件")
            }
            _ => continue,
        };
        return Some(Turn {
            id: event.payload.turn_id,
            state,
            detail,
            at: event.timestamp,
        });
    }
    None
}

fn apply_events(session: &mut Session, bytes: &[u8], now: DateTime<Utc>) {
    if let Some(turn) = latest_turn(&session.id, bytes, now) {
        session.state = turn.state.into();
        session.detail = turn.detail.into();
        session.hints.question_id = (turn.state == "waiting")
            .then(|| format!("{:016x}", crate::identity::stamp((turn.id, turn.at))));
        let stamp = turn.at.to_rfc3339_opts(SecondsFormat::Millis, true);
        if stamp > session.updated_at {
            session.updated_at = stamp;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_thread_schema_excludes_archived_and_hides_long_prompts() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE threads(id TEXT, title TEXT, cwd TEXT, updated_at INTEGER, rollout_path TEXT, archived INTEGER);
             INSERT INTO threads VALUES ('x','archived','',42,'',1),
                 ('y',printf('%081d',42),'project',41,'',0), ('z','invalid','','bad','',0);"
        ).unwrap();
        let rows = from_db(&db).unwrap();
        assert_eq!(rows.len(), 1);
        let s = &rows[0].0;
        assert_eq!(s.id, "y");
        assert!(s.title.starts_with("Codex"));
        assert_eq!(s.workspace, "project");
        assert_eq!(s.updated_at, "1970-01-01T00:00:41.000Z");
        assert_eq!(s.state, "unknown");
    }

    #[test]
    fn only_latest_named_thread_in_fallback_index() {
        let rows = from_index(
            br#"{"id":"x","thread_name":"before","updated_at":"2026-01-01T12:00:00Z"}
{"id":"x","thread_name":"after","updated_at":"2026-01-01T12:30:00Z"}
{"id":"bad"#,
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "after");
    }

    #[test]
    fn question_identity_uses_the_event_without_exposing_its_text() {
        let now: DateTime<Utc> = "2026-01-01T12:00:00Z".parse().unwrap();
        let mut s = session("abc".into(), "", "", now);
        let request = |turn| {
            serde_json::to_vec(&serde_json::json!({
                "timestamp": "2026-01-01T11:59:59Z", "type": "event_msg",
                "payload": { "type":"request_user_input", "turn_id":turn, "question":"private" }
            }))
            .unwrap()
        };
        apply_events(&mut s, &request("private-a"), now);
        let first = s.hints.question_id.clone().unwrap();
        assert!(!serde_json::to_string(&s).unwrap().contains("private"));
        s.updated_at = (now + chrono::Duration::minutes(1)).to_rfc3339();
        apply_events(&mut s, &request("private-a"), now);
        assert_eq!(s.hints.question_id.as_ref(), Some(&first));
        apply_events(&mut s, &request("private-b"), now);
        assert_ne!(s.hints.question_id.as_ref(), Some(&first));
        apply_events(&mut s, br#"{"timestamp":"2026-01-01T12:00:00Z","type":"event_msg","payload":{"type":"task_complete"}}"#, now);
        assert!(s.hints.question_id.is_none());
    }

    #[test]
    fn events_are_bounded_and_stale_activity_expires() {
        let now: DateTime<Utc> = "2026-01-01T12:00:00Z".parse().unwrap();
        let mut s = session("abc".into(), "", "", now);
        let activity = br#"{"timestamp":"2026-01-01T12:00:00Z","type":"event_msg","payload":{"type":"item_completed","turn_id":"x","item":{"type":"task_complete"}}}"#;
        apply_events(&mut s, activity, now);
        assert_eq!(s.state, "active");
        apply_events(&mut s, activity, now + chrono::Duration::minutes(10));
        assert_eq!(s.state, "active");
        apply_events(&mut s, activity, now + chrono::Duration::minutes(16));
        assert_eq!(s.state, "unknown");
        let done = br#"{"timestamp":"2026-01-01T12:00:01Z","ordinal":1,"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"private"}}"#;
        let bytes = [activity.as_slice(), b"\n", done, b"\npartial"].concat();
        let buf = tail(&mut std::io::Cursor::new(bytes), 220).unwrap();
        assert!(buf.starts_with(done));
        apply_events(&mut s, &buf, now);
        assert_eq!(s.state, "done");
        assert!(!s.detail.contains("private"));
        assert_eq!(s.updated_at, "2026-01-01T12:00:01.000Z");
    }
}
