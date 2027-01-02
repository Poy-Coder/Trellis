//! DSH projection cache. Raw transcripts are handled separately by the bounded inventory reader.
use crate::Session;
use anyhow::{bail, Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{
    de::{DeserializeOwned, IgnoredAny},
    Deserialize,
};
use serde_json::Value;
use std::{fs, path::Path};

pub(crate) const MAX_PROJECTION_BYTES: u64 = 4 * 1024 * 1024;

pub(crate) fn index_dir() -> Result<std::path::PathBuf> {
    Ok(crate::client_dirs::dsh()?.join("storages/session_projcache/sessions"))
}

pub fn scan() -> Result<Vec<Session>> {
    scan_dir(&index_dir()?)
}
fn scan_dir(dir: &Path) -> Result<Vec<Session>> {
    let now = Utc::now().timestamp_millis();
    let mut result = Vec::new();
    visit(
        dir,
        |path, id| {
            crate::file_cache::timed(
                path,
                "dsh-session",
                (),
                || read::<Rows>(path)?.session(id, now),
                crate::file_cache::session_lifetime,
            )
        },
        |_, s| result.push(s),
    )?;
    result.sort_unstable_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(result)
}
#[derive(Deserialize, Default)]
struct Goal {
    current: Option<Current>,
    failure: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct Current {
    goal: Objective,
    #[serde(rename = "updatedAt")]
    updated_at: i64,
}

#[derive(Deserialize)]
struct Objective {
    phase: String,
}

#[derive(Deserialize, Default)]
struct Outline {
    #[serde(default)]
    turns: Vec<Preview>,
}

#[derive(Deserialize)]
struct Preview {
    #[serde(default)]
    seq: u64,
    prompt: Option<String>,
    turn: Option<u64>,
}

impl Outline {
    fn clipped(self, last: u64) -> Option<Vec<(u64, String)>> {
        if self.turns.len() as u64 != last || last > 4096 {
            return None;
        }
        let mut result = Vec::new();
        for (i, turn) in self.turns.into_iter().enumerate() {
            if turn.turn != Some(i as u64 + 1) {
                return None;
            }
            let text = turn.prompt.unwrap_or_default();
            result.push((turn.seq, text.trim_end_matches('…').to_owned()));
        }
        Some(result)
    }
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
    goal: Row<Goal>,
    turn_outline: Row<Outline>,
}

struct LastTurn {
    number: u64,
}

impl Rows {
    fn current_goal(&self) -> Option<&Current> {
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
    let home = crate::client_dirs::dsh().ok()?;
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
    fn subagent_identity_marks_child_without_relying_on_title() {
        let mut r = rows();
        r["subagent"] = json!({"val":{"identity":{"label":"reviewer"}}});
        assert!(read(r, 7100).unwrap().hints.child);
        assert!(!read(rows(), 7100).unwrap().hints.child);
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
            let sessions = scan_dir(&dir).unwrap();
            assert_eq!(sessions.len(), 1);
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
}
