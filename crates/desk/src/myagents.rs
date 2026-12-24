//! Session status uses indexes and bounded V2 turn metadata. Task extraction
//! is separate so routine status polling never needs conversation text.
#[path = "myagents_events.rs"]
pub(crate) mod events;
#[path = "myagents_tasks.rs"]
mod task_extract;
use crate::Session;
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::{
    collections::HashMap,
    fs::File,
    path::{Path, PathBuf},
};
pub(crate) use task_extract::tasks;

// Deserialize only these fields. Other fields include provider configuration,
// message previews and user prompts that should stay with the original client.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    id: String,
    sdk_session_id: Option<serde_json::Value>,
    unified_session: Option<serde_json::Value>,
    title: Option<String>,
    agent_dir: Option<String>,
    #[serde(default, deserialize_with = "crate::source_time::optional")]
    last_active_at: Option<DateTime<Utc>>,
    #[serde(default, deserialize_with = "crate::source_time::optional")]
    created_at: Option<DateTime<Utc>>,
    stats: Option<Stats>,
    origin: Option<Origin>,
    system_maintenance_kind: Option<String>,
    cron_task_id: Option<String>,
    pending_continue_after_abort: Option<bool>,
}

impl Row {
    fn sdk_id(&self) -> Option<&str> {
        self.sdk_session_id
            .as_ref()?
            .as_str()
            .filter(|id| id.len() == 36 && uuid::Uuid::try_parse(id).is_ok())
    }
}

#[derive(Deserialize)]
struct Stats {
    #[serde(rename = "messageCount")]
    messages: Option<u64>,
}

#[derive(Deserialize)]
struct Origin {
    kind: Option<String>,
    surface: Option<String>,
}

#[derive(Deserialize)]
struct Goals<'a> {
    #[serde(borrow)]
    goals: Vec<&'a RawValue>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Goal {
    session_id: String,
    #[serde(deserialize_with = "crate::source_time::required")]
    updated_at: DateTime<Utc>,
    status: String,
}

pub(crate) fn read_index(path: PathBuf) -> Result<String> {
    const MAX_BYTES: u64 = 16 * 1024 * 1024;
    trellis_local::storage::read_text(&path, MAX_BYTES)
}

pub(crate) fn home_dir() -> Option<PathBuf> {
    trellis_local::client_paths::myagents().ok()
}

pub fn scan() -> Result<Vec<Session>> {
    scan_with_jobs(&crate::jobs::scan().unwrap_or_default())
}

pub(crate) fn scan_with_jobs(jobs: &crate::jobs::Index) -> Result<Vec<Session>> {
    let home = home_dir().context("未找到 MyAgents 目录")?;
    let index = home.join("sessions.json");
    if !trellis_local::storage::directory(&home)?
        || !trellis_local::storage::regular(&index, false)?
    {
        return Ok(Vec::new());
    }
    let goals = home.join("session_goals.json");
    let mut sessions = crate::file_cache::timed(
        &index,
        "myagents-index",
        (
            &jobs.executions,
            &jobs.schedules,
            crate::file_cache::stamp(&goals),
        ),
        || {
            let data = read_index(index.clone()).ok()?;
            let goals = read_index(goals).unwrap_or_default();
            parse(&data, jobs, &goals).ok()
        },
        |rows| {
            rows.iter()
                .filter_map(crate::file_cache::session_lifetime)
                .min()
        },
    )
    .context("无法读取 MyAgents 会话索引")?;
    let root = home.join("sessions-v2");
    if regular_path(&home, true) && regular_path(&root, true) {
        let now = Utc::now();
        let mut pending: Vec<_> = sessions
            .iter_mut()
            .filter(|s| s.state == "unknown")
            .collect();
        pending.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        for session in pending.into_iter().take(300) {
            if let Some(turn) = last_turn(&root, &session.id) {
                apply_turn(session, turn, now);
            }
        }
    }
    Ok(sessions)
}

pub(crate) fn regular_path(path: &Path, dir: bool) -> bool {
    trellis_local::storage::regular(path, dir).unwrap_or(false)
}

#[derive(Deserialize)]
struct Op {
    kind: String,
    turn: Option<Turn>,
}
#[derive(Clone, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Turn {
    #[serde(deserialize_with = "crate::source_time::required")]
    started_at: DateTime<Utc>,
    duration_ms: Option<i64>,
    status: String,
}

fn v2_path(root: &Path, id: &str) -> Option<PathBuf> {
    // Only native UUID filenames. No arbitrary paths from the session index.
    if id.len() != 36
        || !id.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
    {
        return None;
    }
    let path = root.join(format!("{id}.jsonl"));
    if !regular_path(&path, false)
        || path.canonicalize().ok()?.parent()? != root.canonicalize().ok()?
    {
        return None;
    }
    Some(path)
}
pub(crate) fn open_v2(root: &Path, id: &str) -> Option<File> {
    trellis_local::storage::open_regular(&v2_path(root, id)?).ok()
}

fn last_turn(root: &Path, id: &str) -> Option<Turn> {
    const LIMIT: u64 = 64 * 1024;
    let path = v2_path(root, id)?;
    crate::file_cache::read(&path, "myagents-turn", LIMIT, || {
        let mut file = trellis_local::storage::open_regular(&path).ok()?;
        let bytes = crate::codex::tail(&mut file, LIMIT).ok()?;
        Some(latest_update(&bytes))
    })
    .flatten()
}

fn latest_update(lines: &[u8]) -> Option<Turn> {
    for line in lines.rsplit(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        // A partially-written last record must not resurrect a prior turn.
        let entry = trellis_local::storage::decode_json::<events::Record<Op>>(line).ok()?;
        let Some(batch) = entry.batch else { continue };
        for op in batch.operations.into_iter().rev() {
            if op.kind == "turn-update" {
                return op.turn;
            }
            if op.kind == "turn-start" {
                return None;
            }
        }
    }
    None
}

fn apply_turn(session: &mut Session, turn: Turn, now: DateTime<Utc>) {
    use chrono::Duration;
    let Some(duration) = Duration::try_milliseconds(turn.duration_ms.unwrap_or(0))
        .filter(|v| *v >= Duration::zero())
    else {
        return;
    };
    let Some(at) = turn.started_at.checked_add_signed(duration) else {
        return;
    };
    let Ok(last) = session.updated_at.parse::<DateTime<Utc>>() else {
        return;
    };
    if at > now + Duration::seconds(30) || last - at > Duration::seconds(5) {
        return;
    }
    let (state, detail) = match turn.status.as_str() {
        "complete" => ("done", "最近一轮已结束"),
        "stopped" | "interrupted" => ("idle", "最近一轮已中断"),
        "error" if now - at <= Duration::hours(24) => ("failed", "最近一轮出现错误"),
        "error" => ("idle", "上次执行有错误，已超过一天"),
        "running"
            if trellis_local::recent_activity(now.timestamp_millis(), at.timestamp_millis()) =>
        {
            ("active", "本轮执行中")
        }
        "running" => ("unknown", "近期未收到执行事件"),
        _ => return,
    };
    session.state = state.into();
    session.detail = detail.into();
    session.updated_at = at.max(last).to_rfc3339_opts(SecondsFormat::Millis, true);
}

type IndexedRow = (Row, DateTime<Utc>);
fn index_rows(index: &str) -> Result<impl ExactSizeIterator<Item = Option<IndexedRow>> + '_> {
    let rows: Vec<&RawValue> =
        serde_json::from_str(index).map_err(|_| anyhow::anyhow!("MyAgents 会话索引格式异常"))?;
    Ok(rows.into_iter().map(|raw| {
        let row: Row = serde_json::from_str(raw.get()).ok()?;
        let at = row.last_active_at.or(row.created_at)?;
        (!row.id.trim().is_empty()).then_some((row, at))
    }))
}

// Scheduled and channel runs also use the SDK. Only the native index can
// claim an SDK ID. The project path is comparison data, never a search root.
pub(crate) fn sdk_workspaces() -> HashMap<String, String> {
    let Some(home) = home_dir().filter(|p| regular_path(p, true)) else {
        return HashMap::new();
    };
    let path = home.join("sessions.json");
    crate::file_cache::read(&path, "myagents-sdk", (), || {
        let data = read_index(path.clone()).ok()?;
        let mut owners = HashMap::new();
        for (row, _) in index_rows(&data).ok()?.flatten() {
            let Some(sdk) = row.sdk_id() else { continue };
            let dir = row.agent_dir.as_deref().unwrap_or_default();
            owners.insert(sdk.to_ascii_lowercase(), dir.to_owned());
        }
        Some(owners)
    })
    .unwrap_or_default()
}

pub(crate) fn sessions_from_index(index: &str) -> Result<Vec<Session>> {
    parse(index, &Default::default(), "")
}

/// Live session detail is a changing status message, not an origin. A
/// channel can contribute a structured delivery receipt, never chat text.
pub(crate) fn receipt_sources(home: &Path) -> Option<std::collections::HashSet<String>> {
    let path = home.join("sessions.json");
    crate::file_cache::read(&path, "myagents-check-sources", (), || {
        let data = read_index(path.clone()).ok()?;
        let mut allowed = std::collections::HashSet::new();
        let mut seen = std::collections::HashSet::new();
        for (s, _) in index_rows(&data).ok()?.flatten() {
            if !seen.insert(s.id.clone()) {
                allowed.remove(&s.id);
            } else if s.system_maintenance_kind.is_none()
                && s.cron_task_id.is_none()
                && matches!(
                    s.origin.as_ref().and_then(|o| o.kind.as_deref()),
                    Some("desktop" | "agent-channel")
                )
            {
                allowed.insert(s.id);
            }
        }
        Some(allowed)
    })
}

fn parse(index: &str, jobs: &crate::jobs::Index, goals: &str) -> Result<Vec<Session>> {
    let rows = index_rows(index)?;
    let empty = rows.len() == 0;
    let mut latest_goals: HashMap<String, Goal> = HashMap::new();
    if let Ok(entries) = serde_json::from_str::<Goals>(goals) {
        for entry in entries.goals {
            let Ok(goal) = serde_json::from_str::<Goal>(entry.get()) else {
                continue;
            };
            if latest_goals
                .get(&goal.session_id)
                .is_none_or(|g| g.updated_at < goal.updated_at)
            {
                latest_goals.insert(goal.session_id.clone(), goal);
            }
        }
    }

    // When the jobs catalog is unavailable we can still identify repeated
    // native executions. Never infer recurrence from a duplicated index row.
    let indexed: Vec<_> = rows.flatten().collect();
    let mut owners = std::collections::HashSet::new();
    let mut ambiguous = std::collections::HashSet::new();
    for (row, _) in &indexed {
        if let Some(id) = row.sdk_id().map(str::to_ascii_lowercase) {
            if !owners.insert(id.clone()) {
                ambiguous.insert(id);
            }
        }
    }
    let mut first = HashMap::new();
    let mut repeated = std::collections::HashSet::new();
    for (row, _) in &indexed {
        if row.origin.as_ref().and_then(|o| o.kind.as_deref()) != Some("automation") {
            continue;
        }
        let Some(job) = row
            .cron_task_id
            .as_deref()
            .filter(|id| !id.is_empty() && !jobs.schedules.contains_key(*id))
        else {
            continue;
        };
        if first
            .insert(job, row.id.as_str())
            .is_some_and(|prev| prev != row.id)
        {
            repeated.insert(job.to_owned());
        }
    }
    let mut sessions = Vec::new();
    for (row, mut updated) in indexed {
        let same_sdk = row.sdk_id() == Some(row.id.as_str())
            && !ambiguous.contains(&row.id.to_ascii_lowercase())
            && row
                .origin
                .as_ref()
                .is_none_or(|o| o.kind.as_deref() == Some("desktop"))
            && row.system_maintenance_kind.is_none();
        let mut state = "unknown";
        let origin = row.origin.as_ref().and_then(|o| o.kind.as_deref());
        let scheduled = row.cron_task_id.as_deref();
        let forwarded = origin == Some("session-inbox")
            && row.origin.as_ref().and_then(|o| o.surface.as_deref()) == Some("session_send")
            && scheduled.is_none()
            && row.system_maintenance_kind.is_none()
            && !latest_goals.contains_key(&row.id);
        let system = row.system_maintenance_kind.as_deref().or_else(|| {
            row.origin
                .as_ref()?
                .surface
                .as_deref()
                .filter(|s| *s == "heartbeat")
        });
        let routine = if row.pending_continue_after_abort == Some(true)
            || matches!(origin, Some("desktop" | "session-inbox" | "agent-channel"))
        {
            None
        } else {
            crate::routines::myagents(origin, system, scheduled, jobs).or_else(|| {
                scheduled
                    .filter(|id| origin == Some("automation") && repeated.contains(*id))
                    .map(crate::routines::schedule_key)
            })
        };
        let mut detail = match row.system_maintenance_kind.as_deref() {
            Some("memory_gardener" | "memory_molt") => "自动维护记忆",
            _ => match row.origin.and_then(|o| o.kind).as_deref() {
                Some("automation") => "自动化会话",
                Some("session-inbox") => "收件箱会话",
                Some("agent-channel") => "Agent 频道会话",
                _ => "桌面会话",
            },
        };
        // A recurring task's "running" flag describes the schedule. Only a
        // matching execution, newer than the session activity, has an outcome.
        if let Some(run) = row
            .cron_task_id
            .as_ref()
            .and_then(|id| jobs.executions.get(id))
            .filter(|run| run.session_id.as_ref() == Some(&row.id) && run.at >= updated)
        {
            updated = run.at;
            (state, detail) = if run.success {
                ("done", "本次自动执行已完成")
            } else {
                ("failed", "本次自动执行失败")
            };
        }
        if let Some(goal) = latest_goals
            .get(&row.id)
            .filter(|g| g.updated_at >= updated)
        {
            updated = goal.updated_at;
            (state, detail) = match goal.status.as_str() {
                "complete" | "completed" => ("done", "会话目标已完成"),
                "canceled" | "cancelled" => ("idle", "会话目标已取消"),
                "failed" => ("failed", "会话目标执行失败"),
                "waiting_for_user" => ("waiting", "会话目标等待确认"),
                "running"
                    if trellis_local::recent_activity(
                        Utc::now().timestamp_millis(),
                        updated.timestamp_millis(),
                    ) =>
                {
                    ("active", "会话目标执行中")
                }
                "running" => ("unknown", "目标仍在执行，近期未收到更新"),
                _ => ("unknown", "已设置会话目标"),
            };
        }
        if row.pending_continue_after_abort == Some(true) {
            (state, detail) = ("waiting", "会话中断，等待继续");
        }
        let title = row
            .title
            .filter(|s| !s.trim().is_empty() && crate::extract::safe_text(s))
            .unwrap_or_else(|| {
                let workspace = row
                    .agent_dir
                    .as_deref()
                    .unwrap_or("")
                    .rsplit(['/', '\\'])
                    .find(|part| !part.is_empty() && crate::extract::safe_text(part))
                    .unwrap_or("未命名会话");
                let id = row.id.strip_prefix("session-").unwrap_or(&row.id);
                format!("{workspace} · {}", id.chars().take(8).collect::<String>())
            });
        // The SDK may also record this same desktop turn in Claude Code.
        // Do not expose the SDK configuration or infer links from a title.
        let shared = row.unified_session.as_ref().and_then(|v| v.as_bool()) == Some(true)
            && same_sdk
            && row.cron_task_id.is_none()
            && detail == "桌面会话";
        sessions.push(Session {
            agent: "myagents".into(),
            id: row.id,
            title,
            workspace: row
                .agent_dir
                .filter(|s| crate::extract::safe_text(s))
                .unwrap_or_default(),
            updated_at: updated.to_rfc3339_opts(SecondsFormat::Millis, true),
            state: state.into(),
            detail: detail.into(),
            messages: row.stats.and_then(|v| v.messages),
            hints: crate::sources::SessionHints {
                shared_sdk: shared.then_some(true),
                routine,
                forwarded,
                ..Default::default()
            },
        });
    }
    ensure!(empty || !sessions.is_empty(), "无法识别 MyAgents 会话记录");
    Ok(sessions)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(index: &str, tasks: &str, goals: &str) -> Result<Vec<Session>> {
        super::parse(index, &crate::jobs::parse(tasks).unwrap_or_default(), goals)
    }

    #[test]
    fn v2_latest_turn_only_and_no_partial_fallback() {
        let bytes = br#"{"batch":{"operations":[{"kind":"turn-update","turn":{"startedAt":"2026-01-01T00:00:00Z","status":"error"}}]}}
{"batch":{"operations":[{"kind":"turn-update","turn":{"startedAt":"2026-01-01T00:02:00Z","durationMs":1234,"status":"complete","text":"ignored"}},{"kind":"other"}]}}
"#;
        let mut session = parse(r#"[{"id":"s","createdAt":"2026-01-01T00:02:00Z"}]"#, "", "")
            .unwrap()
            .remove(0);
        let now = "2026-01-01T00:02:03Z".parse().unwrap();
        apply_turn(&mut session, latest_update(bytes).unwrap(), now);
        assert_eq!(session.state, "done");
        assert_eq!(session.updated_at, "2026-01-01T00:02:01.234Z");
        assert!(!session.detail.contains("ignored"));
        assert!(latest_update(&bytes[..bytes.len() - 3]).is_none());
        assert!(last_turn(Path::new("."), "../sessions/other").is_none());
    }

    #[test]
    fn v2_does_not_promote_stale_status() {
        let mut session = parse(r#"[{"id":"s","createdAt":"2026-01-01T00:00:00Z"}]"#, "", "")
            .unwrap()
            .remove(0);
        let now = session.updated_at.parse::<DateTime<Utc>>().unwrap();
        let event = |s: &str| Turn {
            status: s.into(),
            started_at: now,
            duration_ms: None,
        };
        apply_turn(
            &mut session,
            event("running"),
            now + chrono::Duration::minutes(5),
        );
        assert_eq!(session.state, "active");
        apply_turn(
            &mut session,
            event("running"),
            now + chrono::Duration::minutes(16),
        );
        assert_eq!(session.state, "unknown");
        apply_turn(
            &mut session,
            event("error"),
            now + chrono::Duration::days(2),
        );
        assert_eq!(session.state, "idle");
        session.updated_at = "2026-01-01T00:00:20Z".into();
        apply_turn(
            &mut session,
            event("complete"),
            now + chrono::Duration::seconds(20),
        );
        assert_eq!(session.state, "idle");
    }

    #[test]
    fn sdk_link_requires_a_verified_desktop_index_entry() {
        let id = "50ab6de2-793b-4d85-ae3a-a1bff22ac223";
        let row = serde_json::json!({
            "id":id, "lastActiveAt":"2026-01-01T00:00:00Z",
            "sdkSessionId":id, "unifiedSession":true, "providerEnvJson":"private"
        });
        let read = |entry| {
            parse(&serde_json::json!([entry]).to_string(), "", "")
                .unwrap()
                .remove(0)
        };
        let s = read(row.clone());
        assert_eq!(s.hints.shared_sdk, Some(true));
        let text = serde_json::to_string(&s).unwrap();
        assert!(!text.contains("private") && !text.contains("sdkSessionId"));
        let mut other = row.clone();
        other["id"] = serde_json::json!("other");
        let both = parse(&serde_json::json!([row, other]).to_string(), "", "").unwrap();
        assert!(both.iter().all(|r| r.hints.shared_sdk.is_none()));
        for (key, value) in [
            ("sdkSessionId", serde_json::json!("different")),
            ("unifiedSession", serde_json::json!(false)),
            ("unifiedSession", serde_json::json!("true")),
            ("origin", serde_json::json!({"kind":"agent-channel"})),
            ("origin", serde_json::json!({"kind":"unknown"})),
            ("cronTaskId", serde_json::json!("scheduled")),
        ] {
            let mut changed = row.clone();
            changed[key] = value;
            assert!(read(changed).hints.shared_sdk.is_none());
        }
    }

    #[test]
    fn projects_only_index_metadata_and_skips_bad_rows() {
        let rows = r#"[null,{},{"id":"s","agentDir":"C:\\work","title":"测试",
          "lastActiveAt":"2026-01-01T08:00:00+08:00","stats":{"messageCount":12},
          "lastMessagePreview":"private","providerEnvJson":"private"}]"#;
        let sessions = parse(rows, "invalid", "invalid").unwrap();
        assert_eq!(sessions.len(), 1);
        let s = &sessions[0];
        assert_eq!(s.agent, "myagents");
        assert_eq!(s.workspace, r"C:\work");
        assert_eq!(s.updated_at, "2026-01-01T00:00:00.000Z");
        assert_eq!(s.messages, Some(12));
        assert_eq!(s.state, "unknown");
        assert_eq!(s.detail, "桌面会话");
        assert!(parse("[{}]", "", "").is_err());
        assert!(parse("[]", "", "").unwrap().is_empty());
    }

    #[test]
    fn inbox_forward_is_an_explicit_surface_and_not_an_automation() {
        let rows = parse(r#"[
            {"id":"a","lastActiveAt":1700000000000,"origin":{"kind":"session-inbox","surface":"session_send"}},
            {"id":"b","lastActiveAt":1700000000000,"origin":{"kind":"session-inbox"}},
            {"id":"c","lastActiveAt":1700000000000,"origin":{"kind":"desktop","surface":"session_send"}}
        ]"#, "", "").unwrap();
        assert!(rows[0].hints.forwarded);
        assert!(!rows[1].hints.forwarded && !rows[2].hints.forwarded);
        assert!(rows.iter().all(|s| s.hints.routine.is_none()));
    }

    #[test]
    fn missing_job_catalog_requires_distinct_runs_and_never_hides_a_people_thread() {
        let mut index = vec![];
        for (id, kind) in [
            ("one", "automation"),
            ("two", "automation"),
            ("real", "desktop"),
        ] {
            index.push(serde_json::json!({"id":id,"lastActiveAt":1700000000000i64,"origin":{"kind":kind},"cronTaskId":"q"}));
        }
        let data = parse(&serde_json::to_string(&index).unwrap(), "", "").unwrap();
        assert!(data[0].hints.routine.is_some());
        assert_eq!(data[0].hints.routine, data[1].hints.routine);
        assert!(data[2].hints.routine.is_none());
        index[1] = index[0].clone();
        let data = parse(&serde_json::to_string(&index).unwrap(), "", "").unwrap();
        assert!(data.iter().all(|s| s.hints.routine.is_none()));
    }
    #[test]
    fn schedule_evidence_only_groups_recurring_runs() {
        let index = serde_json::json!([
            {"id":"a","title":"自动心跳","origin":{"kind":"desktop"},"lastActiveAt":1700000000000i64},
            {"id":"b","title":"普通项目","origin":{"kind":"automation"},"lastActiveAt":1700000000000i64,"cronTaskId":"keep"},
            {"id":"c","title":"普通项目","origin":{"kind":"automation"},"lastActiveAt":1700000000000i64,"cronTaskId":"fold"},
            {"id":"d","origin":{"kind":"automation"},"lastActiveAt":1700000000000i64,"systemMaintenanceKind":"memory_gardener"}
        ]);
        let data=parse(&index.to_string(),"{\"id\":\"keep\",\"executionMode\":\"once\",\"deleted\":true}\n{\"id\":\"fold\",\"executionMode\":\"recurring\"}","").unwrap();
        assert!(data[0].hints.routine.is_none() && data[1].hints.routine.is_none());
        assert_eq!(
            data[2].hints.routine,
            Some(crate::routines::schedule_key("fold"))
        );
        assert_eq!(data[3].hints.routine.as_deref(), Some("memory_gardener"));
    }
    #[test]
    fn matches_execution_by_session_and_time_not_schedule_status() {
        let rows = r#"[{"id":"s","cronTaskId":"t","createdAt":"2025-01-01T00:00:00Z"}]"#;
        let tasks = r#"{"id":"t","status":"running","lastExecution":{"sessionId":"s","at":1735689601000,"success":true}}"#;
        assert_eq!(parse(rows, tasks, "").unwrap()[0].state, "done");
        for other in [
            tasks.replace("\"s\"", "\"b\""),
            tasks.replace("1735", "1635"),
        ] {
            assert_eq!(parse(rows, &other, "").unwrap()[0].state, "unknown");
        }
        let goals =
            r#"{"goals":[{"sessionId":"s","status":"failed","updatedAt":"2025-01-01T00:00:02Z"}]}"#;
        assert_eq!(parse(rows, tasks, goals).unwrap()[0].state, "failed");
        let stale = goals.replace("failed", "running");
        assert_eq!(parse(rows, tasks, &stale).unwrap()[0].state, "unknown");
        let recent = stale.replace("2025-01-01T00:00:02Z", &Utc::now().to_rfc3339());
        assert_eq!(parse(rows, tasks, &recent).unwrap()[0].state, "active");
    }
}
