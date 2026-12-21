//! Doubao Work standalone and the desktop Doubao work mode share the local
//! agent_mode workspace. No browser stores, cloud calls or ordinary chat data.
use crate::{
    cli::{directory, read_doc},
    extract::{request_titles, safe_text},
    myagents::regular_path,
    Extracted, Session,
};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::{value::RawValue, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    env, fs,
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

const ID: &str = "doubao";
const MIB: u64 = 1024 * 1024;
const STORE: &str = "agent_mode/workspace/.sessions";

fn timestamp(at: SystemTime) -> String {
    DateTime::<Utc>::from(at).to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn valid_session(id: &str) -> bool {
    (!id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_digit()))
        || (id.len() == 36 && uuid::Uuid::try_parse(id).is_ok())
}

fn valid_agent(name: &str) -> bool {
    // s_* helpers run independent prompts for the same parent session.
    (name == "main" || name.starts_with("m_"))
        && (3..=80).contains(&name.len())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn profile_roots(base: &Path, config: &str, roots: &mut Vec<PathBuf>) {
    if !directory(base) {
        return;
    }
    let mut profiles = vec![base.join("Default"), base.to_path_buf()];
    // A named profile need not have a numeric Chromium suffix. Probe only
    // this exact workspace under real, immediate children of the app root.
    if let Ok(entries) = fs::read_dir(base) {
        profiles.extend(entries.take(128).flatten().filter_map(|e| {
            let name = e.file_name();
            let name = name.to_str()?;
            (!name.starts_with('.')
                && name != "Default"
                && name != "User Data"
                && e.file_type().ok()?.is_dir())
            .then(|| e.path())
        }));
    }
    for profile in profiles {
        let p = profile.join(config).join(STORE);
        if directory(&p) {
            roots.push(p);
        }
    }
}

pub(crate) fn custom_roots(p: PathBuf) -> Vec<PathBuf> {
    if !directory(&p) {
        return vec![];
    }
    if p.file_name().is_some_and(|v| v == ".sessions") {
        return vec![p];
    }
    let mut roots: Vec<_> = [
        p.join(".sessions"),
        p.join(STORE),
        p.join("workspace/.sessions"),
    ]
    .into_iter()
    .filter(|p| directory(p))
    .collect();
    if roots.is_empty() {
        for config in [".doubaowork", ".doubao"] {
            profile_roots(&p.join("User Data"), config, &mut roots);
            profile_roots(&p, config, &mut roots);
        }
    }
    roots
}

fn application_roots(parent: &Path) -> Vec<PathBuf> {
    let mut roots = vec![];
    for (app, config) in [
        ("DoubaoWork", ".doubaowork"),
        ("Doubao Work", ".doubaowork"),
        ("Doubao", ".doubao"),
        ("豆包工作", ".doubaowork"),
        ("豆包", ".doubao"),
    ] {
        let base = parent.join(app);
        profile_roots(&base, config, &mut roots);
        profile_roots(&base.join("User Data"), config, &mut roots);
    }
    roots
}

fn discover() -> Result<Vec<PathBuf>> {
    let custom = crate::client_dirs::selected(ID).or_else(|| {
        env::var_os("TRELLIS_DOUBAO_HOME")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
    });
    if let Some(custom) = custom {
        let root = trellis_local::client_paths::expand_home(&custom)?;
        ensure!(
            trellis_local::storage::directory(&root)?,
            "豆包工作目录不可用，请重新选择"
        );
        let result = custom_roots(root);
        ensure!(!result.is_empty(), "未找到 .sessions，请核对豆包工作目录");
        return Ok(result);
    }
    let mut roots = vec![];
    if cfg!(windows) {
        for key in ["LOCALAPPDATA", "APPDATA"] {
            if let Some(base) = env::var_os(key)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
            {
                roots.extend(application_roots(&base));
            }
        }
    } else if let Some(home) = env::home_dir() {
        roots.extend(application_roots(&home.join("Library/Application Support")));
    }
    roots.sort();
    roots.dedup();
    Ok(roots)
}
pub(crate) fn roots() -> Vec<PathBuf> {
    discover().unwrap_or_default()
}

struct Record {
    id: String,
    path: PathBuf,
    systems: Vec<(String, PathBuf)>,
    modified: SystemTime,
}

fn modified(path: &Path) -> Option<SystemTime> {
    regular_path(path, false).then(|| fs::metadata(path).ok()?.modified().ok())?
}

fn record(path: PathBuf) -> Option<Record> {
    let id = path.file_name()?.to_str()?;
    if !valid_session(id) || !regular_path(&path, true) {
        return None;
    }
    let agents = path.join("agents");
    let mut systems = vec![];
    let mut latest = modified(&path.join("board.md"));
    if regular_path(&agents, true) {
        for e in fs::read_dir(&agents)
            .into_iter()
            .flatten()
            .take(128)
            .flatten()
        {
            let agent = e.file_name().to_string_lossy().into_owned();
            if !valid_agent(&agent) || !regular_path(&e.path(), true) {
                continue;
            }
            let system = e.path().join("system");
            if !regular_path(&system, true) {
                continue;
            }
            let t = modified(&system.join("trajectory.jsonl"))
                .max(modified(&system.join("assignment.md")));
            if let Some(at) = t {
                latest = latest.max(t);
                systems.push((at, agent, system));
            }
        }
    }
    systems.sort_unstable();
    let n = systems.len().saturating_sub(8);
    Some(Record {
        id: id.to_owned(),
        path,
        systems: systems
            .into_iter()
            .skip(n)
            .map(|(_, name, path)| (name, path))
            .collect(),
        modified: latest?,
    })
}

fn records(roots: &[PathBuf], wanted: Option<&str>) -> Vec<Record> {
    let mut sessions = Vec::new();
    for root in roots {
        if let Some(id) = wanted {
            if valid_session(id) {
                sessions.extend(record(root.join(id)));
            }
        } else if let Ok(entries) = fs::read_dir(root) {
            sessions.extend(
                entries
                    .take(1024)
                    .flatten()
                    .filter_map(|e| record(e.path()))
                    .take(1024_usize.saturating_sub(sessions.len())),
            );
        }
    }
    sessions.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.id.cmp(&b.id)));
    // Profiles can contain a second copy during the standalone migration.
    let mut seen = HashSet::new();
    sessions.retain(|r| seen.insert(r.id.clone()));
    sessions.truncate(128);
    sessions
}

fn find(id: &str) -> Option<Record> {
    if !valid_session(id) {
        return None;
    }
    records(&roots(), Some(id)).into_iter().next()
}

pub fn standalone(id: &str) -> bool {
    find(id).is_some_and(|r| {
        r.path.ancestors().any(|p| {
            p.file_name().is_some_and(|s| {
                s == ".doubaowork" || s == "DoubaoWork" || s == "Doubao Work" || s == "豆包工作"
            })
        })
    })
}

pub fn memory() -> Vec<Value> {
    memories(records(&roots(), None))
}

fn memories(records: Vec<Record>) -> Vec<Value> {
    records
        .into_iter()
        .filter_map(|r| {
            let folder = r.path.join("memory");
            if !regular_path(&folder, true) {
                return None;
            }
            let mut doc = read_doc(ID, &folder.join("MEMORY.md"), "会话记忆")?;
            doc["session"] = Value::String(r.id);
            Some(doc)
        })
        .take(64)
        .collect()
}

fn small(path: &Path) -> Option<String> {
    trellis_local::storage::read_text(path, 256 * 1024).ok()
}

// The first user turn can exist ONLY in assignment.md. Ignore the role and
// tool metadata above the first section; do not index an entire Markdown file.
fn assignments(text: &str) -> Vec<(String, String)> {
    let mut result = vec![];
    let mut at = None;
    let mut start = 0;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let heading = line
            .trim()
            .trim_start_matches('\u{feff}')
            .strip_prefix("## [");
        if let Some(heading) = heading {
            if let Some(stamp) = at.take() {
                let body = text[start..offset].trim();
                if !body.is_empty() {
                    result.push((stamp, body.to_owned()));
                }
            }
            at = heading.split_once(']').and_then(|(date, label)| {
                if label.trim() != "需求" {
                    return None;
                }
                let at = DateTime::parse_from_rfc3339(date).ok()?.to_utc();
                Some(at.to_rfc3339_opts(SecondsFormat::Millis, true))
            });
            start = offset + line.len();
        }
        offset += line.len();
    }
    if let Some(stamp) = at {
        let body = text[start..].trim();
        if !body.is_empty() {
            result.push((stamp, body.to_owned()));
        }
    }
    result
}

#[derive(Default)]
struct View {
    requests: Vec<(String, String)>,
    scope: crate::project_scope::Scope,
    evidence: crate::project_scope::Evidence,
    tasks: BTreeMap<String, Todo>,
    paths: Vec<String>,
    // The board may list planned outputs. Only tool receipts inform grouping.
    confirmed_paths: Vec<String>,
    snippets: VecDeque<(bool, String)>,
    messages: u64,
}

struct Todo {
    title: String,
    status: &'static str,
    blocked: bool,
}

fn status(s: &str) -> Option<(&'static str, bool)> {
    match s {
        "todo" | "待办" | "未开始" | "待处理" => Some(("todo", false)),
        "blocked" | "阻塞" | "已阻塞" => Some(("todo", true)),
        "running" | "进行中" | "执行中" => Some(("doing", false)),
        "done" | "已完成" | "完成" => Some(("done", false)),
        "review" | "待审核" => Some(("review", false)),
        other => crate::extract::checklist_status(other).map(|status| (status, false)),
    }
}

fn short(text: &str) -> Option<String> {
    if text.len() > 4096 {
        return None;
    }
    crate::extract::request_label(text)
}

fn local_path(s: &str) -> bool {
    let path = Path::new(s);
    s.len() <= 2048
        && safe_text(s)
        && !s.chars().any(char::is_control)
        && !s.starts_with("//")
        && !s.starts_with("\\\\")
        && !path.components().any(|c| c == Component::ParentDir)
        && (path.is_absolute() || s.starts_with("file:///"))
}

impl View {
    fn path(&mut self, s: &str, confirmed: bool) {
        let s = s.trim();
        if !local_path(s) {
            return;
        }
        if self.paths.len() < 128 && !self.paths.iter().any(|old| old == s) {
            self.paths.push(s.to_string());
        }
        if confirmed
            && self.confirmed_paths.len() < 128
            && !self.confirmed_paths.iter().any(|old| old == s)
        {
            self.confirmed_paths.push(s.to_string());
        }
    }

    fn message(&mut self, user: bool, s: &str) {
        self.messages += 1;
        if s.len() <= 32768 && !s.trim().is_empty() && safe_text(s) {
            if self.snippets.len() >= 8 {
                self.snippets.pop_front();
            }
            self.snippets.push_back((user, s.trim().to_string()));
        }
    }

    fn board(&mut self, s: &str) {
        let columns = |line: &str| {
            line.trim()
                .trim_matches('|')
                .split('|')
                .map(|v| v.trim().to_string())
                .collect::<Vec<_>>()
        };
        let mut lines = s.lines().filter(|line| line.trim_start().starts_with('|'));
        let Some(header) = lines.next().map(columns) else {
            return;
        };
        if header.len() != 8
            || header[0] != "任务ID"
            || header[1] != "Organizer 标题"
            || header[4] != "状态"
            || header[6] != "产物路径"
        {
            return;
        }
        for line in lines.take(128) {
            let c = columns(line);
            if c.len() != header.len()
                || !(1..=64).contains(&c[0].len())
                || !c[0]
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                continue;
            }
            let Some((status, blocked)) = status(&c[4]) else {
                continue;
            };
            let Some(title) = short(&c[1]) else { continue };
            self.tasks.insert(
                format!("board-{}", c[0]),
                Todo {
                    title,
                    status,
                    blocked,
                },
            );
            self.path(c[6].trim_matches('\x60'), false);
        }
    }
}

// Only parse the protocol envelope and selected tool arguments. In
// particular, shell output, screenshots and Write.content never become titles.
#[derive(Deserialize)]
struct Row<'a> {
    role: &'a str,
    #[serde(default, deserialize_with = "crate::source_time::millis")]
    timestamp: Option<i64>,
    #[serde(borrow)]
    content: Option<&'a RawValue>,
    #[serde(borrow)]
    tool_calls: Option<&'a RawValue>,
    tool_call_id: Option<&'a str>,
    #[serde(borrow, alias = "isError")]
    is_error: Option<&'a RawValue>,
    #[serde(borrow)]
    error: Option<&'a RawValue>,
    #[serde(borrow)]
    success: Option<&'a RawValue>,
}
#[derive(Deserialize)]
struct Call<'a> {
    id: &'a str,
    #[serde(borrow)]
    function: Function<'a>,
}
#[derive(Deserialize)]
struct Function<'a> {
    name: &'a str,
    #[serde(borrow)]
    arguments: &'a RawValue,
}
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Args {
    subject: Option<String>,
    task_id: Value,
    status: Option<String>,
    #[serde(rename = "file_path")]
    path: Option<String>,
    artifacts: Vec<Artifact>,
}
#[derive(Deserialize)]
struct Artifact {
    source: String,
}

fn parse_args(raw: &RawValue) -> Option<Args> {
    let s = raw.get();
    if s.starts_with('"') {
        serde_json::from_str(&serde_json::from_str::<String>(s).ok()?).ok()
    } else {
        serde_json::from_str(s).ok()
    }
}

fn plain(raw: &RawValue) -> Option<String> {
    let s = raw.get();
    if s.len() > 32768 {
        return None;
    }
    if s.starts_with('"') {
        return serde_json::from_str(s).ok();
    }
    // A multimodal payload can contain hidden/tool blocks mixed with text.
    // Only public, purely textual turns qualify for handoff or task guessing.
    let parts: Vec<Value> = serde_json::from_str(s).ok()?;
    let mut pieces = Vec::new();
    for part in &parts {
        if part["type"] != "text" {
            return None;
        }
        pieces.push(part["text"].as_str()?);
    }
    Some(pieces.join("\n"))
}

// A numbered text response can exceed the snippet budget. Check the
// protocol prefix on the borrowed JSON without decoding or keeping the file.
fn confirmed_read(arguments: &RawValue, response: &RawValue) -> Option<String> {
    let path = parse_args(arguments)?.path.filter(|p| local_path(p))?;
    let encoded = response.get().strip_prefix('"')?;
    if let Some((number, _)) = encoded.trim_start().split_once("\\t") {
        if number.parse::<u32>().is_ok_and(|n| n > 0) {
            return Some(path);
        }
    }
    (encoded.starts_with("Read media file ")
        && plain(response).is_some_and(|reply| {
            reply == format!("Read media file {path} (image). See the attachment in the multimodal content that follows.")
        })).then_some(path)
}

impl View {
    fn confirm(&mut self, agent: &str, name: &str, args: Args, reply: &str, failed: bool, at: i64) {
        let reply = reply.trim();
        match name {
            "TaskCreate" => {
                let Some((id, _)) = reply
                    .strip_prefix("Task #")
                    .and_then(|v| v.split_once(" created successfully"))
                else {
                    return;
                };
                if !valid_session(id) {
                    return;
                }
                let Some(title) = args.subject.as_deref().and_then(short) else {
                    return;
                };
                self.tasks.insert(
                    format!("{agent}-{id}"),
                    Todo {
                        title,
                        status: "todo",
                        blocked: false,
                    },
                );
            }
            "TaskUpdate" => {
                let id = match args.task_id {
                    Value::String(s) if valid_session(&s) => s,
                    Value::Number(n) if n.is_u64() => n.to_string(),
                    _ => return,
                };
                let Some(changes) = reply.strip_prefix(&format!("Updated task #{id} ")) else {
                    return;
                };
                let key = format!("{agent}-{id}");
                let fields = |name: &str| changes.split(',').any(|s| s.trim() == name);
                if fields("status") && args.status.as_deref() == Some("deleted") {
                    self.tasks.remove(&key);
                    return;
                }
                if let Some(item) = self.tasks.get_mut(&key) {
                    if fields("status") {
                        if let Some((s, b)) = args.status.as_deref().and_then(status) {
                            item.status = s;
                            item.blocked = b;
                        }
                    }
                    if fields("subject") {
                        if let Some(title) = args.subject.as_deref().and_then(short) {
                            item.title = title;
                        }
                    }
                }
            }
            "Write" | "Edit" => {
                if let Some(path) = args.path.filter(|p| {
                    reply.contains(p)
                        && (reply.starts_with("File created successfully")
                            || reply.contains("has been updated")
                            || reply.contains("has been edited"))
                }) {
                    if !failed && local_path(path.trim()) {
                        self.evidence.writes += 1;
                        self.evidence.trace.file(path.trim(), true, at, None);
                    }
                    self.path(&path, !failed);
                }
            }
            "present_files"
                if !reply.to_ascii_lowercase().contains("error") && !reply.contains("失败") =>
            {
                let confirmed = !failed
                    && (reply.eq_ignore_ascii_case("ok")
                        || reply.eq_ignore_ascii_case("success")
                        || reply.starts_with("Files presented successfully")
                        || reply.starts_with("File presented successfully"));
                for item in args.artifacts {
                    self.path(&item.source, confirmed);
                }
            }
            _ => (),
        }
    }

    fn trajectory(&mut self, agent: &str, bytes: &[u8], when: &str, assigned: &[(String, String)]) {
        let mut pending = HashMap::new();
        // Reads never consume the existing task and artifact confirmation budget.
        let mut reads = HashMap::new();
        // Subsequent trajectory user turns are usually mirrored in assignment.md.
        // Keep only unmatched later turns, so an old echoed request cannot take
        // over the current title or be counted as a new task.
        let mut reached_last = assigned.len() <= 1;
        for line in bytes.split(|b| *b == b'\n').take(32768) {
            if line.len() > 512 * 1024 {
                continue;
            }
            let Ok(row) = trellis_local::storage::decode_json::<Row>(line) else {
                continue;
            };
            // "when" is the file modification time used for display. A
            // trajectory without its own timestamp cannot establish order.
            let at = row.timestamp.unwrap_or_default();
            let content = || plain(row.content?);
            match row.role {
                "user" => {
                    if let Some(text) = content() {
                        if assigned.last().is_some_and(|(_, q)| q == text.trim()) {
                            reached_last = true;
                            continue;
                        }
                        if !reached_last {
                            continue;
                        }
                        self.message(true, &text);
                        if row.tool_call_id.is_none()
                            && row.tool_calls.is_none_or(|c| c.get() == "[]")
                            && !text.trim().is_empty()
                        {
                            self.evidence.users += 1;
                            self.evidence.trace.user(&text, at);
                            self.evidence.outline.see_at(&text, at);
                            if text.len() <= 4096 {
                                self.scope.observe(&text);
                            }
                        }
                        if text.len() <= 4096 {
                            self.requests.push((when.to_owned(), text));
                        }
                    }
                }
                "assistant" => {
                    let Some(raw) = row.tool_calls.filter(|c| c.get() != "[]") else {
                        if !reached_last {
                            continue;
                        }
                        if let Some(text) = content() {
                            self.message(false, &text);
                        }
                        continue;
                    };
                    let Ok(calls) = serde_json::from_str::<Vec<Call>>(raw.get()) else {
                        continue;
                    };
                    for call in calls.into_iter().take(128) {
                        let f = call.function;
                        if call.id.is_empty() || call.id.len() > 160 {
                            continue;
                        }
                        reads.remove(call.id);
                        if f.name == "Read" {
                            if reads.len() < 128 && !pending.contains_key(call.id) {
                                reads.insert(call.id, f.arguments);
                            }
                            continue;
                        }
                        if !matches!(
                            f.name,
                            "TaskCreate" | "TaskUpdate" | "Write" | "Edit" | "present_files"
                        ) || pending.len() >= 128
                        {
                            continue;
                        }
                        pending.insert(call.id, f);
                    }
                }
                "tool" => {
                    let Some(id) = row.tool_call_id else {
                        continue;
                    };
                    let failed = row.is_error.is_some_and(|e| e.get() != "false")
                        || row.error.is_some_and(|e| e.get() != "false")
                        || row.success.is_some_and(|ok| ok.get() != "true");
                    if let Some(args) = reads.remove(id) {
                        if let Some(path) = row
                            .content
                            .filter(|_| !failed)
                            .and_then(|c| confirmed_read(args, c))
                        {
                            self.evidence.reads += 1;
                            self.evidence.trace.file(&path, false, at, None);
                        }
                        continue;
                    }
                    let Some(f) = pending.remove(id) else {
                        continue;
                    };
                    if let (Some(reply), Some(args)) = (content(), parse_args(f.arguments)) {
                        self.confirm(agent, f.name, args, &reply, failed, at);
                    }
                }
                _ => (),
            }
        }
    }
}

fn sample(r: &Record, budget: &mut u64) -> View {
    let mut view = View::default();
    if let Some(board) = small(&r.path.join("board.md")) {
        view.board(&board);
    }
    for (agent, folder) in &r.systems {
        let assigned = small(&folder.join("assignment.md"))
            .map(|s| assignments(&s))
            .unwrap_or_default();
        // Only dated user requirements, never the assignment's system
        // preamble, board entries, output folders or job titles.
        view.evidence.users += assigned.len();
        for (stamp, body) in &assigned {
            let at = crate::source_time::parse(stamp).map_or(0, |t| t.timestamp_millis());
            view.evidence.trace.user(body, at);
            view.evidence.outline.see_at(body, at);
            if body.len() <= 4096 {
                view.scope.observe(body);
            }
        }
        if let Some((_, text)) = assigned.last() {
            view.snippets.clear();
            view.message(true, text);
        }
        let file = folder.join("trajectory.jsonl");
        let reader = (*budget > 0)
            .then(|| trellis_local::storage::open_regular(&file).ok())
            .flatten();
        if let Some(mut reader) = reader {
            let cap = (*budget).min(8 * MIB);
            if let Ok(data) = crate::codex::tail(&mut reader, cap) {
                *budget -= cap.min(reader.metadata().map_or(cap, |m| m.len()));
                let index = view.requests.len();
                view.trajectory(agent, &data, &timestamp(r.modified), &assigned);
                view.requests.splice(index..index, assigned);
                continue;
            }
        }
        view.requests.extend(assigned);
    }
    view
}

pub fn artifacts(id: &str) -> Vec<String> {
    review(id).1
}

pub(crate) fn review(id: &str) -> (Vec<(bool, String)>, Vec<String>) {
    find(id)
        .map(|r| {
            let view = sample(&r, &mut (8 * MIB));
            (view.snippets.into(), view.paths)
        })
        .unwrap_or_default()
}

pub(crate) fn lesson_messages(id: &str) -> Vec<(bool, String)> {
    let Some(record) = find(id) else {
        return vec![];
    };
    let mut rows = vec![];
    for (_, folder) in record.systems.iter().take(3) {
        let path = folder.join("trajectory.jsonl");
        let Ok(mut f) = trellis_local::storage::open_regular(&path) else {
            continue;
        };
        let Ok(bytes) = crate::codex::tail(&mut f, 2 * MIB) else {
            continue;
        };
        rows.push((true, String::new()));
        for line in bytes.split(|b| *b == b'\n').take(32768) {
            let Ok(row) = trellis_local::storage::decode_json::<Row>(line) else {
                rows.push((true, String::new()));
                continue;
            };
            let user = row.role == "user";
            if user || (row.role == "assistant" && row.tool_calls.is_none_or(|c| c.get() == "[]")) {
                rows.push((user, row.content.and_then(plain).unwrap_or_default()));
            }
        }
    }
    rows
}
pub fn snippets(id: &str) -> Vec<(bool, String)> {
    review(id).0
}

pub fn scan() -> Result<(Vec<Session>, Vec<Extracted>)> {
    let roots = discover()?;
    let data = scan_roots(&roots);
    if data.0.is_empty() {
        for root in &roots {
            let mut entries = fs::read_dir(root).context("无法读取豆包工作目录，请核对访问权限")?;
            if entries.any(|e| e.is_ok_and(|f| f.file_name().to_str().is_some_and(valid_session))) {
                anyhow::bail!("找到了豆包工作记录，暂时无法读取任务内容，请核对目录和权限")
            }
        }
    }
    Ok(data)
}

fn scan_roots(roots: &[PathBuf]) -> (Vec<Session>, Vec<Extracted>) {
    let mut sessions = Vec::new();
    let mut tasks = Vec::new();
    let mut budget = 64 * MIB;
    for r in records(roots, None) {
        let mut v = sample(&r, &mut budget);
        if r.systems.is_empty() && v.tasks.is_empty() {
            continue;
        }
        v.requests.sort_by(|a, b| a.0.cmp(&b.0));
        let updated = timestamp(r.modified);
        let title = v
            .requests
            .iter()
            .find_map(|(_, q)| short(q))
            .or_else(|| v.tasks.values().next().map(|v| v.title.clone()))
            .unwrap_or_else(|| format!("豆包工作 · {}", r.id));
        let (state, detail) = if v.tasks.values().any(|t| t.blocked) {
            ("waiting", "工作清单有阻塞项")
        } else if v.tasks.values().any(|t| t.status == "doing") {
            ("unknown", "工作清单有进行中事项 · 未提供实时状态")
        } else if !v.tasks.is_empty() && v.tasks.values().all(|t| t.status == "done") {
            ("unknown", "已记录的清单项均已完成")
        } else {
            ("unknown", "本地工作记录 · 未提供实时状态")
        };
        sessions.push(Session {
            agent: ID.into(),
            id: r.id.clone(),
            title,
            workspace: r.path.to_string_lossy().into_owned(),
            state: state.into(),
            detail: detail.into(),
            messages: Some(v.messages.max(v.requests.len() as u64)),
            hints: crate::sources::SessionHints {
                scope: v.scope,
                project_evidence: Some(v.evidence),
                output_counts: crate::project_scope::output_counts(&v.confirmed_paths),
                ..Default::default()
            },
            updated_at: updated.clone(),
        });
        for (key, item) in v.tasks.into_iter().take(128) {
            tasks.push(Extracted {
                agent: ID.into(),
                session: r.id.clone(),
                key: format!("todo-{key}"),
                title: item.title,
                status: item.status.into(),
                blocked: item.blocked,
                topic_order: 0,
                source: "工作清单".into(),
                updated_at: updated.clone(),
            });
        }
        let mut seen = HashSet::new();
        for (index, (stamp, text)) in v.requests.into_iter().enumerate().rev().take(128) {
            if text.len() > 4096 || seen.len() >= 64 {
                continue;
            }
            for title in request_titles(&text) {
                if !seen.insert(title.clone()) {
                    continue;
                }
                tasks.push(Extracted {
                    agent: ID.into(),
                    session: r.id.clone(),
                    key: format!("request-{:016x}", crate::identity::text(&title)),
                    title,
                    status: String::new(),
                    blocked: false,
                    topic_order: index as u64 + 1,
                    source: "用户请求".into(),
                    updated_at: stamp.clone(),
                });
            }
        }
    }
    (sessions, tasks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn action(id: &str, name: &str, args: Value, reply: &str) -> String {
        let call = json!({"role":"assistant","tool_calls":[{"id":id,"type":"function","function":{"name":name,"arguments":args.to_string()}}]});
        let output = json!({"role":"tool","tool_call_id":id,"content":reply});
        format!("{call}\n{output}\n")
    }

    #[test]
    fn profiles_and_main_task_history() {
        let temp = env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let path = temp
            .join("DoubaoWork/Default/.doubaowork")
            .join(STORE)
            .join("12345678900123456");
        let sys = path.join("agents/m_123/system");
        let helper = path.join("agents/s_child/system");
        fs::create_dir_all(&sys).unwrap();
        fs::create_dir_all(&helper).unwrap();
        fs::create_dir_all(path.join("memory")).unwrap();
        let file = path.join("memory/MEMORY.md");
        fs::write(&file, "# 交付约定\n每周一").unwrap();
        fs::write(path.join("memory/other.md"), "不应读取").unwrap();
        let text="# Assignment\n- Role: main\n## [2026-01-02T13:10:00Z] 需求\n帮我写一份月报\n## [2026-01-03T14:50:01.234567891Z] 需求\n整理客户回访表格\n## [2026-01-04T15:00:00Z] 需求\n继续\n";
        fs::write(sys.join("assignment.md"), text).unwrap();
        fs::write(helper.join("assignment.md"), text.replace("月报", "子任务")).unwrap();
        let create = action(
            "a",
            "TaskCreate",
            json!({"subject":"统计每日报销量"}),
            "Task #1 created successfully: 统计每日报销量",
        );
        let update = action(
            "b",
            "TaskUpdate",
            json!({"taskId":"1","status":"completed"}),
            "Updated task #1 description, status",
        );
        let history = format!(
            "{create}{update}{}\n{{",
            json!({"role":"assistant","content":"汇总表已生成。"})
        );
        fs::write(sys.join("trajectory.jsonl"), &history).unwrap();
        let root = temp.canonicalize().unwrap();
        let mut roots = vec![];
        profile_roots(&root.join("DoubaoWork"), ".doubaowork", &mut roots);
        assert_eq!(roots.len(), 1);
        let (sessions, tasks) = scan_roots(&roots);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].agent, "doubao");
        assert_eq!(sessions[0].title, "帮我写一份月报");
        let e = sessions[0].hints.project_evidence.as_ref().unwrap();
        assert_eq!((e.users, e.reads, e.writes), (3, 0, 0));
        assert_eq!(tasks.iter().filter(|t| t.topic_order > 0).count(), 2);
        let latest = tasks.iter().max_by_key(|t| t.topic_order).unwrap();
        assert!(latest.title.contains("回访"));
        assert_eq!(latest.updated_at, "2026-01-03T14:50:01.234Z");
        assert_eq!(
            tasks.iter().find(|t| t.status == "done").unwrap().title,
            "统计每日报销量"
        );
        let docs = memories(records(&roots, None));
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0]["session"], sessions[0].id);
        assert!(records(&roots, Some("../12345678900123456")).is_empty());
        assert_eq!(
            fs::read_to_string(sys.join("trajectory.jsonl")).unwrap(),
            history
        );
        fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn project_scope_uses_dated_requirements_and_unmirrored_user_text() {
        let root = env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let dir = root.join("1234567890/agents/main/system");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("assignment.md"),
            "项目目录：D:/Clients/Other\n## [2026-01-01T00:00:00Z] 需求\n项目目录：D:/Clients/Lily\n## [2026-01-01T00:01:00Z] 需求\n核对交付清单"
        ).unwrap();
        let rows = [
            json!({"role":"user","content":"项目目录：D:/Clients/Other"}),
            json!({"role":"user","content":"核对交付清单"}),
            json!({"role":"assistant","content":"项目目录：D:/Clients/Other"}),
            json!({"role":"tool","content":"项目目录：D:/Clients/Other"}),
        ]
        .map(|v| v.to_string())
        .join("\n");
        let p = dir.join("trajectory.jsonl");
        fs::write(&p, &rows).unwrap();
        let roots = [root.canonicalize().unwrap()];
        assert_eq!(
            scan_roots(&roots).0[0].hints.scope,
            crate::project_scope::Scope::Directory(crate::identity::hint(&[
                "folder",
                "d:/clients/lily"
            ]))
        );
        fs::write(
            &p,
            format!(
                "{rows}\n{}",
                json!({"role":"user","content":"项目目录：D:/Clients/Other"})
            ),
        )
        .unwrap();
        assert!(matches!(
            scan_roots(&roots).0[0].hints.scope,
            crate::project_scope::Scope::Multiple(_)
        ));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn task_changes_and_artifacts_need_matching_confirmations() {
        let mut v = View::default();
        let created = action(
            "c",
            "TaskCreate",
            json!({"subject":"核对报表金额"}),
            "Task #3 created successfully: 核对报表金额",
        );
        let blocked = action(
            "d",
            "TaskUpdate",
            json!({"taskId":"3","status":"blocked"}),
            "Updated task #3 status",
        );
        let wrong = action(
            "e",
            "TaskUpdate",
            json!({"taskId":"3","status":"completed"}),
            "Updated task #2 status",
        );
        let output = env::temp_dir()
            .join("test report.txt")
            .to_string_lossy()
            .to_string();
        let write = action(
            "f",
            "Write",
            json!({"file_path":output,"content":"内部脚本"}),
            &format!("File created successfully at: {output}"),
        );
        let failed = action(
            "g",
            "Write",
            json!({"file_path":"file:///example.txt"}),
            "Permission denied",
        );
        let artifact = action(
            "h",
            "present_files",
            json!({"artifacts":[{"source":"https://example.org/untrusted.txt"},{"source":"file:///office/result.csv"}]}),
            "ok",
        );
        let rows = format!("{created}{blocked}{wrong}{write}{failed}{artifact}");
        v.trajectory("m_b", rows.as_bytes(), "", &[]);
        let t = &v.tasks["m_b-3"];
        assert!(t.blocked);
        assert_eq!(t.status, "todo");
        assert_eq!(
            v.paths,
            vec![output, "file:///office/result.csv".to_string()]
        );
        assert_eq!(v.evidence.writes, 1);
        assert_eq!(v.confirmed_paths, v.paths);
        assert!(v.snippets.is_empty());
        assert!(v.requests.is_empty());
        let change = action(
            "i",
            "TaskUpdate",
            json!({"taskId":"3","status":"deleted"}),
            "Updated task #3 status",
        );
        v.trajectory("m_b", change.as_bytes(), "", &[]);
        assert!(v.tasks.is_empty());
    }

    #[test]
    fn read_receipts_count_calls_without_retaining_input_files() {
        let mut v = View::default();
        let file = "file:///office/photo.png";
        let read = |id, reply: &str| action(id, "Read", json!({"file_path":file}), reply);
        let media = format!("Read media file {file} (image). See the attachment in the multimodal content that follows.");
        let rows = [
            read("a", &format!("  1\t{}", "x".repeat(40000))),
            read("b", &media),
            read("c", "Permission denied"),
            read("d", &media.replace("photo.png", "other.png")),
            read("e", &media).replace("\"role\":\"tool\"", "\"role\":\"tool\",\"is_error\":true"),
            read("f", &media).replace("\"tool_call_id\":\"f\"", "\"tool_call_id\":\"different\""),
            json!({"role":"tool", "tool_call_id":"b", "content":media}).to_string(),
        ]
        .join("\n");
        v.trajectory("main", rows.as_bytes(), "", &[]);
        assert_eq!(
            (v.evidence.users, v.evidence.reads, v.evidence.writes),
            (0, 2, 0)
        );
        assert!(v.paths.is_empty() && v.confirmed_paths.is_empty() && v.snippets.is_empty());
    }

    #[test]
    fn continuity_uses_only_user_and_receipt_times() {
        let root = env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let dir = root.join("1222333/agents/main/system");
        fs::create_dir_all(&dir).unwrap();
        let first = "核对兰花项目交付清单";
        let later = "补充兰花项目验收记录";
        let input = "file:///D:/Clients/Lily/checklist.md";
        let output = "file:///D:/Clients/Lily/result.md";
        fs::write(
            dir.join("assignment.md"),
            format!("## [2026-01-01T00:00:00Z] 需求\n{first}\n"),
        )
        .unwrap();
        let rows = [
            json!({"role":"user","content":first}).to_string(),
            json!({"role":"user","content":later}).to_string(),
            json!({"role":"user","tool_call_id":"other","content":"工具转发的其他任务"})
                .to_string(),
            action("a", "Read", json!({"file_path":input}), "1\ttext").replace(
                "\"role\":\"tool\"",
                "\"role\":\"tool\",\"timestamp\":1767225605000",
            ),
            action(
                "b",
                "Write",
                json!({"file_path":output}),
                &format!("File created successfully at: {output}"),
            ),
            action("c", "Edit", json!({"file_path":input}), "Permission denied"),
            action(
                "d",
                "present_files",
                json!({"artifacts":[{"source":"file:///D:/Clients/Lily/extra.md"}]}),
                "ok",
            ),
        ]
        .join("\n");
        fs::write(dir.join("trajectory.jsonl"), rows).unwrap();
        let roots = [root.canonicalize().unwrap()];
        let actual = sample(&records(&roots, None)[0], &mut (8 * MIB)).evidence;
        assert_eq!((actual.users, actual.reads, actual.writes), (2, 1, 1));
        let mut expected = crate::project_continuity::Trace::default();
        expected.user(first, 1_767_225_600_000);
        expected.user(later, 0);
        expected.file(input, false, 1_767_225_605_000, None);
        expected.file(output, true, 0, None);
        assert_eq!(json!(actual.trace), json!(expected));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn planned_paths_do_not_create_output_conflicts() {
        let root = env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let session = root.join("1222333");
        let dir = session.join("agents/main/system");
        fs::create_dir_all(&dir).unwrap();
        let beta = [
            "file:///D:/projects/Beta/one.md",
            "file:///D:/projects/Beta/two.md",
        ];
        let mut board = "| 任务ID | Organizer 标题 | Organizer | 开始时间 | 状态 | 任务进度 | 产物路径 | 产物链接 |\n".to_string();
        for (i, p) in beta.iter().enumerate() {
            board.push_str(&format!(
                "| t{i} | 编写报告 | 团队 |  | 待办 |  | {p} |  |\n"
            ));
        }
        fs::write(session.join("board.md"), board).unwrap();
        let mut rows = String::new();
        for (id, tool) in [("a", "Write"), ("b", "Edit")] {
            let path = format!("file:///D:/projects/Alpha/{id}.md");
            let reply = if tool == "Write" {
                format!("File created successfully at: {path}")
            } else {
                format!("The file {path} has been edited")
            };
            rows.push_str(&action(id, tool, json!({"file_path":path}), &reply));
        }
        let artifacts = json!({"artifacts":[{"source":beta[0]}, {"source":beta[1]}]});
        rows.push_str(&action(
            "c",
            "present_files",
            artifacts.clone(),
            "Permission denied",
        ));
        let file = dir.join("trajectory.jsonl");
        fs::write(&file, &rows).unwrap();
        let roots = [root.canonicalize().unwrap()];
        let view = sample(&records(&roots, None)[0], &mut (8 * MIB));
        assert_eq!(view.paths.len(), 4);
        assert_eq!(view.confirmed_paths.len(), 2);
        assert_eq!(view.evidence.writes, 2);
        assert!(scan_roots(&roots).0[0].hints.output_counts.is_empty());
        rows.push_str(&action("d", "present_files", artifacts, "ok"));
        fs::write(file, rows).unwrap();
        assert_eq!(scan_roots(&roots).0[0].hints.output_counts, vec![2, 2]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn board_only_uses_known_columns_and_messages_exclude_tools() {
        let mut v = View::default();
        v.board("| 任务ID | Organizer 标题 | Organizer | 开始时间 | 状态 | 任务进度 | 产物路径 | 产物链接 |\n| --- | --- | --- | --- | --- | --- | --- | --- |\n| t1 | 写完周报 | 团队 |  | 已完成 | 100% | file:///weekly.pdf |  |\n| t2 | password=fixture | 测试 |  | 未开始 |  |  |  |");
        assert_eq!(v.tasks.len(), 1);
        assert_eq!(v.tasks["board-t1"].status, "done");
        assert_eq!(v.paths, vec!["file:///weekly.pdf"]);
        let rows = [
            json!({"role":"system","content":"系统提示"}),
            json!({"role":"user","content":"请核对投标文档"}),
            json!({"role":"tool","content":"工具结果"}),
            json!({"role":"assistant","content":"token=fixture"}),
            json!({"role":"assistant","content":"已核对"}),
        ];
        let lines = rows.map(|row| row.to_string()).join("\n");
        v.trajectory("m_2", lines.as_bytes(), "", &[]);
        assert_eq!(v.snippets.len(), 2);
        assert_eq!(v.requests.len(), 1);
        assert_eq!(v.requests[0].1, "请核对投标文档");
    }

    #[test]
    fn windows_profile_root_and_override_do_not_walk_outside() {
        let temp = env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(temp.join("User Data/Profile 3/.doubao").join(STORE)).unwrap();
        let dir = temp.canonicalize().unwrap();
        let sessions = dir.join("User Data/Profile 3/.doubao").join(STORE);
        for root in [
            dir.clone(),
            dir.join("User Data"),
            sessions.clone(),
            sessions.parent().unwrap().to_path_buf(),
        ] {
            assert_eq!(custom_roots(root), vec![sessions.clone()]);
        }
        // Joining onto a canonical Windows verbatim path removes `..`
        // before the adapter receives it, so use the original input here.
        assert!(custom_roots(temp.join("User Data/../User Data")).is_empty());
        assert!(custom_roots(PathBuf::from("User Data")).is_empty());
        assert!(custom_roots(dir.join("missing")).is_empty());
        fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn trajectory_adds_unmirrored_requests_without_repeating_older_topics() {
        let turns = [
            ("".into(), "完成月报".into()),
            ("".into(), "起草采购单".into()),
        ];
        let rows = [
            json!({"role":"user","content":"完成月报"}),
            json!({"role":"assistant","content":"历史报表"}),
            json!({"role":"user","content":"起草采购单"}),
            json!({"role":"assistant","content":[{"type":"text","text":"新的回复"}]}),
            json!({"role":"user","content":"再整理本月销售表格"}),
            json!({"role":"assistant","content":[{"type":"thinking","text":"不应输出"}]}),
        ];
        let lines = rows.map(|row| row.to_string()).join("\n");
        let mut view = View::default();
        view.trajectory("m_test", lines.as_bytes(), "", &turns);
        assert_eq!(view.requests.len(), 1);
        assert_eq!(view.evidence.users, 1);
        assert_eq!(view.requests[0].1, "再整理本月销售表格");
        assert_eq!(view.snippets.len(), 2);
        assert_eq!(view.snippets[0].1, "新的回复");
    }
}
