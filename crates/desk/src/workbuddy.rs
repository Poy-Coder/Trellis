//! The desktop index is authoritative, including deletions. Only standalone
//! CLI roots with no desktop database use self-identifying message logs.
use crate::source_db::{millis, stamp, Columns};
use crate::{
    cli::{directory, read_doc},
    extract::{ordinary_request, safe_text},
    transcripts::{self, sample},
    Session,
};
use anyhow::Result;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{value::RawValue, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

const AGENT: &str = "workbuddy";
const MIB: usize = 1024 * 1024;
type Work = Vec<Session>;

fn home() -> Option<PathBuf> {
    crate::client_dirs::workbuddy()
        .ok()
        .filter(|p| directory(p))
}

pub fn roots() -> Vec<PathBuf> {
    let mut roots = crate::client_dirs::workbuddy()
        .into_iter()
        .collect::<Vec<_>>();
    if crate::client_dirs::selected(AGENT).is_none()
        && ["WORKBUDDY_HOME", "TRELLIS_WORKBUDDY_HOME"]
            .iter()
            .all(|k| trellis_local::client_paths::variable(k).is_none())
    {
        for key in ["APPDATA", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(key) {
                let p = PathBuf::from(base).join("WorkBuddy");
                if !roots.contains(&p) && directory(&p) {
                    roots.push(p)
                }
            }
        }
    }
    roots
}
pub fn scan() -> Result<Work> {
    let mut rows = vec![];
    let mut seen = HashSet::new();
    for root in roots() {
        if trellis_local::storage::directory(&root)? {
            rows.extend(
                read_at(&root)?
                    .into_iter()
                    .filter(|s| seen.insert(s.id.clone())),
            );
        }
    }
    Ok(rows)
}
pub fn turns(path: &Path, id: &str) -> Result<Vec<crate::timeline::Turn>> {
    let bytes = trellis_local::storage::read_limited(path, 64 * 1024 * 1024)?;
    let mut rows = vec![];
    let mut offset = 0;
    let mut line = 1;
    messages(id, &bytes, None, |user, raw, ms, _| {
        let pos = raw.get().as_ptr() as usize - bytes.as_ptr() as usize;
        if pos < offset {
            return;
        }
        line += bytes[offset..pos].iter().filter(|b| **b == b'\n').count() as u64;
        offset = pos;
        if let (Some(date), Some(text)) = (ms.and_then(stamp), message_text(user, raw, None)) {
            if let Some(t) = crate::timeline::Turn::new(line, &date, user, &text) {
                rows.push(t)
            }
        }
    });
    Ok(rows)
}

pub(crate) fn valid_id(id: &str) -> bool {
    // Desktop UUIDs use both simple and hyphenated forms. Some cloud
    // projections have numeric IDs and no corresponding local transcript.
    (matches!(id.len(), 32 | 36)
        && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        && uuid::Uuid::try_parse(id).is_ok())
        || ((16..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()))
}

fn state(status: &str, updated: i64) -> (&'static str, &'static str) {
    match status {
        "completed" | "done" => ("done", "本轮已结束"),
        "failed" | "error" => ("failed", "本轮失败"),
        "cancelled" | "canceled" | "interrupted" | "stopped" => ("idle", "本轮已中断"),
        "waiting" | "waiting_for_user" => ("waiting", "等待用户回复"),
        "active" | "running" | "in_progress"
            if trellis_local::recent_activity(Utc::now().timestamp_millis(), updated) =>
        {
            ("active", "本轮有近期活动")
        }
        _ => ("unknown", "本地会话记录"),
    }
}

pub(crate) fn indexed(root: &Path) -> Result<Vec<Session>> {
    let Some(db) = crate::opencode::open_local(&root.join("workbuddy.db"))? else {
        return Ok(vec![]);
    };
    let fields = Columns::read(&db, "sessions")?;
    fields.require(&["id", "updated_at"])?;
    let optional = |name| fields.optional(name);
    let updated = millis("updated_at");
    let activity = millis(optional("last_activity_at"));
    let status = optional("status");
    let visible = fields.visible();
    // Avoid session_settings, plugin contexts, account information and model configuration.
    let sql = format!(
        "SELECT id,substr({},1,512),substr({},1,512),substr({},1,2049),
        lower(trim({status})) AS state,{updated} AS modified_ms,{activity},{} FROM sessions
        WHERE {visible} AND COALESCE(lower(trim({status})), '') NOT IN ('deleted', 'archived')
        AND length(id) BETWEEN 16 AND 36 ORDER BY modified_ms DESC,id LIMIT 256",
        optional("custom_title"),
        optional("title"),
        optional("cwd"),
        optional("is_playground")
    );
    let mut statement = db.prepare(&sql)?;
    let mut rows = statement.query([])?;
    let mut sessions = vec![];
    let mut seen = HashSet::new();
    while let Some(row) = rows.next()? {
        let Ok(id) = row.get::<_, String>(0) else {
            continue;
        };
        let status = row.get::<_, String>(4).unwrap_or_default();
        if !valid_id(&id) || !seen.insert(id.clone()) {
            continue;
        }
        let Ok(ms) = row.get::<_, i64>(5) else {
            continue;
        };
        let Some(updated_at) = stamp(ms) else {
            continue;
        };
        let title = [1, 2]
            .into_iter()
            .filter_map(|col| row.get::<_, String>(col).ok())
            .find(|s| ordinary_request(s))
            .map(|s| s.trim().chars().take(120).collect())
            .unwrap_or_else(|| format!("WorkBuddy 会话 · {}", &id[id.len() - 6..]));
        let workspace = row
            .get::<_, String>(3)
            .ok()
            .filter(|p| p.len() <= 2048 && safe_text(p) && !p.chars().any(char::is_control))
            .unwrap_or_default();
        let (state, detail) = state(&status, row.get::<_, i64>(6).unwrap_or(ms));
        sessions.push(Session {
            agent: AGENT.into(),
            id,
            title,
            workspace,
            state: state.into(),
            detail: detail.into(),
            updated_at,
            messages: None,
            hints: crate::sources::SessionHints {
                playground: row.get::<_, i64>(7).ok() == Some(1),
                ..Default::default()
            },
        });
    }
    Ok(sessions)
}

// Discover only direct project transcripts. Never follow a cwd stored by the client.
pub(crate) fn transcripts(root: &Path) -> HashMap<String, PathBuf> {
    let mut files = HashMap::new();
    for (at, id, path) in
        crate::cli::project_transcripts(&root.join("projects"), valid_id).unwrap_or_default()
    {
        let value = files.entry(id).or_insert_with(|| (at, path.clone()));
        if at > value.0 {
            *value = (at, path)
        }
    }
    files
        .into_iter()
        .map(|(id, (_, path))| (id, path))
        .collect()
}

fn standalone(p: &Path, id: &str) -> Result<Option<Session>> {
    let rows = turns(p, id)?;
    if rows.is_empty() {
        return Ok(None);
    }
    let mut cwd = String::new();
    crate::deep::lines(p, |_, line| {
        if !cwd.is_empty() {
            return Ok(());
        }
        let v: Value = serde_json::from_slice(line)?;
        if v["sessionId"] == id && v["type"] == "message" {
            if let Some(dir) = v["cwd"]
                .as_str()
                .filter(|p| safe_text(p) && Path::new(p).is_absolute())
            {
                cwd = dir.to_owned();
            }
        }
        Ok(())
    })?;
    Ok((!cwd.is_empty()).then(|| crate::deep::session(AGENT, id, &cwd, &rows)))
}

fn read_at(root: &Path) -> Result<Work> {
    if !root.join("workbuddy.db").try_exists()? {
        let mut sessions = vec![];
        for (id, p) in transcripts(root).into_iter().take(256) {
            if let Some(s) = standalone(&p, &id)? {
                sessions.push(s);
            }
        }
        return Ok(sessions);
    }
    let mut sessions = indexed(root)?;
    if sessions.is_empty() {
        return Ok(Work::default());
    }
    let files = transcripts(root);
    for (rank, s) in sessions.iter_mut().enumerate() {
        if let Some(file) = files.get(&s.id).filter(|_| rank < 128) {
            let size = transcripts::window(rank);
            if let Ok((data, gap)) = sample(file, size) {
                let count = messages(&s.id, &data, gap, |user, raw, ms, _| {
                    if user {
                        if let Some(t) =
                            message_text(true, raw, Some((&mut s.hints, ms.unwrap_or_default())))
                        {
                            s.hints.digest = trellis_local::radar::digest(&t, "");
                        }
                    } else if let Some(t) = message_text(false, raw, None) {
                        s.hints
                            .digest
                            .push_str(&trellis_local::radar::digest("", &t));
                    }
                });
                s.messages = gap.is_none().then_some(count);
            }
        }
    }
    Ok(sessions)
}

// Include tool IDs in a parent chain to skip rewound turns, but never use the
// text of a tool, file snapshot or hidden reasoning as a message.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    session_id: Option<&'a str>,
    id: Option<&'a str>,
    parent_id: Option<&'a str>,
    role: Option<&'a str>,
    #[serde(borrow)]
    content: Option<&'a RawValue>,
    #[serde(default, deserialize_with = "crate::source_time::millis")]
    timestamp: Option<i64>,
    status: Option<&'a str>,
}

fn messages(
    id: &str,
    bytes: &[u8],
    gap: Option<usize>,
    mut visit: impl FnMut(bool, &RawValue, Option<i64>, u64),
) -> u64 {
    let mut count = 0;
    let (head, tail) = bytes.split_at(gap.unwrap_or(0));
    for part in [head, tail] {
        let records: Vec<_> = part
            .split(|b| *b == b'\n')
            .filter_map(|line| trellis_local::storage::decode_json::<Event>(line).ok())
            .filter(|e| {
                e.session_id == Some(id)
                    && matches!(
                        e.kind,
                        "message" | "function_call" | "function_call_result" | "reasoning"
                    )
            })
            .collect();
        let ids: HashSet<_> = records.iter().filter_map(|r| r.id).collect();
        let mut parent = None;
        let mut chain = vec![];
        for r in records.into_iter().rev() {
            if parent.is_some() && r.id != parent {
                continue;
            }
            parent = r.parent_id.filter(|p| ids.contains(p));
            if r.kind == "message"
                && matches!(r.role, Some("user" | "assistant"))
                && r.status != Some("incomplete")
            {
                chain.push(r);
            }
        }
        for r in chain.into_iter().rev() {
            if let Some(content) = r.content {
                count += 1;
                visit(r.role == Some("user"), content, r.timestamp, count);
            }
        }
    }
    count
}

#[cfg(test)]
fn visible_text(user: bool, content: &RawValue) -> Option<String> {
    message_text(user, content, None)
}

fn message_text(
    user: bool,
    content: &RawValue,
    mut scope: Option<(&mut crate::sources::SessionHints, i64)>,
) -> Option<String> {
    #[derive(Deserialize)]
    struct Part<'a> {
        #[serde(rename = "type")]
        kind: &'a str,
        text: Option<String>,
    }
    let raw = content.get();
    if raw.len() > 256 * 1024 {
        return None;
    }
    let parts = if raw.starts_with('"') {
        vec![serde_json::from_str::<String>(raw).ok()?]
    } else {
        let blocks: Vec<Part> = serde_json::from_str(raw).ok()?;
        if blocks
            .iter()
            .any(|p| !matches!(p.kind, "text" | "input_text" | "image_blob_ref"))
        {
            scope = None;
        }
        blocks
            .into_iter()
            .filter(|p| {
                p.kind == "text" || p.kind == if user { "input_text" } else { "output_text" }
            })
            .filter_map(|p| p.text)
            .collect()
    };
    // Desktop messages wrap user text with project instructions. Summaries
    // can quote many previous requests. They never represent new work.
    if parts.iter().any(|p| {
        p.contains("<cb_summary")
            || p.contains("<previous_user_message")
            || p.contains("<previous_tool_call")
    }) {
        return None;
    }
    let text = if user && parts.iter().any(|p| p.contains("<user_query>")) {
        let mut tagged = parts.iter().filter(|p| p.contains("<user_query>"));
        let (_, rest) = tagged.next()?.split_once("<user_query>")?;
        if tagged.next().is_some() || rest.contains("<user_query>") {
            return None;
        }
        rest.trim_end()
            .strip_suffix("</user_query>")?
            .trim()
            .to_string()
    } else {
        parts.join("\n").trim().to_string()
    };
    if text.len() > 4096 {
        return None;
    }
    if let Some((scope, at)) = scope.filter(|_| user) {
        scope.scope.observe(&text);
        scope.outline.see_at(&text, at);
    }
    crate::extract::public_message(&text).then_some(text)
}

pub fn artifacts(id: &str) -> Vec<String> {
    // The artifact view supplies already indexed sessions. Avoid reopening
    // the same database once for each of them.
    home()
        .map(|root| read_artifacts(&root, id))
        .unwrap_or_default()
}

fn read_artifacts(root: &Path, id: &str) -> Vec<String> {
    #[derive(Deserialize)]
    struct Index {
        artifacts: Vec<Artifact>,
    }
    #[derive(Deserialize)]
    struct Artifact {
        uri: Option<String>,
    }
    let folder = root.join("artifact-index");
    if !valid_id(id) || !directory(&folder) {
        return vec![];
    }
    let path = folder.join(format!("{id}.json"));
    let Ok(index) = trellis_local::storage::read_json::<Index>(&path, 2 * MIB as u64) else {
        return vec![];
    };
    index
        .artifacts
        .into_iter()
        .filter_map(|a| a.uri)
        .filter(|uri| {
            uri.starts_with("file:///")
                && !uri.starts_with("file:////")
                && uri.len() <= 2048
                && !uri.contains(['?', '#', '\\'])
                && !uri.chars().any(char::is_control)
                && safe_text(uri)
        })
        .take(256)
        .collect()
}

pub fn memory() -> Vec<Value> {
    roots()
        .into_iter()
        .flat_map(|root| memory_at(&root))
        .collect()
}

fn memory_at(root: &Path) -> Vec<Value> {
    if !directory(root) {
        return vec![];
    }
    let mut docs = Vec::new();
    for name in ["MEMORY.md", "USER.md", "SOUL.md"] {
        docs.extend(read_doc(AGENT, &root.join(name), "全局记忆"));
    }
    let folder = root.join("memory");
    if directory(&folder) {
        for entry in fs::read_dir(folder)
            .into_iter()
            .flatten()
            .take(128)
            .flatten()
        {
            let path = entry.path();
            if path
                .file_name()
                .and_then(|p| p.to_str())
                .and_then(|s| s.strip_suffix("_memory.md"))
                .is_some_and(valid_id)
            {
                if let Some(mut doc) = read_doc(AGENT, &path, "用户记忆") {
                    // File names embed the account ID, not a useful title.
                    if doc["title"] == doc["rel_path"] {
                        doc["title"] = "WorkBuddy 用户记忆".into();
                    }
                    doc["rel_path"] = "memory/*_memory.md".into();
                    docs.push(doc);
                }
            }
            if docs.len() >= 16 {
                break;
            }
        }
    }
    docs
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use serde_json::json;

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    fn test_home() -> PathBuf {
        let root = std::env::temp_dir().join(format!("workbuddy-#%-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        #[cfg(not(windows))]
        let root = root.canonicalize().unwrap();
        root
    }

    #[test]
    fn identifiers_are_safe_for_deep_links_and_file_names() {
        assert!(valid_id(ID));
        assert!(valid_id(&ID.replace('-', "")));
        assert!(valid_id("1234567890123456789"));
        for bad in [
            format!("{{{ID}}}"),
            format!("urn:uuid:{ID}"),
            format!("{ID}?x=1"),
            format!("../{ID}"),
        ] {
            assert!(!valid_id(&bad));
        }
    }

    #[test]
    fn tombstones_do_not_consume_the_scan_limit() {
        let root = test_home();
        let db = Connection::open(root.join("workbuddy.db")).unwrap();
        db.execute_batch(&format!(
            "CREATE TABLE sessions(id, updated_at, status, is_deleted);
         INSERT INTO sessions VALUES ('{ID}',1700000000,NULL,0);
         WITH RECURSIVE ids(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n<300)
         INSERT INTO sessions SELECT printf('%032x',n),1700000000+n,' Archived ',0 FROM ids;
         INSERT INTO sessions VALUES ('11111111111111111111111111111111',1700000123,'done',1);"
        ))
        .unwrap();
        drop(db);
        let sessions = indexed(&root).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, ID);
        assert!(!sessions[0].hints.playground);
        let db = Connection::open(root.join("workbuddy.db")).unwrap();
        db.execute_batch("ALTER TABLE sessions ADD COLUMN is_playground INTEGER DEFAULT 1;")
            .unwrap();
        drop(db);
        assert!(indexed(&root).unwrap()[0].hints.playground);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mixed_dates_and_archive_fields_preserve_visible_order() {
        let root = test_home();
        let db = Connection::open(root.join("workbuddy.db")).unwrap();
        db.execute_batch(&format!(
            "CREATE TABLE sessions (id, updated_at, archived_at);
         INSERT INTO sessions VALUES ('{ID}','2023-11-14T22:13:20.000Z',NULL),
         ('11111111111111111111111111111111',1700000001000,NULL),
         ('22222222222222222222222222222222','1700000002',NULL),
         ('33333333333333333333333333333333',1700000003000,1700000004000),
         ('44444444444444444444444444444444','damaged',NULL);"
        ))
        .unwrap();
        drop(db);
        let sessions = indexed(&root).unwrap();
        assert_eq!(sessions.len(), 3);
        assert!(sessions[0].id.starts_with('2'));
        assert_eq!(sessions[2].id, ID);
        assert_eq!(sessions[2].updated_at, "2023-11-14T22:13:20.000Z");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn index_filters_deleted_and_archived_and_preserves_project_scope() {
        let root = test_home();
        let db_path = root.join("workbuddy.db");
        assert!(read_at(&root).unwrap().is_empty());
        assert!(!db_path.exists());
        let db = Connection::open(&db_path).unwrap();
        db.execute_batch(&format!("PRAGMA journal_mode=WAL;
            CREATE TABLE sessions (id TEXT,cwd TEXT,title TEXT,custom_title TEXT,status TEXT,updated_at INTEGER,deleted_at INTEGER);
            INSERT INTO sessions VALUES ('{ID}','/docs','原始标题','采购讨论','Completed',1700000000000,NULL),
            ('11111111111111111111111111111111','/docs','旧任务',NULL,'completed',1700000000000,1700000000001),
            ('22222222222222222222222222222222','/docs','已归档',NULL,'Archived',1700000000002,NULL),
            ('../../../outside/unauthorized','/docs','跳出目录',NULL,'active',1700000000002,NULL);")).unwrap();
        let project = root.join("projects/workspace");
        let tasks = root.join("tasks").join(ID);
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&tasks).unwrap();
        let log = [
            json!({"sessionId":ID,"type":"message","role":"user","timestamp":1700000000000_i64,
                "content":[{"type":"input_text","text":"<system-reminder>制作工作周报</system-reminder>\n<user_query>核对季度采购清单</user_query>"}]}),
            json!({"sessionId":ID,"type":"message","role":"user",
                "content":[{"type":"input_text","text":"<cb_summary><user_query>编制月报</user_query></cb_summary>"}]}),
            json!({"sessionId":ID,"type":"message","role":"user","content":[{"type":"input_text","text":"<user_query>新任务：部署公司主页</user_query>"},{"type":"image_blob_ref","blob_path":"ignored"}]}),
            json!({"sessionId":ID,"type":"message","role":"user","content":"继续"}),
            json!({"sessionId":ID,"type":"message","role":"user","content":r"<system-reminder>项目目录：D:/Clients/Other</system-reminder><user_query>项目目录：D:\Clients\Lily</user_query>"}),
            json!({"sessionId":ID,"type":"message","role":"assistant","content":"项目目录：D:/Clients/Other"}),
            json!({"sessionId":ID,"type":"message","role":"user","content":"<cb_summary><user_query>项目目录：D:/Clients/Other</user_query></cb_summary>"}),
            json!({"sessionId":ID,"type":"message","role":"assistant","content":[{"type":"output_text","text":"制作图表"}]}),
            json!({"sessionId":ID,"type":"message","role":"user","content":"<user_query>password=test 起草会议纪要</user_query>"}),
            json!({"sessionId":"someone-else","type":"message","role":"user","content":"制作培训课件"}),
        ].into_iter().map(|v|v.to_string()).collect::<Vec<_>>().join("\n");
        fs::write(project.join(format!("{ID}.jsonl")), &log).unwrap();
        fs::write(
            tasks.join("1.json"),
            r#"{"id":"1","subject":"核对季度采购清单","status":"completed"}"#,
        )
        .unwrap();
        fs::write(
            tasks.join("2.json"),
            r#"{"id":"2","subject":"填写发票","status":"in_progress"}"#,
        )
        .unwrap();
        let sessions = read_at(&root).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].title, "采购讨论");
        assert_eq!(
            sessions[0].hints.scope,
            crate::project_scope::Scope::Directory(crate::identity::hint(&[
                "folder",
                "d:/clients/lily"
            ]))
        );
        assert_eq!(sessions[0].state, "done");
        crate::wal_test::check_closed(db, &db_path, || {
            assert_eq!(read_at(&root).unwrap()[0].id, ID);
        });
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn standalone_project_requires_native_id_and_time() {
        let root = test_home();
        let project = root.join("projects/example");
        fs::create_dir_all(&project).unwrap();
        let log = json!({"sessionId":ID,"type":"message","role":"user","timestamp":1700000000000_i64,"cwd":root,"content":"核对报告"});
        fs::write(project.join(format!("{ID}.jsonl")), log.to_string()).unwrap();
        let sessions = read_at(&root).unwrap();
        assert_eq!(sessions[0].id, ID);
        assert_eq!(sessions[0].title, "核对报告");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn visible_turns_exclude_rewound_requests_and_background_text() {
        let events=[
            json!({"sessionId":ID,"type":"message","id":"a","role":"user","content":"整理会议纪要"}),
            json!({"sessionId":ID,"type":"message","id":"b","parentId":"a","role":"user","content":"生成上月报告"}),
            json!({"sessionId":ID,"type":"function_call_result","id":"c","parentId":"a","role":"user","content":"工具输出"}),
            json!({"sessionId":ID,"type":"message","id":"d","parentId":"c","role":"assistant","content":[{"type":"output_text","text":"已整理完成"}]}),
            json!({"sessionId":ID,"type":"message","id":"e","parentId":"d","role":"user","content":"<task-notification>整理报表</task-notification>"}),
        ].into_iter().map(|o|o.to_string()).collect::<Vec<_>>().join("\n");
        let mut texts = vec![];
        messages(ID, events.as_bytes(), None, |user, data, _, _| {
            if let Some(t) = visible_text(user, data) {
                texts.push((user, t));
            }
        });
        assert_eq!(
            texts,
            [
                (true, "整理会议纪要".to_string()),
                (false, "已整理完成".to_string())
            ]
        );
        assert_eq!(state("active", 1).0, "unknown");
        assert_eq!(
            state("running", Utc::now().timestamp_millis() - 600_000).0,
            "active"
        );
        assert_eq!(state("active", Utc::now().timestamp_millis()).0, "active");
    }

    #[test]
    fn local_indexes_use_only_dedicated_files_and_safe_file_uris() {
        let root = test_home();
        let artifacts = root.join("artifact-index");
        let memory = root.join("memory");
        fs::create_dir(&artifacts).unwrap();
        fs::create_dir(&memory).unwrap();
        fs::write(artifacts.join(format!("{ID}.json")),json!({"artifacts":[
            {"uri":"file:///D:/demo/weekly%20report.docx"},{"uri":"file:///Users/demo/report.pdf"},
            {"uri":"file://host/example.pdf"},{"uri":"https://example.invalid/report.pdf"},
            {"uri":"agent://tasks"},{"uri":"file:///D:/demo/private.key?token=ignored"}
        ]}).to_string()).unwrap();
        assert_eq!(
            read_artifacts(&root, ID),
            [
                "file:///D:/demo/weekly%20report.docx",
                "file:///Users/demo/report.pdf"
            ]
        );
        assert!(read_artifacts(&root, "../outside").is_empty());
        fs::write(root.join("MEMORY.md"), "# 输出规则\n保留原始表头").unwrap();
        fs::write(memory.join(format!("{ID}_memory.md")), "工作日程").unwrap();
        fs::write(memory.join("other.md"), "不采集").unwrap();
        let docs = memory_at(&root);
        assert_eq!(docs.len(), 2);
        assert!(docs
            .iter()
            .all(|d| d["source_id"] == AGENT && !d.to_string().contains(ID)));
        fs::remove_dir_all(root).unwrap();
    }
}
