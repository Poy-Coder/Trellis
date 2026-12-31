//! A shared Claude log can fill a gap in an indexed MyAgents session.
//! Keep only project evidence. Never follow paths or commands in a log.
use crate::{
    project_scope::{Activity, Evidence},
    Session,
};
use serde::{de::IgnoredAny, Deserialize};
use serde_json::value::RawValue;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use trellis_local::storage;

const FILE_LIMIT: u64 = 10 * 1024 * 1024;
const TOTAL_LIMIT: u64 = 64 * 1024 * 1024;

fn valid(id: &str) -> bool {
    id.len() == 36 && uuid::Uuid::try_parse(id).is_ok()
}

fn candidate(s: &Session) -> bool {
    s.agent == "myagents"
        && s.hints.shared_sdk == Some(true)
        && !s.hints.child
        && !s.hints.forwarded
        && s.hints.routine.is_none()
        && valid(&s.id)
        && !s.workspace.is_empty()
}

pub(crate) fn collect(sessions: &mut [Session]) {
    if !sessions
        .iter()
        .any(|s| candidate(s) && crate::project_scope::folder(&s.workspace).is_none())
    {
        return;
    }
    let Some(home) = crate::myagents::home_dir() else {
        return;
    };
    let Some(config) = crate::client_dirs::claude_roots()
        .ok()
        .and_then(|r| r.projects_home)
    else {
        return;
    };
    fill(
        sessions,
        &home.join("sessions-v2"),
        &config.join("projects"),
    );
}

fn fill(sessions: &mut [Session], v2: &Path, root: &Path) {
    // A linked or unreadable V2 store is not proof that a log is missing.
    if storage::directory(v2).is_err() {
        return;
    }
    let mut seen = HashSet::new();
    let mut excluded = HashSet::new();
    for s in sessions.iter() {
        let id = s.id.to_ascii_lowercase();
        if s.agent == "claude-code" || (s.agent == "myagents" && !seen.insert(id.clone())) {
            excluded.insert(id);
        }
    }
    let missing_v2 = |s: &Session| {
        matches!(
            storage::regular(&v2.join(format!("{}.jsonl", s.id)), false),
            Ok(false)
        )
    };
    let mut pending: Vec<_> = sessions
        .iter_mut()
        .filter(|s| candidate(s) && !excluded.contains(&s.id.to_ascii_lowercase()))
        .map(|s| (crate::project_scope::folder(&s.workspace).is_some(), s))
        .filter(|(peer, s)| *peer || missing_v2(s))
        .collect();
    if pending.iter().all(|(peer, _)| *peer) {
        return;
    }
    let Ok(files) = crate::cli::project_transcripts(root, valid) else {
        return;
    };
    let mut paths = HashMap::new();
    for (_, id, path) in files {
        paths
            .entry(id.to_ascii_lowercase())
            .and_modify(|p| *p = None)
            .or_insert(Some(path));
    }
    // Shared directories get first claim on the byte budget. A dedicated
    // workspace must match evidence from one of those sessions before I/O.
    pending.sort_by(|(x, a), (y, b)| x.cmp(y).then_with(|| b.updated_at.cmp(&a.updated_at)));
    let mut budget = TOTAL_LIMIT;
    let mut targets: Vec<&Evidence> = Vec::new();
    for (peer, s) in pending {
        if peer
            && !targets.iter().any(|e| {
                crate::project_continuity::needs_peer(e, &s.workspace, &s.id, &s.updated_at)
            })
        {
            continue;
        }
        let Some(Some(path)) = paths.get(&s.id.to_ascii_lowercase()) else {
            continue;
        };
        if peer && !missing_v2(s) {
            continue;
        }
        let Ok(meta) = path.symlink_metadata() else {
            continue;
        };
        let size = meta.len();
        if size == 0 || size > FILE_LIMIT.min(budget) {
            continue;
        }
        budget -= size;
        s.hints.project_evidence =
            crate::file_cache::read(path, "myagents-sdk-evidence", (&s.id, &s.workspace), || {
                let bytes = storage::read_limited(path, size).ok()?;
                (bytes.len() as u64 == size).then(|| parse(&s.id, &bytes, &s.workspace, true))
            })
            .flatten();
        if !peer {
            targets.extend(s.hints.project_evidence.as_ref());
        }
    }
}

pub(crate) fn native(id: &str, data: &[u8], workspace: &str) -> Option<Evidence> {
    parse(id, data, workspace, false)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    uuid: Option<&'a str>,
    parent_uuid: Option<&'a str>,
    session_id: Option<&'a str>,
    entrypoint: Option<&'a str>,
    cwd: Option<String>,
    #[serde(default, deserialize_with = "crate::source_time::optional")]
    timestamp: Option<chrono::DateTime<chrono::Utc>>,
    is_sidechain: Option<bool>,
    team_name: Option<IgnoredAny>,
    is_meta: Option<bool>,
    is_compact_summary: Option<bool>,
    #[serde(alias = "isAPIErrorMessage")]
    is_api_error_message: Option<bool>,
    #[serde(alias = "sourceToolAssistantUUID")]
    source_tool_assistant_uuid: Option<&'a str>,
    tool_use_result: Option<&'a RawValue>,
    message: Option<&'a RawValue>,
}

// Compare components lexically, including the boundary after the root.
fn canonical(path: &str) -> Option<String> {
    if path.len() > 4096 || path.chars().any(char::is_control) {
        return None;
    }
    let mut p = path.trim_end_matches(['/', '\\']).to_owned();
    let tail = if matches!(p.as_bytes(), [d,b':',b'/'|b'\\',..] if d.is_ascii_alphabetic()) {
        p = p.replace('\\', "/").to_ascii_lowercase();
        &p[3..]
    } else {
        if p.contains('\\') {
            return None;
        }
        p.strip_prefix('/')?
    };
    if tail.split('/').any(|c| {
        c.is_empty() || c.ends_with([' ', '.']) || c.contains([':', '?', '*', '<', '>', '"', '|'])
    }) {
        return None;
    }
    Some(p)
}

fn chain<'a>(id: &str, data: &'a [u8], workspace: &str, sdk: bool) -> Option<Vec<Row<'a>>> {
    if !valid(id) || data.len() as u64 > FILE_LIMIT {
        return None;
    }
    let base = canonical(workspace)?;
    let mut rows = Vec::new();
    let mut ids = HashSet::new();
    let mut source = None;
    let mut last = None;
    let cutoff = chrono::Utc::now() + chrono::Duration::seconds(30);
    for line in data.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
        let r: Row = storage::decode_json(line).ok()?;
        let message = matches!(r.kind, "assistant" | "user");
        if !message && r.uuid.is_none() {
            continue;
        }
        let uuid = r.uuid.filter(|v| !v.is_empty())?;
        if r.is_sidechain == Some(true)
            || r.team_name.is_some()
            || r.is_compact_summary == Some(true)
            || r.timestamp.is_some_and(|at| at > cutoff)
            || r.session_id.is_some_and(|v| !v.eq_ignore_ascii_case(id))
            || !r
                .parent_uuid
                .map_or(rows.is_empty(), |parent| ids.contains(parent))
            || !ids.insert(uuid)
        {
            return None;
        }
        if let Some(entry) = r.entrypoint {
            let allowed = if sdk {
                matches!(
                    entry,
                    "myagents" | "sdk-ts" | "sdk-py" | "sdk-python" | "sdk-js" | "sdk"
                )
            } else {
                matches!(
                    entry,
                    "cli" | "sdk-cli" | "claude-desktop" | "claude-vscode" | "vscode"
                )
            };
            if !allowed || source.replace(entry).is_some_and(|v| v != entry) {
                return None;
            }
        }
        if let Some(raw) = r.cwd.as_deref() {
            let cwd = canonical(raw)?;
            if cwd != base && (last.is_none() || !cwd.strip_prefix(&base)?.starts_with('/')) {
                return None;
            }
        }
        if message {
            if r.session_id.is_none()
                || r.entrypoint.is_none()
                || r.cwd.is_none()
                || (last.is_none() && r.kind != "user")
            {
                return None;
            }
            last = Some(uuid);
        }
        rows.push(r);
    }
    // Attachments also link adjacent turns. A rewind leaves the old branch
    // in the file; only ancestors of the final message may contribute.
    let mut wanted = Some(last?);
    let mut main = Vec::new();
    for r in rows.into_iter().rev() {
        if r.uuid != wanted {
            continue;
        }
        wanted = r.parent_uuid;
        if matches!(r.kind, "assistant" | "user")
            && r.is_meta != Some(true)
            && r.is_api_error_message != Some(true)
        {
            main.push(r);
        }
    }
    main.reverse();
    Some(main)
}

#[derive(Deserialize)]
struct Message<'a> {
    role: &'a str,
    content: &'a RawValue,
}

#[derive(Deserialize)]
struct Block<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    id: Option<&'a str>,
    name: Option<&'a str>,
    input: Option<&'a RawValue>,
    tool_use_id: Option<&'a str>,
    is_error: Option<bool>,
    role: Option<&'a str>,
    text: Option<&'a RawValue>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    file_path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Receipt<'a> {
    #[serde(rename = "type")]
    kind: Option<&'a str>,
    file: Option<File>,
    file_path: Option<String>,
    structured_patch: Option<Vec<IgnoredAny>>,
    error: Option<IgnoredAny>,
    #[serde(alias = "is_error")]
    is_error: Option<bool>,
    success: Option<bool>,
}

struct Call<'a> {
    author: &'a str,
    name: &'a str,
    input: &'a RawValue,
    turn: u64,
}

impl Call<'_> {
    fn confirmed(&self, result: &RawValue) -> Option<(String, bool)> {
        #[derive(Deserialize)]
        struct Input {
            file_path: String,
        }

        let input: Input = serde_json::from_str(self.input.get()).ok()?;
        let receipt: Receipt = serde_json::from_str(result.get()).ok()?;
        if receipt.error.is_some()
            || receipt.is_error == Some(true)
            || receipt.success == Some(false)
        {
            return None;
        }
        let patched = receipt.structured_patch.is_some_and(|v| !v.is_empty());
        let (path, write) = match (self.name, receipt.kind) {
            ("Read", Some("text" | "file_unchanged")) if receipt.file_path.is_none() => {
                (receipt.file?.file_path, false)
            }
            ("Write", Some("create")) if receipt.file.is_none() => (receipt.file_path?, true),
            ("Write", Some("update")) | ("Edit", None) if patched && receipt.file.is_none() => {
                (receipt.file_path?, true)
            }
            _ => return None,
        };
        (canonical(&input.file_path)? == canonical(&path)?).then_some((path, write))
    }
}

// An exit without interruption does not identify which files were touched.
// Do not deserialize the command, stdout, or stderr.
fn shell_receipt(raw: &RawValue) -> bool {
    #[derive(Deserialize)]
    struct Shell {
        interrupted: bool,
        error: Option<IgnoredAny>,
        success: Option<bool>,
    }
    serde_json::from_str::<Shell>(raw.get())
        .is_ok_and(|s| !s.interrupted && s.error.is_none() && s.success != Some(false))
}

fn parse(id: &str, data: &[u8], workspace: &str, sdk: bool) -> Option<Evidence> {
    let mut activity = Activity::default();
    let mut turn = 0;
    let mut calls = HashMap::new();
    let mut received = HashSet::new();
    for r in chain(id, data, workspace, sdk)? {
        let at = r.timestamp.map_or(0, |t| t.timestamp_millis());
        let m: Message = serde_json::from_str(r.message?.get()).ok()?;
        if m.role != r.kind {
            return None;
        }
        let raw = m.content.get();
        let blocks: Vec<Block> = if raw.starts_with('[') {
            serde_json::from_str(raw).ok()?
        } else {
            vec![]
        };
        if blocks
            .iter()
            .any(|b| b.role.is_some_and(|role| role != m.role))
        {
            return None;
        }
        if r.kind == "assistant" {
            if r.tool_use_result.is_some() || r.source_tool_assistant_uuid.is_some() {
                return None;
            }
            for b in blocks.into_iter().filter(|b| b.kind == "tool_use") {
                let key = b.id.filter(|v| !v.is_empty())?;
                let call = Call {
                    author: r.uuid?,
                    name: b.name?,
                    input: b.input?,
                    turn,
                };
                if calls.insert(key, call).is_some() {
                    return None;
                }
            }
            continue;
        }
        if let [b] = blocks.as_slice() {
            if b.kind == "tool_result" {
                let key = b.tool_use_id?;
                if !received.insert(key) {
                    return None;
                }
                let Some(call) = calls.get(key) else { continue };
                if turn > 0
                    && call.turn == turn
                    && r.source_tool_assistant_uuid == Some(call.author)
                    && b.is_error != Some(true)
                {
                    if matches!(call.name, "Bash" | "PowerShell")
                        && r.tool_use_result.is_some_and(shell_receipt)
                    {
                        activity.command();
                    } else if let Some((path, write)) =
                        r.tool_use_result.and_then(|raw| call.confirmed(raw))
                    {
                        activity.file_at(&path, write, turn, at, None);
                    }
                }
                continue;
            }
        }
        if r.tool_use_result.is_some() || r.source_tool_assistant_uuid.is_some() {
            continue;
        }
        let text = if raw.starts_with('"') {
            serde_json::from_str::<String>(raw).ok()?
        } else if !blocks.is_empty()
            && blocks
                .iter()
                .all(|b| matches!(b.kind, "text" | "image" | "document"))
        {
            blocks
                .iter()
                .filter(|b| b.kind == "text")
                .map(|b| serde_json::from_str::<String>(b.text?.get()).ok())
                .collect::<Option<Vec<_>>>()?
                .join("\n")
        } else {
            continue;
        };
        turn += 1;
        if !text.trim().is_empty() {
            activity.user_at(&text, at);
        }
    }
    (turn > 0).then(|| activity.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::fs;

    const ID: &str = "8ced2f12-c5a8-49c1-8eee-aa4c27ba4b6f";
    const BASE: &str = "D:/Projects";
    const FILE: &str = "D:/Projects/Orchid/plan.md";

    fn records(entry: &str) -> Vec<Value> {
        let mut rows = vec![
            json!({"type":"user","uuid":"u","parentUuid":null,
                "message":{"role":"user","content":[{"type":"text","text":"检查交付计划"}]}}),
            json!({"type":"attachment","uuid":"a","parentUuid":"u"}),
            json!({"type":"assistant","uuid":"b","parentUuid":"a",
            "message":{"role":"assistant","content":[
                {"type":"tool_use","id":"c","name":"Read","input":{"file_path":FILE}}
            ]}}),
            json!({"type":"user","uuid":"r","parentUuid":"b","sourceToolAssistantUUID":"b",
                "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"c","is_error":false}]},
                "toolUseResult":{"type":"text","file":{"filePath":r"d:\Projects\Orchid\plan.md"}}}),
            json!({"type":"user","uuid":"f","parentUuid":"r",
                "message":{"role":"user","content":"再做一次检查"}}),
        ];
        for row in &mut rows {
            row["entrypoint"] = json!(entry);
            row["sessionId"] = json!(ID);
            row["cwd"] = json!(BASE);
        }
        rows[2]["cwd"] = json!("D:/Projects/Orchid");
        rows[3]["cwd"] = rows[2]["cwd"].clone();
        rows
    }

    fn bytes(rows: &[Value]) -> Vec<u8> {
        rows.iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            .into_bytes()
    }

    #[test]
    fn a_command_is_not_a_file_operation() {
        let mut rows = records("cli");
        rows[2]["message"]["content"][0]["name"] = json!("Bash");
        rows[3]["toolUseResult"] = json!({"interrupted":false, "stdout":"file created"});
        let e = native(ID, &bytes(&rows), BASE).unwrap();
        assert!(e.command_receipt);
        assert_eq!((e.reads, e.writes), (0, 0));
        rows[3]["toolUseResult"]["interrupted"] = json!(true);
        assert!(!native(ID, &bytes(&rows), BASE).unwrap().command_receipt);
    }

    #[test]
    fn accepts_only_confirmed_file_operations_on_the_current_branch() {
        let mut rows = records("cli");
        let summary = |rows: &[Value]| {
            let data = native(ID, &bytes(rows), BASE).unwrap();
            (data.users, data.reads, data.writes)
        };
        assert_eq!(summary(&rows), (2, 1, 0));
        rows[3]["toolUseResult"] = json!({"type":"image","file":{"type":"image/png"}});
        assert_eq!(summary(&rows), (2, 0, 0));
        rows[2]["message"]["content"][0]["name"] = json!("Write");
        rows[3]["toolUseResult"] = json!({"type":"create","filePath":FILE});
        assert_eq!(summary(&rows), (2, 0, 1));
        rows[2]["message"]["content"][0]["name"] = json!("Edit");
        rows[3]["toolUseResult"] = json!({"filePath":FILE,"structuredPatch":[{}]});
        assert_eq!(summary(&rows), (2, 0, 1));
        rows[4]["parentUuid"] = json!("u");
        assert_eq!(summary(&rows), (2, 0, 0));
    }

    #[test]
    fn mismatched_receipts_and_duplicate_ids_cannot_supply_evidence() {
        for (path, value) in [
            ("/3/sourceToolAssistantUUID", json!("other")),
            (
                "/3/toolUseResult/file/filePath",
                json!("D:/Projects/Other/file.md"),
            ),
            ("/3/message/content/0/is_error", json!(true)),
            ("/3/message/content/0/tool_use_id", json!("other")),
            ("/2/message/content/0/name", json!("Bash")),
        ] {
            let mut rows = Value::Array(records("cli"));
            *rows.pointer_mut(path).unwrap() = value;
            let data = native(ID, &bytes(rows.as_array().unwrap()), BASE).unwrap();
            assert_eq!((data.users, data.reads, data.writes), (2, 0, 0));
        }
        let mut rows = records("cli");
        let mut duplicate = rows[3].clone();
        duplicate["uuid"] = json!("another");
        duplicate["parentUuid"] = json!("r");
        rows[4]["parentUuid"] = json!("another");
        rows.insert(4, duplicate);
        assert!(native(ID, &bytes(&rows), BASE).is_none());
    }

    #[test]
    fn source_and_workspace_are_checked_across_the_log() {
        let rows = records("sdk-ts");
        let sdk = |rows: &[Value]| parse(ID, &bytes(rows), BASE, true);
        assert!(sdk(&rows).is_some());
        assert!(native(ID, &bytes(&rows), BASE).is_none());
        assert!(sdk(&records("vscode")).is_none());
        for (i, key, value) in [
            (0, "cwd", json!("D:/Projects/Sub")),
            (2, "cwd", json!("D:/Projects2")),
            (3, "cwd", json!("D:/Projects/../Another")),
            (3, "entrypoint", json!("cli")),
            (1, "entrypoint", json!("cli")),
            (2, "timestamp", json!("2200-01-01T00:00:00Z")),
            (2, "isSidechain", json!(true)),
            (1, "sessionId", json!("other")),
            (4, "parentUuid", json!("lost")),
        ] {
            let mut copy = rows.clone();
            copy[i][key] = value;
            assert!(sdk(&copy).is_none());
        }
    }

    #[test]
    fn only_a_matching_earlier_workspace_is_read_for_a_timed_continuation() {
        let tmp = std::env::temp_dir().join(format!("trellis-sdk-{}", uuid::Uuid::new_v4()));
        let v2 = tmp.join("v2");
        let projects = tmp.join("projects");
        let dir = projects.join("one");
        fs::create_dir_all(&dir).unwrap();
        let session = |id: &str, workspace: &str| -> Session {
            serde_json::from_value(json!({
                "id":id, "agent":"myagents", "workspace":workspace, "title":"测试",
                "updated_at":"2025-01-02T12:00:00Z", "state":"done", "shared_sdk":true
            }))
            .unwrap()
        };
        let earlier = |workspace: &str| {
            let id = uuid::Uuid::new_v4().to_string();
            let mut rows = records("sdk-ts");
            for r in &mut rows {
                r["sessionId"] = json!(id);
                r["cwd"] = json!(workspace);
                r["timestamp"] = json!("2025-01-02T11:59:00Z");
            }
            fs::write(dir.join(format!("{id}.jsonl")), bytes(&rows)).unwrap();
            session(&id, workspace)
        };
        let mut rows = records("sdk-ts");
        rows.truncate(4);
        rows[0]["timestamp"] = json!("2025-01-03T12:00:00.000Z");
        rows[0]["message"]["content"][0]["text"] = json!("继续上个会话的工作");
        rows[2]["message"]["content"][0]["name"] = json!("Write");
        rows[3]["toolUseResult"] = json!({"type":"create","filePath":FILE});
        rows[3]["timestamp"] = json!("2025-01-03T12:00:00.010Z");
        fs::write(dir.join(format!("{ID}.jsonl")), bytes(&rows)).unwrap();
        let mut later = session(ID, BASE);
        later.updated_at = "2025-01-03T12:01:00Z".into();
        let orchid = earlier("D:/Projects/Orchid");
        let mut list = [earlier("D:/Projects/Daisy"), orchid.clone(), later.clone()];
        fill(&mut list, &v2, &projects);
        assert!(list[0].hints.project_evidence.is_none());
        assert!(list[1].hints.project_evidence.is_some());
        assert_eq!(list[1].workspace, orchid.workspace);
        assert_eq!(list[2].hints.project_evidence.as_ref().unwrap().writes, 1);
        fs::create_dir_all(&v2).unwrap();
        fs::write(v2.join(format!("{}.jsonl", orchid.id)), []).unwrap();
        let mut with_v2 = [orchid, later];
        fill(&mut with_v2, &v2, &projects);
        assert!(with_v2[0].hints.project_evidence.is_none());
        fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn only_one_copy_without_a_native_or_v2_session_can_fill_the_gap() {
        let tmp = std::env::temp_dir().join(format!("trellis-sdk-{}", uuid::Uuid::new_v4()));
        let v2 = tmp.join("v2");
        let projects = tmp.join("projects");
        let name = format!("{ID}.jsonl");
        fs::create_dir_all(&v2).unwrap();
        fs::create_dir_all(projects.join("one")).unwrap();
        let bytes = bytes(&records("sdk-ts"));
        fs::write(projects.join("one").join(&name), &bytes).unwrap();
        let candidate: Session = serde_json::from_value(json!({
            "id":ID, "agent":"myagents", "workspace":BASE, "title":"测试", "updated_at":"t",
            "state":"done","shared_sdk":true
        }))
        .unwrap();
        let read = |mut sessions: Vec<Session>| {
            fill(&mut sessions, &v2, &projects);
            sessions.remove(0).hints.project_evidence
        };
        for _ in 0..2 {
            let e = read(vec![candidate.clone()]).unwrap();
            assert_eq!((e.users, e.reads, e.writes), (2, 1, 0));
            let stored = serde_json::to_string(&e).unwrap();
            assert!(!stored.contains("Orchid") && !stored.contains("交付计划"));
        }
        let mut native = candidate.clone();
        native.agent = "claude-code".into();
        assert!(read(vec![candidate.clone(), native]).is_none());
        fs::write(v2.join(&name), []).unwrap();
        assert!(read(vec![candidate.clone()]).is_none());
        fs::remove_file(v2.join(&name)).unwrap();
        fs::create_dir_all(projects.join("duplicate")).unwrap();
        fs::write(projects.join("duplicate").join(&name), bytes).unwrap();
        assert!(read(vec![candidate]).is_none());
        fs::remove_dir_all(tmp).unwrap();
    }
}
