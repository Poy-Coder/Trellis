//! Routine executions are kept for inspection, not promoted to human work.
//! Only structured native fields are trusted. A session name, matching text,
//! a short turn or a low message count can never move a conversation here.
use crate::{jobs, records::field};
use serde_json::Value;

pub fn myagents(
    origin: Option<&str>,
    maintenance: Option<&str>,
    id: Option<&str>,
    jobs: &jobs::Index,
) -> Option<String> {
    let id = id.filter(|s| !s.trim().is_empty());
    let plan = id.and_then(|k| jobs.schedules.get(k));
    if plan.is_some_and(|(mode, _)| matches!(mode.as_str(), "once" | "scheduled")) {
        return None;
    }
    let category = maintenance
        .filter(|s| !s.is_empty())
        .or_else(|| plan.map(|(_, kind)| kind.as_str()));
    match category {
        Some(
            kind @ ("memory_gardener"
            | "memory_molt"
            | "memory_auto_update_batch"
            | "heartbeat"
            | "auto_heartbeat"
            | "system_heartbeat"),
        ) => {
            return Some(
                if kind.ends_with("heartbeat") {
                    "heartbeat"
                } else {
                    kind
                }
                .to_owned(),
            );
        }
        _ => (),
    }
    if origin == Some("heartbeat") {
        return Some("heartbeat".into());
    }
    if let Some(id) = id {
        // An opaque job id alone is also used for one-shot schedules.
        return plan
            .is_some_and(|(mode, _)| mode == "recurring")
            .then(|| schedule_key(id));
    }
    None
}

/// Structured scheduler envelopes can also occur inside a human thread.
/// Skip only the control message, never the conversation surrounding it.
pub fn envelope(raw: &str) -> bool {
    let s = raw.trim();
    s.starts_with("<heartbeat>")
        && s.ends_with("</heartbeat>")
        && s.contains("<automation_id>")
        && (s.contains("<current_time_iso>") || s.contains("<decision>"))
}

pub fn schedule_key(id: &str) -> String {
    format!("job-{:016x}", crate::identity::text(id))
}

pub fn label<'a>(d: &'a Value, agent: &str, key: &str) -> &'a str {
    match key {
        "memory_gardener" => "记忆整理",
        "memory_molt" => "记忆维护",
        "memory_auto_update_batch" => "自动更新记忆",
        "heartbeat" => "自动心跳",
        "guardian_review" => "自动审批检查",
        _ if key.starts_with("job-") => crate::records::rows(&d["jobs"])
            .iter()
            .find(|j| j["agent"] == agent && schedule_key(field(j, "id")) == key)
            .map(|j| field(j, "name"))
            .filter(|n| !n.is_empty() && crate::extract::safe_text(n))
            .unwrap_or("定期任务"),
        _ => "自动运行",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn heartbeat_record_is_skipped_but_the_surrounding_human_request_is_retained() {
        let raw="<heartbeat>\n<automation_id>x</automation_id>\n<decision>DONT_NOTIFY</decision>\n</heartbeat>";
        assert!(envelope(raw));
        for human in [
            "请检查自动心跳",
            "修改 <heartbeat> 标签",
            "<heartbeat>工作流程</heartbeat>",
        ] {
            assert!(!envelope(human));
        }
    }
    #[test]
    fn preserve_one_shot_jobs_even_after_deletion() {
        let jobs = jobs::parse(
            r#"{"id":"once","executionMode":"once","deleted":true}
{"id":"at","executionMode":"scheduled"}
{"id":"repeat","executionMode":"recurring","status":"deleted"}
{"id":"garden","managedKind":"memory_gardener","executionMode":"recurring"}"#,
        )
        .unwrap();
        for k in ["once", "at", "missing"] {
            assert_eq!(myagents(Some("automation"), None, Some(k), &jobs), None);
        }
        assert!(jobs.rows.is_empty() && jobs.executions.is_empty());
        assert_eq!(
            myagents(Some("automation"), None, Some("repeat"), &jobs),
            Some(schedule_key("repeat"))
        );
        assert_eq!(
            myagents(Some("automation"), None, Some("garden"), &jobs).as_deref(),
            Some("memory_gardener")
        );
        for kind in ["heartbeat", "auto_heartbeat", "system_heartbeat"] {
            assert_eq!(
                myagents(None, Some(kind), None, &jobs).as_deref(),
                Some("heartbeat")
            );
        }
        assert!(myagents(Some("desktop"), None, None, &jobs).is_none());
    }
    #[test]
    fn preserve_attention_while_grouping_bursts_by_source_and_kind() {
        let mut sessions = vec![];
        for (id, state) in [
            ("a", "done"),
            ("b", "failed"),
            ("c", "waiting"),
            ("d", "done"),
            ("e", "done"),
            ("f", "blocked"),
            ("g", "done"),
            ("h", "done"),
        ] {
            sessions.push(json!({"agent":"myagents","id":id,"routine":"heartbeat","state":state,"updated_at":if id=="b"{"2026-12-20T01:00:00Z"}else{"2026-12-19T00:00:00Z"}}));
        }
        sessions.push(json!({"agent":"codex","id":"a","routine":"heartbeat","state":"idle"}));
        sessions.push(json!({"agent":"myagents","id":"real","title":"自动心跳 / Trellis 增量复盘","state":"done"}));
        sessions[7]["question_id"] = json!("q");
        let data = json!({"sessions":sessions,
            "local":{"marks":[{"agent":"myagents","session":"d","pinned":true}]},
            "hub":{"tasks":[{"id":"t","driver_agent":"myagents","session_ref":"e","status":"doing"}]},
            "extracted":[{"agent":"myagents","session":"g","status":"todo","key":"todo"}]});
        let report =
            crate::follow::analyze(&data, crate::follow::stamp(&json!("2026-12-20T01:05:00Z")));
        assert_eq!(report.sessions.len(), 10);
        assert_eq!(report.routines.len(), 2);
        let first = &report.routines[0];
        assert_eq!(
            (&*first.agent, first.count, first.failures, first.latest),
            ("myagents", 2, 1, 1)
        );
        assert!(report
            .sessions
            .iter()
            .all(|row| row.routine == matches!(row.index, 0 | 1 | 8)));
        assert_eq!(report.week.iter().map(|e| e.count).sum::<usize>(), 6);
    }
}
