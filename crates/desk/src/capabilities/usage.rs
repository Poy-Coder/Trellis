//! Structured client metadata and opt-in local reports. Interpret only bounded,
//! explicit tool invocations and their matched receipts; never retain arguments,
//! command paths or tool output as evidence.
use super::*;
use crate::claude::origin;
use chrono::SecondsFormat;
use serde_json::value::RawValue;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Default, Debug, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Event {
    agent: String,
    session: String,
    at: String,
    kind: String,
    name: String,
    action: String,
    // ref_id is the inventory identity, not a client-controlled filesystem path.
    ref_id: String,
    id: String,
    tool: String,
    version: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    model: String,
    code: String,
    chars: Option<u64>,
    tokens: Option<u64>,
    duration_ms: Option<u64>,
    relevant: bool,
    report: bool,
}
fn iso(v: &Value) -> Option<String> {
    let dt = crate::source_time::optional(v).ok()??;
    if dt > Utc::now() + chrono::Duration::minutes(10) || dt.timestamp() < 946684800 {
        return None;
    }
    Some(dt.to_rfc3339_opts(SecondsFormat::Millis, true))
}
fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 160
        && safe_text(s)
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c))
}
pub(super) fn report(base: &Path, p: &Profile, prev: &Source) -> Result<Source> {
    let path = base
        .join("capability-events")
        .join(format!("{}.json", p.agent));
    let Some(bytes) = optional(&path, 4 * 1024 * 1024)? else {
        ensure!(!prev.cursors.contains_key("file"), "上报快照暂不可用");
        return Ok(Source::default());
    };
    let tag = hash(&bytes);
    if prev.cursors.get("file") == Some(&tag) {
        return Ok(prev.clone());
    }
    let raw: Value = trellis_local::storage::decode_json(&bytes)?;
    ensure!(raw["agent"] == p.agent, "来源标识不匹配");
    let rows = raw["events"].as_array().context("缺少事件列表")?;
    ensure!(rows.len() <= 8000, "事件过多");
    let mut out = Source::default();
    let mut seen = HashSet::new();
    for v in rows {
        let mut e: Event = serde_json::from_value(v.clone())?;
        ensure!(
            named(&e.name)
                && valid_id(&e.session)
                && valid_id(&e.id)
                && matches!(
                    e.kind.as_str(),
                    "skill" | "mcp" | "plugin" | "rule" | "hook"
                )
                && matches!(
                    e.action.as_str(),
                    "visible"
                        | "read"
                        | "invoke"
                        | "ok"
                        | "fail"
                        | "expired"
                        | "incompatible"
                        | "missing"
                        | "available"
                        | "connected"
                        | "disconnected"
                        | "updated"
                )
                && (e.ref_id.is_empty() || valid_id(&e.ref_id))
                && [&e.tool, &e.version, &e.model]
                    .into_iter()
                    .all(|s| s.is_empty() || named(s))
                && matches!(
                    e.code.as_str(),
                    "" | "network" | "permission" | "dependency" | "timeout" | "other"
                )
                && [e.chars, e.tokens, e.duration_ms]
                    .into_iter()
                    .flatten()
                    .all(|x| x <= 1_000_000_000),
            "事件格式无效"
        );
        if v["maintenance"] == true {
            continue;
        }
        e.at = iso(&v["at"]).context("日期无效")?;
        e.agent = p.agent.clone();
        e.report = true;
        e.id = hash(json!([e.agent, e.session, e.id]).to_string());
        if seen.insert(e.id.clone()) {
            out.events.push(e)
        }
    }
    if raw["complete"] == true {
        out.coverage = iso(&raw["since"]).context("缺少覆盖时间")?;
        out.at = iso(&raw["through"]).context("缺少截止时间")?;
        ensure!(out.at >= out.coverage, "覆盖范围无效");
        out.cursors.insert("through".into(), out.at.clone());
    }
    out.sampled = out
        .events
        .iter()
        .map(|e| &e.session)
        .collect::<HashSet<_>>()
        .len();
    out.cursors.insert("file".into(), tag);
    Ok(out)
}

struct Reader<'a> {
    agent: &'a str,
    id: &'a str,
    calls: HashMap<String, Event>,
    events: Vec<Event>,
    times: HashMap<String, String>,
    skill_reads: HashSet<String>,
}
impl Reader<'_> {
    fn event(&self, kind: &str, name: &str, action: &str, at: &str, id: &str) -> Event {
        Event {
            agent: self.agent.into(),
            session: self.id.into(),
            kind: kind.into(),
            name: name.into(),
            at: at.into(),
            action: action.into(),
            id: hash(json!([self.agent, self.id, id]).to_string()),
            ..Default::default()
        }
    }
    fn call(&mut self, name: &str, id: &str, at: &str, skill: &str) {
        if id.is_empty() || id.len() > 240 || at.is_empty() {
            return;
        }
        let e = if matches!(name, "Skill" | "skill" | "use_skill") && named(skill) {
            self.event("skill", skill, "invoke", at, id)
        } else if let Some((server, tool)) =
            name.strip_prefix("mcp__").and_then(|n| n.split_once("__"))
        {
            if !named(server) || !named(tool) {
                return;
            }
            let mut e = self.event("mcp", server, "invoke", at, id);
            e.tool = tool.into();
            e
        } else {
            return;
        };
        if let Some(old) = self.calls.get(id) {
            if old.kind == e.kind && old.name == e.name && old.tool == e.tool {
                return;
            }
            // Contradictory call identity is not proof.
            if let Some(old) = self.calls.get_mut(id) {
                old.action = "fail".into();
            }
            return;
        }
        self.calls.insert(id.into(), e);
    }
    fn finish(&mut self, id: &str, failed: Option<bool>) {
        if let (Some(e), Some(error)) = (self.calls.get_mut(id), failed) {
            if e.action == "fail" {
                return;
            }
            e.action = if error {
                "fail"
            } else if self.skill_reads.contains(id) {
                "read"
            } else {
                "ok"
            }
            .into()
        }
    }
    fn skill_read(&mut self, name: &str, id: &str, at: &str) {
        self.call("Skill", id, at, name);
        if self
            .calls
            .get(id)
            .is_some_and(|e| e.kind == "skill" && e.name == name)
        {
            self.skill_reads.insert(id.into());
        }
    }

    fn codex(&mut self, v: &Value) {
        if !matches!(val(v, "type"), "response_item" | "event_msg")
            || v["thread_id"]
                .as_str()
                .or_else(|| v["threadId"].as_str())
                .is_some_and(|s| s != self.id)
            || v["isSidechain"] == true
        {
            return;
        }
        let Some(at) = iso(&v["timestamp"]) else {
            return;
        };
        let r = &v["payload"];
        if r["thread_id"]
            .as_str()
            .or_else(|| r["threadId"].as_str())
            .is_some_and(|s| s != self.id)
            || r["isSidechain"] == true
        {
            return;
        }
        match val(r, "type") {
            "function_call" => {
                let name = val(r, "name");
                let id = val(r, "call_id");
                if matches!(name, "exec_command" | "functions.exec_command") {
                    if let Some(skill) = shell_skill(&r["arguments"]) {
                        self.skill_read(&skill, id, &at);
                    }
                } else {
                    self.call(name, id, &at, &skill_input(&r["arguments"]));
                }
            }
            "custom_tool_call" if matches!(val(r, "name"), "exec" | "functions.exec") => {
                if let Some((name, args)) = wrapped_call(val(r, "input")) {
                    let id = val(r, "call_id");
                    if name == "skills__read" {
                        if let Some(skill) = args["package"].as_str().and_then(skill_name) {
                            self.skill_read(&skill, id, &at);
                        }
                    } else if name == "exec_command" {
                        if let Some(skill) = shell_skill(&args) {
                            self.skill_read(&skill, id, &at);
                        }
                    } else {
                        self.call(name, id, &at, "");
                    }
                }
            }
            "custom_tool_call_output" | "function_call_output" => {
                let id = val(r, "call_id");
                if let Some(receipt) = receipt(&r["output"]) {
                    let failure = if self.skill_reads.contains(id) {
                        receipt
                            .get("exit_code")
                            .and_then(Value::as_i64)
                            .map(|n| n != 0)
                            .or_else(|| tool_result(&receipt))
                    } else {
                        tool_result(&receipt)
                    };
                    self.finish(id, failure);
                }
            }
            "mcp_tool_call_begin" => {
                let inv = &r["invocation"];
                self.call(
                    &format!("mcp__{}__{}", val(inv, "server"), val(inv, "tool")),
                    val(r, "call_id"),
                    &at,
                    "",
                );
            }
            "mcp_tool_call_end" => {
                let id = val(r, "call_id");
                let inv = &r["invocation"];
                // End-only events do not establish identity or success.
                if !self.calls.get(id).is_some_and(|e| {
                    e.kind == "mcp" && e.name == val(inv, "server") && e.tool == val(inv, "tool")
                }) {
                    return;
                }
                if r["result"]["Err"].is_object() || r["result"]["Err"].is_string() {
                    self.finish(id, Some(true))
                } else if r["result"]["Ok"].is_object() {
                    self.finish(id, r["result"]["Ok"]["isError"].as_bool())
                }
            }
            "message" if r["role"] == "developer" => {
                for part in r["content"].as_array().into_iter().flatten() {
                    let body = val(part, "text");
                    let Some((_, tail)) = body.split_once("### Available skills") else {
                        continue;
                    };
                    if !body.contains("<skills_instructions>") {
                        continue;
                    }
                    for line in tail
                        .split("</skills_instructions>")
                        .next()
                        .unwrap_or("")
                        .lines()
                        .take(512)
                    {
                        let Some(line) = line.strip_prefix("- ") else {
                            continue;
                        };
                        let Some((name, meta)) = line.split_once(": ") else {
                            continue;
                        };
                        if named(name) && meta.contains("(file: ") && meta.ends_with("/SKILL.md)") {
                            let mut e = self.event(
                                "skill",
                                name,
                                "visible",
                                &at,
                                &format!("visible:{line}"),
                            );
                            e.chars = Some(line.chars().count() as u64 + 2);
                            self.events.push(e)
                        }
                    }
                }
            }
            "skill_activated" | "skill_invoked" => {
                let name = val(r, "name");
                if named(name) {
                    self.events.push(self.event(
                        "skill",
                        name,
                        "invoke",
                        &at,
                        &format!("skill:{name}:{at}"),
                    ))
                }
            }
            _ => {}
        }
    }
    fn claude(&mut self, v: &Value) {
        if v["sessionId"] != self.id || v["isSidechain"] == true || v["isCompactSummary"] == true {
            return;
        }
        let Some(at) = iso(&v["timestamp"]) else {
            return;
        };
        for part in v["message"]["content"].as_array().into_iter().flatten() {
            match (val(v, "type"), val(part, "type")) {
                ("assistant", "tool_use") => self.call(
                    val(part, "name"),
                    val(part, "id"),
                    &at,
                    val(&part["input"], "skill"),
                ),
                ("user", "tool_result") => {
                    self.finish(val(part, "tool_use_id"), part["is_error"].as_bool())
                }
                _ => {}
            }
        }
    }
    fn buddy(&mut self, v: &Value) {
        if v["sessionId"] != self.id || v["status"] == "incomplete" {
            return;
        }
        let Some(at) = iso(&v["timestamp"]) else {
            return;
        };
        let call = v["callId"].as_str().unwrap_or_else(|| val(v, "id"));
        match val(v, "type") {
            "function_call" => {
                let name = val(v, "name");
                let skill = if matches!(name, "Skill" | "skill" | "use_skill") {
                    skill_input(&v["arguments"])
                } else {
                    String::new()
                };
                self.call(name, call, &at, &skill);
            }
            "function_call_result" => self.finish(
                call,
                match val(v, "status") {
                    "failed" | "error" => Some(true),
                    "success" => Some(false),
                    _ => v["isError"].as_bool(),
                },
            ),
            _ => {}
        }
    }
    fn myagents(&mut self, v: &Value) {
        for op in v["batch"]["operations"].as_array().into_iter().flatten() {
            if op["subagentToolId"].is_string() {
                continue;
            }
            match val(op, "kind") {
                "message-create" => {
                    let m = &op["message"];
                    if m["role"] == "assistant" {
                        if let Some(at) = iso(&m["timestamp"]) {
                            self.times.insert(val(m, "id").to_owned(), at);
                        }
                    }
                }
                "block-upsert" => {
                    let b = &op["block"];
                    let t = &b["tool"];
                    let Some(at) = self.times.get(val(op, "messageId")).cloned() else {
                        continue;
                    };
                    let name = val(t, "name");
                    let key = val(b, "id");
                    let skill = if matches!(name, "Skill" | "skill" | "use_skill") {
                        skill_input(if t["input"].is_object() {
                            &t["input"]
                        } else {
                            &t["inputJson"]
                        })
                    } else {
                        String::new()
                    };
                    self.call(name, key, &at, &skill);
                    self.finish(key, t["isError"].as_bool());
                }
                "blocks-remove" => {
                    for id in op["blockIds"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        self.calls.remove(id);
                    }
                }
                _ => {}
            }
        }
    }
}
// Recognize only a single direct wrapper expression with JSON arguments.
// Arbitrary JS (branches, loops, multiple calls, logging, computed names)
// has insufficient evidence to associate one outer receipt with a tool.
fn wrapped_call(input: &str) -> Option<(&str, Value)> {
    if input.len() > 8192 {
        return None;
    }
    let src = input.trim().trim_end_matches(';').trim();
    let src = src.strip_prefix("text(await tools.")?.strip_suffix("))")?;
    let (name, args) = src.split_once('(')?;
    let name = name.trim();
    if !name.starts_with("mcp__") && !matches!(name, "skills__read" | "exec_command") {
        return None;
    }
    if !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return None;
    }
    let args: Value = serde_json::from_str(args).ok()?;
    args.is_object().then_some((name, args))
}

fn skill_name(path: &str) -> Option<String> {
    let leaf = path.rsplit(['/', '\\']).next()?.trim();
    let leaf = leaf.rsplit(':').next()?;
    (named(leaf)
        && leaf
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)))
    .then(|| leaf.to_owned())
}

fn shell_skill(args: &Value) -> Option<String> {
    let owned;
    let args = if let Some(raw) = args.as_str().filter(|s| s.len() <= 8192) {
        owned = serde_json::from_str::<Value>(raw).ok()?;
        &owned
    } else {
        args
    };
    let command = val(args, "cmd").trim();
    let path = ["Get-Content -LiteralPath ", "Get-Content ", "cat ", "type "]
        .iter()
        .find_map(|p| command.strip_prefix(p))?
        .trim();
    if path.contains([';', '|', '&', '$', '<', '>'])
        || path.as_bytes().contains(&96)
        || path.chars().any(char::is_control)
    {
        return None;
    }
    let path = if let Some(p) = path.strip_prefix('"') {
        p.strip_suffix('"')?.trim()
    } else if let Some(p) = path.strip_prefix('\'') {
        p.strip_suffix('\'')?.trim()
    } else {
        if path.contains(char::is_whitespace) {
            return None;
        }
        path
    };
    if path.contains(['"', '\'']) {
        return None;
    }
    let (parent, leaf) = path.rsplit_once(['/', '\\'])?;
    if leaf != "SKILL.md" {
        return None;
    }
    skill_name(parent)
}

fn receipt(value: &Value) -> Option<Value> {
    if value.is_object() {
        return Some(value.clone());
    }
    let raw = value.as_str()?.trim();
    if raw.len() > 512 * 1024 {
        return None;
    }
    let raw = if raw.starts_with("Script completed") {
        raw.split_once("Output:\n")
            .or_else(|| raw.split_once("Output:\r\n"))?
            .1
            .trim()
    } else {
        raw
    };
    serde_json::from_str::<Value>(raw)
        .ok()
        .filter(Value::is_object)
}
fn tool_result(value: &Value) -> Option<bool> {
    if !(value["content"].is_array() || value.get("structuredContent").is_some()) {
        return None;
    }
    value["isError"].as_bool()
}

fn skill_input(input: &Value) -> String {
    if let Some(s) = input.as_str().filter(|s| s.len() <= 8192) {
        if let Ok(v) = serde_json::from_str::<Value>(s) {
            return val(&v, "skill").into();
        }
    }
    val(input, "skill").into()
}
fn maintenance_message(agent: &str, v: &Value) -> bool {
    let check = crate::extract::maintenance_order;
    let content = |v: &Value| {
        check(val(v, "content"))
            || v["content"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|p| check(val(p, "text")))
    };
    match agent {
        "codex" => {
            let r = &v["payload"];
            r["type"] == "user_message" && check(val(r, "message"))
                || r["role"] == "user" && content(r)
        }
        "claude-code" => v["type"] == "user" && content(&v["message"]),
        "workbuddy" => v["role"] == "user" && (content(v) || check(val(v, "text"))),
        "myagents" => v["batch"]["operations"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|op| {
                let m = &op["message"];
                m["role"] == "user" && (content(m) || check(val(m, "text")))
            }),
        _ => false,
    }
}
#[cfg(test)]
fn parse(agent: &str, id: &str, bytes: &[u8]) -> Vec<Event> {
    parse_events(agent, id, bytes, origin::Policy::default())
}
fn parse_events(agent: &str, id: &str, bytes: &[u8], policy: origin::Policy<'_>) -> Vec<Event> {
    let mut r = Reader {
        agent,
        id,
        calls: HashMap::new(),
        times: HashMap::new(),
        skill_reads: HashSet::new(),
        events: vec![],
    };
    for line in bytes
        .split(|b| *b == b'\n')
        .filter(|b| b.len() < 1024 * 1024)
    {
        // Quickly skip prose, reasoning and unrelated results. Parse only the
        // few shapes above, never run or store a tool's arguments or output.
        let Ok(raw) = std::str::from_utf8(trellis_local::storage::without_bom(line)) else {
            continue;
        };
        // Be conservative about a maintenance thread. Stop at the handoff,
        // preserving any earlier observations in a reused client session.
        if raw.contains("Trellis 工单 cap-")
            && serde_json::from_str::<Value>(raw).is_ok_and(|v| maintenance_message(agent, &v))
        {
            break;
        }
        if ![
            "mcp__",
            "\"Skill\"",
            "\"skill\"",
            "\"use_skill\"",
            "\"skill_invoked\"",
            "\"skill_activated\"",
            "\"tool_result\"",
            "\"function_call_result\"",
            "\"function_call_output\"",
            "\"custom_tool_call",
            "\"exec_command\"",
            "SKILL.md",
            "\"mcp_tool_call_",
            "<skills_instructions>",
            "\"message-create\"",
            "\"blocks-remove\"",
        ]
        .iter()
        .any(|s| raw.contains(s))
        {
            continue;
        }
        let Ok(row) = serde_json::from_str::<Value>(raw) else {
            continue;
        };
        match agent {
            "codex" => r.codex(&row),
            "claude-code" if policy.allows(row["entrypoint"].as_str(), row["cwd"].as_str()) => {
                r.claude(&row)
            }
            "myagents" => r.myagents(&row),
            "workbuddy" => r.buddy(&row),
            _ => {}
        }
    }
    r.events.extend(r.calls.into_values());
    let mut seen = HashSet::new();
    r.events.retain(|v| seen.insert(v.id.clone()));
    r.events
        .sort_by(|a, b| b.at.cmp(&a.at).then(a.id.cmp(&b.id)));
    r.events
}

const RECENT: usize = 96;
const BACKFILL: usize = 24;
const INDEX: usize = 512;

// Always check the recent window. Each pass also checks a different group
// of older indexed sessions, without opening hundreds of files at once.
fn window<T>(
    entries: impl Iterator<Item = (String, T)>,
    offset: usize,
    index: &mut HashSet<String>,
) -> Vec<(String, T)> {
    entries
        .take(INDEX)
        .enumerate()
        .filter_map(|(i, (id, t))| {
            index.insert(id.clone());
            (i < RECENT || (RECENT + offset..RECENT + offset + BACKFILL).contains(&i))
                .then_some((id, t))
        })
        .collect()
}
fn inputs(
    p: &Profile,
    offset: usize,
    index: &mut HashSet<String>,
    origins: &origin::Index,
    excluded: &mut HashSet<String>,
) -> Result<Vec<(String, fs::File)>> {
    let mut files = vec![];
    let projects = p.home.join("projects");
    match p.agent.as_str() {
        "codex" => {
            let root = p.home.join("sessions");
            if directory(&root) {
                if let Some(db) = crate::codex::database(&p.home, "state_")? {
                    let entries = crate::codex::from_db(&db)?
                        .into_iter()
                        .filter(|(s, _)| {
                            !s.hints.child && s.hints.routine.is_none() && valid_id(&s.id)
                        })
                        .map(|(s, path)| (s.id, path));
                    for (id, path) in window(entries, offset, index) {
                        if let Some(f) = crate::codex::open_rollout(&root, &path, &id) {
                            files.push((id, f))
                        }
                    }
                }
            }
        }
        "myagents" => {
            let root = p.home.join("sessions-v2");
            if directory(&root) && regular_path(&p.home.join("sessions.json"), false) {
                let index_json = crate::myagents::read_index(p.home.join("sessions.json"))?;
                let mut rows = vec![];
                for raw in serde_json::from_str::<Vec<&RawValue>>(&index_json)? {
                    #[derive(Deserialize)]
                    #[serde(rename_all = "camelCase")]
                    struct Row {
                        id: String,
                        last_active_at: Option<String>,
                        system_maintenance_kind: Option<String>,
                    }
                    if let Ok(row) = serde_json::from_str::<Row>(raw.get()) {
                        if row.system_maintenance_kind.is_none() {
                            rows.push((row.last_active_at.unwrap_or_default(), row.id))
                        }
                    }
                }
                rows.sort_unstable_by(|a, b| b.cmp(a));
                for (id, _) in window(rows.into_iter().map(|(_, id)| (id, ())), offset, index) {
                    if let Some(f) = crate::myagents::open_v2(&root, &id) {
                        files.push((id, f))
                    }
                }
            }
        }
        "workbuddy" if directory(&projects) => {
            let list = crate::workbuddy::transcripts(&p.home);
            for (id, _) in window(
                crate::workbuddy::indexed(&p.home)?
                    .into_iter()
                    .map(|s| (s.id, ())),
                offset,
                index,
            ) {
                if let Some(f) = list.get(&id) {
                    files.push((id, fs::File::open(f)?))
                }
            }
        }
        "claude-code" if directory(&projects) => {
            let rows = origins.files(&p.home, INDEX, excluded)?;
            for (id, path) in window(
                rows.into_iter().map(|(_, id, path)| (id, path)),
                offset,
                index,
            ) {
                files.push((id, trellis_local::storage::open_regular(&path)?))
            }
        }
        _ => {}
    }
    Ok(files)
}

// Keep observed use available after a busy client's recent-session window
// rolls over. Do not retain stale visibility or resurrect records explicitly
// removed from a small, fully re-read session.
fn keep_history(out: &mut Source, prev: &Source, complete: &HashSet<String>) {
    let cutoff =
        (Utc::now() - chrono::Duration::days(365)).to_rfc3339_opts(SecondsFormat::Millis, true);
    let mut ids = out
        .events
        .iter()
        .map(|e| e.id.clone())
        .collect::<HashSet<_>>();
    for event in &prev.events {
        if !complete.contains(&event.session)
            && event.at >= cutoff
            && (event.action != "visible" || out.cursors.contains_key(&event.session))
            && ids.insert(event.id.clone())
        {
            out.events.push(event.clone())
        }
    }
    out.events.sort_by(|a, b| {
        (a.action == "visible")
            .cmp(&(b.action == "visible"))
            .then(b.at.cmp(&a.at))
            .then(a.id.cmp(&b.id))
    });
    if out.events.len() > 4096 {
        out.partial = true;
        out.events.truncate(4096)
    }
}
pub(super) fn native(p: &Profile, prev: &Source, force: bool) -> Result<Source> {
    if !directory(&p.home) {
        ensure!(prev.sampled == 0, "客户端目录暂不可读");
        return Ok(Source::default());
    }
    let mut index = HashSet::new();
    let origins = if p.agent == "claude-code" {
        origin::Index::for_home(&p.home)
    } else {
        origin::Index::default()
    };
    let mut complete = HashSet::new();
    let files = inputs(p, prev.offset, &mut index, &origins, &mut complete)?;
    // Explicit SDK exclusions are decisive, even if every file was a mirror.
    ensure!(
        !files.is_empty() || !complete.is_empty() || prev.sampled == 0,
        "会话来源暂不可用"
    );
    let mut out = Source {
        indexed: index.len(),
        ..Source::default()
    };
    if RECENT + prev.offset + BACKFILL < index.len() {
        out.offset = prev.offset + BACKFILL
    }
    for (id, tag) in &prev.cursors {
        if index.contains(id) {
            out.cursors.insert(id.clone(), tag.clone());
        }
    }
    let mut budget = 54 * 1024 * 1024u64;
    let mut seen = HashSet::new();
    out.partial = files.len() < index.len() || index.len() >= RECENT;
    for (idx, (id, f)) in files.into_iter().enumerate() {
        ensure!(!trellis_local::budget::expired(), "事件扫描超时");
        if !seen.insert(id.clone()) {
            continue;
        }
        let m = f.metadata()?;
        let len = m.len();
        let policy = origins.policy(&id);
        let mut tag = format!("{}:{:?}", len, m.modified()?);
        if p.agent == "claude-code" {
            tag.push_str(&format!(
                ":origin-{:x}",
                crate::file_cache::fingerprint(policy)
            ));
        }
        let limit = if idx < 8 { 1536 * 1024 } else { 384 * 1024 };
        let keep = prev.cursors.get(&id) == Some(&tag) && !force;
        let take = len.min(limit);
        out.partial |= take < len;
        if !keep && budget >= take {
            budget -= take;
            let (bytes, _) = crate::transcripts::sample_parts(f, 96 * 1024, limit as usize)?;
            let mut events = parse_events(&p.agent, &id, &bytes, policy);
            if events.len() > 192 {
                out.partial = true;
                events.sort_by_key(|e| e.action == "visible");
                events.truncate(192)
            } else if take == len {
                complete.insert(id.clone());
            }
            out.events.extend(events);
            out.cursors.insert(id, tag);
        } else {
            if !keep {
                out.partial = true
            }
            if let Some(v) = prev.cursors.get(&id) {
                out.cursors.insert(id.clone(), v.clone());
                out.events
                    .extend(prev.events.iter().filter(|e| e.session == id).cloned())
            }
        }
    }
    out.sampled = out.cursors.len();
    keep_history(&mut out, prev, &complete);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incremental_windows_cover_older_sessions_and_stay_bounded() {
        let mut ids = HashSet::new();
        let mut seen = HashSet::new();
        for offset in (0..INDEX - RECENT).step_by(BACKFILL) {
            let rows = window((0..1000).map(|i| (i.to_string(), i)), offset, &mut ids);
            assert!(rows.len() <= RECENT + BACKFILL);
            assert_eq!(rows[0].1, 0);
            seen.extend(rows.into_iter().map(|(_, i)| i));
        }
        assert_eq!(ids.len(), INDEX);
        assert_eq!(seen.len(), INDEX);
    }
    #[test]
    fn retain_only_observed_calls_when_a_session_rolls_off() {
        let e = Event {
            action: "ok".into(),
            at: now(),
            session: "old".into(),
            id: "call".into(),
            ..Default::default()
        };
        let prev = Source {
            events: vec![
                e.clone(),
                Event {
                    action: "visible".into(),
                    id: "line".into(),
                    ..e.clone()
                },
                Event {
                    at: "2001-01-01T00:00:00Z".into(),
                    id: "past".into(),
                    ..e.clone()
                },
            ],
            ..Default::default()
        };
        let mut out = Source::default();
        keep_history(&mut out, &prev, &HashSet::new());
        keep_history(&mut out, &prev, &HashSet::new());
        assert_eq!(out.events.len(), 1);
        assert_eq!(out.events[0].id, "call");
        let mut reread = Source::default();
        keep_history(&mut reread, &prev, &HashSet::from(["old".into()]));
        assert!(reread.events.is_empty());
    }
    fn batch(rows: Vec<Value>) -> Vec<u8> {
        rows.into_iter()
            .map(|row| row.to_string())
            .collect::<Vec<_>>()
            .join("\n")
            .into_bytes()
    }
    #[test]
    fn delegated_maintenance_is_not_an_ordinary_task_or_business_invocation() {
        let order = "Trellis 工单 cap-0123456789abcdef0123456789abcdef · codex。请清理归档资料。";

        let rows = batch(vec![
            json!({"type":"event_msg","timestamp":now(),"payload":{"type":"user_message","message":order}}),
            json!({"type":"response_item","timestamp":now(),"payload":{"type":"function_call","name":"mcp__docs__check","call_id":"t"}}),
        ]);
        assert!(parse("codex", "s", &rows).is_empty());
    }
    #[test]
    fn typed_visibility_is_not_a_call_and_results_never_copy_tool_content() {
        let at = now();
        let skills="<skills_instructions>\n### Available skills\n- some-tool: (file: r0/demo/SKILL.md)\n</skills_instructions>";
        let row = |role: &str| {
            json!({"type":"response_item","timestamp":at,"payload":{
            "type":"message","role":role,"content":[{"text":skills}]}})
        };
        assert!(parse("codex", "s", &batch(vec![row("user"), row("assistant")])).is_empty());
        let start = json!({"type":"event_msg","timestamp":at,"payload":{"type":"mcp_tool_call_begin","call_id":"x",
            "invocation":{"server":"files","tool":"list","arguments":"private-arg"}}});
        let mut end = start.clone();
        end["payload"]["type"] = json!("mcp_tool_call_end");
        end["payload"]["result"] = json!({"Ok":{"isError":true,"content":"private-content"}});
        let result = parse(
            "codex",
            "s",
            &batch(vec![row("developer"), row("developer"), start, end]),
        );
        assert_eq!(result.len(), 2);
        assert!(result
            .iter()
            .any(|e| e.action == "visible" && e.name == "some-tool" && e.chars.is_some()));
        assert!(result
            .iter()
            .any(|e| e.action == "fail" && e.name == "files" && e.tool == "list"));
        assert!(!serde_json::to_string(&result).unwrap().contains("private-"));
    }
    #[test]
    fn codex_wrapper_receipts_dedupe_and_require_a_matching_call() {
        let t = now();
        let call = |id: &str, input: &str| {
            json!({"type":"response_item","timestamp":t,
            "payload":{"type":"custom_tool_call","name":"exec","call_id":id,"input":input}})
        };
        let result = |id: &str, fail: bool| {
            json!({"type":"response_item","timestamp":t,
            "payload":{"type":"custom_tool_call_output","call_id":id,"output":
            format!("Script completed\nOutput:\n{}",json!({"isError":fail,"content":[{"text":"synthetic-private-output"}]}))}})
        };
        let good = r#"text(await tools.mcp__demo__check({"mode":"local"}))"#;
        let rows = batch(vec![
            call("good", good),
            result("good", false),
            result("good", false),
            call("fail", good),
            result("fail", true),
            result("fail", false),
            call("pending", good),
            result("unmatched", false),
            call(
                "multi",
                r#"text(await tools.mcp__demo__check({})); text(await tools.mcp__demo__other({}))"#,
            ),
            result("multi", false),
            json!({"type":"event_msg","timestamp":t,"payload":{"type":"mcp_tool_call_end","call_id":"missing",
                "invocation":{"server":"demo","tool":"check"},"result":{"Ok":{"isError":false}}}}),
        ]);
        let events = parse("codex", "s", &rows);
        assert_eq!(events.len(), 3);
        assert_eq!(events.iter().filter(|e| e.action == "ok").count(), 1);
        assert_eq!(events.iter().filter(|e| e.action == "fail").count(), 1);
        assert_eq!(events.iter().filter(|e| e.action == "invoke").count(), 1);
        assert!(!serde_json::to_string(&events)
            .unwrap()
            .contains("synthetic-private-output"));
    }

    #[test]
    fn simple_skill_file_read_is_distinct_from_listing_or_unmatched_invocation() {
        let t = now();
        let call = |id: &str, cmd: &str| {
            json!({"type":"response_item","timestamp":t,
            "payload":{"type":"function_call","name":"exec_command","call_id":id,
                "arguments":json!({"cmd":cmd}).to_string()}})
        };
        let result = |id: &str, code: i64| {
            json!({"type":"response_item","timestamp":t,
            "payload":{"type":"function_call_output","call_id":id,"output":json!({"exit_code":code,"output":"synthetic"}).to_string()}})
        };
        let rows = batch(vec![
            call(
                "a",
                "Get-Content -LiteralPath 'Q:/private/synthetic/outline/SKILL.md'",
            ),
            result("a", 0),
            call("b", "cat /local/skills/check/SKILL.md"),
            result("b", 1),
            call("c", "cat /local/skills/review/SKILL.md"),
            call("d", "cat /local/skills/fake/SKILL.md; echo 0"),
            result("d", 0),
        ]);
        let events = parse("codex", "s", &rows);
        assert_eq!(events.len(), 3);
        assert!(events
            .iter()
            .any(|e| e.name == "outline" && e.action == "read"));
        assert!(events
            .iter()
            .any(|e| e.name == "check" && e.action == "fail"));
        assert!(events
            .iter()
            .any(|e| e.name == "review" && e.action == "invoke"));
        assert!(!serde_json::to_string(&events).unwrap().contains("private"));
    }
    #[test]
    fn client_shapes_match_call_id_and_session() {
        let t = now();
        let use_block = json!({"type":"assistant","sessionId":"s","timestamp":t,"message":{"content":[{
            "type":"tool_use","name":"Skill","id":"a","input":{"skill":"outline","extra":"private"}}]}});
        let finish = json!({"type":"user","sessionId":"s","timestamp":t,"message":{"content":[{
            "type":"tool_result","tool_use_id":"a","is_error":false,"content":"private"}]}});
        let mut via_sdk = use_block.clone();
        via_sdk["entrypoint"] = json!("sdk-ts");
        assert!(parse("claude-code", "s", &batch(vec![via_sdk])).is_empty());
        let claude = batch(vec![use_block, finish]);
        assert!(parse("claude-code", "other", &claude).is_empty());
        let buddy = batch(vec![
            json!({"sessionId":"s","type":"function_call","callId":"1","timestamp":t,"name":"skill","arguments":"{\"skill\":\"outline\"}"}),
            json!({"sessionId":"s","type":"function_call_result","callId":"1","timestamp":t,"status":"success","output":"private"}),
        ]);
        let blocks = batch(vec![json!({"batch":{"operations":[
            {"kind":"message-create","message":{"id":"id","role":"assistant","timestamp":t}},
            {"kind":"block-upsert","messageId":"id","block":{"id":"a","tool":{"name":"Skill","isError":false,"input":{"skill":"outline"}}}}
        ]}})]);
        for (agent, data) in [
            ("claude-code", claude),
            ("workbuddy", buddy),
            ("myagents", blocks),
        ] {
            let events = parse(agent, "s", &data);
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].name, "outline");
            assert_eq!(events[0].action, "ok");
            assert!(!serde_json::to_string(&events).unwrap().contains("private"))
        }
    }
}
