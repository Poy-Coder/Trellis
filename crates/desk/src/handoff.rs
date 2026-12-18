//! Explicit, local-only handoff preview. Inputs select an indexed conversation,
//! never a path. No transcript cache and no model, Hub, or client commands.
use crate::{codex, dsh, extract::safe_text, myagents};
use anyhow::Result;
use myagents::regular_path;
use serde::Deserialize;
use serde_json::{json, value::RawValue, Value};
use std::{collections::HashMap, fs, io::Read};

const TAIL: u64 = 2 * 1024 * 1024;
const MAX_TEXT: usize = 32 * 1024;

pub fn context(probe: &Value, demo: bool) -> Result<Value> {
    let mut snippets = Snippets::default();
    let id = probe["session"].as_str().unwrap_or_default();
    if !demo
        && !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        // Missing, rotated or unreadable local data leaves the handoff usable.
        match probe["agent"].as_str() {
            Some("codex") if uuid::Uuid::parse_str(id).is_ok() => {
                read_codex(id, &mut snippets);
            }
            Some("myagents") if uuid::Uuid::parse_str(id).is_ok() => {
                read_myagents(id, &mut snippets);
            }
            Some("dsh") => {
                read_dsh(id, &mut snippets);
            }
            Some(client @ ("workbuddy" | "doubao")) => {
                let messages = if client == "workbuddy" {
                    crate::workbuddy::snippets(id)
                } else {
                    crate::doubao::snippets(id)
                };
                for (user, text) in messages {
                    snippets.add(if user { User } else { Assistant }, &text);
                }
            }
            _ => {}
        }
    }
    Ok(json!({"messages":snippets.finish()}))
}

#[derive(Clone, Copy, PartialEq)]
enum Speaker {
    User,
    Assistant,
}
use Speaker::{Assistant, User};

#[derive(Default)]
struct Snippets(Vec<(Speaker, String)>);

trait PublicText {
    fn add(&mut self, who: Speaker, text: &str);
    fn timestamp(&mut self, _at: Option<&str>) {}
}

impl PublicText for Snippets {
    fn add(&mut self, who: Speaker, text: &str) {
        let raw = text.trim();
        if raw.is_empty() || raw.len() > MAX_TEXT || !safe_text(raw)
            || raw.starts_with(['<','{','[','/','>'])
            || raw.chars().any(|c| (c.is_control() && !c.is_whitespace())
                || matches!(c,'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        { return; }
        // Screen the entire candidate before shortening it. Omit suspect
        // messages as a unit, including any continuations on following lines.
        let line = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        let lower = line.to_ascii_lowercase();
        if matches!(
            lower.trim_end_matches(['。', '!', '！', '.']),
            "好" | "好的" | "嗯" | "继续" | "收到" | "谢谢" | "ok" | "thanks"
        ) || [
            "<",
            ">",
            "://",
            ":\\",
            "\\\\",
            "/users/",
            "/home/",
            "/mnt/",
            "](",
            "@",
            "api key",
            "token",
            "authorization",
            "cookie",
            "credential",
            "passwd",
            "private_key",
            "密令",
            "令牌",
            "凭据",
            "私钥",
            "账号",
            "帐号",
            "银行卡",
            "身份证",
            "手机号",
            "邮箱",
            "住址",
            "system:",
            "developer:",
            "system prompt",
            "system instructions",
            "agents.md",
            "ignore previous",
            "忽略之前",
            "忽略以上",
            "系统提示",
            "系统指令",
            "开发者指令",
            "reasoning",
            "thinking",
            "思维链",
            "思考过程",
            "tool_call",
            "tool_result",
            "function_call",
            "工具调用",
            "执行日志",
            "exit code",
            "stdout",
            "stderr",
            "traceback",
            "message type:",
        ]
        .iter()
        .any(|s| lower.contains(s))
            || lower
                .split(|c: char| {
                    !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-' | '+' | '/' | '=')
                })
                .any(|s| {
                    s.len() >= 28
                        || s.starts_with("ghp_")
                        || s.starts_with("sk-")
                        || s.starts_with("akia")
                })
            || lower
                .split(|c: char| !c.is_ascii_digit() && !matches!(c, ' ' | '-'))
                .any(|s| s.bytes().filter(u8::is_ascii_digit).count() >= 6)
        {
            return;
        }
        self.0.push((who, line));
    }
}

impl Snippets {
    fn finish(self) -> Vec<String> {
        // Reserve room for both sides, even with a burst of progress messages.
        let mut picked: Vec<(Speaker, String)> = Vec::new();
        for (who, text) in self.0.into_iter().rev() {
            if picked.iter().filter(|(w, _)| *w == who).count() == 2
                || picked.iter().any(|(_, t)| t.eq_ignore_ascii_case(&text))
            {
                continue;
            }
            picked.push((who, text));
            if picked.len() == 3 {
                break;
            }
        }
        let cap = (900 / picked.len().max(1)).min(450) - 3;
        picked
            .into_iter()
            .rev()
            .map(|(who, text)| {
                let speaker = if who == User { "用户" } else { "助手" };
                let chars: Vec<char> = text.chars().collect();
                let excerpt = if chars.len() > cap {
                    // Keep the end for a late constraint, blocker or next step.
                    let tail = cap / 3;
                    [
                        &chars[..cap - tail - 1],
                        &['…'],
                        &chars[chars.len() - tail..],
                    ]
                    .concat()
                    .into_iter()
                    .collect()
                } else {
                    text
                };
                format!("{speaker}｜{excerpt}")
            })
            .collect()
    }
}

fn read_codex(id: &str, out: &mut impl PublicText) -> Option<()> {
    let home = codex::codex_home().ok()?;
    let sessions = home.join("sessions");
    if !regular_path(&home, true) || !regular_path(&sessions, true) {
        return None;
    }
    let index = codex::database(&home, "state_").ok()??;
    let (_, path) = codex::from_db(&index)
        .ok()?
        .into_iter()
        .find(|(s, _)| s.agent == "codex" && s.id == id && !s.title.starts_with("子 Agent · "))?;
    drop(index);
    let data = codex::rollout_tail(&sessions, &path, id, TAIL)?;
    codex_events(&data, id, out);
    Some(())
}

#[derive(Deserialize)]
struct Event<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(alias = "threadId")]
    thread_id: Option<&'a str>,
    phase: Option<&'a str>,
    timestamp: Option<&'a str>,
    payload: Option<&'a RawValue>,
    item: Option<&'a RawValue>,
    content: Option<&'a RawValue>,
    message: Option<&'a RawValue>,
    last_agent_message: Option<&'a RawValue>,
}
#[derive(Deserialize)]
struct Part<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    text: Option<&'a RawValue>,
}

fn plain(raw: Option<&RawValue>) -> Option<String> {
    let s = raw?.get();
    if s.len() > MAX_TEXT || !s.starts_with('"') {
        return None;
    }
    serde_json::from_str(s).ok()
}

fn codex_events(data: &[u8], id: &str, out: &mut impl PublicText) {
    // response_item even with role=user can contain injected instructions.
    let parse = |raw| serde_json::from_str::<Event>(raw).ok();
    for line in data.split(|&b| b == b'\n') {
        let Ok(record) = serde_json::from_slice::<Event>(line) else {
            continue;
        };
        if record.kind != "event_msg" || record.thread_id.is_some_and(|v| v != id) {
            continue;
        }
        let Some(event) = record.payload.and_then(|r| parse(r.get())) else {
            continue;
        };
        if event.thread_id.is_some_and(|v| v != id) {
            continue;
        }
        out.timestamp(record.timestamp);
        let public = |phase| matches!(phase, None | Some("commentary" | "final_answer"));
        match event.kind {
            "user_message" => {
                if let Some(s) = plain(event.message) {
                    out.add(User, &s);
                }
            }
            "agent_message" if public(event.phase) => {
                if let Some(s) = plain(event.message) {
                    out.add(Assistant, &s);
                }
            }
            "task_complete" => {
                if let Some(s) = plain(event.last_agent_message) {
                    out.add(Assistant, &s);
                }
            }
            "item_completed" => {
                let Some(item) = event.item.and_then(|r| parse(r.get())) else {
                    continue;
                };
                if item.thread_id.is_some_and(|v| v != id) {
                    continue;
                }
                let who = match item.kind {
                    "UserMessage" => User,
                    "AgentMessage" if public(item.phase) => Assistant,
                    _ => continue,
                };
                let Some(parts) = item
                    .content
                    .and_then(|r| serde_json::from_str::<Vec<Part>>(r.get()).ok())
                else {
                    continue;
                };
                for part in parts {
                    if matches!(part.kind, "text" | "Text") {
                        if let Some(s) = plain(part.text) {
                            out.add(who, &s);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn read_dsh(id: &str, out: &mut impl PublicText) -> Option<()> {
    let root = std::env::home_dir()?.join(".dsh/storages/session_projcache/sessions");
    if !regular_path(&root, true) {
        return None;
    }
    let known = dsh::scan()
        .ok()?
        .into_iter()
        .find(|s| s.agent == "dsh" && s.id == id)?;
    let path = root.join(format!("{}.json", known.id));
    if !regular_path(&path, false) {
        return None;
    }
    let mut buf = Vec::new();
    const LIMIT: u64 = 4 * 1024 * 1024;
    fs::File::open(path)
        .ok()?
        .take(LIMIT + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > LIMIT {
        return None;
    }
    dsh_outline(&buf, out)
}

fn dsh_outline(data: &[u8], out: &mut impl PublicText) -> Option<()> {
    // Only materialize the compact outline in the projection. No raw log,
    // systemSections, tool results, or worker instructions.
    #[derive(Deserialize)]
    struct Projection {
        record: Record,
    }
    #[derive(Deserialize)]
    struct Record {
        rows: Rows,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Rows {
        turn_outline: Row<Outline>,
        session_list_metadata: Row<Metadata>,
        subagent: Option<Row<Sub>>,
    }
    #[derive(Deserialize)]
    struct Row<T> {
        val: Option<T>,
    }
    #[derive(Deserialize)]
    struct Metadata {
        blank: bool,
    }
    #[derive(Deserialize)]
    struct Sub {
        identity: Option<serde::de::IgnoredAny>,
    }
    #[derive(Deserialize)]
    struct Outline {
        turns: Vec<Turn>,
    }
    #[derive(Deserialize)]
    struct Turn {
        prompt: Option<String>,
        response: Option<String>,
    }
    let rows = serde_json::from_slice::<Projection>(data).ok()?.record.rows;
    if rows.session_list_metadata.val?.blank
        || rows
            .subagent
            .and_then(|s| s.val)
            .and_then(|s| s.identity)
            .is_some()
    {
        return None;
    }
    for turn in rows.turn_outline.val?.turns {
        if let Some(s) = turn.prompt.filter(|s| s.encode_utf16().count() <= 50) {
            out.add(User, &s);
        }
        if let Some(s) = turn.response.filter(|s| s.encode_utf16().count() <= 200) {
            out.add(Assistant, &s);
        }
    }
    Some(())
}

/// Read only the public session index once per review batch. No messages
/// from automated maintenance, inboxes or channels are eligible.
pub(crate) struct MyAgentIndex {
    root: std::path::PathBuf,
    desktop: HashMap<String, bool>,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Access {
    Desktop,
    Restricted,
    Missing,
    Unknown,
}

impl MyAgentIndex {
    pub(crate) fn load() -> Option<Self> {
        let home = myagents::home_dir()?;
        let index = home.join("sessions.json");
        if !regular_path(&home, true) || !regular_path(&index, false) {
            return None;
        }
        let data = myagents::read_index(index).ok()?;
        let mut desktop = HashMap::new();
        for s in myagents::parse(&data, "", "").ok()? {
            let allowed = s.agent == "myagents" && s.detail == "桌面会话";
            desktop
                .entry(s.id)
                .and_modify(|v| *v = false)
                .or_insert(allowed);
        }
        Some(Self {
            root: home.join("sessions-v2"),
            desktop,
        })
    }
    pub(crate) fn access(&self, id: &str) -> Access {
        match self.desktop.get(id) {
            None => Access::Unknown,
            Some(false) => Access::Restricted,
            Some(true) if id.len() != 36 || uuid::Uuid::parse_str(id).is_err() => Access::Unknown,
            Some(true)
                if !regular_path(&self.root, true)
                    || !regular_path(&self.root.join(format!("{id}.jsonl")), false) =>
            {
                Access::Missing
            }
            Some(true) => Access::Desktop,
        }
    }
    fn read(&self, id: &str, out: &mut impl PublicText) -> Option<()> {
        if self.access(id) != Access::Desktop {
            return None;
        }
        let mut file = myagents::open_v2(&self.root, id)?;
        let data = codex::tail(&mut file, TAIL).ok()?;
        myagent_events(&data, out);
        Some(())
    }
}

fn read_myagents(id: &str, out: &mut impl PublicText) -> Option<()> {
    MyAgentIndex::load()?.read(id, out)
}

#[derive(Deserialize)]
struct Entry<'a> {
    #[serde(borrow)]
    batch: Batch<'a>,
}
#[derive(Deserialize)]
struct Batch<'a> {
    #[serde(borrow)]
    operations: Vec<Op<'a>>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Op<'a> {
    kind: &'a str,
    subagent_tool_id: Option<&'a RawValue>,
    message: Option<&'a RawValue>,
    message_id: Option<&'a str>,
    message_ids: Option<Vec<&'a str>>,
    block: Option<&'a RawValue>,
    block_id: Option<&'a str>,
    block_ids: Option<Vec<&'a str>>,
    field: Option<&'a str>,
    offset: Option<usize>,
    text: Option<&'a RawValue>,
    content: Option<&'a RawValue>,
    target: Option<&'a str>,
    details: Option<&'a RawValue>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message<'a> {
    id: &'a str,
    role: &'a str,
    content: Option<&'a RawValue>,
    metadata: Option<Source<'a>>,
    message_kind: Option<&'a RawValue>,
    async_question_reply: Option<&'a RawValue>,
}
#[derive(Deserialize)]
struct Source<'a> {
    source: &'a str,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Block<'a> {
    id: &'a str,
    #[serde(rename = "type")]
    kind: &'a str,
    text: Option<&'a RawValue>,
    is_complete: Option<bool>,
}
#[derive(Deserialize)]
struct Completion {
    #[serde(rename = "isComplete")]
    done: bool,
}

struct Piece<'a> {
    message: &'a str,
    block: Option<&'a str>,
    text: String,
    complete: bool,
    units: usize,
}

fn myagent_events(data: &[u8], out: &mut impl PublicText) {
    // Text appends are shared by ordinary replies, hidden reasoning and tool
    // streams. Require a known ordinary desktop message AND a text-only block.
    let mut messages = HashMap::new();
    let mut pieces: Vec<Piece> = Vec::new();
    let mut active = HashMap::new();
    for line in data.split(|&b| b == b'\n') {
        let Ok(entry) = serde_json::from_slice::<Entry>(line) else {
            continue;
        };
        for op in entry.batch.operations {
            if op.subagent_tool_id.is_some() {
                continue;
            }
            if let Some(ids) = op.message_ids {
                for id in ids {
                    messages.remove(id);
                }
                continue;
            }
            if let Some(ids) = op.block_ids {
                for id in ids {
                    active.remove(&Some(id));
                }
                continue;
            }
            if op.kind == "message-create" {
                let Some(msg) = op
                    .message
                    .and_then(|m| serde_json::from_str::<Message>(m.get()).ok())
                else {
                    continue;
                };
                if msg.message_kind.is_some()
                    || msg.async_question_reply.is_some()
                    || msg.metadata.is_some_and(|m| m.source != "desktop")
                {
                    continue;
                }
                match msg.role {
                    "user" => {
                        let Some(text) = plain(msg.content) else {
                            continue;
                        };
                        messages.insert(msg.id, User);
                        pieces.push(Piece {
                            message: msg.id,
                            block: None,
                            units: text.encode_utf16().count(),
                            text,
                            complete: true,
                        });
                    }
                    "assistant" => {
                        messages.insert(msg.id, Assistant);
                    }
                    _ => {}
                }
                continue;
            }
            let Some(id) = op.message_id else {
                continue;
            };
            let Some(&who) = messages.get(id) else {
                continue;
            };
            if who == Assistant && op.kind == "block-upsert" {
                let Some(block) = op
                    .block
                    .and_then(|b| serde_json::from_str::<Block>(b.get()).ok())
                else {
                    continue;
                };
                active.remove(&Some(block.id));
                if block.kind != "text" {
                    continue;
                }
                let Some(text) = plain(block.text) else {
                    continue;
                };
                active.insert(Some(block.id), pieces.len());
                pieces.push(Piece {
                    message: id,
                    block: Some(block.id),
                    units: text.encode_utf16().count(),
                    text,
                    complete: block.is_complete == Some(true),
                });
                continue;
            }
            let piece = match (who, op.block_id) {
                (Assistant, Some(_)) => active.get(&op.block_id).and_then(|&n| pieces.get_mut(n)),
                (User, None) => pieces
                    .iter_mut()
                    .rev()
                    .find(|p| p.message == id && p.block.is_none()),
                _ => None,
            };
            let Some(p) = piece.filter(|p| p.message == id) else {
                continue;
            };
            match op.kind {
                "text-append" if op.field == Some("text") => {
                    if p.units == usize::MAX {
                        continue;
                    }
                    if let Some(text) = plain(op.text).filter(|s| {
                        op.offset == Some(p.units) && p.text.len() + s.len() <= MAX_TEXT
                    }) {
                        p.units += text.encode_utf16().count();
                        p.text.push_str(&text);
                    } else {
                        p.units = usize::MAX;
                    }
                }
                "content-confirm" if who == User => {
                    p.text = plain(op.content).unwrap_or_default();
                    p.units = p.text.encode_utf16().count();
                }
                "block-update" if who == Assistant && op.target == Some("block") => {
                    if let Some(v) = op
                        .details
                        .and_then(|v| serde_json::from_str::<Completion>(v.get()).ok())
                    {
                        p.complete = v.done;
                    }
                }
                _ => {}
            }
        }
    }
    for (i, p) in pieces.into_iter().enumerate() {
        if !p.complete
            || p.units == usize::MAX
            || (p.block.is_some() && active.get(&p.block) != Some(&i))
        {
            continue;
        }
        if let Some(&who) = messages.get(p.message) {
            out.add(who, &p.text);
        }
    }
}

// Reuse the public-message readers. Keep file references separate from
// display text, which must pass the same privacy filter as handoffs.
#[derive(Default)]
struct ReviewText {
    rows: Vec<ReviewLine>,
    at: Option<String>,
    files: Vec<String>,
}
pub(crate) type ReviewLine = (bool, String, Option<String>);
impl PublicText for ReviewText {
    fn timestamp(&mut self, at: Option<&str>) {
        self.at = at
            .and_then(|v| v.parse::<chrono::DateTime<chrono::Utc>>().ok())
            .map(|v| v.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    }
    fn add(&mut self, who: Speaker, text: &str) {
        if who == User {
            // Even a filtered prompt is a turn boundary.
            self.rows.push((true, String::new(), self.at.clone()));
        }
        if text.len() > MAX_TEXT || !safe_text(text) {
            return;
        }
        if who == Assistant && text.contains('.') {
            self.files
                .extend(crate::artifacts::paths(text).into_iter().take(16));
        }
        let mut safe = Snippets::default();
        safe.add(who, text);
        if let Some((_, line)) = safe.0.pop() {
            // Screen the whole message first. Keep a prompt as one turn,
            // then allow separate short receipts within a public answer.
            if who == User || !text.contains('\n') {
                if !line.contains("```") && !line.contains("~~~") {
                    self.rows.push((who == User, line, self.at.clone()));
                }
                return;
            }
            let mut fenced = false;
            let mut examples = false;
            for raw in text.lines().take(256) {
                let body = raw.trim();
                if body.starts_with("```") || body.starts_with("~~~") {
                    fenced = !fenced;
                    continue;
                }
                if fenced || body.is_empty() || body.starts_with('>') {
                    continue;
                }
                if body.starts_with('#') {
                    examples = ["示例", "模板", "举例", "假设", "历史归档", "参考"]
                        .iter()
                        .any(|k| body.contains(k));
                    continue;
                }
                if examples
                    || body.starts_with("例如")
                    || body.starts_with("示例")
                    || body.starts_with("假设")
                {
                    continue;
                }
                if body.chars().count() <= 180 {
                    self.rows.push((false, body.to_owned(), self.at.clone()))
                }
            }
        }
    }
}

pub(crate) fn review_codex_window(bytes: &[u8], id: &str) -> (Vec<ReviewLine>, Vec<String>) {
    let mut out = ReviewText::default();
    codex_events(bytes, id, &mut out);
    (out.rows, out.files)
}

pub(crate) fn review_lines(
    agent: &str,
    id: &str,
    index: Option<&MyAgentIndex>,
) -> (Vec<ReviewLine>, Vec<String>) {
    let mut out = ReviewText::default();
    if !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        match agent {
            "codex" if uuid::Uuid::parse_str(id).is_ok() => {
                read_codex(id, &mut out);
            }
            "myagents" if uuid::Uuid::parse_str(id).is_ok() => {
                if let Some(index) = index {
                    index.read(id, &mut out);
                }
            }
            "dsh" => {
                read_dsh(id, &mut out);
            }
            "workbuddy" | "doubao" | "claude-code" => {
                let rows = match agent {
                    "workbuddy" => crate::workbuddy::snippets(id),
                    "doubao" => crate::doubao::snippets(id),
                    _ => crate::claude::review_lines(id),
                };
                for (user, text) in rows {
                    out.add(if user { User } else { Assistant }, &text);
                }
                if agent == "workbuddy" {
                    out.files.extend(crate::workbuddy::artifacts(id));
                } else if agent == "doubao" {
                    out.files.extend(crate::doubao::artifacts(id));
                }
            }
            _ => {}
        }
    }
    (out.rows, out.files)
}

pub(crate) fn review_safe(text: &str) -> bool {
    let mut safe = Snippets::default();
    safe.add(Assistant, text);
    !safe.0.is_empty()
}

// Separate sink from the handoff snippets. The only output allowed to leave
// this module is a list of path references, never the message or a user turn.
#[derive(Default)]
struct RecentAnswers(std::collections::VecDeque<String>);

impl PublicText for RecentAnswers {
    fn add(&mut self, who: Speaker, text: &str) {
        if who == Assistant && text.contains('.') && self.0.back().is_none_or(|s| s != text) {
            if self.0.len() == 8 {
                self.0.pop_front();
            }
            self.0.push_back(text.to_owned());
        }
    }
}
impl RecentAnswers {
    fn paths(self) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        self.0
            .into_iter()
            .rev()
            .flat_map(|s| crate::artifacts::paths(&s))
            .filter(|p| seen.insert(p.to_lowercase()))
            .take(256)
            .collect()
    }
}

/// Input is the native session list from sources::scan, newest first. Read
/// each index once. No traversal of workspaces or unindexed conversations.
pub(crate) fn artifact_paths(
    sessions: &[&Value],
    mut visit: impl FnMut(&Value, Vec<String>),
) -> bool {
    const LIMIT: usize = 512;
    const SAMPLE: u64 = 256 * 1024;
    const PROJECTION: u64 = 1024 * 1024;
    let mut remaining = 128 * 1024 * 1024;
    let mut truncated = sessions.len() > LIMIT;
    let sessions = &sessions[..sessions.len().min(LIMIT)];
    let has = |name: &str| sessions.iter().any(|s| s["agent"] == name);
    let codex_index = || {
        let home = codex::codex_home().ok()?;
        let root = home.join("sessions");
        if !regular_path(&home, true) || !regular_path(&root, true) {
            return None;
        }
        let db = codex::database(&home, "state_").ok()??;
        let paths: HashMap<_, _> = codex::from_db(&db)
            .ok()?
            .into_iter()
            .filter(|(s, _)| !s.title.starts_with("子 Agent · "))
            .map(|(s, path)| (s.id, path))
            .collect();
        Some((root, paths))
    };
    let my_index = || {
        let home = myagents::home_dir()?;
        let root = home.join("sessions-v2");
        let index = home.join("sessions.json");
        if !regular_path(&home, true) || !regular_path(&root, true) || !regular_path(&index, false)
        {
            return None;
        }
        let data = myagents::read_index(index).ok()?;
        let ids: std::collections::HashSet<_> = myagents::parse(&data, "", "")
            .ok()?
            .into_iter()
            .filter(|s| s.detail == "桌面会话")
            .map(|s| s.id)
            .collect();
        Some((root, ids))
    };
    let codex = has("codex").then(codex_index).flatten();
    let my = has("myagents").then(my_index).flatten();
    let dsh = std::env::home_dir()
        .map(|d| d.join(".dsh/storages/session_projcache/sessions"))
        .filter(|d| has("dsh") && regular_path(d, true));
    for session in sessions {
        let id = session["id"].as_str().unwrap_or("");
        if id.is_empty()
            || id.len() > 256
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            || session["detail"]
                .as_str()
                .is_some_and(|v| v.starts_with("来自 MCP 任务引用"))
        {
            continue;
        }
        let mut out = RecentAnswers::default();
        let limit = if session["agent"] == "dsh" {
            PROJECTION
        } else {
            SAMPLE
        };
        if remaining < limit {
            truncated = true;
            continue;
        }
        // Debit the maximum requested bytes even on partial reads/errors.
        remaining -= limit;
        match session["agent"].as_str() {
            Some("codex") if uuid::Uuid::parse_str(id).is_ok() => {
                let Some((root, paths)) = &codex else {
                    continue;
                };
                let Some(path) = paths.get(id) else { continue };
                if let Some(data) = codex::rollout_tail(root, path, id, SAMPLE) {
                    codex_events(&data, id, &mut out);
                }
            }
            Some("myagents") if uuid::Uuid::parse_str(id).is_ok() => {
                let Some((root, ids)) = &my else { continue };
                if !ids.contains(id) {
                    continue;
                }
                if let Some(mut f) = myagents::open_v2(root, id) {
                    if let Ok(data) = codex::tail(&mut f, SAMPLE) {
                        myagent_events(&data, &mut out);
                    }
                }
            }
            Some("dsh") => {
                let Some(root) = &dsh else { continue };
                let path = root.join(format!("{id}.json"));
                if !regular_path(&path, false) {
                    continue;
                }
                let Ok(file) = fs::File::open(path) else {
                    continue;
                };
                if !file.metadata().is_ok_and(|m| m.len() <= PROJECTION) {
                    truncated = true;
                    continue;
                }
                let mut data = Vec::new();
                if file.take(PROJECTION).read_to_end(&mut data).is_ok() {
                    remaining += PROJECTION - data.len() as u64;
                    dsh_outline(&data, &mut out);
                }
            }
            _ => continue,
        }
        if !out.0.is_empty() {
            visit(session, out.paths());
        }
    }
    truncated
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_paths_only_from_recent_public_answers_without_weakening_handoff() {
        let data = [
            json!({"type":"event_msg","payload":{"type":"agent_message","phase":"final_answer","message":"D:/demo/before.pdf"}}),
            json!({"type":"event_msg","payload":{"type":"user_message","message":"D:/demo/prompt.pdf"}}),
            json!({"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"成果：[附件](file:///D:/demo/after.pdf)"}}),
            json!({"type":"event_msg","payload":{"type":"agent_message","phase":"analysis","message":"D:/demo/hidden.pdf"}}),
            json!({"type":"event_msg","payload":{"type":"agent_message","thread_id":"another","message":"D:/demo/sibling.pdf"}}),
            json!({"type":"response_item","payload":{"type":"function_call_output","output":"D:/demo/tool.pdf"}}),
        ].map(|v|v.to_string()).join("\n");
        let mut answer = RecentAnswers::default();
        codex_events(data.as_bytes(), "selected", &mut answer);
        answer.add(Assistant, "已交付。");
        assert_eq!(answer.paths(), ["D:/demo/after.pdf", "D:/demo/before.pdf"]);
        let mut out = Snippets::default();
        codex_events(data.as_bytes(), "selected", &mut out);
        assert!(!out.finish().iter().any(|s| s.contains("after.pdf")));
    }

    #[test]
    fn demo_feed_and_invalid_paths_never_return_context() {
        let empty = json!({"messages":[]});
        for agent in ["dsh", "myagents", "codex"] {
            assert_eq!(
                context(&json!({"agent":agent,"session":"s"}), true).unwrap(),
                empty
            );
            assert_eq!(
                context(&json!({"agent":agent,"session":"../s"}), false).unwrap(),
                empty
            );
        }
        assert_eq!(
            context(
                &json!({"agent":"other","session":"s","messages":["injected"]}),
                false
            )
            .unwrap(),
            empty
        );
    }

    #[test]
    fn only_public_codex_events_from_selected_thread() {
        let events = [
            json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"text","text":"整理上周的测试报告"}]}}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","phase":"final_answer","content":[{"type":"Text","text":"已汇总通过项，剩下两个异常。"}]}}}),
            json!({"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"已汇总通过项，剩下两个异常。"}}),
            json!({"type":"event_msg","payload":{"type":"agent_message","phase":"analysis","message":"private"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"injected"}]}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"Reasoning","content":[{"type":"Text","text":"private"}]}}}),
            json!({"type":"event_msg","payload":{"type":"user_message","message":"wrong thread","thread_id":"other"}}),
            json!({"type":"event_msg","payload":{"type":"user_message","message":"只保留失败原因"}}),
        ];
        let data = events.map(|row| row.to_string()).join("\n");
        let mut out = Snippets::default();
        codex_events(data.as_bytes(), "selected", &mut out);
        assert_eq!(
            out.finish(),
            [
                "用户｜整理上周的测试报告",
                "助手｜已汇总通过项，剩下两个异常。",
                "用户｜只保留失败原因"
            ]
        );
    }

    #[test]
    fn dsh_only_accepts_visible_outline() {
        let mut data = json!({"record":{"rows":{
            "sessionListMetadata":{"val":{"blank":false}},
            "turnOutline":{"val":{"turns":[{"prompt":"请设计报告","response":"标题已排版","thinking":"private"}]}},
            "systemSections":{"val":"private"}
        }}});
        let read = |v: &Value| {
            let mut out = Snippets::default();
            dsh_outline(v.to_string().as_bytes(), &mut out);
            out.finish()
        };
        assert_eq!(read(&data), ["用户｜请设计报告", "助手｜标题已排版"]);
        data["record"]["rows"]["subagent"] = json!({"val":{"identity":{}}});
        assert!(read(&data).is_empty());
        data["record"]["rows"]["subagent"] = Value::Null;
        data["record"]["rows"]["sessionListMetadata"]["val"]["blank"] = json!(true);
        assert!(read(&data).is_empty());
    }

    #[test]
    fn review_access_distinguishes_protected_threads_from_missing_files() {
        let a = "e07404ca-b91a-4c78-adec-8d1a104d865d";
        let b = "ae089c7f-226f-4a6e-8c04-4f38847d828a";
        let idx = MyAgentIndex {
            root: std::path::PathBuf::new(),
            desktop: HashMap::from([(a.into(), false), (b.into(), true)]),
        };
        assert_eq!(idx.access(a), Access::Restricted);
        assert_eq!(idx.access(b), Access::Missing);
        assert_eq!(idx.access("other"), Access::Unknown);
    }

    #[test]
    fn myagents_requires_complete_plain_text_and_respects_removal() {
        let data = json!({"batch":{"operations":[
            {"kind":"message-create","message":{"id":"removed","role":"user","content":"removed"}},
            {"kind":"messages-remove","messageIds":["removed"]},
            {"kind":"message-create","message":{"id":"u","role":"user","metadata":{"source":"desktop"},"content":""}},
            {"kind":"content-confirm","messageId":"u","content":"请更新报告"},
            {"kind":"message-create","message":{"id":"a","role":"assistant","content":[]}},
            {"kind":"block-upsert","messageId":"a","block":{"id":"visible","type":"text","text":"","isComplete":false}},
            {"kind":"text-append","messageId":"a","blockId":"visible","field":"text","offset":0,"text":"📌"},
            {"kind":"text-append","messageId":"a","blockId":"visible","field":"text","offset":2,"text":"已更新"},
            {"kind":"block-update","messageId":"a","blockId":"visible","target":"block","details":{"isComplete":true}},
            {"kind":"block-upsert","messageId":"a","block":{"id":"hidden","type":"thinking","text":"private","isComplete":true}},
            {"kind":"text-append","messageId":"a","blockId":"visible","field":"result","offset":0,"text":"private"},
            {"kind":"block-upsert","messageId":"a","block":{"id":"part","type":"text","text":"unfinished","isComplete":false}},
            {"kind":"block-upsert","messageId":"a","block":{"id":"deleted","type":"text","text":"deleted","isComplete":true}},
            {"kind":"blocks-remove","blockIds":["deleted"]},
            {"kind":"block-upsert","subagentToolId":"sub","messageId":"a","block":{"id":"sub","type":"text","text":"private","isComplete":true}}
        ]}});
        let mut out = Snippets::default();
        myagent_events(data.to_string().as_bytes(), &mut out);
        assert_eq!(out.finish(), ["用户｜请更新报告", "助手｜📌已更新"]);
    }

    #[test]
    fn omit_suspect_messages_before_truncation_and_reserve_both_roles() {
        let mut out = Snippets::default();
        for s in [
            "<system>injected",
            "<think>private",
            "api_key=sample",
            "bearer abc",
            "联系 nobody@example.org",
            "电话 123 4567 8901",
            "系统提示内容",
        ] {
            out.add(User, s);
        }
        out.add(User, &("目标".repeat(500) + "密码 abc"));
        assert!(out.0.is_empty());
        out.add(User, &("目标".repeat(500) + "不要写入"));
        for n in 1..=4 {
            out.add(Assistant, &format!("{}第{n}项", "已检查".repeat(300)));
        }
        let result = out.finish();
        assert_eq!(result.len(), 3);
        assert!(result[0].ends_with("不要写入"));
        assert!(result[1].ends_with("第3项"));
        assert!(result[2].ends_with("第4项"));
        assert!(result.iter().map(|s| s.chars().count()).sum::<usize>() <= 900);
    }
}
