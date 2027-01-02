//! Codex owns the index. Never create or migrate it, and never copy conversations.
use crate::{source_db::Columns, Session};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::Connection;
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

const LIMIT: usize = 300;
// Vault inventory imports index metadata beyond the live overview quota,
// without increasing the number of transcripts opened.
const INVENTORY_LIMIT: usize = 10_000;

pub(crate) fn coverage(sessions: &[Session]) -> String {
    let main = sessions.iter().filter(|s| !s.hints.child).count();
    let children = sessions.len() - main;
    let limit = INVENTORY_LIMIT;
    let status = |n| {
        if n >= limit {
            "已达上限"
        } else {
            "未达上限"
        }
    };
    format!("\n本轮 Codex · 主会话 {main}/{limit}（{}） · 派生与审核 {children}/{limit}（{}） · 总结仅计主会话",status(main),status(children))
}
const EVENT_LIMIT: usize = 50;
const EVENT_BYTES: u64 = 64 * 1024;

pub(crate) use crate::client_dirs::codex_home;

pub(crate) fn database(home: &Path, prefix: &str) -> Result<Option<Connection>> {
    if !trellis_local::storage::directory(home)? {
        return Ok(None);
    }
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
    scan_limit(LIMIT, None)
}
pub fn inventory(out: &mut crate::deep::Data) -> Result<Vec<Session>> {
    scan_limit(INVENTORY_LIMIT, Some(out))
}
fn scan_limit(limit: usize, mut out: Option<&mut crate::deep::Data>) -> Result<Vec<Session>> {
    let home = codex_home()?;
    ensure!(
        !crate::client_dirs::linked_root(&home),
        "目录为联接或符号链接，未读取 Codex 会话和记忆。请在设置中选择真实目录"
    );
    // JSONL includes stale names for archived threads. Never merge it into an
    // authoritative SQLite result, even if the active list is empty.
    let Some(conn) = database(&home, "state_")? else {
        let path = home.join("session_index.jsonl");
        if !trellis_local::storage::directory(&home)?
            || !trellis_local::storage::regular(&path, false)?
        {
            return Ok(Vec::new());
        }
        return crate::file_cache::read(&path, "codex-index", ("split-quota", limit), || {
            let mut index = trellis_local::storage::open_regular(&path).ok()?;
            Some(index_rows(&tail(&mut index, 1024 * 1024).ok()?, limit))
        })
        .context("未找到 Codex 会话索引");
    };
    let records = if limit == LIMIT {
        from_db(&conn)?
    } else {
        indexed_sessions(&conn, limit as i64)?
    };
    drop(conn);
    let root = home.join("sessions");
    let now = Utc::now();
    let mut main_read = 0;
    Ok(records
        .into_iter()
        .map(|(mut session, rollout)| {
            if let Some(data) = out.as_deref_mut().filter(|_| !session.hints.child) {
                if let Some(path) = rollout_path(&root, &rollout, &session.id) {
                    match history(&path, &mut session) {
                        Ok(rows) => data.add(&session, &path, rows),
                        Err(e) => data.warn("codex", &path, &e.to_string()),
                    }
                } else {
                    data.warn(
                        "codex",
                        &root,
                        &format!("{} · rollout 路径未通过检查、联接或原件缺失", session.id),
                    );
                }
            } else if !session.hints.child && main_read < EVENT_LIMIT {
                main_read += 1;
                if let Some(path) = rollout_path(&root, &rollout, &session.id) {
                    if path.extension().is_some_and(|e| e == "zst") {
                        return session;
                    }
                    let version = (
                        &session.id,
                        &session.title,
                        &session.workspace,
                        &session.updated_at,
                        session.hints.child,
                        session.hints.routine.clone(),
                        EVENT_BYTES,
                    );
                    if let Some(current) = crate::file_cache::timed(
                        &path,
                        "codex-status-usage",
                        version,
                        || {
                            let bytes = tail(
                                &mut trellis_local::storage::open_regular(&path).ok()?,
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
fn thread_columns(conn: &Connection) -> Result<Columns> {
    let fields = Columns::read(conn, "threads")?;
    fields.require(&["id"])?;
    ensure!(
        fields.has("archived") || fields.has("archived_at"),
        "缺少 Codex 归档标记"
    );
    Ok(fields)
}

// The unqualified Codex fields are seconds, including on legacy indexes.
// Prefer millisecond timestamps when present, keeping second-based fallback.
fn thread_stamp(fields: &Columns, ms: &'static str, seconds: &'static str) -> String {
    use crate::source_db::{timestamp, Unit};
    let a = timestamp(fields.optional(ms), Unit::Millis);
    let b = timestamp(fields.optional(seconds), Unit::Seconds);
    format!("COALESCE({a}, {b})")
}

pub(crate) fn indexed_sessions(conn: &Connection, limit: i64) -> Result<Vec<(Session, String)>> {
    let fields = thread_columns(conn)?;
    ensure!(
        fields.has("updated_at_ms") || fields.has("updated_at"),
        "缺少 Codex 更新时间"
    );
    let stamp = thread_stamp(&fields, "updated_at_ms", "updated_at");
    let visible = fields.visible();
    let name = fields.optional("name");
    let title = fields.optional("title");
    let cwd = fields.optional("cwd");
    let rollout = fields.optional("rollout_path");
    let nick = fields.optional("agent_nickname");
    let origin = fields.optional("thread_source");
    let source = fields.optional("source");
    // A generated name isn't proof of either a user request or a child.
    let child = format!(
        r#"COALESCE({origin} IN ('subagent','guardian_review')
           OR {source} IN ('subagent','guardian_review','"subagent"','"guardian_review"')
           OR CASE WHEN json_valid({source}) THEN
              json_type({source},'$.subagent') IN ('text','object') END
           OR NULLIF({nick}, '') IS NOT NULL,0)"#
    );
    let mut query = conn.prepare(&format!(
        "WITH ranked AS (SELECT id, CASE WHEN {child}
                THEN '子 Agent · ' || COALESCE(NULLIF(substr({nick}, 1, 60), ''),
                    NULLIF(substr({name}, 1, 80), ''), substr(id, -6))
                ELSE COALESCE(NULLIF(substr({name}, 1, 120), ''),
                CASE WHEN length({title}) <= 80 AND instr({title}, char(10)) = 0 THEN {title} END, '') END,
                {cwd}, {stamp} AS modified_ms, {rollout}, {child},
                CASE WHEN {origin}='guardian_review' OR {source} IN ('guardian_review','\"guardian_review\"') THEN 'guardian_review'
                     WHEN {origin} IN ('heartbeat','automation') THEN {origin} END,
                row_number() OVER (PARTITION BY {child} ORDER BY {stamp} DESC, id) AS quota
                FROM threads
         WHERE {visible} AND length(id)>0 AND {stamp} IS NOT NULL) SELECT * FROM ranked WHERE quota <= ?1 ORDER BY modified_ms DESC, id"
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
        current.hints.routine = row.get(6)?;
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

#[cfg(test)]
fn from_index(bytes: &[u8]) -> Vec<Session> {
    index_rows(bytes, LIMIT)
}
fn index_rows(bytes: &[u8], limit: usize) -> Vec<Session> {
    #[derive(Deserialize)]
    struct Name {
        id: String,
        thread_name: String,
        #[serde(default)]
        thread_source: String,
        #[serde(default)]
        source: serde_json::Value,
        #[serde(deserialize_with = "crate::source_time::required")]
        updated_at: DateTime<Utc>,
    }
    let mut latest = HashMap::new();
    let mut counts = [0usize; 2];
    for line in bytes.rsplit(|&b| b == b'\n') {
        if let Ok(row) = trellis_local::storage::decode_json::<Name>(line) {
            if !row.id.is_empty() && !latest.contains_key(&row.id) {
                let child = matches!(row.thread_source.as_str(), "subagent" | "guardian_review")
                    || matches!(row.source.as_str(), Some("subagent" | "guardian_review"))
                    || !row.source["subagent"].is_null();
                if counts[child as usize] < limit {
                    counts[child as usize] += 1;
                    let mut record = session(row.id.clone(), &row.thread_name, "", row.updated_at);
                    record.hints.child = child;
                    latest.insert(row.id, record);
                }
            }
            if counts == [limit, limit] {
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
    let path = rollout_path(root, value, id)?;
    if path.extension()?.to_str()? == "zst" {
        let mut lines = std::collections::VecDeque::new();
        let mut size = 0;
        crate::deep::lines(&path, |_, l| {
            size += l.len();
            lines.push_back(l.to_vec());
            while size > limit as usize {
                size -= lines.pop_front().unwrap().len();
            }
            Ok(())
        })
        .ok()?;
        return Some(lines.into_iter().flatten().collect());
    }
    tail(&mut open_rollout(root, value, id)?, limit).ok()
}

pub(crate) fn rollout_path(root: &Path, value: &str, id: &str) -> Option<std::path::PathBuf> {
    rollout_at(root, value, id, &crate::client_dirs::codex_prior(root))
}

fn rollout_at(
    root: &Path,
    value: &str,
    id: &str,
    prior: &[std::path::PathBuf],
) -> Option<std::path::PathBuf> {
    // Use only known lexical prefixes; never read or follow an old directory.
    let path = Path::new(value.strip_prefix(r"\\?\").unwrap_or(value));
    let suffix = path
        .strip_prefix(root)
        .ok()
        .or_else(|| prior.iter().find_map(|old| path.strip_prefix(old).ok()))?;
    let mut parts = suffix.iter();
    for n in [4, 2, 2] {
        let part = parts.next()?.to_str()?;
        if part.len() != n || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    let file = parts.next()?.to_str()?;
    if parts.next().is_some()
        || id.is_empty()
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || !file.starts_with("rollout-")
        || !file
            .strip_suffix(".zst")
            .unwrap_or(file)
            .ends_with(&format!("-{id}.jsonl"))
        || !file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return None;
    }
    let mut target = root.join(suffix);
    if !target.try_exists().ok()? && file.ends_with(".jsonl") {
        target.set_extension("jsonl.zst");
    }
    if !trellis_local::storage::directory(target.parent()?).ok()?
        || !trellis_local::storage::regular(&target, false).ok()?
    {
        return None;
    }
    Some(target)
}
pub(crate) fn open_rollout(root: &Path, value: &str, id: &str) -> Option<fs::File> {
    let path = rollout_path(root, value, id)?;
    if path.extension()?.to_str()? == "zst" {
        return None;
    }
    trellis_local::storage::open_regular(&path).ok()
}

fn history(path: &Path, s: &mut Session) -> Result<Vec<crate::timeline::Turn>> {
    use serde_json::Value;
    let mut turns = vec![];
    let mut latest = None;
    let mut status = Vec::new();
    crate::deep::lines(path, |line, raw| {
        // Skip huge image snapshots and tool results before materializing JSON.
        let head = &raw[..raw.len().min(512)];
        if ![
            b"\"message\"".as_slice(),
            b"\"token_usage_record\"",
            b"\"event_msg\"",
            b"\"session_meta\"",
        ]
        .iter()
        .any(|w| head.windows(w.len()).any(|a| a == *w))
        {
            return Ok(());
        }
        #[derive(Deserialize)]
        struct Envelope<'a> {
            timestamp: &'a str,
            #[serde(rename = "type")]
            kind: &'a str,
            #[serde(borrow)]
            payload: &'a serde_json::value::RawValue,
        }
        let Ok(record) = serde_json::from_slice::<Envelope>(raw) else {
            anyhow::bail!("无效 JSONL · 第 {line} 行")
        };
        let data = record.payload.get();
        if record.kind == "event_msg"
            && ![
                "token_count",
                "task_complete",
                "turn_complete",
                "turn_aborted",
                "turn_failed",
                "task_started",
                "request_user_input",
            ]
            .iter()
            .any(|k| data.get(..100).unwrap_or(data).contains(k))
        {
            return Ok(());
        }
        let p: Value = serde_json::from_str(data)?;
        if p["thread_id"].as_str().is_some_and(|id| id != s.id) {
            return Ok(());
        }
        match record.kind {
            "session_meta" => ensure!(
                p["id"].as_str().is_none_or(|id| id == s.id),
                "会话 ID 不匹配"
            ),
            "token_usage_record" if p["thread_id"] == s.id => {
                latest = crate::token_usage::codex(&p["thread_token_usage"]).or(latest)
            }
            "event_msg" if p["type"] == "token_count" => {
                latest = crate::token_usage::codex(&p["info"]["total_token_usage"]).or(latest)
            }
            "event_msg" => {
                status.clear();
                status.extend_from_slice(raw);
            }
            "response_item" if p["type"] == "message" => {
                let user = p["role"] == "user";
                if !user
                    && (p["role"] != "assistant"
                        || !matches!(
                            p["phase"].as_str(),
                            None | Some("final_answer" | "commentary")
                        ))
                {
                    return Ok(());
                }
                let text = crate::deep::visible(&p["content"]);
                if user && (text.trim_start().starts_with('<') || text.contains("<INSTRUCTIONS>")) {
                    return Ok(());
                }
                if let Some(t) = crate::timeline::Turn::new(line, record.timestamp, user, &text) {
                    turns.push(t)
                }
            }
            _ => (),
        }
        Ok(())
    })?;
    apply_events(s, &status, Utc::now());
    s.hints.tokens = latest;
    Ok(turns)
}

// Deserialise only the event header. Message bodies, tool inputs/outputs,
// reasoning and final answers never enter a Session or any persistent store.
#[derive(Deserialize)]
struct Event<'a> {
    #[serde(deserialize_with = "crate::source_time::required")]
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
    #[serde(borrow)]
    info: Option<&'a serde_json::value::RawValue>,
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
        let Ok(event) = trellis_local::storage::decode_json::<Event>(line) else {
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
    // The tail contains repeated cumulative snapshots, including on
    // rate-limit updates. Read only the newest valid total for this thread.
    session.hints.tokens = bytes.rsplit(|&b| b == b'\n').find_map(|line| {
        let e = trellis_local::storage::decode_json::<Event>(line).ok()?;
        if e.kind != "event_msg"
            || e.payload.kind != "token_count"
            || e.timestamp > now + chrono::Duration::seconds(30)
            || e.thread_id.is_some_and(|v| v != session.id)
            || e.payload.thread_id.is_some_and(|v| v != session.id)
            || e.payload
                .item
                .as_ref()
                .and_then(|i| i.thread_id)
                .is_some_and(|v| v != session.id)
        {
            return None;
        }
        let info: serde_json::Value = serde_json::from_str(e.payload.info?.get()).ok()?;
        crate::token_usage::codex(&info["total_token_usage"])
    });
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
    fn compressed_rows_use_native_lines_and_cumulative_usage() -> Result<()> {
        use ruzstd::encoding::{compress_to_vec, CompressionLevel};
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let folder = root.join("2026/12/18");
        fs::create_dir_all(&folder)?;
        let plain = folder.join("rollout-demo-abc.jsonl");
        let path = plain.with_extension("jsonl.zst");
        let time = "2026-12-18T01:01:01Z";
        let log=[
            serde_json::json!({"type":"response_item","timestamp":time,"payload":{"type":"message","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":"已发布 v1.0.0"}]}}),
            serde_json::json!({"timestamp":time,"type":"token_usage_record","payload":{"thread_id":"abc","thread_token_usage":{"input_tokens":12,"output_tokens":4,"total_tokens":16}}})
        ].map(|v|v.to_string()).join("\n");
        fs::write(
            &path,
            compress_to_vec(log.as_bytes(), CompressionLevel::Uncompressed),
        )?;
        for p in [&plain, &path] {
            assert_eq!(
                rollout_at(&root, p.to_str().unwrap(), "abc", &[]).as_ref(),
                Some(&path)
            );
        }
        let mut s = session("abc".into(), "", "", Utc::now());
        let turns = history(&path, &mut s)?;
        assert_eq!(turns[0].text, "已发布 v1.0.0");
        assert_eq!(s.hints.tokens.unwrap().total, 16);
        fs::write(&path, "invalid")?;
        assert!(history(&path, &mut s).is_err());
        fs::remove_dir_all(root)?;
        Ok(())
    }
    #[test]
    fn cumulative_token_snapshots_are_never_added_together() {
        let mut s = session("a".into(), "", "", Utc::now());
        let event = |id: &str, n: u64| {
            serde_json::json!({"timestamp":Utc::now(),"type":"event_msg","payload":{"thread_id":id,"type":"token_count",
         "info":{"total_token_usage":{"input_tokens":40,"cached_input_tokens":20,"output_tokens":n,"reasoning_output_tokens":1,"total_tokens":40+n},
            "last_token_usage":{"total_tokens":999}}}}).to_string()
        };
        let log = [event("a", 2), event("a", 7), event("a", 7), event("b", 99)].join("\n");
        apply_events(&mut s, log.as_bytes(), Utc::now());
        let t = s.hints.tokens.unwrap();
        assert_eq!((t.input, t.output, t.cache_read, t.total), (40, 7, 20, 47));
        apply_events(&mut s, b"{}", Utc::now());
        assert!(s.hints.tokens.is_none());
    }
    #[test]
    fn child_and_review_threads_never_displace_main_sessions() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT, name, updated_at, thread_source, archived);
            WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<640)
            INSERT INTO threads SELECT printf('%04d',n),'work',n,CASE WHEN n<=310 THEN 'cli' WHEN n%2=0 THEN 'guardian_review' ELSE 'subagent' END,0 FROM seq;").unwrap();
        let rows = from_db(&db).unwrap();
        let sessions: Vec<_> = rows.into_iter().map(|(s, _)| s).collect();
        assert_eq!(sessions.len(), 600);
        assert_eq!(
            indexed_sessions(&db, INVENTORY_LIMIT as i64).unwrap().len(),
            640
        );
        assert_eq!(sessions.iter().filter(|s| !s.hints.child).count(), 300);
        assert_eq!(sessions.last().unwrap().id, "0011");
        assert!(coverage(&sessions).contains("300/10000（未达上限）"));
        assert!(coverage(&sessions[..1]).contains("未达上限"));
    }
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
    fn millisecond_index_is_ordered_and_keeps_child_flags_out_of_titles() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT, name TEXT, updated_at_ms INTEGER, thread_source TEXT, archived_at INTEGER);
            INSERT INTO threads VALUES ('a','子 Agent 这个词只是标题',1001,'cli',NULL),
             ('b','整理报告',1002,'subagent',NULL),('c','归档',1003,'cli',1004);").unwrap();
        let rows = from_db(&db).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0.id, "b");
        assert!(rows[0].0.hints.child);
        assert_eq!(serde_json::to_value(&rows[0].0).unwrap()["child"], true);
        assert!(!rows[1].0.hints.child);
        assert!(rows[1].0.workspace.is_empty());
        assert!(rows[1].1.is_empty());
        db.execute_batch("ALTER TABLE threads DROP COLUMN archived_at")
            .unwrap();
        assert!(from_db(&db).is_err());
    }

    #[test]
    fn mixed_codex_schema_uses_explicit_clocks_and_structured_origin() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            r#"CREATE TABLE Threads(Id, Source, Updated_At, Updated_At_Ms, Archived, Deleted_At);
            INSERT INTO threads VALUES ('a','{"extra":0, "subagent": {}}', '41', NULL, 0,NULL),
              ('b','"subagent"', 99,'41001', '0',NULL),
              ('c','{"subagent":null}',42, 'bad',0,NULL),
              ('d','bad',42,'2025-03-01T00:00:00Z',0,NULL),
              ('e','cli',45, NULL,0,45),
              ('f','cli',99999999999999, NULL,0,NULL);"#,
        )
        .unwrap();
        let rows = from_db(&db).unwrap();
        assert_eq!(
            rows.iter()
                .map(|(s, _)| (s.id.as_str(), s.hints.child))
                .collect::<Vec<_>>(),
            [("d", false), ("c", false), ("b", true), ("a", true)]
        );
        assert_eq!(rows[2].0.updated_at, "1970-01-01T00:00:41.001Z");
        let names = from_index(br#"{"id":"s","thread_name":"local","updated_at":"1700000000"}"#);
        assert_eq!(names[0].updated_at, "2023-11-14T22:13:20.000Z");
    }

    #[test]
    fn only_latest_named_thread_in_fallback_index() {
        assert!(from_index(br#"{"id":"child","thread_name":"audit","thread_source":"guardian_review","updated_at":1700000000}"#)[0].hints.child);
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
