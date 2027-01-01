//! Local, on-demand DSH checks. The regular scanner never opens these files.
//! Project reading and manual file inspection have separate projections.
use crate::{
    file_cache,
    project_continuity::{note, version as note_version},
    project_scope::{Activity, Evidence},
};
use ruzstd::decoding::{FrameDecoder, StreamingDecoder};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};
use trellis_local::storage;

const MIB: usize = 1024 * 1024;
const FILE_BYTES: usize = 16 * MIB;
const EXPANDED_BYTES: usize = 64 * MIB;
const FRAME_BYTES: usize = MIB;
const FRAMES: usize = 16384;

pub(crate) struct Budget {
    compressed: usize,
    expanded: usize,
    frames: usize,
    slots: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            compressed: 64 * MIB,
            expanded: 256 * MIB,
            frames: 65536,
            slots: 128,
        }
    }
}

impl Budget {
    /// Recover user passages for an opened project without granting tool
    /// events any weight. Only the bounded, filtered outline can leave here.
    pub(crate) fn passages(
        &mut self,
        requested: &HashMap<String, (String, String)>,
    ) -> HashMap<String, crate::project_outline::Outline> {
        let mut output = HashMap::new();
        if requested.is_empty() || requested.len() > self.slots {
            return output;
        }
        self.slots -= requested.len();
        let Ok(home) = trellis_local::client_paths::dsh() else {
            return output;
        };
        let ids = requested.keys().cloned().collect();
        let Some(dirs) = selected(&home.join("sessions"), &ids) else {
            return output;
        };
        for (id, dir) in dirs {
            let Some((path, version)) = session_file(&dir) else {
                continue;
            };
            let Some(before) = file_cache::stamp(&path) else {
                continue;
            };
            let (workspace, updated) = &requested[&id];
            let Some(previews) = crate::dsh::previews(&id, workspace, updated) else {
                continue;
            };
            let key = file_cache::fingerprint((&id, workspace, updated, &previews));
            let answer = file_cache::read(&path, "dsh-passages", key, || {
                let bytes =
                    storage::read_limited(&path, FILE_BYTES.min(self.compressed) as u64).ok()?;
                self.compressed -= bytes.len();
                let mut reading = crate::project_outline::Outline::default();
                let mut parser = Session {
                    previews: Some(previews),
                    ..Default::default()
                };
                parser.decode(
                    &bytes,
                    &id,
                    version,
                    &mut self.expanded,
                    &mut self.frames,
                    |item| {
                        if let Input::Text(text, at) = item {
                            reading.see_at(text, at);
                        }
                    },
                )?;
                Some(reading)
            });
            if let Some(reading) = answer.filter(|_| file_cache::stamp(&path) == Some(before)) {
                output.insert(id, reading);
            }
        }
        output
    }

    pub(crate) fn collect(&mut self, ids: &HashSet<String>) -> HashMap<String, Evidence> {
        let mut output = HashMap::new();
        if ids.is_empty() || ids.len() > self.slots {
            return output;
        }
        self.slots -= ids.len();
        let Ok(home) = trellis_local::client_paths::dsh() else {
            return output;
        };
        let Some(dirs) = selected(&home.join("sessions"), ids) else {
            return output;
        };
        for (id, dir) in dirs {
            let Some((path, version)) = session_file(&dir) else {
                continue;
            };
            let Some(before) = file_cache::stamp(&path) else {
                continue;
            };
            let evidence = file_cache::read(&path, "dsh-evidence", &id, || {
                let bytes =
                    storage::read_limited(&path, FILE_BYTES.min(self.compressed) as u64).ok()?;
                self.compressed -= bytes.len();
                let mut activity = Activity::default();
                decode(
                    &bytes,
                    &id,
                    version,
                    &mut self.expanded,
                    &mut self.frames,
                    |item| match item {
                        Input::Text(s, at) => activity.user_at(s, at),
                        Input::Command => activity.command(),
                        Input::File(path, write, turn, at, version) => {
                            activity.file_at(path, write, turn, at, version)
                        }
                    },
                )?;
                Some(activity.finish())
            });
            if let Some(evidence) = evidence.filter(|_| file_cache::stamp(&path) == Some(before)) {
                output.insert(id, evidence);
            }
        }
        output
    }
}

// Complete the bounded directory walk before opening anything. An ID in two
// workspaces must never be resolved by filesystem enumeration order.
fn selected(root: &Path, ids: &HashSet<String>) -> Option<Vec<(String, PathBuf)>> {
    if !storage::directory(root).ok()? {
        return None;
    }
    let mut remaining = 50000usize;
    let mut matches = HashMap::new();
    for workspace in fs::read_dir(root).ok()? {
        if trellis_local::budget::expired() {
            return None;
        }
        remaining = remaining.checked_sub(1)?;
        let workspace = workspace.ok()?;
        if !workspace.file_type().ok()?.is_dir()
            || !storage::regular(&workspace.path(), true).ok()?
        {
            continue;
        }
        for entry in fs::read_dir(workspace.path()).ok()? {
            remaining = remaining.checked_sub(1)?;
            let entry = entry.ok()?;
            let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !ids.contains(&id)
                || !id.strip_prefix("session-").is_some_and(|s| {
                    uuid::Uuid::parse_str(s).is_ok_and(|u| u.hyphenated().to_string() == s)
                })
            {
                continue;
            }
            matches
                .entry(id)
                .and_modify(|p| *p = None)
                .or_insert(Some(entry.path()));
        }
    }
    let mut result: Vec<_> = matches
        .into_iter()
        .filter_map(|(id, dir)| Some((id, dir?)))
        .collect();
    result.sort_unstable();
    Some(result)
}

fn session_file(dir: &Path) -> Option<(PathBuf, u8)> {
    if !storage::directory(dir).ok()? {
        return None;
    }
    let mut file = None;
    for (n, entry) in fs::read_dir(dir).ok()?.enumerate() {
        if n >= 64 {
            return None;
        }
        let entry = entry.ok()?;
        let name = entry.file_name();
        let name = name.to_str()?;
        if name.starts_with("session.v") && name.ends_with(".jsonl.zstd") {
            if file.is_some() || !storage::regular(&entry.path(), false).ok()? {
                return None;
            }
            let version = match name {
                "session.v3.jsonl.zstd" => 3,
                "session.v4.jsonl.zstd" => 4,
                _ => return None,
            };
            file = Some((entry.path(), version));
        }
    }
    file
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    version: u8,
    id: &'a str,
    is_seeded: bool,
    delegation_depth: u32,
}
#[derive(Deserialize)]
struct Event<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    seq: u64,
    time: Option<&'a RawValue>,
    #[serde(borrow)]
    data: Option<&'a RawValue>,
}
#[derive(Deserialize)]
struct Turn {
    turn: u64,
}
#[derive(Deserialize)]
struct Source<'a> {
    kind: &'a str,
    #[serde(rename = "callId")]
    call: Option<&'a str>,
}
#[derive(Deserialize)]
struct User<'a> {
    role: &'a str,
    #[serde(borrow)]
    source: Source<'a>,
    content: &'a RawValue,
}
#[derive(Deserialize)]
struct Part<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    text: Option<&'a RawValue>,
}
#[derive(Deserialize)]
struct Call<'a> {
    turn: u64,
    step: u64,
    #[serde(rename = "callId")]
    id: &'a str,
    name: &'a str,
    arguments: &'a RawValue,
}
#[derive(Deserialize)]
struct Argument {
    file_path: String,
}
#[derive(Deserialize)]
struct ResultEvent<'a> {
    turn: u64,
    step: u64,
    #[serde(borrow)]
    message: Receipt<'a>,
    meta: Option<&'a RawValue>,
}
#[derive(Deserialize)]
struct ImagePath {
    path: String,
}

// Only complete, matching handoff notes have comparable versions. A damaged
// optional payload must not discard an otherwise verified operation.
const NOTE_BYTES: usize = 64 * 1024;
const NOTE_LINES: usize = 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteNote {
    #[serde(rename = "file_path")]
    _path: serde::de::IgnoredAny,
    content: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadNote {
    #[serde(rename = "file_path")]
    _path: serde::de::IgnoredAny,
    offset: Option<usize>,
    limit: Option<usize>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NoteMeta {
    path: String,
    offset: usize,
    total_lines: usize,
    #[serde(default, alias = "isTruncated", alias = "partial")]
    truncated: bool,
    lines: Vec<NoteLine>,
}
#[derive(Deserialize)]
struct NoteLine {
    number: usize,
    text: String,
    #[serde(default, alias = "isTruncated")]
    truncated: bool,
}

enum Note {
    Read { limit: usize },
    Written(String),
}

impl Note {
    fn prepare(name: &str, path: &str, args: &str) -> Option<Self> {
        if args.len() > 2 * NOTE_BYTES || !note(path) {
            return None;
        }
        match name {
            "write" => {
                let body: WriteNote = serde_json::from_str(args).ok()?;
                if body.content.len() > NOTE_BYTES {
                    return None;
                }
                // Hold just the version until a successful receipt arrives.
                note_version(&body.content).map(Self::Written)
            }
            "read" => {
                let read: ReadNote = serde_json::from_str(args).ok()?;
                (read.offset.unwrap_or(1) == 1).then_some(Self::Read {
                    limit: read.limit.unwrap_or(NOTE_LINES).min(NOTE_LINES),
                })
            }
            _ => None,
        }
    }

    fn confirmed(self, path: &str, meta: Option<&RawValue>) -> Option<String> {
        let limit = match self {
            Self::Written(version) => {
                if let Some(raw) = meta {
                    let target: ImagePath = serde_json::from_str(raw.get()).ok()?;
                    if target.path != path {
                        return None;
                    }
                }
                return Some(version);
            }
            Self::Read { limit } => limit,
        };
        let raw = meta?.get();
        if raw.len() > 2 * NOTE_BYTES {
            return None;
        }
        let m: NoteMeta = serde_json::from_str(raw).ok()?;
        if m.path != path
            || m.offset != 1
            || m.truncated
            || m.total_lines == 0
            || m.total_lines > limit
            || m.total_lines != m.lines.len()
        {
            return None;
        }
        let mut text = String::new();
        for (i, line) in m.lines.into_iter().enumerate() {
            if line.number != i + 1 || line.truncated || line.text.contains(['\r', '\n']) {
                return None;
            }
            if i > 0 {
                text.push('\n');
            }
            if text.len() + line.text.len() > NOTE_BYTES {
                return None;
            }
            text.push_str(&line.text);
        }
        note_version(&text)
    }
}
#[derive(Deserialize)]
struct Receipt<'a> {
    role: &'a str,
    #[serde(borrow)]
    source: Source<'a>,
    #[serde(rename = "toolCallId")]
    id: Option<&'a str>,
    #[serde(rename = "isError")]
    error: Option<bool>,
    content: Option<&'a RawValue>,
}
#[derive(Deserialize)]
struct LegacyResult<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(rename = "toolCallId")]
    id: &'a str,
    #[serde(rename = "isError")]
    error: bool,
}

impl<'a> Receipt<'a> {
    fn checked(self, version: u8) -> Option<(&'a str, bool)> {
        // v3 wraps a tool result in a user-role message. It can never
        // supply a user instruction, even when the tool returns text.
        let (id, error) = match (version, self.role, self.id, self.error) {
            (4, "tool", Some(id), Some(error)) => (id, error),
            (3, "user", None, None) => {
                let [result]: [LegacyResult<'_>; 1] =
                    serde_json::from_str(self.content?.get()).ok()?;
                if result.kind != "tool-result" {
                    return None;
                }
                (result.id, result.error)
            }
            _ => return None,
        };
        (self.source.kind == "tool" && self.source.call == Some(id)).then_some((id, error))
    }
}

// No filesystem lookups and no relative paths. A tool's working directory
// can differ from both the session's initial and its last recorded cwd.
fn absolute(path: &str) -> bool {
    if path.len() > 4096 || path.chars().any(char::is_control) {
        return false;
    }
    let p = path.replace('\\', "/");
    let rest =
        if p.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) && p.get(1..3) == Some(":/") {
            &p[3..]
        } else if path.starts_with('/') {
            &p[1..]
        } else {
            return false;
        };
    !rest.contains([':', '*', '?', '"', '<', '>', '|'])
        && rest.split('/').all(|part| {
            !matches!(part, "" | "." | "..") && part.trim() == part && !part.ends_with('.')
        })
}

enum Input<'a> {
    Command,
    Text(&'a str, i64),
    File(&'a str, bool, u64, i64, Option<String>),
}
struct Pending {
    turn: u64,
    step: u64,
    command: bool,
    image: bool,
    file: Option<(String, bool, Option<Note>)>,
}
#[derive(Default)]
struct Session {
    seq: u64,
    turn: u64,
    open: bool,
    user: bool,
    // In reading mode validate the native turn number, start sequence and
    // visible prompt prefix. Never interpret a command or receipt in this mode.
    previews: Option<Vec<(u64, String)>>,
    // Keep a tombstone after matching. Duplicate calls or results invalidate
    // the session even if the first pair had already appeared successful.
    calls: HashMap<String, Option<Pending>>,
}

impl Session {
    fn event(&mut self, e: Event<'_>, version: u8, emit: &mut impl FnMut(Input<'_>)) -> Option<()> {
        if self.seq != e.seq || self.seq >= 32768 {
            return None;
        }
        self.seq += 1;
        let at = e
            .time
            .and_then(|t| serde_json::from_str::<i64>(t.get()).ok())
            .unwrap_or(0);
        match e.kind {
            "session" => return None,
            "turn/start" | "turn/end" => {
                let Turn { turn } = serde_json::from_str(e.data?.get()).ok()?;
                if e.kind == "turn/start" {
                    if self.open || turn != self.turn + 1 {
                        return None;
                    }
                    self.turn = turn;
                    if let Some(previews) = &self.previews {
                        if previews.get(turn as usize - 1)?.0 != e.seq {
                            return None;
                        }
                    }
                    self.user = false;
                    self.open = true;
                } else if self.open && self.turn == turn {
                    if !self.user
                        && self
                            .previews
                            .as_ref()
                            .is_some_and(|v| !v[turn as usize - 1].1.is_empty())
                    {
                        return None;
                    }
                    self.open = false;
                } else {
                    return None;
                }
            }
            "user/message" => {
                let u: User<'_> = serde_json::from_str(e.data?.get()).ok()?;
                if self.open
                    && u.role == "user"
                    && u.source.kind == "user"
                    && u.source.call.is_none()
                {
                    // A genuine image-only prompt can also precede a file
                    // operation in the explicit file audit.
                    if self.previews.is_none() {
                        self.user = true;
                    }
                    let parts: Vec<Part<'_>> = serde_json::from_str(u.content.get()).ok()?;
                    let mut message = String::new();
                    for part in parts {
                        if part.kind == "text" {
                            let text: String = serde_json::from_str(part.text?.get()).ok()?;
                            if !message.is_empty() {
                                message.push('\n');
                            }
                            message.push_str(&text);
                        }
                    }
                    if !message.is_empty() {
                        if let Some(previews) = &self.previews {
                            let expected = &previews[self.turn as usize - 1].1;
                            if at <= 0
                                || (!self.user
                                    && !message
                                        .split_whitespace()
                                        .collect::<Vec<_>>()
                                        .join(" ")
                                        .starts_with(expected))
                            {
                                return None;
                            }
                        }
                        self.user = true;
                        emit(Input::Text(&message, at));
                    }
                }
            }
            "tool/call" | "tool/result" if self.previews.is_some() => {}
            "tool/call" => {
                let c: Call<'_> = serde_json::from_str(e.data?.get()).ok()?;
                if !self.open
                    || c.turn != self.turn
                    || c.step == 0
                    || self.calls.len() >= 4096
                    || c.id.is_empty()
                    || c.id.len() > 256
                    || self.calls.contains_key(c.id)
                {
                    return None;
                }
                let file =
                    if self.user && matches!(c.name, "read" | "read_image" | "write" | "edit") {
                        let args: String = serde_json::from_str(c.arguments.get()).ok()?;
                        let Argument { file_path } = serde_json::from_str(&args).ok()?;
                        absolute(&file_path).then(|| {
                            let note = Note::prepare(c.name, &file_path, &args);
                            (file_path, matches!(c.name, "write" | "edit"), note)
                        })
                    } else {
                        None
                    };
                self.calls.insert(
                    c.id.to_owned(),
                    Some(Pending {
                        turn: c.turn,
                        step: c.step,
                        command: self.user && c.name == "pwsh",
                        image: c.name == "read_image",
                        file,
                    }),
                );
            }
            "tool/result" => {
                let r: ResultEvent<'_> = serde_json::from_str(e.data?.get()).ok()?;
                let (id, error) = r.message.checked(version)?;
                let c = self.calls.get_mut(id)?.take()?;
                if !self.open || r.turn != self.turn || r.turn != c.turn || r.step != c.step {
                    return None;
                }
                if c.command && !error {
                    emit(Input::Command);
                }
                if let Some((path, write, note)) = c.file.filter(|_| !error) {
                    if c.image
                        && !r
                            .meta
                            .and_then(|m| serde_json::from_str::<ImagePath>(m.get()).ok())
                            .is_some_and(|v| v.path == path)
                    {
                        return Some(());
                    }
                    let note_id = note.and_then(|value| value.confirmed(&path, r.meta));
                    emit(Input::File(&path, write, c.turn, at, note_id));
                }
            }
            _ => {}
        }
        Some(())
    }
}

fn decode(
    bytes: &[u8],
    id: &str,
    version: u8,
    expanded: &mut usize,
    frames: &mut usize,
    emit: impl FnMut(Input<'_>),
) -> Option<()> {
    Session::default().decode(bytes, id, version, expanded, frames, emit)
}

impl Session {
    fn decode(
        &mut self,
        mut bytes: &[u8],
        id: &str,
        version: u8,
        expanded: &mut usize,
        frames: &mut usize,
        mut emit: impl FnMut(Input<'_>),
    ) -> Option<()> {
        let mut decoder = FrameDecoder::new();
        decoder.set_max_window_size((4 * MIB) as u64);
        let mut remaining = EXPANDED_BYTES;
        let mut frame = Vec::new();
        let mut header = false;
        for _ in 0..FRAMES {
            if trellis_local::budget::expired() {
                return None;
            }
            if bytes.is_empty() {
                break;
            }
            *frames = frames.checked_sub(1)?;
            let before = bytes.len();
            let cap = FRAME_BYTES.min(remaining).min(*expanded);
            frame.clear();
            let stream = StreamingDecoder::new_with_decoder(&mut bytes, &mut decoder).ok()?;
            stream.take(cap as u64 + 1).read_to_end(&mut frame).ok()?;
            *expanded = expanded.saturating_sub(frame.len());
            if frame.len() > cap
                || !frame.ends_with(b"\n")
                || before <= bytes.len()
                || !decoder.is_finished()
                || (decoder.content_size() != 0 && decoder.content_size() != frame.len() as u64)
                || decoder
                    .get_checksum_from_data()
                    .is_some_and(|v| decoder.get_calculated_checksum() != Some(v))
            {
                return None;
            }
            remaining -= frame.len();
            for line in std::str::from_utf8(&frame).ok()?.lines() {
                if !header {
                    let h: Header<'_> = serde_json::from_str(line).ok()?;
                    if h.kind != "session"
                        || h.id != id
                        || h.version != version
                        || h.is_seeded
                        || h.delegation_depth != 0
                    {
                        return None;
                    }
                    header = true;
                } else {
                    self.event(serde_json::from_str(line).ok()?, version, &mut emit)?;
                }
            }
        }
        (bytes.is_empty()
            && self.turn > 0
            && !self.open
            && self
                .previews
                .as_ref()
                .is_none_or(|v| v.len() as u64 == self.turn)
            && self.calls.values().all(Option::is_none))
        .then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruzstd::encoding::{compress_to_vec, CompressionLevel};
    use serde_json::{json, Value};

    fn rows(version: u8) -> Vec<Value> {
        let receipt = if version == 3 {
            json!({"role":"user","source":{"kind":"tool","callId":"a"},
                "content":[{"type":"tool-result","toolCallId":"a","isError":false,
                    "content":[{"type":"text","text":"tool output"}]}]})
        } else {
            json!({"role":"tool","source":{"kind":"tool","callId":"a"},"toolCallId":"a",
                "isError":false,"content":[{"type":"text","text":"tool output"}]})
        };
        vec![
            json!({"type":"session","version":version,"id":"test","isSeeded":false,"delegationDepth":0}),
            json!({"seq":0,"type":"turn/start","data":{"turn":1}}),
            json!({"seq":1,"type":"user/message","data":{"source":{"kind":"agent-instructions"},
                "role":"user","content":[{"type":"text","text":"injected"}]}}),
            json!({"seq":2,"type":"user/message","data":{"source":{"kind":"user"},
                "role":"user","content":[{"type":"image","text":"ignored"},{"type":"text","text":"request"}]}}),
            json!({"seq":3,"type":"assistant/message","data":{"role":"assistant","text":"ignored"}}),
            json!({"seq":4,"type":"tool/call","data":{"turn":1,"step":2,"callId":"a","name":"edit",
                "arguments":json!({"file_path":"D:/Project/test.rs","new_string":"ignored"}).to_string()}}),
            json!({"seq":5,"type":"tool/result","data":{"turn":1,"step":2,"message":receipt}}),
            json!({"seq":6,"type":"turn/end","data":{"turn":1}}),
        ]
    }

    fn frames(rows: &[Value]) -> Vec<u8> {
        rows.chunks(3)
            .flat_map(|chunk| {
                let text = chunk
                    .iter()
                    .map(|row| format!("{row}\n"))
                    .collect::<String>();
                compress_to_vec(text.as_bytes(), CompressionLevel::Uncompressed)
            })
            .collect()
    }
    fn read(bytes: &[u8], version: u8) -> Option<Vec<String>> {
        let mut result = Vec::new();
        let (mut expanded, mut available) = (EXPANDED_BYTES, FRAMES);
        decode(
            bytes,
            "test",
            version,
            &mut expanded,
            &mut available,
            |item| {
                result.push(match item {
                    Input::Text(text, _) => text.to_owned(),
                    Input::Command => "command".into(),
                    Input::File(path, write, turn, _, _) => format!("{path} {write} {turn}"),
                })
            },
        )?;
        Some(result)
    }

    #[test]
    fn recovery_requires_the_matching_complete_turn_and_never_yields_tool_evidence() {
        let mut data = rows(4);
        data[3]["time"] = json!(123);
        data[6]["data"] = json!({"unsupported_receipt":"never a request"});
        let recover = |data: &[Value], seq, prefix: &str| {
            let mut session = Session {
                previews: Some(vec![(seq, prefix.to_string())]),
                ..Default::default()
            };
            let mut lines = vec![];
            let (mut expanded, mut available) = (EXPANDED_BYTES, FRAMES);
            session.decode(
                &frames(data),
                "test",
                4,
                &mut expanded,
                &mut available,
                |item| {
                    let Input::Text(line, at) = item else {
                        panic!("unexpected receipt")
                    };
                    lines.push((line.to_owned(), at));
                },
            )?;
            Some(lines)
        };
        assert_eq!(
            recover(&data, 0, "req"),
            Some(vec![("request".into(), 123)])
        );
        assert!(read(&frames(&data), 4).is_none());
        assert!(recover(&data, 0, "other").is_none());
        assert!(recover(&data, 1, "req").is_none());
        assert!(recover(&data[..7], 0, "req").is_none());
        data[0]["delegationDepth"] = json!(1);
        assert!(recover(&data, 0, "req").is_none());
    }

    #[test]
    #[ignore = "reads a selected local DSH conversation; never prints text"]
    fn replay_dsh_passage() {
        let suffix = std::env::var("TRELLIS_REVIEW_SESSION").unwrap();
        assert!(suffix.len() >= 8);
        let expected = std::env::var("TRELLIS_REVIEW_PHRASE").unwrap();
        assert!(!expected.is_empty());
        let selected: Vec<_> = crate::dsh::scan()
            .unwrap()
            .into_iter()
            .filter(|s| s.id.ends_with(&suffix))
            .collect();
        assert_eq!(selected.len(), 1);
        let s = &selected[0];
        let request = HashMap::from([(s.id.clone(), (s.workspace.clone(), s.updated_at.clone()))]);
        let result = Budget::default().passages(&request);
        let outline = result.get(&s.id).expect("no verified projection");
        assert!(
            serde_json::to_value(outline).unwrap()["story"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["at"].as_i64() > Some(0)
                    && p["line"].as_str().unwrap().contains(&expected))
        );
    }

    #[test]
    fn joins_a_single_user_message_and_timestamps_the_receipt_not_the_call() {
        let mut data = rows(4);
        data[3]["data"]["content"] = json!([
            {"type":"text","text":"继续上次工作"},
            {"type":"image","text":"ignored"},
            {"type":"text","text":"但不要继续修改插件"}
        ]);
        for at in [0, 1_700_000_000_000_i64] {
            let expected = if at == 0 { 0 } else { at + 300 };
            if at > 0 {
                data[3]["time"] = json!(at);
                data[5]["time"] = json!(at + 100);
                data[6]["time"] = json!(expected);
            }
            let (mut messages, mut files) = (0, 0);
            let (mut expanded, mut available) = (EXPANDED_BYTES, FRAMES);
            decode(
                &frames(&data),
                "test",
                4,
                &mut expanded,
                &mut available,
                |item| match item {
                    Input::Text(text, time) => {
                        assert_eq!(text, "继续上次工作\n但不要继续修改插件");
                        assert_eq!(time, at);
                        messages += 1;
                    }
                    Input::File(_, true, 1, time, None) => {
                        assert_eq!(time, expected);
                        files += 1;
                    }
                    _ => panic!("unexpected evidence"),
                },
            )
            .unwrap();
            assert_eq!((messages, files), (1, 1));
        }
    }

    const FIRST: &str = "本次已核对月报中的币种和小数位，保留了原表格和逐项核对清单。后续应使用相同的时间范围和单位。";
    const SECOND: &str = "交接时请从第二张工作表继续核实季度数据，待确认的异常值已经单独列出，暂时保留旧版本以便复查。";
    fn note_rows(name: &str, path: &str) -> Vec<Value> {
        let mut data = rows(4);
        let mut args = json!({"file_path":path});
        if name != "read" {
            args["content"] = json!(format!("{FIRST}\n{SECOND}"));
        }
        data[5]["data"]["name"] = json!(name);
        data[5]["data"]["arguments"] = json!(args.to_string());
        data[6]["data"]["meta"] = json!({"path":path, "offset":1, "totalLines":2,
            "lines":[{"number":1,"text":FIRST},{"number":2,"text":SECOND}]});
        data
    }

    // Every fixture here is still one successful file operation, even when
    // its optional version cannot be established.
    fn observed_note(data: &[Value]) -> Option<String> {
        let (mut expanded, mut available) = (EXPANDED_BYTES, FRAMES);
        let mut seen = Vec::new();
        decode(
            &frames(data),
            "test",
            4,
            &mut expanded,
            &mut available,
            |item| {
                if let Input::File(_, _, _, _, version) = item {
                    seen.push(version);
                }
            },
        )
        .unwrap();
        assert_eq!(seen.len(), 1);
        seen.pop().unwrap()
    }

    #[test]
    fn complete_reads_match_whole_writes_only_for_handoff_notes() {
        let expected = note_version(&format!("{FIRST}\n{SECOND}"));
        assert!(expected.is_some());
        for name in ["MEMORY.md", "HANDOFF.md", "交接.md"] {
            let path = format!("D:/Work/{name}");
            let mut write = note_rows("write", &path);
            write[6]["data"]["meta"] = json!({"path":path});
            assert_eq!(observed_note(&write), expected);
            assert_eq!(observed_note(&note_rows("read", &path)), expected);
            assert!(observed_note(&note_rows("edit", &path)).is_none());
            write[6]["data"]["meta"]["path"] = json!("D:/Other/MEMORY.md");
            assert!(observed_note(&write).is_none());
        }
        for tool in ["read", "write"] {
            assert!(observed_note(&note_rows(tool, "D:/Work/README.md")).is_none());
        }
    }

    #[test]
    fn partial_or_misaligned_notes_preserve_the_operation_without_a_version() {
        let path = "D:/Work/MEMORY.md";
        for (key, value) in [
            ("/path", json!("D:/Other/MEMORY.md")),
            ("/offset", json!(2)),
            ("/totalLines", json!(3)),
            ("/lines/0/number", json!(2)),
            ("/lines/1/number", json!(1)),
            ("/lines/1/number", json!(3)),
            ("/lines/1/text", Value::Null),
            ("/lines/1/text", json!(format!("{FIRST}\n{SECOND}"))),
            ("/lines/1/text", json!("x".repeat(NOTE_BYTES + 1))),
        ] {
            let mut data = note_rows("read", path);
            *data[6]["data"]["meta"].pointer_mut(key).unwrap() = value;
            assert!(observed_note(&data).is_none(), "{key}");
        }
        let mut data = note_rows("read", path);
        data[6]["data"]["meta"]["truncated"] = json!(true);
        assert!(observed_note(&data).is_none());
        data[6]["data"]["meta"] = Value::Null;
        data[6]["data"]["message"]["content"] =
            json!([{"type":"text","text":format!("{FIRST}\n{SECOND}")}]);
        assert!(observed_note(&data).is_none());
        for (name, args) in [
            ("read", json!({"file_path":path,"limit":1})),
            ("read", json!({"file_path":path,"offset":2})),
            (
                "write",
                json!({"file_path":path,"content":FIRST,"append":true}),
            ),
            ("write", json!({"file_path":path,"new_string":FIRST})),
        ] {
            let mut data = note_rows(name, path);
            data[5]["data"]["arguments"] = json!(args.to_string());
            assert!(observed_note(&data).is_none());
        }
    }

    #[test]
    fn only_real_users_and_matched_successful_absolute_file_operations() {
        for version in [3, 4] {
            let mut data = rows(version);
            for (name, write) in [("read", false), ("write", true), ("edit", true)] {
                data[5]["data"]["name"] = json!(name);
                assert_eq!(
                    read(&frames(&data), version).unwrap(),
                    vec![
                        "request".to_string(),
                        format!("D:/Project/test.rs {write} 1")
                    ]
                );
            }
            data[3]["data"]["source"]["kind"] = json!("plugin");
            assert!(read(&frames(&data), version).unwrap().is_empty());
        }
        for name in ["grep", "shell", "read_image"] {
            let mut data = rows(4);
            data[5]["data"]["name"] = json!(name);
            assert_eq!(read(&frames(&data), 4).unwrap(), ["request"]);
        }
        let mut data = rows(4);
        data[5]["data"]["name"] = json!("read_image");
        data[6]["data"]["meta"] = json!({"path":"D:/Project/test.rs"});
        assert_eq!(
            read(&frames(&data), 4).unwrap(),
            ["request", "D:/Project/test.rs false 1"]
        );
        data[6]["data"]["meta"]["path"] = json!("D:/Other/test.rs");
        assert_eq!(read(&frames(&data), 4).unwrap(), ["request"]);
        data[5]["data"]["name"] = json!("pwsh");
        assert_eq!(read(&frames(&data), 4).unwrap(), ["request", "command"]);
        let mut data = rows(4);
        data[6]["data"]["message"]["isError"] = json!(true);
        assert_eq!(read(&frames(&data), 4).unwrap(), ["request"]);
        for path in [
            "./rel",
            "D:rel",
            "//host/share/file",
            "C:/a/../b",
            "C:/a:b",
            r"\relative",
        ] {
            assert!(!absolute(path));
        }
        assert!(absolute("/work/app/test.rs") && absolute(r"C:\app\test.rs"));
    }

    #[test]
    fn mismatched_or_corrupt_tail_never_keeps_partial_evidence() {
        let data = rows(4);
        let bytes = frames(&data);
        assert!(read(&bytes, 3).is_none());
        assert!(read(&bytes[..bytes.len() - 1], 4).is_none());
        assert!(read(&frames(&data[..7]), 4).is_none());
        for (row, key, value) in [
            (0, "/id", json!("other")),
            (0, "/isSeeded", json!(true)),
            (0, "/delegationDepth", json!(1)),
            (6, "/data/message/source/callId", json!("other")),
            (6, "/data/message/toolCallId", json!("other")),
            (6, "/data/message/isError", Value::Null),
            (6, "/data/message/source/kind", json!("user")),
            (6, "/data/turn", json!(2)),
            (6, "/data/step", json!(1)),
            (7, "/seq", json!(5)),
        ] {
            let mut broken = data.clone();
            *broken[row].pointer_mut(key).unwrap() = value;
            assert!(read(&frames(&broken), 4).is_none(), "{key}");
        }
        for repeated in [5, 6] {
            let mut broken = data.clone();
            let mut duplicate = broken[repeated].clone();
            duplicate["seq"] = json!(6);
            broken[7]["seq"] = json!(7);
            broken.insert(7, duplicate);
            assert!(read(&frames(&broken), 4).is_none());
        }
        for (mut bytes_left, mut frames_left) in [(1, FRAMES), (EXPANDED_BYTES, 2)] {
            assert!(decode(&bytes, "test", 4, &mut bytes_left, &mut frames_left, |_| {}).is_none());
        }
    }

    #[test]
    fn resolves_only_a_unique_selected_native_session_and_version() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(uuid::Uuid::new_v4().to_string());
        let id = format!("session-{}", uuid::Uuid::new_v4());
        let ids = HashSet::from([id.clone(), "session-unknown".into()]);
        let dir = root.join("a").join(&id);
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(root.join("a").join("session-unknown")).unwrap();
        fs::create_dir_all(
            root.join("a")
                .join(format!("session-{}", uuid::Uuid::new_v4())),
        )
        .unwrap();
        assert_eq!(selected(&root, &ids).unwrap(), [(id.clone(), dir.clone())]);
        fs::write(dir.join("session.v4.jsonl.zstd"), []).unwrap();
        assert_eq!(session_file(&dir).unwrap().1, 4);
        fs::write(dir.join("session.v3.jsonl.zstd"), []).unwrap();
        assert!(session_file(&dir).is_none());
        fs::create_dir_all(root.join("b").join(&id)).unwrap();
        assert!(selected(&root, &ids).unwrap().is_empty());
        fs::remove_dir_all(root).unwrap();
    }
}
