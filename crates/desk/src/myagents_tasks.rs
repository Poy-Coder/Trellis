//! Extract named V2 tool inputs. Keep only a numeric task ID and the success
//! flag from matching receipts. Never use the end of a turn as task completion.
use super::events::Event;
use super::{home_dir, open_v2, read_index, regular_path, Goals, Row};
use crate::{
    extract::{request_titles as request_items, safe_text, Scopes},
    project_scope::Scope,
    Extracted, Session,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{Read, Seek, SeekFrom},
};

pub(crate) fn tasks(sessions: &[Session], scopes: &mut Scopes) -> Vec<Extracted> {
    let mut result = vec![];
    let known: HashMap<_, _> = sessions
        .iter()
        .filter(|s| s.agent == "myagents" && s.hints.routine.is_none())
        .map(|s| (s.id.as_str(), s))
        .collect();
    let Some(home) = home_dir().filter(|p| !known.is_empty() && regular_path(p, true)) else {
        return result;
    };
    let goals = home.join("session_goals.json");
    if regular_path(&goals, false) {
        if let Ok(data) = read_index(goals) {
            add_goals(&data, &known, &mut result);
        }
    }
    let root = home.join("sessions-v2");
    let index = home.join("sessions.json");
    if !regular_path(&root, true) || !regular_path(&index, false) {
        return result;
    }
    let Ok(index) = read_index(index) else {
        return result;
    };
    let Ok(rows) = serde_json::from_str::<Vec<&RawValue>>(&index) else {
        return result;
    };
    let mut candidates = vec![];
    for raw in rows {
        let Ok(row) = serde_json::from_str::<Row>(raw.get()) else {
            continue;
        };
        let Some(s) = known.get(row.id.as_str()) else {
            continue;
        };
        if row.system_maintenance_kind.is_some() {
            continue;
        }
        let desktop = row.origin.and_then(|o| o.kind).as_deref() == Some("desktop")
            && row.cron_task_id.is_none();
        candidates.push((*s, desktop));
    }
    candidates.sort_by(|a, b| b.0.updated_at.cmp(&a.0.updated_at));
    let mut budget = 112 * 1024 * 1024;
    let mut recent_desktop = 0;
    for (s, desktop) in candidates.into_iter().take(150) {
        if budget < 1024 * 1024 {
            break;
        }
        let Some(file) = open_v2(&root, &s.id) else {
            continue;
        };
        let recent = desktop && recent_desktop < 10;
        if recent {
            recent_desktop += 1;
        }
        let Some((data, gap)) = sample(file, &mut budget, recent) else {
            continue;
        };
        // A goal describes one topic. It doesn't cover every request in a
        // desktop conversation, even when the goal is still open.
        let mut scope = Scope::default();
        let mut outline = crate::project_outline::Outline::default();
        result.extend(extract_with_outline(
            s,
            &data,
            desktop,
            gap,
            &mut scope,
            &mut outline,
        ));
        if !scope.is_empty() || !outline.empty() {
            let entry = scopes.entry(s.id.clone()).or_default();
            entry.0.merge(scope);
            entry.1 = outline;
        }
    }
    result
}

fn has_tools(text: &str) -> bool {
    [
        r#""TaskCreate""#,
        r#""TaskUpdate""#,
        r#""TodoWrite""#,
        r#""update_plan""#,
    ]
    .iter()
    .any(|s| text.contains(s))
}

// Retain the start for existing tasks and give recent desktop conversations
// more tail space: a single tool response can bury the latest user request.
fn sample(mut file: File, budget: &mut usize, recent: bool) -> Option<(Vec<u8>, Option<usize>)> {
    const HEAD: usize = 640 * 1024;
    const TAIL: usize = 128 * 1024;
    let size = usize::try_from(file.metadata().ok()?.len()).ok()?;
    let mut data = Vec::new();
    (&mut file).take(HEAD as u64).read_to_end(&mut data).ok()?;
    *budget = budget.saturating_sub(data.len());
    if size <= data.len() {
        return Some((data, None));
    }
    let remaining = size - data.len();
    let end = data
        .iter()
        .rposition(|c| *c == b'\n')
        .map_or(0, |at| at + 1);
    let cap = if std::str::from_utf8(&data[..end]).is_ok_and(has_tools) {
        5 * 1024 * 1024
    } else if recent {
        2 * 1024 * 1024
    } else {
        TAIL
    }
    .min(*budget);
    let mut gap = None;
    if remaining > cap {
        data.truncate(end);
        file.seek(SeekFrom::Start((size - cap) as u64)).ok()?;
        let mut tail = Vec::new();
        file.take(cap as u64).read_to_end(&mut tail).ok()?;
        *budget = budget.saturating_sub(tail.len());
        gap = Some(data.len());
        if let Some(index) = tail.iter().position(|c| *c == b'\n') {
            data.extend_from_slice(&tail[index + 1..]);
        }
    } else {
        file.take(remaining as u64).read_to_end(&mut data).ok()?;
        *budget = budget.saturating_sub(remaining);
    }
    Some((data, gap))
}

fn item(s: &Session, key: String, title: &str, status: &str, source: &str) -> Option<Extracted> {
    let title = title.trim();
    if title.is_empty()
        || !safe_text(title)
        || title.starts_with(['<', '{'])
        || title.contains("://")
    {
        return None;
    }
    Some(Extracted {
        agent: "myagents".into(),
        session: s.id.clone(),
        key,
        title: title.lines().next()?.chars().take(84).collect(),
        status: match status {
            "todo" | "blocked" => "todo",
            "running" | "active" => "doing",
            "review" | "waiting_for_user" => "review",
            "complete" | "done" => "done",
            other => crate::extract::checklist_status(other).unwrap_or(""),
        }
        .into(),
        blocked: matches!(status, "blocked" | "failed"),
        source: source.into(),
        updated_at: s.updated_at.clone(),
        topic_order: 0,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Target {
    id: String,
    session_id: String,
    objective: String,
    status: String,
    updated_at: DateTime<Utc>,
}

fn add_goals(data: &str, known: &HashMap<&str, &Session>, result: &mut Vec<Extracted>) {
    let Ok(goals) = serde_json::from_str::<Goals>(data) else {
        return;
    };
    for raw in goals.goals {
        let Ok(g) = serde_json::from_str::<Target>(raw.get()) else {
            continue;
        };
        if g.status == "deleted" {
            continue;
        }
        let Some(s) = known.get(g.session_id.as_str()) else {
            continue;
        };
        if let Some(mut t) = item(
            s,
            format!("goal:{}", g.id),
            &g.objective,
            &g.status,
            "会话目标",
        ) {
            t.updated_at = g.updated_at.to_rfc3339();
            result.push(t);
        }
    }
}

#[derive(Deserialize)]
struct Block<'a> {
    id: &'a str,
    #[serde(borrow)]
    tool: Fields<'a>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fields<'a> {
    name: Option<&'a str>,
    #[serde(borrow)]
    input: Option<&'a RawValue>,
    input_json: Option<&'a RawValue>,
    input_complete: Option<bool>,
    is_error: Option<bool>,
}

#[derive(Deserialize)]
struct Created {
    id: String,
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Receipt {
    task: Option<Created>,
    task_id: Option<String>,
    success: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Input {
    subject: Option<String>,
    task_id: Option<String>,
    status: Option<String>,
    todos: Option<Vec<Step>>,
    plan: Option<Vec<Step>>,
}
#[derive(Deserialize)]
struct Step {
    #[serde(alias = "step")]
    content: String,
    status: String,
}

#[derive(Default)]
struct Call<'a> {
    name: &'a str,
    id: &'a str,
    message: Option<&'a str>,
    at: Option<DateTime<Utc>>,
    after_user: usize,
    input: String,
    complete: bool,
    failed: bool,
    receipt: Option<Receipt>,
}
impl Call<'_> {
    fn fields(&mut self, f: Fields) {
        if f.is_error == Some(true) {
            self.failed = true
        }
        if let Some(v) = f.input_json.and_then(string).filter(|s| !s.is_empty()) {
            self.input = v;
        } else if let Some(v) = f
            .input
            .filter(|v| v.get().len() <= 32 * 1024 && v.get() != "{}")
        {
            self.input = v.get().into();
            self.complete = true;
        }
        if let Some(done) = f.input_complete {
            self.complete = done;
        }
    }
    fn update(&mut self, op: &Event) {
        if op.kind == "block-update" && op.target == Some("tool") {
            if let Some(fields) = op
                .details
                .and_then(|d| serde_json::from_str::<Fields>(d.get()).ok())
            {
                self.fields(fields);
            }
        } else if op.kind == "text-append" {
            if op.field == Some("inputJson") && op.offset == Some(self.input.encode_utf16().count())
            {
                if let Some(text) = op
                    .text
                    .and_then(string)
                    .filter(|t| t.len() + self.input.len() <= 32 * 1024)
                {
                    self.input.push_str(&text);
                }
            } else if op.field == Some("result")
                && op.offset == Some(0)
                && matches!(self.name, "TaskCreate" | "TaskUpdate")
            {
                // Only the SDK task receipt. Do not deserialize any other tool result.
                self.receipt = op
                    .text
                    .filter(|t| t.get().len() <= 8192)
                    .and_then(string)
                    .and_then(|s| serde_json::from_str(&s).ok());
            }
        }
    }
}

fn string(raw: &RawValue) -> Option<String> {
    if raw.get().len() > 32 * 1024 || !raw.get().starts_with('"') {
        return None;
    }
    serde_json::from_str(raw.get()).ok()
}

struct Request<'a> {
    id: &'a str,
    at: DateTime<Utc>,
    order: usize,
    text: Option<String>,
}

impl Request<'_> {
    fn update(&mut self, op: &Event<'_>) {
        match op.kind {
            "content-confirm" => {
                self.text = op.content.and_then(string).filter(|s| s.len() <= 4096)
            }
            "text-append" if op.field == Some("text") => {
                // Offsets count UTF-16 code units. A missing or oversized part
                // invalidates the whole request until its full text is confirmed.
                self.text = self.text.take().and_then(|mut text| {
                    let part = op.text.and_then(string)?;
                    if op.offset != Some(text.encode_utf16().count())
                        || text.len() + part.len() > 4096
                    {
                        return None;
                    }
                    text.push_str(&part);
                    Some(text)
                });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
fn extract_sample(
    s: &Session,
    data: &[u8],
    desktop: bool,
    gap: Option<usize>,
    scope: &mut Scope,
) -> Vec<Extracted> {
    extract_with_outline(s, data, desktop, gap, scope, &mut Default::default())
}
fn extract_with_outline(
    s: &Session,
    data: &[u8],
    desktop: bool,
    gap: Option<usize>,
    scope: &mut Scope,
    outline: &mut crate::project_outline::Outline,
) -> Vec<Extracted> {
    let mut requests: Vec<Request> = vec![];
    let mut user_ids = HashMap::new();
    let mut message_times = HashMap::new();
    let mut calls: Vec<Call> = vec![];
    let mut by_id = HashMap::new();
    let mut removed = HashSet::new();
    let mut ambiguous = HashSet::new();
    let mut removed_blocks = HashSet::new();
    // A partially written UTF-8 character at EOF must not hide prior turns.
    let text = std::str::from_utf8(data)
        .unwrap_or_else(|err| std::str::from_utf8(&data[..err.valid_up_to()]).unwrap_or_default());
    let tools = has_tools(text);
    if !desktop && !tools {
        return vec![];
    }
    let mut offset = 0;
    let mut order = 0;
    let mut boundary = None;
    for line in text.split_inclusive('\n') {
        if gap == Some(offset) {
            // The missing interval may contain a new request. Never attach
            // orphaned tail snapshots or fragments to the last head message.
            order += 1;
            boundary = Some(order);
            user_ids.clear();
            message_times.clear();
        }
        offset += line.len();
        if !tools
            && !line.contains(r#""message-create""#)
            && !line.contains(r#""messages-remove""#)
            && !line.contains(r#""content-confirm""#)
            && !line.contains(r#""text-append""#)
        {
            continue;
        }
        for op in super::events::operations(line.as_bytes()) {
            if let Some(ids) = op.message_ids {
                removed.extend(ids);
                continue;
            }
            if let Some(ids) = op.block_ids {
                removed_blocks.extend(ids);
                continue;
            }
            if op.kind == "message-create" {
                let Some(msg) = op.created() else { continue };
                let ordinary = desktop && msg.role == "user" && msg.ordinary();
                if desktop && (!ordinary || user_ids.contains_key(msg.id)) {
                    ambiguous.insert(msg.id);
                }
                let Some(timestamp) = msg.timestamp else {
                    continue;
                };
                if tools {
                    message_times.insert(msg.id, timestamp);
                }
                if ordinary {
                    order += 1;
                    user_ids.insert(msg.id, requests.len());
                    requests.push(Request {
                        id: msg.id,
                        at: timestamp,
                        order,
                        text: match msg.content {
                            Some(raw) => string(raw).filter(|s| s.len() <= 4096),
                            None => Some(String::new()),
                        },
                    });
                }
            } else if desktop
                && matches!(op.kind, "text-append" | "content-confirm")
                && op.block_id.is_none()
                && op.message_id.is_some()
            {
                // The native client first creates an empty user message. Only
                // accept its own plain text, never block/thinking/tool text.
                if let Some(&i) = op.message_id.and_then(|id| user_ids.get(id)) {
                    if op.target.is_some_and(|t| t != "message")
                        || op.field.is_some_and(|f| f != "text")
                    {
                        ambiguous.insert(requests[i].id);
                    }
                    requests[i].update(&op);
                }
            } else if op.kind == "block-upsert" && tools {
                let Some(block) = op
                    .block
                    .and_then(|b| serde_json::from_str::<Block>(b.get()).ok())
                else {
                    continue;
                };
                let name = block.tool.name.unwrap_or_default();
                if !matches!(
                    name,
                    "TaskCreate" | "TaskUpdate" | "TodoWrite" | "update_plan"
                ) {
                    continue;
                }
                let index = *by_id.entry(block.id).or_insert_with(|| {
                    calls.push(Call {
                        name,
                        id: block.id,
                        message: op.message_id,
                        after_user: order,
                        at: op
                            .message_id
                            .and_then(|id| message_times.get(id).copied())
                            .or_else(|| {
                                requests
                                    .last()
                                    .filter(|r| boundary.is_none_or(|n| r.order > n))
                                    .map(|r| r.at)
                            }),
                        ..Default::default()
                    });
                    calls.len() - 1
                });
                calls[index].fields(block.tool);
            } else if let Some(i) = op.block_id.and_then(|id| by_id.get(id)) {
                calls[*i].update(&op);
            }
        }
    }
    calls.retain(|call| {
        !removed_blocks.contains(call.id) && !call.message.is_some_and(|id| removed.contains(id))
    });
    // Keep the first turn and the latest 64 requests. A long series of
    // follow-ups ("继续") must not push the current topic out of the window.
    requests.retain(|r| !removed.contains(r.id));
    let mut groups = Vec::new();
    for (i, request) in requests.into_iter().enumerate().rev() {
        let Some(text) = request.text.as_deref() else {
            continue;
        };
        // An omitted interval could contain a removal or a replacement.
        // Only use complete, unambiguous messages after the last such gap.
        if !s.hints.child
            && !s.hints.forwarded
            && !request.id.is_empty()
            && !ambiguous.contains(request.id)
            && (gap.is_none() || boundary.is_some_and(|n| request.order > n))
        {
            scope.observe(text);
            outline.earlier_at(text, request.at.timestamp_millis());
        }
        if i != 0 && groups.len() >= 64 {
            continue;
        }
        let titles = request_items(text);
        if !titles.is_empty() {
            groups.push((request, titles));
        }
    }
    let mut topics = Vec::new();
    let mut candidates = Vec::new();
    for (request, titles) in groups.into_iter().rev() {
        topics.push((request.order, Some(request.id)));
        for (n, title) in titles.into_iter().enumerate() {
            let key = format!("request:{}:{n}", request.id);
            if let Some(mut task) = item(s, key, &title, "", "用户请求") {
                task.updated_at = request.at.to_rfc3339();
                task.topic_order = request.order as u64;
                candidates.push(task);
            }
        }
    }
    if let Some(n) = boundary {
        let index = topics.partition_point(|(order, _)| *order < n);
        topics.insert(index, (n, None));
    }
    let (mut tasks, retired) = tasks_from_calls(s, calls, &topics);
    for candidate in candidates {
        let renamed = retired.get(&candidate.title);
        if let Some(t) = tasks
            .iter_mut()
            .find(|t| t.title == candidate.title || renamed == Some(&t.key))
        {
            t.topic_order = candidate.topic_order;
            if t.source == "用户请求" {
                t.updated_at = candidate.updated_at;
            }
        } else if renamed.is_none() {
            tasks.push(candidate);
        }
    }
    tasks
}

fn tasks_from_calls(
    s: &Session,
    calls: Vec<Call>,
    topics: &[(usize, Option<&str>)],
) -> (Vec<Extracted>, HashMap<String, String>) {
    let mut tasks = vec![];
    let mut retired = HashMap::new();
    let mut ids = HashMap::new();
    let mut plans = Vec::<(usize, Vec<Extracted>)>::new();
    let mut gap_id = None;
    for call in calls {
        if call.failed || !call.complete {
            continue;
        }
        let Ok(input) = serde_json::from_str::<Input>(&call.input) else {
            continue;
        };
        let receipt = call.receipt.unwrap_or_default();
        if receipt.success == Some(false) {
            continue;
        }
        let id =
            receipt.task.map(|t| t.id).or(receipt.task_id).filter(|id| {
                !id.is_empty() && id.len() < 20 && id.bytes().all(|b| b.is_ascii_digit())
            });
        match call.name {
            "TaskCreate" => {
                let Some(subject) = input.subject else {
                    continue;
                };
                let key = format!("block:{}", call.id);
                if let Some(id) = id {
                    ids.insert(id, key.clone());
                }
                if let Some(mut t) = item(s, key, &subject, "pending", "会话任务") {
                    if let Some(at) = call.at {
                        t.updated_at = at.to_rfc3339();
                    }
                    tasks.push(t)
                }
            }
            "TaskUpdate" if receipt.success == Some(true) && id == input.task_id => {
                let Some(key) = id.and_then(|n| ids.get(&n)).cloned() else {
                    continue;
                };
                let Some(i) = tasks.iter().position(|t| t.key == key) else {
                    continue;
                };
                let status = input.status.as_deref().unwrap_or_default();
                if status == "deleted" {
                    retired.insert(tasks.remove(i).title, key);
                    continue;
                }
                let t = &mut tasks[i];
                // A verified rename need not repeat the task's status. Keep
                // the block key so local flags and saved progress stay linked.
                if let Some(subject) = input.subject {
                    if let Some(new) = item(s, key.clone(), &subject, status, "会话任务") {
                        if t.title != new.title {
                            retired.insert(std::mem::replace(&mut t.title, new.title), key.clone());
                        }
                    }
                }
                if let Some(new) = item(s, key, &t.title, status, "会话任务") {
                    if !new.status.is_empty() {
                        t.status = new.status;
                        t.blocked = new.blocked;
                    }
                }
                if let Some(at) = call.at {
                    t.updated_at = at.to_rfc3339();
                }
            }
            "TodoWrite" | "update_plan" => {
                if let Some(list) = input.todos.or(input.plan) {
                    // Follow-ups update the same snapshot. A different user
                    // request owns separate steps, even if both start at 0.
                    let topic = topics.partition_point(|(n, _)| *n <= call.after_user);
                    if plans.last().is_some_and(|(last, _)| *last == topic) {
                        plans.pop();
                    }
                    let (prefix, fallback_order) = match topics[..topic].last() {
                        // The plan is our only evidence of the new topic when
                        // the user turn fell between the sampled windows.
                        Some((n, None)) => (
                            format!("step:gap:{}", gap_id.get_or_insert(call.id)),
                            *n as u64,
                        ),
                        Some((_, Some(id))) if !plans.is_empty() => (format!("step:{id}"), 0),
                        _ => ("step".to_string(), 0),
                    };
                    let steps = list
                        .iter()
                        .take(100)
                        .enumerate()
                        .filter_map(|(i, v)| {
                            let mut task = item(
                                s,
                                format!("{prefix}:{i}"),
                                &v.content,
                                &v.status,
                                "执行计划",
                            )?;
                            task.topic_order = fallback_order;
                            if let Some(at) = call.at {
                                task.updated_at = at.to_rfc3339();
                            }
                            Some(task)
                        })
                        .collect();
                    plans.push((topic, steps));
                }
            }
            _ => {}
        }
    }
    // A carried-over step keeps its first identity and latest state. Local
    // progress and notes are indexed by that original key.
    let mut latest = HashMap::<String, usize>::new();
    for row in plans.into_iter().rev().flat_map(|(_, items)| items) {
        if let Some(&i) = latest.get(&row.title) {
            tasks[i].key = row.key;
            tasks[i].topic_order = row.topic_order;
        } else if latest.len() < 100 {
            latest.insert(row.title.clone(), tasks.len());
            tasks.push(row);
        }
    }
    (tasks, retired)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn extract(s: &Session, data: &[u8], desktop: bool) -> Vec<Extracted> {
        extract_sample(s, data, desktop, None, &mut Scope::default())
    }

    fn session() -> Session {
        Session {
            id: "s".into(),
            agent: "myagents".into(),
            title: "session".into(),
            workspace: String::new(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            state: "done".into(),
            detail: String::new(),
            messages: Some(4),
            hints: Default::default(),
        }
    }
    fn batch(ops: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({"batch":{"operations":ops}})).unwrap()
    }
    #[test]
    fn matches_confirmed_updates_by_id_and_ignores_tool_content() {
        let mut ops = json!([
            {"kind":"block-upsert","messageId":"a","block":{"id":"c","tool":{"name":"TaskCreate","input":{}}}},
            {"kind":"text-append","blockId":"c","field":"inputJson","offset":0,"text":"{\"subject\":\"Prepare draft\"}"},
            {"kind":"block-update","blockId":"c","target":"tool","details":{"inputComplete":true}},
            {"kind":"text-append","blockId":"c","field":"result","offset":0,"text":"{\"task\":{\"id\":\"7\",\"description\":\"private\"}}"},
            {"kind":"block-upsert","block":{"id":"d","tool":{"name":"TaskCreate","input":{"subject":"Check totals"}}}},
            {"kind":"block-upsert","block":{"id":"u","tool":{"name":"TaskUpdate","input":{"taskId":"7","status":"completed"}}}},
            {"kind":"text-append","blockId":"u","field":"result","offset":0,"text":"{\"taskId\":\"7\",\"success\":true}"},
            {"kind":"block-upsert","block":{"id":"unrelated","tool":{"name":"Other","input":{"subject":"private"}}}}
        ]);
        let tasks = extract(&session(), &batch(ops.clone()), true);
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].status, "done");
        assert_eq!(tasks[1].status, "todo");
        assert!(!serde_json::to_string(&tasks).unwrap().contains("private"));
        ops[6]["text"] = json!("{\"success\":true,\"taskId\":\"8\"}");
        assert_eq!(extract(&session(), &batch(ops), true)[0].status, "todo");
    }
    #[test]
    fn desktop_requests_do_not_inherit_turn_completion() {
        let data = batch(json!([
            {"kind":"message-create","message":{"role":"user","id":"u","timestamp":"2026-01-01T00:00:00Z","content":""}},
            {"kind":"text-append","messageId":"u","field":"text","offset":0,"text":"1. 创建周报模板\n2. 核实本月数据"},
            {"kind":"message-create","message":{"role":"assistant","id":"a","timestamp":"2026-01-01T00:00:00Z","content":"请生成其他任务"}}
        ]));
        let tasks = extract(&session(), &data, true);
        assert_eq!(tasks.len(), 2);
        assert!(tasks.iter().all(|t| t.status.is_empty()));
        assert!(extract(&session(), &data, false).is_empty());
        assert!(request_items("请帮我重置密码").is_empty());
    }
    #[test]
    fn capture_intermediate_requests_but_do_not_repeat_the_plan() {
        let data = batch(json!([
            {"kind":"message-create","message":{"role":"user","id":"a","timestamp":"2026-01-01T00:00:00Z","content":"汇总年度报表"}},
            {"kind":"block-upsert","block":{"id":"todo","tool":{"name":"TodoWrite","input":{"todos":[{"content":"汇总年度报表","status":"completed"}]}}}},
            {"kind":"message-create","message":{"role":"user","id":"b","timestamp":"2026-01-01T00:01:00Z","content":"撰写报表分析；制作汇报PPT"}},
            {"kind":"message-create","message":{"role":"user","id":"c","timestamp":"2026-01-01T00:02:00Z","content":"请继续"}}
        ]));
        let rows = extract(&session(), &data, true);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].status, "done");
        assert_eq!(rows[1].key, "request:b:0");
        assert_eq!(rows[2].key, "request:b:1");
        assert!(rows[1..].iter().all(|t| t.status.is_empty()));
        assert_eq!(rows[0].topic_order, 1);
        assert_eq!(rows[1].topic_order, 2);
        assert_eq!(rows[1].topic_order, rows[2].topic_order);
    }

    fn request(id: &str, text: &str) -> Value {
        json!({"kind":"message-create","message":{"role":"user","id":id,
            "timestamp":"2026-01-01T00:00:00Z","content":text}})
    }

    #[test]
    fn directory_requires_a_surviving_unambiguous_desktop_request() {
        let other = "工作目录：D:/Clients/Orchid";
        let data = batch(json!([
            request("first", "整理报表"),
            request("gone", other),
            {"kind":"messages-remove","messageIds":["gone"]},
            request("tool", ""),
            {"kind":"content-confirm","messageId":"tool","target":"tool","content":other},
            request("mixed", other),
            {"kind":"message-create","message":{"id":"mixed","role":"assistant","content":other}},
            {"kind":"message-create","message":{"id":"auto","role":"user","timestamp":"2026-01-01T00:00:00Z",
                "metadata":{"source":"automation"},"content":other}},
            request("next", ""),
            {"kind":"content-confirm","messageId":"next","content":"项目目录：D:/Clients/Lily"},
            {"kind":"content-confirm","messageId":"next","blockId":"tool","content":other},
            {"kind":"content-confirm","messageId":"next","subagentToolId":"child","content":other}
        ]));
        let mut scope = Scope::default();
        extract_sample(&session(), &data, false, None, &mut scope);
        extract_sample(&session(), &data, true, Some(data.len()), &mut scope);
        assert!(scope.is_empty());
        extract_sample(&session(), &data, true, None, &mut scope);
        assert!(matches!(scope, Scope::Directory(_)));
        let followup = batch(json!([request("last", other)]));
        extract_sample(&session(), &followup, true, None, &mut scope);
        assert!(matches!(scope, Scope::Multiple(_)));
    }

    fn plan(id: &str, title: &str, status: &str) -> Value {
        json!({"kind":"block-upsert","block":{"id":id,"tool":{"name":"TodoWrite",
            "input":{"todos":[{"content":title,"status":status}]}}}})
    }

    #[test]
    fn many_follow_ups_do_not_hide_the_last_independent_request() {
        let mut ops = vec![request("a", "撰写会议纪要"), request("b", "制作年度报表")];
        ops.extend((0..70).map(|i| request(&format!("next{i}"), "请继续")));
        let rows = extract(&session(), &batch(Value::Array(ops)), true);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].title, "制作年度报表");
        assert_eq!(rows[1].topic_order, 2);
    }

    #[test]
    fn new_topic_keeps_earlier_requests_and_their_own_checklists() {
        let data = batch(json!([
            request("a", "撰写会议纪要"),
            plan("one", "撰写会议纪要", "pending"),
            request("b", "请继续"),
            plan("two", "撰写会议纪要", "completed"),
            request("c", "整理客户清单"),
            request("d", "制作年度报表"),
            plan("three", "制作年度报表", "in_progress"),
            request("e", "继续"),
            plan("four", "制作年度报表", "completed"),
            request("f", "看看进度"),
        ]));
        let mut s = session();
        s.updated_at = "2026-01-02T00:00:00Z".into();
        let rows = extract(&s, &data, true);
        assert_eq!(rows.len(), 3);
        let first = rows.iter().find(|t| t.title == "撰写会议纪要").unwrap();
        let middle = rows.iter().find(|t| t.title == "整理客户清单").unwrap();
        let latest = rows.iter().max_by_key(|t| t.topic_order).unwrap();
        assert_eq!(first.key, "step:0");
        assert_eq!(first.status, "done");
        assert_eq!(middle.key, "request:c:0");
        assert!(middle.status.is_empty());
        assert!(middle.topic_order > first.topic_order);
        assert_eq!(latest.title, "制作年度报表");
        assert_eq!(latest.status, "done");
        assert_eq!(latest.key, "step:d:0");
        assert!(latest.topic_order > middle.topic_order);
        assert_eq!(first.updated_at, "2026-01-01T00:00:00+00:00");
    }

    #[test]
    fn a_carried_over_step_keeps_its_key_but_gets_the_latest_status() {
        let data = batch(json!([
            request("a", "撰写会议纪要"),
            plan("one", "撰写会议纪要", "pending"),
            request("b", "制作年度报表"),
            {"kind":"block-upsert","block":{"id":"two","tool":{"name":"TodoWrite",
                "input":{"todos":[
                    {"content":"撰写会议纪要","status":"completed"},
                    {"content":"制作年度报表","status":"in_progress"}
                ]}}}}
        ]));
        let rows = extract(&session(), &data, true);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].key, "step:0");
        assert_eq!(rows[0].status, "done");
        assert_eq!(rows[1].key, "step:b:1");
        assert_eq!(rows[1].status, "doing");
        assert!(rows[0].topic_order < rows[1].topic_order);
    }

    #[test]
    fn a_verified_rename_retains_the_task_and_does_not_steal_a_later_topic() {
        let data = batch(json!([
            request("a", "整理数据清单"),
            {"kind":"block-upsert","block":{"id":"c","tool":{"name":"TaskCreate","input":{"subject":"整理数据清单"}}}},
            {"kind":"text-append","blockId":"c","field":"result","offset":0,"text":"{\"task\":{\"id\":\"7\"}}"},
            request("b", "撰写会议纪要"),
            {"kind":"block-upsert","block":{"id":"u","tool":{"name":"TaskUpdate","input":{"taskId":"7","subject":"汇总数据清单"}}}},
            {"kind":"text-append","blockId":"u","field":"result","offset":0,"text":"{\"taskId\":\"7\",\"success\":true}"}
        ]));
        let rows = extract(&session(), &data, true);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "汇总数据清单");
        assert_eq!(rows[0].key, "block:c");
        assert_eq!(rows[0].status, "todo");
        assert_eq!(rows[0].topic_order, 1);
        assert_eq!(rows[1].title, "撰写会议纪要");
        assert_eq!(rows[1].topic_order, 2);
    }

    #[test]
    fn user_fragments_survive_interleaving_but_ignore_untrusted_or_removed_messages() {
        let data = batch(json!([
            request("a", "撰写会议纪要"),
            request("b", ""),
            {"kind":"text-append","messageId":"b","field":"text","offset":0,"text":"制作📅"},
            request("c", "请继续"),
            {"kind":"text-append","messageId":"b","field":"text","offset":4,"text":"年度报表"},
            request("d", "编写待删除脚本"),
            {"kind":"messages-remove","messageIds":["d"]},
            request("e", "设计展会邀请函"),
            {"kind":"text-append","messageId":"e","field":"text","offset":14,"text":"missing"},
            {"kind":"message-create","message":{"id":"other","role":"user","timestamp":"2026-12-02T02:00:00Z",
                "content":"创建不相关的报表","metadata":{"source":"automation"}}},
            {"kind":"content-confirm","messageId":"b","subagentToolId":"x","content":"设计首页"},
            {"kind":"text-append","messageId":"b","blockId":"hidden","field":"text","offset":8,"text":"hidden"}
        ]));
        let rows = extract(&session(), &data, true);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].title, "制作📅年度报表");
        assert_eq!(rows[1].topic_order, 2);
    }

    fn sampled_rows(records: impl IntoIterator<Item = Vec<u8>>) -> Vec<Extracted> {
        use std::io::Write;
        let root = std::env::temp_dir();
        let path = root.join(format!("trellis-myagents-{}.jsonl", uuid::Uuid::new_v4()));
        let mut file = File::create(&path).unwrap();
        for record in records {
            file.write_all(&record).unwrap();
            file.write_all(b"\n").unwrap();
        }
        drop(file);
        let mut budget = 8 * 1024 * 1024;
        let content = sample(File::open(&path).unwrap(), &mut budget, true);
        std::fs::remove_file(path).unwrap();
        let (data, gap) = content.unwrap();
        assert!(budget < 8 * 1024 * 1024);
        extract_sample(&session(), &data, true, gap, &mut Scope::default())
    }

    #[test]
    fn recent_activity_is_read_beyond_the_old_tail_even_after_a_large_first_record() {
        let rows = sampled_rows([
            batch(json!([{"kind":"skip","text":"a".repeat(720 * 1024)}])),
            batch(json!([request("b", "制作年度报表")])),
            batch(json!([{"kind":"skip","text":"b".repeat(210 * 1024)}])),
        ]);
        assert_eq!(rows[0].title, "制作年度报表");
    }

    #[test]
    fn a_gap_between_samples_must_not_assign_a_new_plan_to_the_old_request() {
        let rows = sampled_rows([
            batch(json!([
                request("a", "撰写会议纪要"),
                plan("one", "撰写会议纪要", "completed")
            ])),
            batch(json!([{"kind":"skip","text":"a".repeat(700 * 1024)}])),
            batch(json!([request("b", "制作年度报表")])),
            batch(json!([{"kind":"skip","text":"b".repeat(5200 * 1024)}])),
            batch(json!([plan("two", "制作年度报表", "pending")])),
            batch(json!([plan("three", "制作年度报表", "in_progress")])),
        ]);
        assert_eq!(rows.len(), 2);
        let first = rows.iter().find(|row| row.title == "撰写会议纪要").unwrap();
        let latest = rows.iter().max_by_key(|row| row.topic_order).unwrap();
        assert_eq!(first.key, "step:0");
        assert_eq!(first.status, "done");
        assert_eq!(latest.title, "制作年度报表");
        assert_eq!(latest.status, "doing");
        assert_eq!(latest.key, "step:gap:two:0");
        assert!(latest.topic_order > first.topic_order);
    }

    #[test]
    fn plan_snapshot_replaces_old_items_and_filters_removed_messages() {
        let data = batch(json!([
            {"kind":"block-upsert","messageId":"gone","block":{"id":"del","tool":{"name":"TaskCreate","input":{"subject":"removed"}}}},
            {"kind":"messages-remove","messageIds":["gone"]},
            {"kind":"block-upsert","block":{"id":"before","tool":{"name":"TodoWrite","input":{"todos":[{"content":"old","status":"pending"}]}}}},
            {"kind":"block-upsert","block":{"id":"after","tool":{"name":"TodoWrite","input":{"todos":[{"content":"new","status":"in_progress"}]}}}}
        ]));
        let tasks = extract(&session(), &data, true);
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].title, "new");
        assert_eq!(tasks[0].status, "doing");
    }
}
