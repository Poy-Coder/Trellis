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
                && matches!(item.status.as_str(), "todo" | "done" | "unsure")
                && !item.title.trim().is_empty()
                && !item.evidence.trim().is_empty()
                && !item.next.trim().is_empty()
                && item.files.len() <= 16,
            "历史复盘条目重复或格式不正确"
        );
    }
    Ok(json!(review))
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
