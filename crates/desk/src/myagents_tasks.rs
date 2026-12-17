//! Extract named V2 tool inputs. Keep only a numeric task ID and the success
//! flag from matching receipts. Never use the end of a turn as task completion.
use super::{home_dir, open_v2, read_index, regular_path, Goals, Row};
use crate::{
    extract::{request_titles as request_items, safe_text},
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

pub fn tasks(sessions: &[Session]) -> Vec<Extracted> {
    let mut result = vec![];
    let known: HashMap<_, _> = sessions
        .iter()
        .filter(|s| s.agent == "myagents")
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
    for (s, desktop) in candidates.into_iter().take(150) {
        if budget < 1024 * 1024 {
            break;
        }
        let Some(file) = open_v2(&root, &s.id) else {
            continue;
        };
        let Some(data) = sample(file, &mut budget) else {
            continue;
        };
        let fallback = desktop && !result.iter().any(|t| t.session == s.id);
        result.extend(extract(s, &data, fallback));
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

// Most checklists are created near the start. Include a tail for status changes
// and read the intervening data only for small transcripts with task events.
fn sample(mut file: File, budget: &mut usize) -> Option<Vec<u8>> {
    const HEAD: usize = 640 * 1024;
    const TAIL: usize = 128 * 1024;
    let size = usize::try_from(file.metadata().ok()?.len()).ok()?;
    let mut data = Vec::new();
    (&mut file).take(HEAD as u64).read_to_end(&mut data).ok()?;
    *budget = budget.saturating_sub(data.len());
    if size <= data.len() {
        return Some(data);
    }
    let remaining = size - data.len();
    let head = std::str::from_utf8(&data[..data.iter().rposition(|c| *c == b'\n')?]).ok()?;
    let cap = if has_tools(head) {
        (5 * 1024 * 1024).min(*budget)
    } else {
        TAIL
    };
    if remaining > cap {
        data.truncate(head.len() + 1);
        file.seek(SeekFrom::Start((size - cap) as u64)).ok()?;
        let mut tail = Vec::new();
        file.take(cap as u64).read_to_end(&mut tail).ok()?;
        *budget = budget.saturating_sub(tail.len());
        if let Some(index) = tail.iter().position(|c| *c == b'\n') {
            data.extend_from_slice(&tail[index + 1..]);
        }
    } else {
        file.take(remaining as u64).read_to_end(&mut data).ok()?;
        *budget = budget.saturating_sub(remaining);
    }
    Some(data)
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
            "pending" | "todo" | "blocked" => "todo",
            "in_progress" | "running" | "active" => "doing",
            "review" | "waiting_for_user" => "review",
            "complete" | "completed" | "done" => "done",
            _ => "",
        }
        .into(),
        blocked: matches!(status, "blocked" | "failed"),
        source: source.into(),
        updated_at: s.updated_at.clone(),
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
        if matches!(g.status.as_str(), "canceled" | "cancelled" | "deleted") {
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
struct Record<'a> {
    #[serde(borrow)]
    batch: Batch<'a>,
}
#[derive(Deserialize)]
struct Batch<'a> {
    #[serde(borrow)]
    operations: Vec<Event<'a>>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event<'a> {
    kind: &'a str,
    message: Option<&'a RawValue>,
    message_id: Option<&'a str>,
    message_ids: Option<Vec<&'a str>>,
    content: Option<&'a RawValue>,
    block: Option<&'a RawValue>,
    block_id: Option<&'a str>,
    block_ids: Option<Vec<&'a str>>,
    subagent_tool_id: Option<&'a str>,
    field: Option<&'a str>,
    offset: Option<usize>,
    text: Option<&'a RawValue>,
    target: Option<&'a str>,
    details: Option<&'a RawValue>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message<'a> {
    id: &'a str,
    role: &'a str,
    timestamp: DateTime<Utc>,
    content: &'a RawValue,
    metadata: Option<Metadata<'a>>,
    message_kind: Option<&'a str>,
    async_question_reply: Option<&'a RawValue>,
}
#[derive(Deserialize)]
struct Metadata<'a> {
    source: &'a str,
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

fn extract(s: &Session, data: &[u8], desktop: bool) -> Vec<Extracted> {
    let mut requests: Vec<(&str, DateTime<Utc>, &RawValue)> = vec![];
    let mut covered = 0;
    let mut calls: Vec<Call> = vec![];
    let mut by_id = HashMap::new();
    let mut removed = HashSet::new();
    let mut removed_blocks = HashSet::new();
    let text = std::str::from_utf8(data).unwrap_or_default();
    let tools = has_tools(text);
    if !desktop && !tools {
        return vec![];
    }
    for line in text.lines() {
        if !tools
            && !line.contains(r#""message-create""#)
            && !line.contains(r#""messages-remove""#)
            && !requests.last().is_some_and(|(id, _, _)| line.contains(id))
        {
            continue;
        }
        let Ok(record) = serde_json::from_str::<Record>(line) else {
            continue;
        };
        for op in record.batch.operations {
            if let Some(ids) = op.message_ids {
                removed.extend(ids);
                continue;
            }
            if let Some(ids) = op.block_ids {
                removed_blocks.extend(ids);
                continue;
            }
            if op.subagent_tool_id.is_some() {
                continue;
            }
            if desktop && op.kind == "message-create" {
                let Some(msg) = op
                    .message
                    .and_then(|m| serde_json::from_str::<Message>(m.get()).ok())
                else {
                    continue;
                };
                if msg.role == "user"
                    && msg.async_question_reply.is_none()
                    && msg.message_kind.is_none()
                    && msg.metadata.is_none_or(|m| m.source == "desktop")
                    && msg.content.get().len() <= 4096
                {
                    requests.push((msg.id, msg.timestamp, msg.content));
                }
            } else if desktop
                && matches!(op.kind, "text-append" | "content-confirm")
                && op.block_id.is_none()
                && op.message_id.is_some()
            {
                // The native client first creates an empty user message. Only
                // accept its own plain text, never block/thinking/tool text.
                if let Some((_, _, content)) = requests
                    .last_mut()
                    .filter(|(id, _, _)| Some(*id) == op.message_id)
                {
                    let raw = match (op.kind, op.field, op.offset) {
                        ("text-append", Some("text"), Some(0)) => op.text,
                        ("content-confirm", _, _) => op.content,
                        _ => None,
                    };
                    if let Some(value) = raw {
                        *content = value;
                    }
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
                covered = requests.len();
                let index = *by_id.entry(block.id).or_insert_with(|| {
                    calls.push(Call {
                        name,
                        id: block.id,
                        message: op.message_id,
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
    let mut tasks = tasks_from_calls(s, calls);
    if desktop {
        // A later independent request may follow a structured checklist.
        // Keep the original first/last keys and include intervening turns.
        if !tasks.is_empty() {
            requests.drain(..covered);
        }
        requests.retain(|(id, _, _)| !removed.contains(id));
        let rest = requests.get(1..).unwrap_or_default();
        for &(id, timestamp, content) in requests
            .first()
            .into_iter()
            .chain(rest.iter().rev().take(64))
        {
            let Some(text) = string(content).filter(|q| q.len() <= 4096) else {
                continue;
            };
            for (n, title) in request_items(&text).into_iter().enumerate() {
                if tasks.iter().any(|t| t.title == title) {
                    continue;
                }
                if let Some(mut task) = item(s, format!("request:{id}:{n}"), &title, "", "用户请求")
                {
                    task.updated_at = timestamp.to_rfc3339();
                    tasks.push(task);
                }
            }
        }
    }
    tasks
}

fn tasks_from_calls(s: &Session, calls: Vec<Call>) -> Vec<Extracted> {
    let mut tasks = vec![];
    let mut ids = HashMap::new();
    let mut steps = vec![];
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
                if let Some(t) = item(s, key, &subject, "pending", "会话任务") {
                    tasks.push(t)
                }
            }
            "TaskUpdate" if receipt.success == Some(true) && id == input.task_id => {
                let Some(key) = id.and_then(|n| ids.get(&n)).cloned() else {
                    continue;
                };
                let Some(status) = input.status else { continue };
                if matches!(status.as_str(), "deleted" | "cancelled" | "canceled") {
                    tasks.retain(|t| t.key != key);
                    continue;
                }
                if let Some(t) = tasks.iter_mut().find(|t| t.key == key) {
                    if let Some(new) = item(s, key, &t.title, &status, "会话任务") {
                        *t = new
                    }
                }
            }
            "TodoWrite" | "update_plan" => {
                if let Some(list) = input.todos.or(input.plan) {
                    steps = list
                        .iter()
                        .take(100)
                        .enumerate()
                        .filter_map(|(i, v)| {
                            item(s, format!("step:{i}"), &v.content, &v.status, "执行计划")
                        })
                        .collect();
                }
            }
            _ => {}
        }
    }
    tasks.extend(steps);
    tasks
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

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
