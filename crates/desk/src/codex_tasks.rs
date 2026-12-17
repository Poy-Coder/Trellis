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
    selected.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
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
        request_titles(&text)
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
}

#[derive(Deserialize)]
struct Record<'a> {
    timestamp: DateTime<Utc>,
    #[serde(rename = "type")]
    kind: &'a str,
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
    #[serde(borrow)]
    item: Option<Item<'a>>,
}

#[derive(Deserialize)]
struct Item<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
}

fn events(s: &Session, bytes: &[u8]) -> Batch {
    let mut batch = Batch::default();
    let mut found_plan = false;
    for line in bytes.rsplit(|&b| b == b'\n') {
        if line.len() > 32 * 1024 {
            continue;
        }
        let Ok(text) = std::str::from_utf8(line) else {
            continue;
        };
        let head = &text[..text.floor_char_boundary(1024)];
        if ![
            "\"plan_update\"",
            "\"update_plan\"",
            "\"thread_goal_updated\"",
            "\"UserMessage\"",
            "\"user_message\"",
        ]
        .iter()
        .any(|v| head.contains(v))
        {
            continue;
        }
        let Ok(record) = serde_json::from_str::<Record>(text) else {
            continue;
        };
        let raw = record.payload.get();
        let Ok(h) = serde_json::from_str::<Header>(raw) else {
            continue;
        };
        if h.thread_id.is_some_and(|id| id != s.id) {
            continue;
        }
        let at = record.timestamp;
        // Do not inspect role=user response items. They also carry environment
        // context, injected instructions, and messages from other agents.
        match (record.kind, h.kind) {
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
                    && (h.kind == "user_message"
                        || h.item.as_ref().is_some_and(|i| i.kind == "UserMessage")) =>
            {
                let Ok(data) = serde_json::from_str::<Value>(raw) else {
                    continue;
                };
                let text = if h.kind == "user_message" {
                    data["message"].as_str()
                } else {
                    data["item"]["content"].as_array().and_then(|content| {
                        content
                            .iter()
                            .find(|c| c["type"] == "text")
                            .and_then(|c| c["text"].as_str())
                    })
                };
                if let Some(text) = text.filter(|t| t.len() <= 4096) {
                    for title in request_titles(text) {
                        if let Some(row) = task(s, "request", &title, "", at) {
                            if !batch.requests.iter().any(|r| r.key == row.key) {
                                batch.requests.push(row);
                            }
                        }
                    }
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
        json!({"type":ty,"timestamp":"2026-12-17T00:00:00Z","payload":payload}).to_string()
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
