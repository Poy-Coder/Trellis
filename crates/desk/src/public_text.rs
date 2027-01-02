//! Local artifact references from bounded, public assistant replies.
use crate::{codex, dsh, myagents};
use myagents::regular_path;
use serde::Deserialize;
use serde_json::{value::RawValue, Value};
use std::{collections::HashMap, io::Read};
use trellis_local::storage;

const MAX_TEXT: usize = 32 * 1024;
#[derive(Clone, Copy, PartialEq)]
enum Speaker {
    User,
    Assistant,
}
use Speaker::{Assistant, User};

trait PublicText {
    fn add(&mut self, who: Speaker, text: &str);
    fn identified(&mut self, _id: &str, who: Speaker, text: &str) {
        self.add(who, text)
    }
    fn outline(&mut self, prompt: Option<&str>, response: Option<&str>) {
        if let Some(s) = prompt {
            self.add(User, s);
        }
        if let Some(s) = response {
            self.add(Assistant, s);
        }
    }
    fn timestamp(&mut self, _at: Option<&str>) {}
    fn line(&mut self, _line: u64) {}
    fn local_timeline(&self) -> bool {
        false
    }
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
    serde_json::from_str::<String>(s)
        .ok()
        .filter(|s| !crate::extract::envelope(s))
}

fn codex_events(data: &[u8], id: &str, out: &mut impl PublicText) {
    // response_item even with role=user can contain injected instructions.
    let parse = |raw| serde_json::from_str::<Event>(raw).ok();
    for line in data.split(|&b| b == b'\n') {
        let Ok(record) = storage::decode_json::<Event>(line) else {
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
    let rows = storage::decode_json::<Projection>(data).ok()?.record.rows;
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
        out.outline(
            turn.prompt
                .as_deref()
                .filter(|s| s.encode_utf16().count() <= 50),
            turn.response
                .as_deref()
                .filter(|s| s.encode_utf16().count() <= 200),
        );
    }
    Some(())
}

/// Read only the public session index once per review batch. No messages
/// from automated maintenance, inboxes or channels are eligible.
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
    let mut locations = HashMap::new();
    for (line_no, line) in data.split(|&b| b == b'\n').enumerate() {
        for op in myagents::events::operations(line) {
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
                    .created()
                    .filter(|msg| msg.ordinary() || (out.local_timeline() && msg.direct_input()))
                else {
                    continue;
                };
                locations.insert(msg.id, (line_no as u64 + 1, msg.direct_input()));
                match msg.role {
                    "user" => {
                        let Some(text) = plain(msg.content) else {
                            continue;
                        };
                        messages.insert(msg.id, (User, pieces.len(), msg.timestamp));
                        pieces.push(Piece {
                            message: msg.id,
                            block: None,
                            units: text.encode_utf16().count(),
                            text,
                            complete: true,
                        });
                    }
                    "assistant" => {
                        messages.insert(msg.id, (Assistant, pieces.len(), msg.timestamp));
                    }
                    _ => {}
                }
                continue;
            }
            let Some(id) = op.message_id else {
                continue;
            };
            let Some(&(who, _, _)) = messages.get(id) else {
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
                "content-confirm" if who == User && !locations[id].1 => {
                    let confirmed = plain(op.content).unwrap_or_default();
                    if !out.local_timeline()
                        || !confirmed.trim_start().starts_with("<system-reminder>")
                    {
                        p.text = confirmed;
                    }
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
        if let Some(&(who, start, time)) = messages.get(p.message) {
            // A removed and recreated message id must not date or restore an old piece.
            if i < start {
                continue;
            }
            let at = time.map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
            out.timestamp(at.as_deref());
            out.line(locations[p.message].0);
            out.identified(p.message, who, &p.text);
        }
    }
}

// Reuse the public-message readers. Keep file references separate from
// display text, which must pass the same privacy filter as handoffs.
pub(crate) type ReviewLine = (bool, String, Option<String>);
#[derive(Default)]
struct SliceReader {
    date: String,
    line: u64,
    rows: Vec<crate::timeline::Turn>,
}
impl PublicText for SliceReader {
    fn line(&mut self, n: u64) {
        self.line = n
    }
    fn local_timeline(&self) -> bool {
        true
    }
    fn timestamp(&mut self, t: Option<&str>) {
        self.date = t.unwrap_or_default().into()
    }
    fn add(&mut self, who: Speaker, text: &str) {
        if let Some(t) = crate::timeline::Turn::new(self.line, &self.date, who == User, text) {
            if let Some(last) = self
                .rows
                .last_mut()
                .filter(|p| p.line == t.line && p.date == t.date && p.user == t.user)
            {
                last.text.push('\n');
                last.text.push_str(&t.text);
            } else {
                self.rows.push(t)
            }
        }
    }
}
pub(crate) fn my_turns(data: &[u8]) -> Vec<crate::timeline::Turn> {
    let mut out = SliceReader::default();
    myagent_events(data, &mut out);
    out.rows
}
#[derive(Default)]
struct RecentAnswers(
    std::collections::VecDeque<String>,
    String,
    String,
    Option<Vec<trellis_local::review::Turn>>,
);

impl PublicText for RecentAnswers {
    fn add(&mut self, who: Speaker, text: &str) {
        if let Some(turns) = &mut self.3 {
            turns.push(trellis_local::review::Turn {
                role: if who == User { "user" } else { "assistant" }.into(),
                text: text.to_string(),
            });
        }
        if who == User {
            self.1 = text.chars().take(800).collect();
            self.2.clear();
        } else {
            self.2 = text.chars().take(1400).collect();
        }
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
    mut visit: impl FnMut(&Value, Vec<String>, String),
) -> bool {
    sample_sessions(sessions, false, |s, out| {
        let summary = trellis_local::radar::digest(&out.1, &out.2);
        visit(s, out.paths(), summary)
    })
}

// Only a user-selected local session is expanded. Keep its public turns in
// memory until ranking and scrubbing, never in the portable snapshot.
pub(crate) fn review_turns(agent: &str, id: &str) -> Vec<trellis_local::review::Turn> {
    if agent == "claude-code" {
        return crate::claude::review_lines(id)
            .into_iter()
            .map(|(user, text, _)| trellis_local::review::Turn {
                role: if user { "user" } else { "assistant" }.into(),
                text,
            })
            .collect();
    }
    let row = serde_json::json!({"agent":agent,"id":id});
    let mut turns = vec![];
    sample_sessions(&[&row], true, |_, out| turns = out.3.unwrap_or_default());
    turns
}

fn sample_sessions(
    sessions: &[&Value],
    review: bool,
    mut visit: impl FnMut(&Value, RecentAnswers),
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
            .filter(|(s, _)| !s.hints.child && s.hints.routine.is_none())
            .map(|(s, path)| (s.id, path))
            .collect();
        Some((root, paths))
    };
    let my_index = || {
        let home = myagents::home_dir()?;
        let root = home.join("sessions-v2");
        if !regular_path(&home, true) || !regular_path(&root, true) {
            return None;
        }
        let data = myagents::merged_index(&home, &mut vec![]).ok()?;
        let ids: std::collections::HashSet<_> = myagents::sessions_from_index(&data)
            .ok()?
            .into_iter()
            .filter(|s| s.detail == "桌面会话")
            .map(|s| s.id)
            .collect();
        Some((root, ids))
    };
    let codex = has("codex").then(codex_index).flatten();
    let my = has("myagents").then(my_index).flatten();
    let dsh = dsh::index_dir()
        .ok()
        .filter(|d| has("dsh") && crate::cli::directory(d));
    for session in sessions {
        if trellis_local::budget::expired() {
            return true;
        }
        let id = session["id"].as_str().unwrap_or("");
        if id.is_empty()
            || id.len() > 256
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            continue;
        }
        let mut out = RecentAnswers::default();
        if review {
            out.3 = Some(vec![]);
        }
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
                if !review
                    && codex::rollout_path(root, path, id)
                        .is_some_and(|p| p.extension().is_some_and(|x| x == "zst"))
                {
                    continue;
                }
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
                let Ok(file) = storage::open_regular(&path) else {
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
        if !out.0.is_empty() || !out.1.is_empty() || !out.2.is_empty() {
            visit(session, out);
        }
    }
    truncated
}
