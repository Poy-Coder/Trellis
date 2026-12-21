//! A local, dated review is evidence about work, not a new agent or session.
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashSet, fs, io::Read, path::Path};

#[derive(Serialize, Deserialize)]
struct Review {
    as_of: String,
    #[serde(default)]
    checked_through: String,
    items: Vec<Item>,
    // Signatures identify the exact request including agent, session, key
    // and title. Never close an entire session on a single receipt.
    #[serde(default)]
    receipts: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    rechecks: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    receipt_dates: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    receipt_times: std::collections::BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
struct Item {
    key: String,
    agent: String,
    #[serde(default)]
    session: String,
    #[serde(default)]
    workspace: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    covers: Vec<String>,
    day: String,
    title: String,
    evidence: String,
    next: String,
    status: String,
    #[serde(default)]
    files: Vec<String>,
}

pub fn load(dir: &Path) -> Result<Value> {
    let path = dir.join("history-review.json");
    if !path.try_exists()? {
        return Ok(Value::Null);
    }
    let meta = path.symlink_metadata()?;
    const LIMIT: u64 = 1024 * 1024;
    ensure!(
        meta.is_file() && meta.len() <= LIMIT,
        "历史复盘文件无效或过大"
    );
    let mut buf = Vec::new();
    fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut buf)?;
    ensure!(buf.len() as u64 <= LIMIT, "历史复盘文件过大");
    parse(&buf)
}

fn parse(bytes: &[u8]) -> Result<Value> {
    let review: Review = serde_json::from_slice(bytes)?;
    let mut seen = HashSet::new();
    let date = |s: &str| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d");
    let cutoff = date(&review.as_of)?;
    ensure!(review.items.len() <= 1000, "历史复盘条目过多");
    for item in &review.items {
        ensure!(
            date(&item.day)? <= cutoff
                && !item.agent.is_empty()
                && item.agent.len() <= 128
                && (item.key.starts_with("review-") || item.key.starts_with("memory-hint:"))
                && item.key.len() <= 128
                && seen.insert((&item.agent, &item.key))
                && matches!(
                    item.status.as_str(),
                    "todo" | "done" | "unsure" | "shelved" | "abandoned"
                )
                && !item.title.trim().is_empty()
                && !item.evidence.trim().is_empty()
                && !item.next.trim().is_empty()
                && item.files.len() <= 16,
            "历史复盘条目重复或格式不正确"
        );
    }
    Ok(json!(review))
}

fn signature(t: &Value) -> String {
    let field = |k: &str| crate::records::field(t, k);
    let mut parts = vec![
        field("agent"),
        field("session"),
        field("key"),
        field("title"),
    ];
    if matches!(field("status"), "doing" | "todo") {
        parts.extend([field("status"), field("updated_at")]);
    }
    crate::identity::hint(&parts)
}

fn current(t: &Value, review: &Value, sig: &str) -> bool {
    let Some(at) = t["updated_at"]
        .as_str()
        .and_then(|ts| chrono::DateTime::parse_from_rfc3339(ts).ok())
    else {
        return false;
    };
    if let Some(cutoff) = review["receipt_times"].get(sig) {
        return cutoff
            .as_str()
            .and_then(|v| chrono::DateTime::parse_from_rfc3339(v).ok())
            .is_some_and(|v| at <= v);
    }
    // An older review has day precision only. Never resolve a reopened
    // request on that same day without an exact checkpoint.
    review["receipt_dates"][sig]
        .as_str()
        .or_else(|| review["as_of"].as_str())
        .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        .is_some_and(|day| at.with_timezone(&chrono::Local).date_naive() < day)
}

/// Only the native read model is enriched. Keep the Hub, scanner, signatures
/// and on-disk client status independent of the desktop's conclusions.
pub(crate) fn project(d: &mut Value) {
    use crate::{
        identity::{auto_id, review_id},
        records::{field, rows},
    };
    let review = &d["review"];
    if !review.is_object() && !d["local"]["saved_tasks"].is_object() {
        return;
    }
    let local = &d["local"];
    let mut covered = HashSet::new();
    let mut known = HashSet::new();
    let mut extra = Vec::new();
    for item in rows(&review["items"]) {
        let id = review_id(item);
        if !known.insert(id.clone()) {
            continue;
        }
        for v in rows(&item["covers"]).iter().filter_map(Value::as_str) {
            if v.starts_with("hint:") || v.starts_with("auto:") || v.starts_with("memory-hint:") {
                covered.insert((field(item, "agent"), v));
            }
        }
        let mut row = item.clone();
        row["reviewed_item"] = json!(true);
        row["source"] = json!("历史复盘");
        row["next_action"] = item["next"].clone();
        row["summary"] = item["evidence"].clone();
        row["updated_at"] = json!(format!("{}T00:00:00+00:00", field(item, "day")));
        extra.push(row);
    }
    let mut out = Vec::new();
    let mut resolved = 0;
    for t in rows(&d["extracted"]) {
        let id = auto_id(t);
        if known.contains(&id) {
            continue;
        }
        let mut row = t.clone();
        let state = field(t, "status");
        let agent = field(t, "agent");
        if local["flags"][&id].is_null()
            && local["pauses"][&id].is_null()
            && !crate::recognition::tracking_state_override(d, &id)
            && !crate::local::upkeep_reference(local, agent, field(t, "session"), &id)
            && !matches!(state, "done" | "review" | "hidden")
            && !crate::lifecycle::stopped(state)
            && t["task_decision"] != true
            && t["blocked"] != true
            && t["hold"] != true
            && t["conflict"] != true
            && t["missing"] != true
            && t["continuation"].is_null()
        {
            let sig = signature(t);
            if let Some(reason) = review["rechecks"][&sig]
                .as_str()
                .filter(|s| !s.trim().is_empty())
            {
                row["review_note"] = json!(reason);
            } else if let Some(receipt) = review["receipts"][&sig]
                .as_str()
                .filter(|s| !s.trim().is_empty() && current(t, review, &sig))
            {
                // A receipt closes this one extracted stage, never a Hub acceptance.
                row["status"] = json!("done");
                row["review_note"] = json!(receipt);
                row["source"] = json!("阶段回执");
                resolved += 1;
            } else if state.is_empty()
                && [id.as_str(), sig.as_str(), field(t, "key")]
                    .iter()
                    .any(|k| covered.contains(&(agent, *k)))
                && current(t, review, &sig)
            {
                continue;
            }
        }
        out.push(row);
    }
    out.extend(extra);
    if let Some(saved) = local["saved_tasks"].as_object().filter(|m| !m.is_empty()) {
        let live = out.iter().map(auto_id).collect::<HashSet<_>>();
        for (id, record) in saved {
            if live.contains(id) || auto_id(record) != *id {
                continue;
            }
            let mut row = crate::local::card(record);
            row["source"] = json!("本机保留");
            row["review_note"] = json!("原记录不在当前扫描范围，显示上次手动保留的任务。");
            row["saved_only"] = json!(true);
            out.push(row);
        }
    }
    d["extracted"] = Value::Array(out);
    d["stage_receipts"] = json!(resolved);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_invalid_or_duplicate_conclusions() {
        let mut review = json!({"as_of":"2026-05-02","items":[{
            "agent":"agent","key":"review-a","title":"设备","status":"todo",
            "day":"2026-05-01","evidence":"尚未试机","next":"真机验收"
        }]});
        let check = |r: &Value| parse(r.to_string().as_bytes()).is_ok();
        assert!(check(&review));
        let item = review["items"][0].clone();
        review["items"][0]["day"] = json!("2026-05-03");
        assert!(!check(&review));
        review["items"] = json!([item, item]);
        assert!(!check(&review));
    }
}

#[cfg(test)]
mod stage_tests {
    use super::*;
    fn sample() -> Value {
        json!({"review":{"as_of":"2026-12-20","items":[{"agent":"codex","key":"review-1","title":"延续项目","session":"x","day":"2026-12-14","status":"todo","next":"验证交付","evidence":"确认当前范围"}],
            "receipts":{"hint:484921f04411764c":"已提交本轮结果"},"receipt_times":{"hint:484921f04411764c":"2026-12-15T03:30:00Z"}},
            "extracted":[{"agent":"codex","session":"s","key":"task-1","title":"复核😀","status":"todo","updated_at":"2026-12-15T03:00:00Z"}],
            "hub":{"tasks":[{"id":"t","driver_agent":"codex","session_ref":"s","status":"review"}]}})
    }
    #[test]
    fn exact_stage_matches_python_signature_and_never_accepts_the_hub_task() {
        let mut d = sample();
        assert_eq!(signature(&d["extracted"][0]), "hint:484921f04411764c");
        project(&mut d);
        assert_eq!(d["stage_receipts"], 1);
        assert_eq!(d["extracted"][0]["status"], "done");
        assert_eq!(d["hub"]["tasks"][0]["status"], "review");
        assert_eq!(d["extracted"][1]["next_action"], "验证交付");
        assert_eq!(
            crate::identity::auto_id(&d["extracted"][1]),
            crate::identity::review_id(&d["review"]["items"][0])
        );
        let rows = d["extracted"].clone();
        project(&mut d);
        assert_eq!(d["extracted"], rows);
    }
    #[test]
    fn project_membership_keeps_receipts_without_overriding_tracking_state() {
        let mut d = sample();
        let id = crate::identity::auto_id(&d["extracted"][0]);
        let rule = crate::identity::hint(&["task", &id]);
        d["local"]["tracking"]["rules"] = json!([{"id":rule,"target":"solo","state":"auto"}]);
        let mut protected = d.clone();
        protected["local"]["tracking"]["rules"][0]["state"] = json!("closed");
        project(&mut protected);
        assert_eq!(protected["stage_receipts"], 0);
        assert_eq!(protected["extracted"][0]["status"], "todo");
        project(&mut d);
        assert_eq!(d["stage_receipts"], 1);
        assert_eq!(d["extracted"][0]["status"], "done");
        assert_eq!(d["extracted"][0]["review_note"], "已提交本轮结果");
    }

    #[test]
    fn hold_newer_requests_and_unresolved_evidence_take_priority() {
        let mut d = sample();
        let id = crate::identity::auto_id(&d["extracted"][0]);
        for table in ["flags", "pauses"] {
            let mut paused = d.clone();
            paused["local"][table][&id] = json!("hidden");
            project(&mut paused);
            assert_eq!(paused["extracted"][0]["status"], "todo");
        }
        for k in ["blocked", "hold", "conflict", "missing", "continuation"] {
            let mut held = d.clone();
            held["extracted"][0][k] = json!(true);
            project(&mut held);
            assert_eq!(held["stage_receipts"], 0);
        }
        let mut protected = d.clone();
        protected["local"]["upkeep"] =
            json!([{"state":"active","refs":[{"kind":"session","agent":"codex","id":"s"}]}]);
        project(&mut protected);
        assert_eq!(protected["stage_receipts"], 0);
        let mut changed = d.clone();
        changed["extracted"][0]["updated_at"] = json!("2026-12-15T04:00:00Z");
        project(&mut changed);
        assert_eq!(changed["extracted"][0]["status"], "todo");
        d["review"]["rechecks"]["hint:484921f04411764c"] = json!("仍待核对");
        project(&mut d);
        assert_eq!(d["extracted"][0]["status"], "todo");
        assert_eq!(d["extracted"][0]["review_note"], "仍待核对");
    }
    #[test]
    fn partial_day_receipts_and_new_turns_cannot_close_current_work() {
        let d = sample();
        let t = &d["extracted"][0];
        let date = chrono::DateTime::parse_from_rfc3339(t["updated_at"].as_str().unwrap())
            .unwrap()
            .with_timezone(&chrono::Local)
            .date_naive();
        assert!(!current(t, &json!({"as_of":date.to_string()}), "a"));
        assert!(!current(
            t,
            &json!({"receipt_times":{"a":"2026-12-15T02:59:59Z"},"as_of":"2026-12-16"}),
            "a"
        ));
        assert!(current(
            t,
            &json!({"receipt_dates":{"a":"2026-12-17"}}),
            "a"
        ));
    }
}
