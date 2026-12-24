//! Read DSH's projection cache. Never open the raw *.jsonl.zstd sessions.
use crate::{Extracted, Session};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{
    de::{DeserializeOwned, IgnoredAny},
    Deserialize,
};
use serde_json::Value;
use std::{fs, path::Path};

#[path = "dsh_tasks.rs"]
mod extraction;

pub(crate) const MAX_PROJECTION_BYTES: u64 = 4 * 1024 * 1024;

pub(crate) fn index_dir() -> Result<std::path::PathBuf> {
    Ok(trellis_local::client_paths::dsh()?.join("storages/session_projcache/sessions"))
}

pub fn scan() -> Result<Vec<Session>> {
    Ok(scan_dir(&index_dir()?, None)?.0)
}

pub fn scan_work(hub: &Value) -> Result<(Vec<Session>, Vec<Extracted>)> {
    scan_dir(&index_dir()?, Some(hub))
}

fn scan_dir(dir: &Path, hub: Option<&Value>) -> Result<(Vec<Session>, Vec<Extracted>)> {
    let now = Utc::now().timestamp_millis();
    let mut result = Vec::new();
    let mut tasks = Vec::new();
    // Only a completed DSH receipt affects interpretation of the projection.
    let revision = crate::file_cache::fingerprint(hub.map(|state| {
        state["tasks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["driver_agent"] == "dsh" && t["status"] == "done" && t["blocked"] != true)
            .map(|t| (t["id"].as_str(), t["updated_at"].as_str()))
            .collect::<Vec<_>>()
    }));
    visit(
        dir,
        |path, id| {
            crate::file_cache::timed(
                path,
                if hub.is_some() {
                    "dsh-work"
                } else {
                    "dsh-session"
                },
                revision,
                || {
                    let record = read::<Rows>(path)?;
                    let turn = record.rows.last_turn();
                    let Some(mut session) = record.session(id, now) else {
                        return Some(None);
                    };
                    let mut board = Vec::new();
                    if let Some(hub) = hub {
                        extraction::read_board(record.rows, &mut session, turn, hub, &mut board);
                    }
                    Some(Some((session, board)))
                },
                |item| {
                    item.as_ref()
                        .and_then(|pair| crate::file_cache::session_lifetime(&pair.0))
                },
            )
        },
        |_, item| {
            if let Some((s, mut board)) = item {
                result.push(s);
                tasks.append(&mut board);
            }
        },
    )?;
    result.sort_unstable_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok((result, tasks))
}

fn read<R: DeserializeOwned>(path: &Path) -> Option<Record<R>> {
    Some(
        trellis_local::storage::read_json::<Projection<R>>(path, MAX_PROJECTION_BYTES)
            .ok()?
            .record,
    )
}

// Called only after the raw log was resolved to a unique native directory.
// Bind the projection to this particular set of completed turns.
pub(crate) fn previews(id: &str, workspace: &str, updated: &str) -> Option<Vec<(u64, String)>> {
    let dir = index_dir().ok()?;
    if !trellis_local::storage::directory(&dir).ok()? {
        return None;
    }
    let record = read::<Rows>(&dir.join(format!("{id}.json")))?;
    let session = record.session(id, Utc::now().timestamp_millis())?;
    if session.hints.child || session.workspace != workspace || session.updated_at != updated {
        return None;
    }
    let last = record.rows.last_turn()?;
    record.rows.turn_outline.val?.clipped(last.number)
}

fn visit<T>(
    dir: &Path,
    mut load: impl FnMut(&Path, &str) -> Option<T>,
    mut handle: impl FnMut(&str, T),
) -> Result<()> {
    if !trellis_local::storage::directory(dir)? {
        return Ok(());
    }
    let entries = fs::read_dir(dir).context("未找到或无法读取 DSH 会话索引")?;
    let mut files = 0;
    let mut parsed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if !entry.file_type().is_ok_and(|t| t.is_file())
            || path.extension().and_then(|e| e.to_str()) != Some("json")
        {
            continue;
        }
        let Some(id) = path.file_stem().and_then(|v| v.to_str()) else {
            continue;
        };
        files += 1;
        if let Some(item) = load(&path, id) {
            parsed += 1;
            handle(id, item)
        }
    }
    if files > 0 && parsed == 0 {
        bail!("DSH 会话索引暂时无法解析");
    }
    Ok(())
}

#[derive(Deserialize)]
struct Projection<R = Rows> {
    record: Record<R>,
}

#[derive(Deserialize)]
struct Record<R = Rows> {
    identity: Identity,
    rows: R,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Identity {
    cwd: Option<String>,
    created_at: Option<i64>,
}

#[derive(Deserialize, Default)]
struct Row<T = Value> {
    val: Option<T>,
}

// The board and session use a single allow-list projection. Never materialize tool payloads.
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Rows {
    title: Row<String>,
    working_directory: Row<String>,
    session_list_metadata: Row,
    time_context: Row,
    turn_boundary: Row,
    subagent: Row,
    user_questions: Row<Questions>,
    todos: Row<Vec<extraction::Item>>,
    agent_team: Row<extraction::Board>,
    goal: Row<extraction::Goal>,
    turn_outline: Row<extraction::Outline>,
}

struct LastTurn {
    number: u64,
    prompt_ms: i64,
    end_ms: i64,
}

impl Rows {
    fn current_goal(&self) -> Option<&extraction::Current> {
        self.goal
            .val
            .as_ref()
            .filter(|g| g.failure.is_none())
            .and_then(|g| g.current.as_ref())
    }

    // Context refreshes and goal updates can continue between visible messages.
    // Only trust them on an open turn. A cache rewrite alone is not activity.
    fn open_activity(&self, now: i64) -> Option<i64> {
        let time = self.time_context.val.as_ref().unwrap_or(&Value::Null);
        [
            time["lastInjectionTime"].as_i64(),
            time["lastTurnInjectionTime"].as_i64(),
            self.current_goal()
                .filter(|current| current.goal.phase == "active")
                .map(|current| current.updated_at),
        ]
        .into_iter()
        .flatten()
        .filter(|&at| at > 0 && at <= now)
        .max()
    }

    fn last_turn(&self) -> Option<LastTurn> {
        let boundary = self.turn_boundary.val.as_ref()?;
        if boundary.get("openTurnStartSeq") != Some(&Value::Null)
            || boundary["lastStepBoundary"]["kind"] != "end"
        {
            return None;
        }
        let prompt_ms = self.session_list_metadata.val.as_ref()?["lastPromptAt"].as_i64()?;
        let end_ms = self.time_context.val.as_ref()?["lastMessageTime"].as_i64()?;
        (end_ms >= prompt_ms).then_some(LastTurn {
            number: boundary["lastTurn"].as_u64()?,
            prompt_ms,
            end_ms,
        })
    }
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Navigation {
    session_list_metadata: Row,
    subagent: Row,
    subagent_catalog: Row,
}

/// DSH's Ctrl+K index hides child sessions. Only return a nonblank, persisted
/// main session or a verified child's unique parent, never arbitrary input.
pub fn navigation_id(session: &str) -> Option<String> {
    let home = trellis_local::client_paths::dsh().ok()?;
    let mut found = false;
    let mut parent = Vec::new();
    let mut main = false;
    visit(
        &index_dir().ok()?,
        |path, _| read::<Navigation>(path),
        |id, record| {
            let row = record.rows;
            if !row
                .session_list_metadata
                .val
                .is_some_and(|v| v["blank"] == false)
            {
                return;
            }
            let child = row.subagent.val.is_some_and(|v| v["identity"].is_object());
            if id == session {
                found = true;
                main = !child && id.starts_with("session-");
            }
            if !child
                && id.starts_with("session-")
                && row.subagent_catalog.val.is_some_and(|v| {
                    v["head"]["values"]
                        .as_array()
                        .is_some_and(|items| items.iter().any(|item| item["childId"] == session))
                })
            {
                parent.push(id.to_owned());
            }
        },
    )
    .ok()?;
    if !found || (!main && parent.len() != 1) {
        return None;
    }
    let target = if main { session } else { &parent[0] };
    // Check native storage by metadata only. No path is constructed from
    // request data and no session file is opened.
    let sessions = home.join("sessions");
    if !crate::cli::directory(&sessions) {
        return None;
    }
    for workspace in fs::read_dir(sessions).ok()?.flatten() {
        if !workspace.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Ok(children) = fs::read_dir(workspace.path()) else {
            continue;
        };
        for child in children.flatten() {
            if child.file_name() != target || !child.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            if fs::read_dir(child.path()).ok()?.flatten().any(|f| {
                let name = f.file_name();
                let name = name.to_string_lossy();
                name.starts_with("session.v")
                    && name.ends_with(".jsonl.zstd")
                    && f.file_type().is_ok_and(|t| t.is_file())
            }) {
                return Some(target.to_owned());
            }
        }
    }
    None
}

#[derive(Deserialize, Default)]
struct Questions {
    questions: Option<Active>,
}

#[derive(Deserialize, Default)]
struct Active {
    #[serde(default)]
    active: Vec<IgnoredAny>,
}

use extraction::Item;
fn summarize(items: &[Item], name: &str, parts: &mut Vec<String>) {
    let total = items.iter().filter(|t| t.status != "deleted").count();
    if total == 0 {
        return;
    }
    let done = items.iter().filter(|t| t.status == "completed").count();
    parts.push(format!("{name}已完成 {done}/{total}"));
    let blocked = items
        .iter()
        .filter(|t| {
            !matches!(t.status.as_str(), "completed" | "deleted") && !t.blocked_by.is_empty()
        })
        .count();
    if blocked > 0 {
        parts.push(format!("{blocked} 项有前置依赖"));
    }
}

impl Record {
    fn session(&self, id: &str, now: i64) -> Option<Session> {
        let rows = &self.rows;
        let list = rows.session_list_metadata.val.as_ref()?;
        if list["blank"].as_bool()? {
            return None;
        }
        let prompt = list["lastPromptAt"].as_i64();
        let message = rows
            .time_context
            .val
            .as_ref()
            .and_then(|t| t["lastMessageTime"].as_i64());
        let boundary = rows.turn_boundary.val.as_ref().unwrap_or(&Value::Null);
        let open = boundary["openTurnStartSeq"].is_u64();
        let mut latest = message.max(prompt).or(self.identity.created_at);
        if open {
            latest = latest.max(rows.open_activity(now));
        }
        let latest = latest?;
        let updated_at = DateTime::<Utc>::from_timestamp_millis(latest)?
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        let sub = rows.subagent.val.as_ref().unwrap_or(&Value::Null);
        let child = sub["identity"].is_object();
        let title = rows
            .title
            .val
            .as_ref()
            .filter(|s| !s.trim().is_empty() && crate::extract::safe_text(s))
            .cloned()
            .or_else(|| {
                sub["identity"]["label"]
                    .as_str()
                    .filter(|s| crate::extract::safe_text(s))
                    .map(String::from)
            })
            .unwrap_or_else(|| {
                format!(
                    "DSH 会话 {}",
                    id.trim_start_matches("session-")
                        .chars()
                        .take(8)
                        .collect::<String>()
                )
            });
        let mut parts = Vec::new();
        if child {
            parts.push("子 Agent".to_owned());
        }
        let questions = rows
            .user_questions
            .val
            .as_ref()
            .and_then(|q| q.questions.as_ref())
            .map_or(0, |q| q.active.len());
        let complete = rows.current_goal().is_some_and(|g| {
            g.goal.phase == "complete" && prompt.is_some_and(|t| g.updated_at >= t)
        });
        // An open turn is independent evidence of work, but an abandoned
        // projection must not leave the session running indefinitely.
        let state = if questions > 0 {
            parts.push(format!("{questions} 个问题待回答"));
            "waiting"
        } else if open {
            if trellis_local::recent_activity(now, latest) {
                "active"
            } else {
                parts.push("本轮未结束，近 15 分钟未检测到活动".to_owned());
                "unknown"
            }
        } else if boundary.get("openTurnStartSeq") == Some(&Value::Null) {
            match boundary["lastStepBoundary"]["kind"].as_str() {
                // A completed step alone does not mean the goal was met.
                // Old goals can persist through later, unrelated prompts.
                Some("end") if complete => "done",
                Some("end") => "idle",
                _ => "unknown",
            }
        } else {
            "unknown"
        };
        if let Some(turns) = boundary["lastTurn"].as_u64().filter(|n| *n > 0) {
            parts.push(format!("{turns} 轮对话"));
        }
        if let Some(items) = &rows.todos.val {
            summarize(items, "待办", &mut parts);
        }
        if let Some(team) = &rows.agent_team.val {
            summarize(&team.tasks, "团队任务", &mut parts);
        }
        Some(Session {
            agent: "dsh".into(),
            id: id.into(),
            title,
            workspace: rows
                .working_directory
                .val
                .as_ref()
                .filter(|s| !s.trim().is_empty())
                .or(self.identity.cwd.as_ref())
                .filter(|v| crate::extract::safe_text(v))
                .cloned()
                .unwrap_or_default(),
            updated_at,
            state: state.into(),
            detail: parts.join(" · "),
            messages: None, // DSH counts turns, not messages.
            hints: crate::sources::SessionHints {
                child,
                ..Default::default()
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rows() -> Value {
        json!({
            "sessionListMetadata":{"val":{"blank":false, "lastPromptAt":5000}},
            "title":{"val":"示例"},
            "timeContext":{"val":{"lastMessageTime":7000}},
            "turnBoundary":{"val":{"openTurnStartSeq":null,"lastStepBoundary":{"kind":"end"},"lastTurn":2}},
            "turnOutline":{"val":{"turns":[{"prompt":"private","response":"private"}]}}
        })
    }

    fn read(r: Value, now: i64) -> Option<Session> {
        let p: Projection = serde_json::from_value(json!({"version":7, "record":{
            "identity":{"cwd":"D:/demo","createdAt":1000},"rows":r
        }}))
        .unwrap();
        p.record.session("session-1", now)
    }

    #[test]
    fn closed_team_needs_a_matching_hub_receipt_and_preserves_independent_todos() {
        let (r, hub) = closing_project();
        let (session, tasks) = board(&r, &hub);
        assert_eq!(session.state, "done");
        assert!(session.detail.contains("项目已结项"));
        assert_eq!(tasks.len(), 4);
        assert!(tasks[..3].iter().all(|t| t.status == "done" && !t.blocked));
        assert_eq!(tasks[0].source, "团队任务");
        assert!(tasks[1].source.contains("原进行中"));
        assert!(tasks[2].source.contains("原待办"));
        assert_eq!(tasks[3].status, "todo");
        let mut reopened = hub.clone();
        reopened["tasks"][0]["status"] = json!("doing");
        let (session, active) = board(&r, &reopened);
        assert_eq!(session.state, "idle");
        assert_eq!(active[1].status, "doing");
        assert_eq!(active[1].key, tasks[1].key);
        assert!(active[2].blocked);
    }

    fn closing_project() -> (Value, Value) {
        let mut r = rows();
        r["turnOutline"] = json!({"val":{"turns":[
            {"turn":1,"seq":5,"prompt":"制作月报"},
            {"turn":2,"seq":42,"prompt":"请把这个项目标记为已完成。","response":"已把 Trellis 里的任务标记为已完成。任务 `t-0a1b2c3d`"}
        ]}});
        r["agentTeam"] = json!({"val":{"id":"session-1","tasks":[
            {"id":"1","subject":"核对数据","status":"completed"},
            {"id":"2","subject":"编制报表","status":"in_progress"},
            {"id":"3","subject":"交付","status":"pending","blockedBy":["2"]}
        ]}});
        r["todos"] = json!({"val":[{"content":"整理下个月的选题","status":"pending"}]});
        let hub = json!({"tasks":[{"id":"t-0a1b2c3d","driver_agent":"dsh","status":"done","updated_at":"1970-01-01T00:00:06Z"}]});
        (r, hub)
    }

    fn board(rows: &Value, hub: &Value) -> (Session, Vec<Extracted>) {
        let bytes = serde_json::to_vec(&json!({"record":{"identity":{},"rows":rows}})).unwrap();
        let p: Projection = serde_json::from_slice(&bytes).unwrap();
        let turn = p.record.rows.last_turn();
        let mut session = p.record.session("session-1", 8000).unwrap();
        let mut tasks = Vec::new();
        extraction::read_board(p.record.rows, &mut session, turn, hub, &mut tasks);
        (session, tasks)
    }

    #[test]
    fn no_project_completion_from_an_idle_turn_or_ambiguous_receipt() {
        let (r, hub) = closing_project();
        for (key, value) in [
            ("prompt", json!("把这一个任务标记为已完成")),
            ("prompt", json!("项目标记为已完成了吗？")),
            ("prompt", json!("先不要把项目标记为已完成")),
            (
                "response",
                json!("已尝试标记为已完成，但失败了。t-0a1b2c3d"),
            ),
            ("response", json!("已标为已完成。t-0a1b2c3d 和 t-00000000")),
            ("response", json!("已标记为已完成。t-0a1b2c3d-extra")),
            ("response", Value::Null),
            ("turn", json!(1)),
        ] {
            let mut changed = r.clone();
            changed["turnOutline"]["val"]["turns"][1][key] = value;
            assert_eq!(board(&changed, &hub).1[1].status, "doing");
        }
        for (key, value) in [
            ("id", json!("t-00000000")),
            ("driver_agent", json!("codex")),
            ("status", json!("review")),
            ("blocked", json!(true)),
            ("updated_at", json!("1970-01-01T00:00:04Z")),
            ("updated_at", json!("1970-01-01T00:00:08Z")),
        ] {
            let mut changed = hub.clone();
            changed["tasks"][0][key] = value;
            assert_eq!(board(&r, &changed).1[1].status, "doing");
        }
        for (key, value) in [
            ("subagent", json!({"identity":{"label":"子任务"}})),
            ("userQuestions", json!({"questions":{"active":[{}]}})),
            (
                "turnBoundary",
                json!({"openTurnStartSeq":45,"lastStepBoundary":{"kind":"end"},"lastTurn":2}),
            ),
        ] {
            let mut changed = r.clone();
            changed[key] = json!({"val":value});
            assert_eq!(board(&changed, &hub).1[1].status, "doing");
        }
        let mut changed = r.clone();
        changed["agentTeam"]["val"]["id"] = json!("session-2");
        assert_eq!(board(&changed, &hub).1[1].status, "doing");
    }

    #[test]
    fn idle_until_current_goal_is_explicitly_complete() {
        let mut r = rows();
        r["goal"] = json!({"val":{"current":{"updatedAt":4000,"goal":{"phase":"complete"}}}});
        let s = read(r.clone(), 7100).unwrap();
        assert_eq!(s.state, "idle");
        assert_eq!(s.updated_at, "1970-01-01T00:00:07.000Z");
        assert_eq!(s.workspace, "D:/demo");
        assert_eq!(s.detail, "2 轮对话");
        assert_eq!(s.messages, None);
        r["goal"]["val"]["current"]["updatedAt"] = json!(6000);
        assert_eq!(read(r.clone(), 7100).unwrap().state, "done");
        r["goal"]["val"]["failure"] = json!("failed projection");
        assert_eq!(read(r, 7100).unwrap().state, "idle");
    }

    #[test]
    fn long_turn_uses_recent_activity_without_reopening_closed_sessions() {
        let mut r = rows();
        r["turnBoundary"]["val"]["openTurnStartSeq"] = json!(8);
        r["timeContext"]["val"]["lastInjectionTime"] = json!(990_000);
        let active = read(r.clone(), 1_000_000).unwrap();
        assert_eq!(active.state, "active");
        assert_eq!(active.updated_at, "1970-01-01T00:16:30.000Z");
        assert_eq!(read(r.clone(), 1_890_001).unwrap().state, "unknown");
        r["userQuestions"] = json!({"val":{"questions":{"active":[{}]}}});
        assert_eq!(read(r.clone(), 1_000_000).unwrap().state, "waiting");
        r["userQuestions"] = json!({"val":null});
        r["turnBoundary"]["val"]["openTurnStartSeq"] = Value::Null;
        let closed = read(r, 1_000_000).unwrap();
        assert_eq!(closed.state, "idle");
        assert_eq!(closed.updated_at, "1970-01-01T00:00:07.000Z");
    }

    #[test]
    fn refresh_observes_long_turn_progress_and_end_without_a_new_message() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let path = dir.join("session-example.json");
        let scan = |rows: &Value| {
            let projection = json!({"record":{"identity":{}, "rows":rows}});
            fs::write(&path, projection.to_string()).unwrap();
            let (sessions, tasks) = scan_dir(&dir, Some(&json!({}))).unwrap();
            assert_eq!(sessions.len(), 1);
            assert_eq!(tasks.len(), 1);
            assert_eq!(tasks[0].status, "doing");
            sessions[0].state.clone()
        };
        let mut r = rows();
        r["todos"] = json!({"val":[{"content":"核对项目清单","status":"in_progress"}]});
        r["turnBoundary"]["val"]["openTurnStartSeq"] = json!(8);
        assert_eq!(scan(&r), "unknown");
        r["timeContext"]["val"]["lastInjectionTime"] = json!(Utc::now().timestamp_millis());
        assert_eq!(scan(&r), "active");
        r["turnBoundary"]["val"]["openTurnStartSeq"] = Value::Null;
        assert_eq!(scan(&r), "idle");
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn only_current_activity_counts_and_future_ticks_do_not_mask_it() {
        let mut r = rows();
        r["turnBoundary"]["val"]["openTurnStartSeq"] = json!(8);
        r["timeContext"]["val"]["lastInjectionTime"] = json!(i64::MAX);
        r["timeContext"]["val"]["lastTurnInjectionTime"] = json!(900_000);
        assert_eq!(read(r.clone(), 1_000_000).unwrap().state, "active");
        r["timeContext"]["val"]["lastTurnInjectionTime"] = Value::Null;
        r["goal"] = json!({"val":{"current":{"updatedAt":990_000,"goal":{"phase":"active"}}}});
        let running = read(r.clone(), 1_000_000).unwrap();
        assert_eq!(running.state, "active");
        assert_eq!(running.updated_at, "1970-01-01T00:16:30.000Z");
        r["goal"]["val"]["failure"] = json!("projection failed");
        assert_eq!(read(r.clone(), 1_000_000).unwrap().state, "unknown");
        r["goal"]["val"]["failure"] = Value::Null;
        for phase in ["paused", "complete", "blocked"] {
            r["goal"]["val"]["current"]["goal"]["phase"] = json!(phase);
            let session = read(r.clone(), 1_000_000).unwrap();
            assert_eq!(session.state, "unknown");
            assert!(session.detail.contains("15 分钟"));
        }
    }

    #[test]
    fn open_turn_expires_and_questions_take_precedence() {
        let mut r = rows();
        r["turnBoundary"]["val"]["openTurnStartSeq"] = json!(8);
        assert_eq!(read(r.clone(), 7100).unwrap().state, "active");
        assert_eq!(read(r.clone(), 1_000_000).unwrap().state, "unknown");
        r["userQuestions"] = json!({"val":{"questions":{"active":[{"text":"private"}]}}});
        let s = read(r, 7100).unwrap();
        assert_eq!(s.state, "waiting");
        assert_eq!(s.detail, "1 个问题待回答 · 2 轮对话");
    }

    #[test]
    fn summarizes_team_status_without_descriptions_or_inferred_completion() {
        let mut r = rows();
        r["title"]["val"] = Value::Null;
        r["subagent"] = json!({"val":{"identity":{"label":"示例子任务"}}});
        r["agentTeam"] = json!({"val":{"tasks":[
            {"status":"completed","subject":"private"},
            {"status":"pending","blockedBy":["1"]}
        ]}});
        let s = read(r.clone(), 7100).unwrap();
        assert_eq!(s.title, "示例子任务");
        assert_eq!(s.state, "idle");
        assert_eq!(
            s.detail,
            "子 Agent · 2 轮对话 · 团队任务已完成 1/2 · 1 项有前置依赖"
        );
        r["sessionListMetadata"]["val"]["blank"] = json!(true);
        assert!(read(r, 7100).is_none());
    }
}
