//! A stop applies to one named task, never to a whole conversation. The cached
//! decision contains no title or message and does not mutate either database.
use crate::records::{field, rows};
use anyhow::Result;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::HashMap;

pub fn explicit_state(value: &str) -> Option<&'static str> {
    match value {
        "paused" | "shelved" | "搁置" | "已搁置" | "已暂停" => Some("shelved"),
        "abandoned" | "cancelled" | "canceled" | "已取消" | "放弃" | "已放弃" => {
            Some("abandoned")
        }
        _ => None,
    }
}

pub fn stopped(value: &str) -> bool {
    hub_core::TaskStatus::canonical(value).is_some_and(hub_core::TaskStatus::is_stopped)
}

/// Only the exact command and one named subject are recognized. A release
/// hold, an interrupted turn or a discussion of a hypothetical choice is not
/// a decision to stop following the underlying task.
pub fn directive(message: &str) -> Option<(&'static str, &str)> {
    let s = message.trim().trim_end_matches(['。', '！', '!']);
    if s.len() > 720
        || s.contains(['\r', '\n', '?', '？'])
        || s.chars().count() > 180
        || [
            "如果",
            "考虑",
            "例如",
            "是否",
            "可能",
            "假设",
            "不要取消",
            "别取消",
            "不要放弃",
            "别放弃",
            "能否",
            "比如",
            "建议",
        ]
        .iter()
        .any(|w| s.contains(w))
    {
        return None;
    }
    let (verb, name) = if let Some(pair) = s.split_once(['：', ':']) {
        pair
    } else if let Some((verb, name)) = s.strip_suffix('」').and_then(|s| s.split_once('「')) {
        (verb, name)
    } else {
        s.split_once(' ')?
    };
    let kind = match verb.trim() {
        "取消" | "已取消" | "取消任务" | "放弃" | "已放弃" | "放弃任务" | "不再推进" => {
            "cancel"
        }
        "停止执行" | "停止" => "stop",
        "暂停" | "先暂停" | "暂缓" | "暂存" | "搁置" | "先搁置" | "已搁置" | "暂时不做"
        | "搁置任务" => "defer",
        "恢复任务" | "恢复推进" | "继续推进" | "重新启动任务" => "resume",
        _ => return None,
    };
    let name = name.trim();
    let target = name
        .strip_prefix('「')
        .and_then(|s| s.strip_suffix('」'))
        .unwrap_or(name)
        .trim();
    if target.chars().count() < 3
        || target.chars().count() > 160
        || target.contains(['「', '」', '；', ';', '。'])
        || !crate::handoff::review_safe(target)
    {
        return None;
    }
    Some((kind, target))
}

fn key(agent: &str, session: &str, name: &str) -> String {
    crate::delegation::hash(json!([agent, session, name.trim()]))
}

pub fn decisions(c: &Connection) -> Result<Value> {
    let mut stmt = c.prepare(
        "SELECT body FROM review_records
        WHERE staged=0 AND kind IN ('defer','cancel','stop','resume')",
    )?;
    let mut map = serde_json::Map::new();
    let now = chrono::Utc::now().timestamp_millis();
    for body in stmt.query_map([], |r| r.get::<_, String>(0))? {
        let row: Value = serde_json::from_str(&body?)?;
        let agent = field(&row, "agent");
        let session = field(&row, "session");
        let name = field(&row, "text");
        let at = crate::follow::stamp(&row["at"]);
        if row["role"] != "user"
            || row["precision"] != "event"
            || at <= 0
            || at > now + 30_000
            || session.is_empty()
            || agent.is_empty()
            || name.is_empty()
            || row["source"]
                != crate::identity::source(&json!(["session", agent, session]).to_string())
        {
            continue;
        }
        let status = match field(&row, "kind") {
            "defer" | "stop" => "shelved",
            "cancel" => "abandoned",
            "resume" => "todo",
            _ => continue,
        };
        let entry = map.entry(key(agent, session, name)).or_insert(Value::Null);
        let prev = entry["at"].as_i64().unwrap_or_default();
        if at > prev {
            *entry = json!({"at":at,"status":status});
        } else if at == prev && entry["status"] != status {
            entry["status"] = Value::Null;
        }
    }
    Ok(Value::Object(map))
}

/// Project onto local tasks and the previously reviewed list. An unrelated Hub
/// item with the same name is never a target. Exact duplicates are ambiguous.
pub fn apply(data: &mut Value) {
    let Some(choices) = data["activity"]["task_decisions"]
        .as_object()
        .filter(|m| !m.is_empty())
    else {
        return;
    };
    let local = &data["local"];
    let mut hits = HashMap::new();
    for (path, source) in [("/extracted", false), ("/review/items", true)] {
        for (i, t) in rows(data.pointer(path).unwrap_or(&Value::Null))
            .iter()
            .enumerate()
        {
            let agent = field(t, "agent");
            let sid = field(t, "session");
            if sid.is_empty() {
                continue;
            }
            let k = key(agent, sid, field(t, "title"));
            let Some(choice) = choices.get(&k) else {
                continue;
            };
            let next = field(choice, "status");
            let at = choice["at"].as_i64().unwrap_or(0);
            let current = field(t, "status");
            let id = if source {
                crate::identity::review_id(t)
            } else {
                crate::identity::auto_id(t)
            };
            let Some(when) = chrono::DateTime::from_timestamp_millis(at) else {
                continue;
            };
            let after_source = if source {
                chrono::NaiveDate::parse_from_str(field(t, "day"), "%Y-%m-%d")
                    .is_ok_and(|day| when.with_timezone(&chrono::Local).date_naive() > day)
            } else {
                let last = crate::follow::stamp(&t["updated_at"]);
                last > 0 && at >= last
            };
            let eligible = after_source
                && !next.is_empty()
                && next != current
                && (next != "todo" || stopped(current))
                && !matches!(current, "done" | "review" | "hidden")
                && !["conflict", "missing", "hold", "blocked"]
                    .iter()
                    .any(|k| t[*k] == true)
                && t["continuation"].is_null()
                && local["flags"][&id].is_null()
                && local["pauses"][&id].is_null()
                && !crate::recognition::tracking_state_override(data, &id)
                && !crate::local::upkeep_reference(local, agent, sid, &id);
            hits.entry(k)
                .and_modify(|slot| *slot = None)
                .or_insert_with(|| eligible.then(|| (path, i, next.to_owned(), when)));
        }
    }
    for (path, i, status, at) in hits.into_values().flatten() {
        let row = &mut data.pointer_mut(path).expect("known source")[i];
        let message = match status.as_str() {
            "shelved" => "明确要求暂停或搁置",
            "abandoned" => "明确取消或放弃",
            _ => "明确要求恢复推进",
        };
        let date = at.with_timezone(&chrono::Local);
        row["status"] = json!(status);
        row["review_note"] = json!(format!(
            "{} · 用户在原会话中{message}",
            date.format("%Y-%m-%d")
        ));
        row["task_decision"] = json!(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const WHEN: &str = "2026-04-12T11:20:31Z";
    const TITLE: &str = "核对出库凭证";
    fn row() -> Value {
        json!({"agent":"codex","session":"r","title":TITLE,"status":"doing","key":"k","updated_at":"2026-04-12T10:12:00Z"})
    }

    #[test]
    fn decisions_require_one_named_subject_no_hypothetical_or_hold() {
        assert_eq!(directive("搁置：核对出库凭证"), Some(("defer", TITLE)));
        assert_eq!(directive("放弃「核对出库凭证」"), Some(("cancel", TITLE)));
        assert_eq!(directive("恢复任务 核对出库凭证"), Some(("resume", TITLE)));
        for raw in [
            "先等一下",
            "暂停发布",
            "取消：核对出库凭证？",
            "不要放弃：核对出库凭证",
            "例如，暂停：核对出库凭证",
            "搁置：核对出库凭证\n另一项工作",
            "状态里缺少搁置和放弃",
        ] {
            assert!(directive(raw).is_none());
        }
    }

    #[test]
    fn regrouping_keeps_source_decisions_and_manual_tracking_state() {
        let rule = crate::identity::hint(&["task", &crate::identity::auto_id(&row())]);
        for (previous, next) in [
            ("doing", "shelved"),
            ("doing", "abandoned"),
            ("shelved", "todo"),
        ] {
            let mut d = json!({"extracted":[row()], "local":{"tracking":{"rules":[
                {"id":rule,"target":"hint:0123456789abcdef","state":"auto"}
            ]}}});
            d["extracted"][0]["status"] = json!(previous);
            d["activity"]["task_decisions"][key("codex", "r", TITLE)] =
                json!({"at":crate::follow::stamp(&json!(WHEN)),"status":next});
            let mut protected = d.clone();
            protected["local"]["tracking"]["rules"][0]["state"] = json!("muted");
            apply(&mut protected);
            assert_eq!(protected["extracted"][0]["status"], previous);
            apply(&mut d);
            assert_eq!(d["extracted"][0]["status"], next);
            assert_eq!(d["extracted"][0]["task_decision"], true);
        }
    }

    #[test]
    fn only_confirmed_user_evidence_can_change_a_unique_unprotected_stage() -> Result<()> {
        let c = Connection::open_in_memory()?;
        c.execute_batch("CREATE TABLE review_records(staged INTEGER,kind TEXT,body TEXT);")?;
        let add = |kind: &str, role: &str, at: &str, staged: i64| -> Result<()> {
            let e = json!({"agent":"codex","session":"r","text":TITLE,"source":crate::identity::source(&json!(["session","codex","r"]).to_string()),"role":role,"precision":"event","at":at,"kind":kind});
            c.execute(
                "INSERT INTO review_records VALUES(?,?,?)",
                rusqlite::params![staged, kind, e.to_string()],
            )?;
            Ok(())
        };
        add("cancel", "assistant", WHEN, 0)?;
        add("cancel", "user", WHEN, 1)?;
        add("cancel", "user", "2999-01-01T00:00:00Z", 0)?;
        assert_eq!(decisions(&c)?, json!({}));
        add("defer", "user", WHEN, 0)?;
        let changes = decisions(&c)?;
        assert!(!changes.to_string().contains(TITLE));
        let initial = json!({"activity":{"task_decisions":changes},"extracted":[row()],"hub":{"tasks":[row()]}});
        let mut d = initial.clone();
        apply(&mut d);
        assert_eq!(d["extracted"][0]["status"], "shelved");
        assert_eq!(d["hub"], initial["hub"]);
        for flag in ["flags", "pauses"] {
            let mut marked = initial.clone();
            marked["local"][flag][crate::identity::auto_id(&row())] = json!("done");
            apply(&mut marked);
            assert_eq!(marked["extracted"][0]["status"], "doing");
        }
        for (key, v) in [
            ("session", json!("z")),
            ("blocked", json!(true)),
            ("updated_at", json!("2026-04-13T00:00:00Z")),
            ("status", json!("review")),
        ] {
            let mut protected = initial.clone();
            protected["extracted"][0][key] = v;
            let before = protected.clone();
            apply(&mut protected);
            assert_eq!(protected, before);
        }
        let mut repeated = initial.clone();
        repeated["extracted"] = json!([row(), row()]);
        apply(&mut repeated);
        assert_eq!(repeated["extracted"][0]["status"], "doing");
        add("cancel", "user", WHEN, 0)?;
        let mut conflict = initial.clone();
        conflict["activity"]["task_decisions"] = decisions(&c)?;
        apply(&mut conflict);
        assert_eq!(conflict["extracted"][0]["status"], "doing");
        add("cancel", "user", "2026-04-13T00:00:00Z", 0)?;
        d["activity"]["task_decisions"] = decisions(&c)?;
        apply(&mut d);
        assert_eq!(d["extracted"][0]["status"], "abandoned");
        add("resume", "user", "2026-04-14T00:00:00Z", 0)?;
        d["activity"]["task_decisions"] = decisions(&c)?;
        apply(&mut d);
        assert_eq!(d["extracted"][0]["status"], "todo");
        Ok(())
    }
}
