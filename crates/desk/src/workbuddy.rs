//! WorkBuddy's desktop index is authoritative. JSONL and task files can
//! outlive a deleted session, so never discover sessions from them alone.
use crate::{
    cli::{directory, read_doc},
    extract::{ordinary_request, request_titles, safe_text},
    myagents::regular_path,
    Extracted, Session,
};
use anyhow::{ensure, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::{value::RawValue, Value};
use std::{
    collections::{HashMap, HashSet},
    env, fs,
    hash::{DefaultHasher, Hasher},
    io::Read,
    path::{Path, PathBuf},
};

const AGENT: &str = "workbuddy";
const MIB: usize = 1024 * 1024;
type Work = (Vec<Session>, Vec<Extracted>);

fn home() -> Option<PathBuf> {
    match env::var_os("TRELLIS_WORKBUDDY_HOME") {
        Some(p) => Some(PathBuf::from(p)),
        None => env::home_dir().map(|h| h.join(".workbuddy")),
    }
    .filter(|p| directory(p))
}

pub fn scan() -> Result<Work> {
    let Some(root) = home() else {
        return Ok(Work::default());
    };
    read_at(&root)
        .map_err(|_| anyhow::anyhow!("无法只读打开 WorkBuddy 会话库，请检查目录权限和客户端版本"))
}

pub(crate) fn valid_id(id: &str) -> bool {
    // Desktop UUIDs use both simple and hyphenated forms. Some cloud
    // projections have numeric IDs and no corresponding local transcript.
    (matches!(id.len(), 32 | 36)
        && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        && uuid::Uuid::try_parse(id).is_ok())
        || ((16..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()))
}

fn stamp(ms: i64) -> Option<String> {
    Some(DateTime::from_timestamp_millis(ms)?.to_rfc3339_opts(SecondsFormat::Millis, true))
}

fn state(status: &str, updated: i64) -> (&'static str, &'static str) {
    match status {
        "completed" | "done" => ("done", "本轮已结束"),
        "failed" | "error" => ("failed", "本轮失败"),
        "cancelled" | "canceled" | "interrupted" | "stopped" => ("idle", "本轮已中断"),
        "waiting" | "waiting_for_user" => ("waiting", "等待用户回复"),
        "active" | "running" | "in_progress"
            if (0..=300_000).contains(&Utc::now().timestamp_millis().saturating_sub(updated)) =>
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
    ensure!(
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_list
        WHERE schema='main' AND name='sessions' AND type='table')",
            [],
            |r| r.get::<_, bool>(0)
        )?,
        "没有会话表"
    );
    let fields = db
        .prepare("SELECT name FROM pragma_table_info('sessions')")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    let optional = |field: &'static str| {
        if fields.contains(field) {
            field
        } else {
            "NULL"
        }
    };
    // Avoid session_settings, plugin contexts, account information and model configuration.
    let sql = format!(
        "SELECT id,substr({},1,512),substr({},1,512),substr({},1,2049),
        lower({}),updated_at,{} FROM sessions WHERE {} IS NULL
        AND length(id) BETWEEN 16 AND 36 ORDER BY updated_at DESC,id LIMIT 256",
        optional("custom_title"),
        optional("title"),
        optional("cwd"),
        optional("status"),
        optional("last_activity_at"),
        optional("deleted_at")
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
        if !valid_id(&id)
            || matches!(status.as_str(), "deleted" | "archived")
            || !seen.insert(id.clone())
        {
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
        });
    }
    Ok(sessions)
}

// Discover only direct project transcripts. Never follow a cwd stored by the client.
pub(crate) fn transcripts(root: &Path) -> HashMap<String, PathBuf> {
    let mut files = HashMap::new();
    let projects = root.join("projects");
    if !directory(&projects) {
        return HashMap::new();
    }
    let mut budget = 8192;
    for project in fs::read_dir(projects)
        .into_iter()
        .flatten()
        .take(1024)
        .flatten()
    {
        if budget == 0 {
            break;
        }
        if !regular_path(&project.path(), true) {
            continue;
        }
        let Ok(entries) = fs::read_dir(project.path()) else {
            continue;
        };
        for entry in entries.take(budget).flatten() {
            budget -= 1;
            let path = entry.path();
            let Some(id) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".jsonl"))
            else {
                continue;
            };
            if !valid_id(id) || !regular_path(&path, false) {
                continue;
            }
            let Ok(at) = entry.metadata().and_then(|m| m.modified()) else {
                continue;
            };
            let value = files.entry(id.to_owned()).or_insert((at, path.clone()));
            if at > value.0 {
                *value = (at, path);
            }
        }
    }
    files
        .into_iter()
        .map(|(id, (_, path))| (id, path))
        .collect()
}

fn read_at(root: &Path) -> Result<Work> {
    let mut sessions = indexed(root)?;
    if sessions.is_empty() {
        return Ok(Work::default());
    }
    let files = transcripts(root);
    let dir = root.join("tasks");
    let mut budget = if directory(&dir) { 4 * MIB } else { 0 };
    let mut tasks = vec![];
    for (rank, s) in sessions.iter_mut().enumerate() {
        let mut list = crate::claude::read_tasks(&dir, &s.id, &mut budget, AGENT, "WorkBuddy 任务");
        if let Some(file) = files.get(&s.id).filter(|_| rank < 128) {
            let size = if rank < 8 { 4 * MIB } else { MIB / 4 };
            if let Ok((data, gap)) = crate::claude::sample(file, size) {
                let mut requests = vec![];
                let count = messages(&s.id, &data, gap, |user, raw, ms, order| {
                    if !user {
                        return;
                    }
                    let Some(text) = visible_text(true, raw) else {
                        return;
                    };
                    for title in request_titles(&text) {
                        if let Some(row) = list.iter_mut().find(|r| r.title == title) {
                            row.topic_order = order;
                            continue;
                        }
                        if let Some(i) = requests.iter().position(|r: &Extracted| r.title == title)
                        {
                            requests.remove(i);
                        } else if requests.len() == 64 {
                            requests.remove(0);
                        }
                        let mut hash = DefaultHasher::new();
                        hash.write(title.as_bytes());
                        requests.push(Extracted {
                            agent: AGENT.into(),
                            session: s.id.clone(),
                            key: format!("request-{:016x}", hash.finish()),
                            title,
                            status: String::new(),
                            blocked: false,
                            source: "用户请求".into(),
                            updated_at: ms.and_then(stamp).unwrap_or_else(|| s.updated_at.clone()),
                            topic_order: order,
                        })
                    }
                });
                s.messages = gap.is_none().then_some(count);
                list.extend(requests);
            }
        }
        tasks.extend(list);
    }
    Ok((sessions, tasks))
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
            .filter_map(|line| serde_json::from_slice::<Event>(line).ok())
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

fn visible_text(user: bool, content: &RawValue) -> Option<String> {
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
    (text.len() <= 4096 && ordinary_request(&text)).then_some(text)
}

fn verified_root(id: &str) -> Option<PathBuf> {
    if !valid_id(id) {
        return None;
    }
    let root = home()?;
    indexed(&root)
        .ok()?
        .iter()
        .any(|s| s.id == id)
        .then_some(root)
}

pub fn snippets(id: &str) -> Vec<(bool, String)> {
    let Some(root) = verified_root(id) else {
        return vec![];
    };
    let Some(path) = transcripts(&root).remove(id) else {
        return vec![];
    };
    let Ok((data, gap)) = crate::claude::sample(&path, 2 * MIB) else {
        return vec![];
    };
    let mut result = vec![];
    messages(id, &data[gap.unwrap_or(0)..], None, |user, text, _, _| {
        if let Some(t) = visible_text(user, text) {
            if result.len() == 8 {
                result.remove(0);
            }
            result.push((user, t));
        }
    });
    result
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
    if !regular_path(&path, false) {
        return vec![];
    }
    let Ok(file) = fs::File::open(path) else {
        return vec![];
    };
    let mut buf = vec![];
    if file.take(2 * MIB as u64 + 1).read_to_end(&mut buf).is_err() || buf.len() > 2 * MIB {
        return vec![];
    }
    let Ok(index) = serde_json::from_slice::<Index>(&buf) else {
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
    home().map(|root| memory_at(&root)).unwrap_or_default()
}

fn memory_at(root: &Path) -> Vec<Value> {
    if !directory(root) {
        return vec![];
    }
    let mut docs = Vec::new();
    docs.extend(read_doc(AGENT, &root.join("MEMORY.md"), "全局记忆"));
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
        let root = env::temp_dir().join(format!("workbuddy-#%-{}", uuid::Uuid::new_v4()));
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
    fn index_filters_deleted_and_archived_and_distinguishes_tasks_from_turns() {
        let root = test_home();
        let db_path = root.join("workbuddy.db");
        assert!(read_at(&root).unwrap().0.is_empty());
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
        let (sessions, items) = read_at(&root).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].title, "采购讨论");
        assert_eq!(sessions[0].state, "done");
        assert_eq!(items.len(), 3);
        assert!(items.iter().all(|t| t.agent == AGENT && t.session == ID));
        assert_eq!(items[0].status, "done");
        assert_eq!(items[1].status, "doing");
        assert_eq!(items[2].title, "部署公司主页");
        assert!(items[2].status.is_empty() && items[2].topic_order > items[0].topic_order);
        drop(db);
        let before = fs::read(&db_path).unwrap();
        assert_eq!(read_at(&root).unwrap().1[2].key, items[2].key);
        assert_eq!(fs::read(&db_path).unwrap(), before);
        assert!(!root.join("workbuddy.db-wal").exists());
        assert!(!root.join("workbuddy.db-shm").exists());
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
