//! Gemini CLI's local session recordings, never its credentials or settings.
//! The official ChatRecordingService writes append-only JSONL. Older installs
//! use a single JSON ConversationRecord with an embedded messages array.
use crate::{
    extract::{ordinary_request, request_label as label, request_titles},
    myagents::regular_path,
    Extracted, Session,
};
use anyhow::{Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::{value::RawValue, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const ID: &str = "gemini-cli";
const MIB: u64 = 1024 * 1024;

pub fn scan() -> Result<(Vec<Session>, Vec<Extracted>)> {
    let dir = trellis_local::client_paths::gemini()?;
    let mut roots = vec![dir.clone()];
    // macOS Seatbelt can keep a separate persistent runtime root.
    if cfg!(target_os = "macos") {
        if let Some(home) = dir.parent() {
            roots.push(home.join(".cache/.gemini"));
        }
    }
    scan_roots(&roots)
}

fn registry(root: &Path) -> HashMap<String, String> {
    #[derive(Deserialize)]
    struct Index {
        projects: HashMap<String, String>,
    }
    let mut paths = HashMap::new();
    if let Ok(index) = trellis_local::storage::read_json::<Index>(&root.join("projects.json"), MIB)
    {
        for (path, folder) in index.projects {
            // Do not guess if two workspaces claim the same short ID.
            paths
                .entry(folder)
                .and_modify(|v: &mut String| v.clear())
                .or_insert(path);
        }
    }
    paths
}

fn scan_roots(roots: &[PathBuf]) -> Result<(Vec<Session>, Vec<Extracted>)> {
    let mut files = Vec::new();
    for root in roots {
        if files.len() >= 4096 {
            break;
        }
        let tmp = root.join("tmp");
        if !trellis_local::storage::directory(root)? || !regular_path(&tmp, true) {
            continue;
        }
        let index = registry(root);
        let projects = fs::read_dir(tmp).context("无法读取 Gemini CLI 会话目录")?;
        for project in projects.take(256).flatten() {
            let dir = project.path();
            let chats = dir.join("chats");
            if !regular_path(&dir, true) || !regular_path(&chats, true) {
                continue;
            }
            // Marker contents are for display only. Never follow the path.
            let workspace = trellis_local::storage::read_text(&dir.join(".project_root"), 4096)
                .ok()
                .or_else(|| index.get(project.file_name().to_str()?).cloned())
                .map(|s| s.trim().to_owned())
                .filter(|s| {
                    s.len() <= 4096
                        && Path::new(s).is_absolute()
                        && !s.chars().any(char::is_control)
                })
                .unwrap_or_default();
            let Ok(entries) = fs::read_dir(chats) else {
                continue;
            };
            for entry in entries.take(1024).flatten() {
                let path = entry.path();
                if !path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("session-"))
                    || !matches!(
                        path.extension().and_then(|v| v.to_str()),
                        Some("json" | "jsonl")
                    )
                    || !regular_path(&path, false)
                {
                    continue;
                }
                let Ok(at) = entry.metadata().and_then(|m| m.modified()) else {
                    continue;
                };
                files.push((at, path, workspace.clone()));
                if files.len() >= 4096 {
                    break;
                }
            }
            if files.len() >= 4096 {
                break;
            }
        }
    }
    files.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut budget = 64 * MIB;
    let mut seen = HashSet::new();
    let (mut sessions, mut tasks) = (vec![], vec![]);
    for (mtime, path, workspace) in files.into_iter().take(128) {
        if budget == 0 {
            break;
        }
        let jsonl = path.extension().is_some_and(|v| v == "jsonl");
        let Some((session, mut rows)) =
            crate::file_cache::read(&path, "gemini-session", (&workspace, jsonl), || {
                let bytes = sample(&path, jsonl, &mut budget)?;
                Some(History::parse(&bytes, jsonl)?.finish(workspace.clone(), mtime.into()))
            })
        else {
            continue;
        };
        if seen.insert(session.id.clone()) {
            sessions.push(session);
            tasks.append(&mut rows);
        }
    }
    Ok((sessions, tasks))
}

fn sample(path: &Path, jsonl: bool, budget: &mut u64) -> Option<Vec<u8>> {
    const LIMIT: u64 = 16 * MIB;
    const HEADER: u64 = 32 * 1024;
    let mut file = trellis_local::storage::open_regular(path).ok()?;
    let size = file.metadata().ok()?.len();
    let mut bytes = Vec::new();
    let cap = size.min(LIMIT);
    if cap == 0 || cap > *budget || (size > LIMIT && !jsonl) {
        return None;
    }
    *budget -= cap;
    if size > LIMIT {
        // Keep the header for the UUID and project metadata, then skip the
        // partial first event at the start of the tail.
        (&mut file).take(HEADER).read_to_end(&mut bytes).ok()?;
        bytes.truncate(bytes.iter().position(|b| *b == b'\n')? + 1);
        bytes.extend(crate::codex::tail(&mut file, LIMIT - HEADER).ok()?);
    } else {
        file.take(size).read_to_end(&mut bytes).ok()?;
    }
    Some(bytes)
}

// Keep opaque content borrowed, so large tool results and model responses
// are never expanded into strings or considered as user tasks.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Record<'a> {
    session_id: Option<&'a str>,
    kind: Option<&'a str>,
    subagent_metadata: Option<serde::de::IgnoredAny>,
    summary: Option<String>,
    #[serde(default, deserialize_with = "crate::source_time::optional")]
    start_time: Option<DateTime<Utc>>,
    #[serde(default, deserialize_with = "crate::source_time::optional")]
    last_updated: Option<DateTime<Utc>>,
    #[serde(borrow)]
    messages: Option<Vec<&'a RawValue>>,
    #[serde(rename = "$set", borrow)]
    set: Option<&'a RawValue>,
    #[serde(rename = "$rewindTo")]
    rewind: Option<&'a str>,
    #[serde(rename = "$patch", borrow)]
    patch: Option<&'a RawValue>,
    id: Option<&'a str>,
    #[serde(rename = "type")]
    role: Option<&'a str>,
    #[serde(default, deserialize_with = "crate::source_time::optional")]
    timestamp: Option<DateTime<Utc>>,
    #[serde(borrow)]
    content: Option<&'a RawValue>,
    #[serde(borrow)]
    display_content: Option<&'a RawValue>,
    #[serde(borrow)]
    tool_calls: Option<&'a RawValue>,
}

#[derive(Default)]
struct History<'a> {
    id: &'a str,
    summary: Option<String>,
    at: Option<DateTime<Utc>>,
    rows: Vec<Record<'a>>,
    positions: HashMap<&'a str, usize>,
}

impl<'a> History<'a> {
    fn parse(bytes: &'a [u8], jsonl: bool) -> Option<Self> {
        let mut chat = Self::default();
        if jsonl {
            for line in bytes.split(|b| *b == b'\n') {
                // A partially written last event must not erase earlier turns.
                if let Ok(row) = trellis_local::storage::decode_json(line) {
                    chat.apply(row)?;
                }
            }
        } else {
            chat.apply(trellis_local::storage::decode_json(bytes).ok()?)?;
        }
        (chat.id.len() == 36
            && uuid::Uuid::try_parse(chat.id).is_ok()
            && chat
                .rows
                .iter()
                .any(|r| r.role == Some("user") && user_text(r, None).is_some()))
        .then_some(chat)
    }

    fn apply(&mut self, mut row: Record<'a>) -> Option<()> {
        if let Some(to) = row.rewind {
            // Gemini drops the target too. An unknown target clears history.
            let n = self.positions.get(to).copied().unwrap_or(0);
            self.rows.truncate(n);
            self.positions.retain(|_, i| *i < n);
            return Some(());
        }
        if let Some(raw) = row.patch {
            self.patch(raw);
            return Some(());
        }
        if let Some(raw) = row.set {
            row = serde_json::from_str(raw.get()).ok()?;
        }
        if row.kind.is_some_and(|k| k != "main") || row.subagent_metadata.is_some() {
            return None;
        }
        if let Some(id) = row.session_id {
            self.id = id;
        }
        if let Some(title) = row.summary.take() {
            self.summary = label(&title);
        }
        self.at = self.at.max(row.last_updated.or(row.start_time));
        if let Some(messages) = row.messages.take() {
            self.rows.clear();
            self.positions.clear();
            for raw in messages {
                if let Ok(msg) = serde_json::from_str(raw.get()) {
                    self.push(msg)?;
                }
            }
        } else if row.role.is_some() {
            self.push(row)?;
        }
        Some(())
    }

    fn push(&mut self, row: Record<'a>) -> Option<()> {
        if let Some(id) = row.id {
            if let Some(i) = self.positions.get(id) {
                self.rows[*i] = row;
                return Some(());
            }
            self.positions.insert(id, self.rows.len());
        }
        if self.rows.len() >= 8192 {
            return None;
        }
        self.rows.push(row);
        Some(())
    }

    fn patch(&mut self, raw: &'a RawValue) {
        #[derive(Deserialize, Default)]
        #[serde(default, rename_all = "camelCase")]
        struct Patch<'a> {
            #[serde(borrow)]
            updates: Vec<Record<'a>>,
            remove_ids: HashSet<&'a str>,
            order_ids: Vec<&'a str>,
        }
        let Ok(mut patch) = serde_json::from_str::<Patch>(raw.get()) else {
            return;
        };
        if let Ok(single) = serde_json::from_str::<Record>(raw.get()) {
            patch.updates.insert(0, single);
        }
        for update in patch.updates {
            let Some(id) = update.id else { continue };
            if let Some(&i) = self.positions.get(id) {
                let old = &mut self.rows[i];
                if update.content.is_some() {
                    old.content = update.content;
                    old.display_content = None;
                }
            }
        }
        if patch.remove_ids.is_empty() && patch.order_ids.is_empty() {
            return;
        }
        if !patch.remove_ids.is_empty() {
            self.rows
                .retain(|r| !r.id.is_some_and(|id| patch.remove_ids.contains(id)));
        }
        if !patch.order_ids.is_empty() {
            let ranks: HashMap<_, _> = patch
                .order_ids
                .into_iter()
                .enumerate()
                .map(|(i, k)| (k, i))
                .collect();
            self.rows
                .sort_by_key(|r| r.id.and_then(|id| ranks.get(id).copied()));
        }
        self.positions = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| Some((r.id?, i)))
            .collect();
    }

    fn finish(self, workspace: String, mtime: DateTime<Utc>) -> (Session, Vec<Extracted>) {
        let stamp = |at: DateTime<Utc>| at.to_rfc3339_opts(SecondsFormat::Millis, true);
        let updated = self
            .rows
            .iter()
            .filter_map(|r| r.timestamp)
            .max()
            .max(self.at)
            .unwrap_or(mtime);
        let mut title = self.summary;
        let mut requests = HashMap::new();
        let mut plan = None;
        let mut hints = crate::sources::SessionHints::default();
        for (i, row) in self.rows.iter().enumerate() {
            let at = stamp(row.timestamp.unwrap_or(updated));
            match row.role {
                Some("user") => {
                    // Observe only the final, post-patch / post-rewind history.
                    let scope = (row.session_id.is_none_or(|id| id == self.id)
                        && row.kind.is_none_or(|kind| kind == "main")
                        && row.subagent_metadata.is_none()
                        && row.tool_calls.is_none_or(|c| c.get() == "[]"))
                    .then_some(&mut hints);
                    let Some(text) = user_text(row, scope) else {
                        continue;
                    };
                    if title.is_none() {
                        title = label(&text);
                    }
                    for name in request_titles(&text) {
                        requests.insert(name, (i as u64 + 1, at.clone()));
                    }
                }
                Some("gemini") => {
                    if let Some(items) = row.tool_calls.and_then(todos) {
                        plan = Some((items, at));
                    }
                }
                _ => {}
            }
        }
        let session = Session {
            agent: ID.into(),
            id: self.id.into(),
            title: title.unwrap_or_else(|| format!("Gemini CLI 会话 · {}", &self.id[..8])),
            workspace,
            state: "unknown".into(),
            detail: "本地会话记录 · 未提供实时执行状态".into(),
            messages: Some(self.rows.len() as u64),
            hints,
            updated_at: stamp(updated),
        };
        let mut tasks = vec![];
        let mut add = |title: String, status: &str, blocked: bool, order: u64, at: String| {
            tasks.push(Extracted {
                agent: ID.into(),
                session: self.id.into(),
                key: format!("task-{:016x}", crate::identity::text(&title)),
                title,
                status: status.into(),
                blocked,
                topic_order: order,
                updated_at: at,
                source: if status.is_empty() {
                    "用户请求"
                } else {
                    "会话待办"
                }
                .into(),
            });
        };
        // write_todos is a complete replacement, not an incremental update.
        if let Some((items, at)) = plan {
            for item in items {
                let (status, blocked) = match item.status.as_str() {
                    "blocked" => ("todo", true),
                    value => {
                        let Some(status) = crate::extract::checklist_status(value) else {
                            continue;
                        };
                        (status, false)
                    }
                };
                let order = requests.remove(&item.description).map_or(0, |v| v.0);
                add(item.description, status, blocked, order, at.clone());
            }
        }
        let mut requests: Vec<_> = requests.into_iter().collect();
        requests.sort_unstable_by(|(a, (i, _)), (b, (j, _))| j.cmp(i).then_with(|| a.cmp(b)));
        for (name, (order, at)) in requests.into_iter().take(64) {
            add(name, "", false, order, at);
        }
        (session, tasks)
    }
}

fn user_text(
    row: &Record<'_>,
    mut scope: Option<&mut crate::sources::SessionHints>,
) -> Option<String> {
    let raw = row.display_content.or(row.content)?.get();
    if raw.len() > 32 * 1024 {
        return None;
    }
    let content: Value = serde_json::from_str(raw).ok()?;
    let parts = content
        .as_array()
        .map_or_else(|| std::slice::from_ref(&content), Vec::as_slice);
    let mut text = String::new();
    for part in parts {
        if part.get("functionResponse").is_some()
            || part.get("functionCall").is_some()
            || part.get("thought").is_some()
            || part.get("thoughtSignature").is_some()
        {
            return None;
        }
        if part.get("type").is_some_and(|kind| kind != "text")
            || part.get("codeExecutionResult").is_some()
            || part.get("executableCode").is_some()
        {
            scope = None;
        }
        if let Some(s) = part.as_str().or_else(|| part.get("text")?.as_str()) {
            text.push_str(s);
        } else {
            scope = None;
        }
    }
    let text = text.trim();
    if text.len() > 4096 || text.starts_with('?') {
        return None;
    }
    if let Some(scope) = scope {
        scope.scope.observe(text);
        scope
            .outline
            .see_at(text, row.timestamp.map_or(0, |t| t.timestamp_millis()));
    }
    ordinary_request(text).then(|| text.to_owned())
}

#[derive(Deserialize)]
struct Todo {
    description: String,
    status: String,
}

fn todos(raw: &RawValue) -> Option<Vec<Todo>> {
    #[derive(Deserialize)]
    struct Call<'a> {
        name: &'a str,
        status: &'a str,
        #[serde(borrow)]
        args: &'a RawValue,
    }
    #[derive(Deserialize)]
    struct Args {
        todos: Vec<Todo>,
    }
    let calls: Vec<&RawValue> = serde_json::from_str(raw.get()).ok()?;
    for data in calls.into_iter().rev() {
        let Ok(call) = serde_json::from_str::<Call>(data.get()) else {
            continue;
        };
        if call.name != "write_todos"
            || call.status != "success"
            || call.args.get().len() > 128 * 1024
        {
            continue;
        }
        let args: Args = serde_json::from_str(call.args.get()).ok()?;
        return Some(
            args.todos
                .into_iter()
                .filter(|t| {
                    t.description.chars().count() <= 160 && ordinary_request(&t.description)
                })
                .take(100)
                .collect(),
        );
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SID: &str = "12345678-1234-4abc-bcde-123456789012";

    fn header() -> Value {
        json!({"sessionId": SID, "projectHash":"abc", "kind":"main", "startTime":"2026-01-01T00:00:00Z"})
    }

    fn user(id: &str, text: &str) -> Value {
        json!({"id":id, "type":"user", "content":[{"text":text}]})
    }

    fn lines(rows: Vec<Value>) -> String {
        rows.into_iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn scan_lines(rows: Vec<Value>) -> (Session, Vec<Extracted>) {
        let raw = lines(rows);
        History::parse(raw.as_bytes(), true)
            .unwrap()
            .finish(String::new(), Utc::now())
    }

    #[test]
    fn only_remaining_user_turns_can_change_project_scope() {
        let (s, _) = scan_lines(vec![
            header(),
            user("1", "核对交付清单"),
            user("2", r"项目目录：D:\Clients\Lily"),
            json!({"type":"gemini","content":"项目目录：D:/Clients/Other"}),
            json!({"type":"user","content":[{"functionResponse":{}},{"text":"项目目录：D:/Clients/Other"}]}),
            user("3", "项目目录：D:/Clients/Other"),
            json!({"$rewindTo":"3"}),
        ]);
        assert_eq!(
            s.hints.scope,
            crate::project_scope::Scope::Directory(crate::identity::hint(&[
                "folder",
                "d:/clients/lily"
            ]))
        );
    }

    #[test]
    fn distinct_requests_and_explicit_todos_keep_their_own_state() {
        let request = user("1", "请帮我核对采购清单");
        let (_, first) = scan_lines(vec![header(), request.clone()]);
        let (s, tasks) = scan_lines(vec![
            header(),
            request,
            user("2", "接下来帮我部署公司主页"),
            json!({"id":"3","type":"gemini","timestamp":"2026-01-01T01:00:00Z",
            "content":"请制作无关年度报表","thoughts":[{"text":"不可见"}],
            "toolCalls":[
                {"name":"write_todos","status":"success","args":{"todos":[
                    {"description":"核对采购清单","status":"completed"},
                    {"description":"检查部署状态","status":"blocked"},
                    {"description":"password=隐藏","status":"pending"}
                ]}},
                {"name":"write_todos","status":"error","args":{"todos":[]}}
            ]}),
            user("4", "请继续"),
            json!({"$set":{"summary":"采购讨论"}}),
        ]);
        assert_eq!(s.id, SID);
        assert_eq!(s.agent, ID);
        assert_eq!(s.title, "采购讨论");
        assert_eq!(s.state, "unknown");
        assert_eq!(s.updated_at, "2026-01-01T01:00:00.000Z");
        assert_eq!(tasks.len(), 3);
        assert_eq!(tasks[0].key, first[0].key);
        assert_eq!(tasks[0].status, "done");
        assert!(tasks[1].blocked);
        assert_eq!(tasks[2].title, "部署公司主页");
        assert_eq!(tasks[2].status, "");
        assert!(tasks[2].topic_order > tasks[0].topic_order);
    }

    #[test]
    fn checkpoint_patches_rewind_and_incomplete_last_line() {
        let mut raw = lines(vec![
            header(),
            user("old", "起草早期合同"),
            json!({"$set":{"messages":[user("a","制作六月报表"),user("b","起草销售合同"),
                user("c","设计活动海报"),user("d","检查网站部署")]}}),
            json!({"$patch":{"updates":[{"id":"a","content":"制作七月报表"}],
                              "removeIds":["b"],"orderIds":["d","c"]}}),
            json!({"$rewindTo":"c"}),
            json!({"$patch":{"id":"d","content":[{"text":"检查新网站部署"}]}}),
        ]);
        raw.push_str("\n{\"type\":\"user\",");
        let (s, tasks) = History::parse(raw.as_bytes(), true)
            .unwrap()
            .finish(String::new(), Utc::now());
        assert_eq!(s.messages, Some(2));
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].title, "检查新网站部署");
        assert_eq!(tasks[1].title, "制作七月报表");
    }

    #[test]
    fn commands_context_tools_subagents_and_private_text_are_excluded() {
        let mut legacy = header();
        legacy["messages"] = json!([
            user("sys", "<session_context>写一篇新闻稿"),
            user("hook", "<hook_context>撰写汇报材料"),
            user("cmd", "/resume 起草工作总结"),
            user("private", "撰写季度报告，密码是示例"),
            json!({"type":"user","content":[{"functionResponse":{"name":"read_file"}},{"text":"生成会议纪要"}]}),
            json!({"type":"user","content":[{"thought":true,"text":"编制工资报表"}]}),
            json!({"type":"user","content":"制作内部测试报告","displayContent":"请帮我整理客户资料"}),
        ]);
        let parse = |data: &Value| {
            History::parse(&serde_json::to_vec(data).unwrap(), false)
                .map(|c| c.finish(String::new(), Utc::now()))
        };
        let (s, tasks) = parse(&legacy).unwrap();
        assert_eq!(s.title, "请帮我整理客户资料");
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].title, "整理客户资料");
        legacy["kind"] = json!("subagent");
        assert!(parse(&legacy).is_none());
        legacy["kind"] = json!("main");
        legacy["sessionId"] = json!("bad id");
        assert!(parse(&legacy).is_none());
    }

    #[test]
    fn native_files_and_registry_are_read_only_and_deduplicated() {
        let root = std::env::temp_dir().join(format!("trellis-gemini-{}", uuid::Uuid::new_v4()));
        let roots = std::slice::from_ref(&root);
        assert!(scan_roots(roots).unwrap().0.is_empty());
        let project = root.join("tmp/example");
        let chats = project.join("chats");
        fs::create_dir_all(&chats).unwrap();
        let project_path = root.join("unopened-workspace");
        let index = json!({"projects":{(project_path.to_string_lossy()):"example"}});
        fs::write(root.join("projects.json"), index.to_string()).unwrap();
        let mut legacy = header();
        legacy["messages"] = json!([user("1", "制作项目周报")]);
        let original = serde_json::to_vec_pretty(&legacy).unwrap();
        let path = chats.join("session-old.json");
        fs::write(&path, &original).unwrap();
        let (sessions, tasks) = scan_roots(roots).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].workspace, project_path.to_string_lossy());
        assert_eq!(tasks.len(), 1);
        fs::write(
            project.join(".project_root"),
            root.to_string_lossy().as_bytes(),
        )
        .unwrap();
        fs::write(
            chats.join("session-copy.jsonl"),
            lines(vec![header(), user("1", "制作项目周报")]),
        )
        .unwrap();
        legacy["sessionId"] = json!(uuid::Uuid::new_v4());
        fs::write(chats.join("checkpoint-user.json"), legacy.to_string()).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                chats.join("checkpoint-user.json"),
                chats.join("session-link.json"),
            )
            .unwrap();
        }
        let (sessions, tasks) = scan_roots(roots).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].workspace, root.to_string_lossy());
        assert_eq!(tasks.len(), 1);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(!project_path.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn large_jsonl_samples_the_header_and_latest_whole_events_within_budget() {
        use std::io::{Seek, SeekFrom, Write};
        let path =
            std::env::temp_dir().join(format!("trellis-gemini-{}.jsonl", uuid::Uuid::new_v4()));
        let mut file = fs::File::create_new(&path).unwrap();
        writeln!(file, "{}", header()).unwrap();
        file.seek(SeekFrom::Start(17 * MIB)).unwrap();
        writeln!(file, "\n{}", user("new", "再次核对采购清单")).unwrap();
        drop(file);
        let mut budget = 16 * MIB;
        assert!(sample(&path, false, &mut budget).is_none());
        let bytes = sample(&path, true, &mut budget).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(budget, 0);
        let chat = History::parse(&bytes, true).unwrap();
        assert_eq!(chat.id, SID);
        assert_eq!(chat.rows[0].id, Some("new"));
    }
}
