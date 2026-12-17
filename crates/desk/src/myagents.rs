//! Session status uses indexes and bounded V2 turn metadata. Task extraction
//! is separate so routine status polling never needs conversation text.
#[path = "myagents_tasks.rs"]
mod task_extract;
use crate::Session;
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::{
    collections::HashMap,
    env,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
pub use task_extract::tasks;

// Deserialize only these fields. Other fields include provider configuration,
// message previews and user prompts that should stay with the original client.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    id: String,
    title: Option<String>,
    agent_dir: Option<String>,
    last_active_at: Option<DateTime<Utc>>,
    created_at: Option<DateTime<Utc>>,
    stats: Option<Stats>,
    origin: Option<Origin>,
    system_maintenance_kind: Option<String>,
    cron_task_id: Option<String>,
    pending_continue_after_abort: Option<bool>,
}

#[derive(Deserialize)]
struct Stats {
    #[serde(rename = "messageCount")]
    messages: Option<u64>,
}

#[derive(Deserialize)]
struct Origin {
    kind: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Task {
    id: String,
    deleted: Option<bool>,
    last_execution: Option<Execution>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Execution {
    session_id: String,
    at: i64,
    success: bool,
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
    updated_at: DateTime<Utc>,
    status: String,
}

pub(crate) fn read_index(path: PathBuf) -> Result<String> {
    const MAX_BYTES: u64 = 16 * 1024 * 1024;
    let mut data = String::new();
    let file = File::open(path)?;
    ensure!(file.metadata()?.is_file(), "MyAgents 索引必须是普通文件");
    file.take(MAX_BYTES + 1).read_to_string(&mut data)?;
    ensure!(data.len() as u64 <= MAX_BYTES, "MyAgents 索引超过 16 MiB");
    if data.starts_with('\u{feff}') {
        data.remove(0);
    }
    Ok(data)
}

pub(crate) fn home_dir() -> Option<PathBuf> {
    env::var_os("MYAGENTS_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("USERPROFILE")
                .or_else(|| env::var_os("HOME"))
                .map(|p| PathBuf::from(p).join(".myagents"))
        })
}

pub fn scan() -> Result<Vec<Session>> {
    let home = home_dir().context("未找到 MyAgents 目录")?;
    let index = read_index(home.join("sessions.json")).context("无法读取 MyAgents 会话索引")?;
    // Older clients may have neither of the optional outcome indexes.
    let tasks = read_index(home.join("tasks.jsonl")).unwrap_or_default();
    let goals = read_index(home.join("session_goals.json")).unwrap_or_default();
    let mut sessions = parse(&index, &tasks, &goals)?;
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
    let Ok(meta) = path.symlink_metadata() else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        } // Includes junctions.
    }
    if dir {
        meta.is_dir()
    } else {
        meta.is_file()
    }
}

#[derive(Deserialize)]
struct Entry {
    batch: Option<Batch>,
}
#[derive(Deserialize)]
struct Batch {
    operations: Vec<Op>,
}
#[derive(Deserialize)]
struct Op {
    kind: String,
    turn: Option<Turn>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Turn {
    started_at: DateTime<Utc>,
    duration_ms: Option<i64>,
    status: String,
}

pub(crate) fn open_v2(root: &Path, id: &str) -> Option<File> {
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
    File::open(path).ok()
}

fn last_turn(root: &Path, id: &str) -> Option<Turn> {
    const LIMIT: u64 = 64 * 1024;
    let mut file = open_v2(root, id)?;
    let start = file.metadata().ok()?.len().saturating_sub(LIMIT);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(LIMIT).read_to_end(&mut bytes).ok()?;
    let lines = if start > 0 {
        &bytes[bytes.iter().position(|b| *b == b'\n')? + 1..]
    } else {
        &bytes[..]
    };
    latest_update(lines)
}

fn latest_update(lines: &[u8]) -> Option<Turn> {
    for line in lines.rsplit(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        // A partially-written last record must not resurrect a prior turn.
        let entry = serde_json::from_slice::<Entry>(line).ok()?;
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
        "running" if now - at <= Duration::minutes(2) => ("active", "本轮执行中"),
        "running" => ("unknown", "近期未收到执行事件"),
        _ => return,
    };
    session.state = state.into();
    session.detail = detail.into();
    session.updated_at = at.max(last).to_rfc3339_opts(SecondsFormat::Millis, true);
}

pub(crate) fn parse(index: &str, tasks: &str, goals: &str) -> Result<Vec<Session>> {
    let rows: Vec<&RawValue> =
        serde_json::from_str(index).map_err(|_| anyhow::anyhow!("MyAgents 会话索引格式异常"))?;
    let mut executions = HashMap::new();
    for line in tasks.lines() {
        let Ok(task) = serde_json::from_str::<Task>(line) else {
            continue;
        };
        if task.deleted != Some(true) {
            if let Some(run) = task.last_execution {
                executions.insert(task.id, run);
            }
        }
    }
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

    let mut sessions = Vec::new();
    for raw in &rows {
        let Ok(row) = serde_json::from_str::<Row>(raw.get()) else {
            continue;
        };
        if row.id.trim().is_empty() {
            continue;
        }
        let Some(mut updated) = row.last_active_at.or(row.created_at) else {
            continue;
        };
        let mut state = "unknown";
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
        if let Some(run) = row.cron_task_id.as_ref().and_then(|id| executions.get(id)) {
            if let Some(at) = DateTime::from_timestamp_millis(run.at)
                .filter(|at| run.session_id == row.id && *at >= updated)
            {
                updated = at;
                (state, detail) = if run.success {
                    ("done", "本次自动执行已完成")
                } else {
                    ("failed", "本次自动执行失败")
                };
            }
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
                "running" => ("active", "会话目标执行中"),
                _ => ("unknown", "已设置会话目标"),
            };
        }
        if row.pending_continue_after_abort == Some(true) {
            (state, detail) = ("waiting", "会话中断，等待继续");
        }
        let title = row
            .title
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                let workspace = row
                    .agent_dir
                    .as_deref()
                    .unwrap_or("")
                    .rsplit(['/', '\\'])
                    .find(|part| !part.is_empty())
                    .unwrap_or("未命名会话");
                let id = row.id.strip_prefix("session-").unwrap_or(&row.id);
                format!("{workspace} · {}", id.chars().take(8).collect::<String>())
            });
        sessions.push(Session {
            agent: "myagents".into(),
            id: row.id,
            title,
            workspace: row.agent_dir.unwrap_or_default(),
            updated_at: updated.to_rfc3339_opts(SecondsFormat::Millis, true),
            state: state.into(),
            detail: detail.into(),
            messages: row.stats.and_then(|v| v.messages),
        });
    }
    ensure!(
        rows.is_empty() || !sessions.is_empty(),
        "无法识别 MyAgents 会话记录"
    );
    Ok(sessions)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
