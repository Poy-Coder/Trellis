//! Prefer structured goals and checklist snapshots. A user request is only
//! a fallback, and a completed chat turn never marks a request as done.
use super::{codex_home, database, rollout_tail, Session, EVENT_LIMIT, LIMIT};
use crate::{extract::request_titles, Extracted};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{value::RawValue, Value};
use std::hash::{DefaultHasher, Hasher};

pub fn tasks(sessions: &[Session]) -> Vec<Extracted> {
    let mut selected: Vec<_> = sessions.iter().filter(|s| s.agent == "codex").collect();
    if selected.is_empty() {
        return vec![];
    }
    // The caller can pass sessions from several sources in arbitrary order.
    selected.sort_by_key(|s| {
        (
            s.title.starts_with("子 Agent · "),
            std::cmp::Reverse(&s.updated_at),
        )
    });
    let Ok(home) = codex_home() else {
        return vec![];
    };
    let Ok(Some(index)) = database(&home, "state_") else {
        return vec![];
    };
    let goals = database(&home, "goals_").ok().flatten();
    let root = home.join("sessions");
    let mut out = Vec::new();
    let Ok(mut query) =
        index.prepare("SELECT rollout_path FROM threads WHERE id=?1 AND archived=0")
    else {
        return out;
    };
    for (i, s) in selected.into_iter().take(LIMIT).enumerate() {
        let Ok(path) = query.query_row([&s.id], |r| r.get::<_, String>(0)) else {
            continue;
        };
        let mut batch = Batch::default();
        // At most 20 MiB across all sessions. Never follow arbitrary file paths
        // from a feed or open an archived rollout.
        if i < EVENT_LIMIT {
            let bytes = if i < 10 { 1024 * 1024 } else { 256 * 1024 };
            if let Some(tail) = rollout_tail(&root, &path, &s.id, bytes) {
                batch = events(s, &tail);
            }
        }
        if let Some(db) = goals.as_ref() {
            // The current row overrides historical events, including a cleared goal.
            batch.goal = indexed_goal(db, s);
        }
        if !s.title.starts_with("子 Agent · ") {
            batch.mark_unfinished(s);
            if batch.goal.is_none() && batch.steps.is_empty() {
                for first in first_requests(&index, s).unwrap_or_default() {
                    if batch.requests.iter().all(|r| r.key != first.key) {
                        out.push(first);
                    }
                }
            }
            // A later user request can start a new task after an older plan.
            out.extend(batch.requests.into_iter().filter(|r| {
                batch
                    .goal
                    .iter()
                    .chain(&batch.steps)
                    .all(|step| r.updated_at > step.updated_at && r.title != step.title)
            }));
        }
        out.extend(batch.goal);
        out.extend(batch.steps);
    }
    out
}

fn task(s: &Session, kind: &str, name: &str, status: &str, at: DateTime<Utc>) -> Option<Extracted> {
    let title: String = name
        .trim()
        .lines()
        .next()?
        .trim()
        .chars()
        .take(120)
        .collect();
    if title.is_empty() || !crate::extract::safe_text(name) || title.contains("://") {
        return None;
    }
    // The same checklist item keeps its identity across updates and reordering.
    // Never include a raw title or user prompt in the key.
    let mut digest = DefaultHasher::new();
    digest.write(title.as_bytes());
    Some(Extracted {
        agent: "codex".into(),
        session: s.id.clone(),
        key: format!("{kind}-{:016x}", digest.finish()),
        title,
        status: status.into(),
        blocked: false,
        source: match kind {
            "goal" => "会话目标",
            "plan" => "执行计划",
            _ => "用户请求",
        }
        .into(),
        updated_at: at.to_rfc3339_opts(SecondsFormat::Millis, true),
    })
}

fn goal(s: &Session, title: &str, state: &str, at: DateTime<Utc>) -> Option<Extracted> {
    let (status, blocked) = match state {
        "complete" => ("done", false),
        "active" => ("doing", false),
        "paused" => ("todo", false),
        "blocked" | "usage_limited" | "budget_limited" | "usageLimited" | "budgetLimited" => {
            ("doing", true)
        }
        _ => return None,
    };
    let mut row = task(s, "goal", title, status, at)?;
    row.blocked = blocked;
    Some(row)
}

fn indexed_goal(db: &Connection, s: &Session) -> Option<Extracted> {
    let sql = "SELECT substr(objective,1,256), status, updated_at_ms FROM thread_goals WHERE thread_id=?1";
    let (title, state, updated): (String, String, i64) = db
        .prepare_cached(sql)
        .ok()?
        .query_row([&s.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .ok()?;
    goal(s, &title, &state, DateTime::from_timestamp_millis(updated)?)
}

fn first_requests(db: &Connection, s: &Session) -> Option<Vec<Extracted>> {
    let sql = "SELECT substr(first_user_message,1,512),created_at FROM threads WHERE id=?1 AND archived=0";
    let (text, created): (String, i64) = db
        .prepare_cached(sql)
        .ok()?
        .query_row([&s.id], |r| Ok((r.get(0)?, r.get(1)?)))
        .ok()?;
    let at = DateTime::from_timestamp(created, 0)?;
    Some(
        request_titles(request_body(&text)?)
            .into_iter()
            .filter_map(|title| task(s, "request", &title, "", at))
            .collect(),
    )
}

#[derive(Default)]
struct Batch {
    steps: Vec<Extracted>,
    goal: Option<Extracted>,
    requests: Vec<Extracted>,
    progress: Option<Progress>,
    // Requests are read newest first. Only the most recent user message
    // belonging to the open turn can provide its task(s).
    current: Option<std::ops::Range<usize>>,
}

struct Progress {
    status: &'static str,
    source: &'static str,
    blocked: bool,
    at: DateTime<Utc>,
}

impl Progress {
    fn from_turn(turn: &super::Turn<'_>) -> Option<Self> {
        let (status, source, blocked) = match turn.state {
            "active" => ("doing", "本轮执行中", false),
            "waiting" => ("doing", "等待输入", true),
            "failed" => ("todo", "本轮失败", true),
            "idle" => ("todo", "本轮中断", false),
            _ => return None,
        };
        Some(Self {
            status,
            source,
            blocked,
            at: turn.at,
        })
    }
}

impl Batch {
    fn mark_unfinished(&mut self, s: &Session) {
        let Some(p) = self.progress.take() else {
            return;
        };
        let structured = || self.goal.iter().chain(&self.steps);
        if let Some(range) = self.current.take().filter(|r| !r.is_empty()) {
            let stamp = p.at.to_rfc3339_opts(SecondsFormat::Millis, true);
            for task in &mut self.requests[range] {
                // A distinct request can follow a finished plan. Do not use
                // its activity to reopen any of the earlier steps.
                if structured().any(|t| {
                    t.status != "done" || t.updated_at >= task.updated_at || t.title == task.title
                }) {
                    continue;
                }
                task.status = p.status.into();
                task.source = p.source.into();
                task.blocked = p.blocked;
                if stamp > task.updated_at {
                    task.updated_at = stamp.clone();
                }
            }
            return;
        }
        if structured().next().is_some() {
            return;
        }
        // The prompt can be a short follow-up or outside the bounded tail.
        // Keep a single resumable thread instead of promoting old requests.
        let title = if crate::extract::ordinary_request(&s.title) {
            s.title.as_str()
        } else {
            "未结束的 Codex 会话"
        };
        if let Some(mut row) = task(s, "turn", title, p.status, p.at) {
            row.key = "session-title".into();
            row.source = p.source.into();
            row.blocked = p.blocked;
            self.requests.push(row);
        }
    }
}

#[derive(Deserialize)]
struct Record<'a> {
    timestamp: DateTime<Utc>,
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(alias = "threadId")]
    thread_id: Option<&'a str>,
    #[serde(borrow)]
    payload: &'a RawValue,
}

#[derive(Deserialize)]
struct Header<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    name: Option<&'a str>,
    #[serde(alias = "threadId")]
    thread_id: Option<&'a str>,
    #[serde(alias = "turnId")]
    turn_id: Option<&'a str>,
    #[serde(borrow)]
    item: Option<Item<'a>>,
}

#[derive(Deserialize)]
struct Item<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(alias = "threadId")]
    thread_id: Option<&'a str>,
}

// Ignore image data and file metadata. Only the public text parts of a
// verified UserMessage can be passed to the ordinary request filters.
fn user_text(raw: &str, legacy: bool) -> Option<String> {
    #[derive(Deserialize)]
    struct Message {
        message: Option<String>,
        item: Option<Content>,
    }
    #[derive(Deserialize)]
    struct Content {
        content: Vec<Part>,
    }
    #[derive(Deserialize)]
    struct Part {
        #[serde(rename = "type")]
        kind: String,
        text: Option<String>,
    }
    let message = serde_json::from_str::<Message>(raw).ok()?;
    let text = if legacy {
        message.message?
    } else {
        message
            .item?
            .content
            .into_iter()
            .filter(|part| matches!(part.kind.as_str(), "text" | "Text"))
            .filter_map(|part| part.text)
            .collect::<Vec<_>>()
            .join("\n")
    };
    request_body(&text).map(str::to_owned)
}

fn request_body(text: &str) -> Option<&str> {
    let mut body = text.trim();
    if let Some(files) = body.strip_prefix("# Files mentioned by the user:") {
        body = files.split_once("\n## My request:")?.1.trim();
    }
    (body.len() <= 4096).then_some(body)
}

fn events(s: &Session, bytes: &[u8]) -> Batch {
    let now = Utc::now();
    let turn = super::latest_turn(&s.id, bytes, now);
    let mut batch = Batch {
        progress: turn.as_ref().and_then(Progress::from_turn),
        ..Batch::default()
    };
    let mut in_turn = batch.progress.is_some();
    let mut terminal_seen = false;
    let mut found_plan = false;
    for line in bytes.rsplit(|&b| b == b'\n') {
        // The type field can follow a large inline image. Decode just the
        // header before applying size limits, independent of JSON key order.
        let Ok(record) = serde_json::from_slice::<Record>(line) else {
            continue;
        };
        let raw = record.payload.get();
        let Ok(h) = serde_json::from_str::<Header>(raw) else {
            continue;
        };
        let is_request = h.kind == "user_message"
            || (h.kind == "item_completed"
                && h.item.as_ref().is_some_and(|i| i.kind == "UserMessage"));
        if (line.len() > 32 * 1024 && !is_request)
            || record.thread_id.is_some_and(|id| id != s.id)
            || h.thread_id.is_some_and(|id| id != s.id)
            || h.item
                .as_ref()
                .and_then(|item| item.thread_id)
                .is_some_and(|id| id != s.id)
            || record.timestamp > now + chrono::Duration::seconds(30)
        {
            continue;
        }
        let at = record.timestamp;
        // Do not inspect role=user response items. They also carry environment
        // context, injected instructions, and messages from other agents.
        match (record.kind, h.kind) {
            ("event_msg", "task_started" | "turn_started" | "task_complete" | "turn_complete") => {
                in_turn = false;
            }
            ("event_msg", "turn_aborted" | "turn_failed") => {
                // Traversing backwards, the latest interruption belongs to
                // this turn. An earlier one delimits a different request.
                in_turn &= !terminal_seen && turn.as_ref().is_some_and(|t| t.at == at);
                terminal_seen = true;
            }
            ("event_msg", "plan_update") if !found_plan => {
                if let Ok(data) = serde_json::from_str::<Value>(raw) {
                    found_plan = read_plan(&mut batch, s, &data, at);
                }
            }
            ("response_item", "function_call") if !found_plan && h.name == Some("update_plan") => {
                let Ok(data) = serde_json::from_str::<Value>(raw) else {
                    continue;
                };
                if let Some(args) = data["arguments"].as_str() {
                    if let Ok(plan) = serde_json::from_str::<Value>(args) {
                        found_plan = read_plan(&mut batch, s, &plan, at);
                    }
                } else {
                    found_plan = read_plan(&mut batch, s, &data["arguments"], at);
                }
            }
            ("event_msg", "thread_goal_updated") if batch.goal.is_none() => {
                let Ok(data) = serde_json::from_str::<Value>(raw) else {
                    continue;
                };
                let g = &data["goal"];
                if g["threadId"].as_str().is_some_and(|id| id != s.id) {
                    continue;
                }
                if let (Some(name), Some(status)) = (g["objective"].as_str(), g["status"].as_str())
                {
                    batch.goal = goal(s, name, status, at);
                }
            }
            ("event_msg", "user_message" | "item_completed")
                if !found_plan
                    && batch.goal.is_none()
                    && batch.requests.len() < 48
                    && is_request =>
            {
                let start = batch.requests.len();
                if let Some(text) = user_text(raw, h.kind == "user_message") {
                    for title in request_titles(&text) {
                        if let Some(row) = task(s, "request", &title, "", at) {
                            if !batch.requests.iter().any(|r| r.key == row.key) {
                                batch.requests.push(row);
                            }
                        }
                    }
                }
                if in_turn
                    && batch.current.is_none()
                    && !turn
                        .as_ref()
                        .and_then(|t| t.id)
                        .zip(h.turn_id)
                        .is_some_and(|(a, b)| a != b)
                {
                    batch.current = Some(start..batch.requests.len());
                }
            }
            _ => {}
        }
    }
    batch
}

fn read_plan(batch: &mut Batch, s: &Session, data: &Value, at: DateTime<Utc>) -> bool {
    let Some(steps) = data["plan"].as_array() else {
        return false;
    };
    for step in steps.iter().take(64) {
        let state = match step["status"].as_str() {
            Some("completed") => "done",
            Some("in_progress") => "doing",
            Some("pending") => "todo",
            _ => continue,
        };
        if let Some(row) = step["step"]
            .as_str()
            .and_then(|t| task(s, "plan", t, state, at))
        {
            if !batch.steps.iter().any(|r| r.key == row.key) {
                batch.steps.push(row)
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn demo() -> Session {
        super::super::session("abc".into(), "Demo", "", Utc::now())
    }

    fn row(ty: &str, payload: Value) -> String {
        json!({"type":ty,"timestamp":Utc::now(),"payload":payload}).to_string()
    }

    fn follow(s: &Session, payloads: &[Value]) -> Batch {
        let lines = payloads
            .iter()
            .map(|v| row("event_msg", v.clone()))
            .collect::<Vec<_>>()
            .join("\n");
        let mut batch = events(s, lines.as_bytes());
        batch.mark_unfinished(s);
        batch
    }

    #[test]
    fn only_current_request_follows_turn_and_keeps_manual_state_key() {
        let s = demo();
        let mut lines = vec![
            json!({"type":"user_message","message":"撰写春季宣传文章","turn_id":"old"}),
            json!({"type":"task_complete","turn_id":"old"}),
            json!({"type":"task_started","turn_id":"new"}),
            json!({"type":"user_message","message":"制作年度经营报表；整理采购清单","turn_id":"new"}),
        ];
        let active = follow(&s, &lines);
        assert_eq!(active.requests.len(), 3);
        assert_eq!(
            active
                .requests
                .iter()
                .filter(|t| t.status == "doing")
                .count(),
            2
        );
        assert!(active.requests[2].status.is_empty());
        for (signal, status, blocked) in [
            ("request_user_input", "doing", true),
            ("turn_failed", "todo", true),
            ("turn_aborted", "todo", false),
            ("task_complete", "", false),
        ] {
            lines.push(json!({"type":signal,"turn_id":"new"}));
            let b = follow(&s, &lines);
            assert_eq!(b.requests[0].key, active.requests[0].key);
            assert_eq!(b.requests[0].status, status);
            assert_eq!(b.requests[0].blocked, blocked);
            assert!(b.requests[2].status.is_empty());
            lines.pop();
        }
    }

    #[test]
    fn interrupted_followup_recovers_thread_without_promoting_unrelated_work() {
        let mut s = demo();
        s.title = "季度汇报".into();
        let lines = [
            json!({"type":"user_message","turn_id":"old","message":"整理上个月的采购清单"}),
            json!({"type":"item_completed","turn_id":"new","item":{"type":"UserMessage",
                "content":[{"type":"Text","text":"继续"}]}}),
            json!({"type":"turn_aborted","turn_id":"new"}),
            json!({"type":"task_complete","threadId":"other"}),
        ];
        let b = follow(&s, &lines);
        assert_eq!(b.requests.len(), 2);
        assert!(b.requests[0].status.is_empty());
        assert_eq!(b.requests[1].title, s.title);
        assert_eq!(b.requests[1].source, "本轮中断");
        assert_eq!(b.requests[1].key, "session-title");
        s.title = "password=private".into();
        let fallback = follow(&s, &lines[2..]);
        assert_eq!(fallback.requests[0].title, "未结束的 Codex 会话");
    }

    #[test]
    fn plan_is_authoritative_and_a_new_task_can_follow_completion() {
        let s = demo();
        let lines = [
            json!({"type":"task_started","turn_id":"one"}),
            json!({"type":"user_message","message":"整理上个月的采购清单"}),
            json!({"type":"plan_update","plan":[{"step":"整理采购清单","status":"completed"}]}),
            json!({"type":"turn_aborted","turn_id":"one"}),
        ];
        let b = follow(&s, &lines);
        assert!(b.requests.is_empty());
        assert_eq!(b.steps[0].status, "done");
        let older =
            json!({"type":"event_msg","timestamp":"2020-01-01T00:00:00Z","payload":lines[2]});
        let next = row(
            "event_msg",
            json!({"type":"user_message","message":"撰写春季宣传文章"}),
        );
        let stop = row("event_msg", json!({"type":"turn_aborted"}));
        let mut b = events(&s, format!("{older}\n{next}\n{stop}").as_bytes());
        b.mark_unfinished(&s);
        assert_eq!(b.steps[0].status, "done");
        assert_eq!(b.requests[0].status, "todo");
    }

    #[test]
    fn attachment_headers_and_other_threads_cannot_supply_tasks() {
        let text = "\n# Files mentioned by the user:\r\n## 制作示例表格: C:/tmp/data.png\r\n## My request:\r\n帮我制作季度报表";
        let message = json!({"type":"item_completed","item":{"type":"UserMessage","content":[
            {"type":"Text","text":text},
            {"type":"local_image","data":"x".repeat(96000)}
        ]}});
        let s = demo();
        let b = follow(
            &s,
            &[
                message.clone(),
                json!({"type":"item_completed","item":{"type":"UserMessage","thread_id":"other",
                "content":[{"type":"text","text":"请制作销售报表"}]}}),
            ],
        );
        assert_eq!(b.requests.len(), 1);
        assert_eq!(b.requests[0].title, "制作季度报表");
        assert!(b.requests[0].status.is_empty());
        let mut unsafe_message = message;
        unsafe_message["item"]["content"][1] = json!({"type":"text","text":"password=private"});
        assert!(follow(&s, &[unsafe_message]).requests.is_empty());
    }

    #[test]
    fn latest_plan_is_a_snapshot_and_progress_keeps_identity() {
        let first = row(
            "event_msg",
            json!({"type":"plan_update","plan":[
                {"step":"Draft","status":"pending"},{"step":"Dropped","status":"pending"}
            ]}),
        );
        let last = row(
            "response_item",
            json!({"type":"function_call","name":"update_plan",
            "arguments":json!({"plan":[
                {"step":"Audit","status":"in_progress"},{"step":"Draft","status":"completed"},
                {"step":"Send","status":"pending"},{"step":"api_key: hidden","status":"completed"}
            ]}).to_string()}),
        );
        let s = demo();
        let original = events(&s, first.as_bytes());
        let batch = events(&s, format!("{first}\n{last}\n{{").as_bytes());
        assert_eq!(batch.steps.len(), 3);
        assert_eq!(batch.steps[0].status, "doing");
        assert_eq!(batch.steps[1].status, "done");
        assert_eq!(batch.steps[1].key, original.steps[0].key);
        assert_eq!(batch.steps[2].status, "todo");
    }

    #[test]
    fn multiple_deliverables_and_intermediate_turns_keep_their_keys() {
        let lines = [
            "调研年度采购趋势；制作年度汇报PPT",
            "设计展会邀请函",
            "好的",
            "设计展会邀请函",
        ]
        .map(|s| row("event_msg", json!({"type":"user_message","message":s})));
        let s = demo();
        let rows = events(&s, lines.join("\n").as_bytes()).requests;
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r.status.is_empty()));
        let earlier = events(&s, lines[1].as_bytes());
        assert!(rows.iter().any(|t| t.key == earlier.requests[0].key));
    }

    #[test]
    fn verified_user_only_and_turn_completion_is_not_task_completion() {
        let lines = [
            row(
                "event_msg",
                json!({"type":"item_completed","thread_id":"abc",
                "item":{"type":"UserMessage","content":[{"type":"text","text":"Create a test report"}]}}),
            ),
            row(
                "event_msg",
                json!({"type":"user_message","thread_id":"other","message":"Build another app"}),
            ),
            row(
                "response_item",
                json!({"type":"message","role":"user","content":"Create UserMessage data"}),
            ),
            row(
                "response_item",
                json!({"type":"function_call_output","name":"update_plan",
                "plan":[{"step":"invented","status":"completed"}]}),
            ),
            row("event_msg", json!({"type":"task_complete"})),
        ];
        let b = events(&demo(), lines.join("\n").as_bytes());
        assert!(b.steps.is_empty());
        let request = b.requests.first().unwrap();
        assert_eq!(request.title, "Create a test report");
        assert!(request.status.is_empty());
    }

    #[test]
    fn indexed_goal_and_first_request_have_distinct_evidence() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE thread_goals(thread_id, objective, status, updated_at_ms);
            INSERT INTO thread_goals VALUES('abc','Ship release','budget_limited',123000);
            CREATE TABLE threads(id, archived, first_user_message, created_at);
            INSERT INTO threads VALUES ('abc',0,'Prepare release notes',42);",
        )
        .unwrap();
        let s = demo();
        let r = indexed_goal(&db, &s).unwrap();
        assert!(r.blocked);
        assert_ne!(r.status, "done");
        db.execute("UPDATE thread_goals SET status='complete'", [])
            .unwrap();
        let done = indexed_goal(&db, &s).unwrap();
        assert_eq!(r.key, done.key);
        assert_eq!(done.status, "done");
        let first = first_requests(&db, &s).unwrap().remove(0);
        assert!(first.status.is_empty());
        assert_eq!(first.updated_at, "1970-01-01T00:00:42.000Z");
    }
}
