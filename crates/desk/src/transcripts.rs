//! Shared by Claude Code and WorkBuddy. Their transcript envelopes differ,
//! but both use a bounded JSONL sample and numbered session task files.
use crate::{
    extract::{request_label as label, safe_text},
    myagents::regular_path,
    Extracted,
};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

const KIB: usize = 1024;
const HEAD: usize = 64 * KIB;

pub(crate) fn window(rank: usize) -> usize {
    if rank < 8 {
        4096 * KIB
    } else {
        256 * KIB
    }
}

// Preserve the opening title and recent turns. Discard both partial records
// around a gap and do not attempt to follow parent UUIDs across that gap.
pub(crate) fn sample(path: &Path, limit: usize) -> anyhow::Result<(Vec<u8>, Option<usize>)> {
    sample_parts(trellis_local::storage::open_regular(path)?, HEAD, limit)
}

pub(crate) fn sample_parts(
    mut file: fs::File,
    head: usize,
    limit: usize,
) -> anyhow::Result<(Vec<u8>, Option<usize>)> {
    anyhow::ensure!(limit > head && head != 0, "读取范围过小");
    let size = file.metadata()?.len();
    let mut data = vec![];
    if size <= limit as u64 {
        file.take(limit as u64).read_to_end(&mut data)?;
        return Ok((data, None));
    }
    (&mut file).take(head as u64).read_to_end(&mut data)?;
    let gap = data.iter().rposition(|&b| b == b'\n').map_or(0, |n| n + 1);
    data.truncate(gap);
    let tail = (limit - head) as u64;
    file.seek(SeekFrom::Start(size - tail))?;
    file.take(tail).read_to_end(&mut data)?;
    let first = data[gap..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(data.len(), |n| gap + n + 1);
    data.drain(gap..first);
    Ok((data, Some(gap)))
}

/// A repeated request moves to its latest turn without changing its local key.
pub(crate) fn push_request(
    requests: &mut Vec<Extracted>,
    agent: &str,
    id: &str,
    title: String,
    updated_at: String,
    topic_order: u64,
) {
    if let Some(i) = requests.iter().position(|r| r.title == title) {
        requests.remove(i);
    } else if requests.len() == 64 {
        requests.remove(0);
    }
    requests.push(Extracted {
        agent: agent.into(),
        session: id.into(),
        key: format!("request-{:016x}", crate::identity::bytes(&title)),
        title,
        status: String::new(),
        blocked: false,
        source: "用户请求".into(),
        updated_at,
        topic_order,
    });
}

/// File status wins, but its modification time is not a topic switch.
pub(crate) fn merge_requests(list: &mut Vec<Extracted>, requests: Vec<Extracted>) {
    for row in requests {
        if let Some(item) = list.iter_mut().find(|t| t.title == row.title) {
            item.topic_order = row.topic_order;
        } else {
            list.push(row);
        }
    }
}

// The on-disk schema is best effort. Never guess a shared team task-list ID
// or use tool prompts as proof that a TaskCreate/TaskUpdate succeeded.
pub(crate) fn read_tasks(
    root: &Path,
    id: &str,
    budget: &mut usize,
    agent: &str,
    source: &str,
) -> Vec<Extracted> {
    #[derive(Clone, Deserialize, serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Item {
        id: String,
        subject: String,
        status: String,
        #[serde(default)]
        blocked_by: Vec<String>,
    }
    let dir = root.join(id);
    if *budget == 0 || !regular_path(&dir, true) {
        return vec![];
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return vec![];
    };
    let mut items = BTreeMap::new();
    for entry in entries.take(128).flatten() {
        let path = entry.path();
        let Some(key) = path
            .file_name()
            .and_then(|v| v.to_str())
            .and_then(|v| v.strip_suffix(".json"))
        else {
            continue;
        };
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_digit()) || !regular_path(&path, false)
        {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.len() > (*budget).min(64 * KIB) as u64 {
            continue;
        }
        *budget -= meta.len() as usize;
        let Some(item) = crate::file_cache::read(&path, "checklist", agent, || {
            let item = trellis_local::storage::read_json::<Item>(&path, 64 * KIB as u64).ok()?;
            (safe_text(&item.subject) && item.id == key).then_some(item)
        }) else {
            continue;
        };
        if item.id != key {
            continue;
        }
        let Some(status) = crate::extract::checklist_status(&item.status) else {
            continue;
        };
        let Some(title) = label(&item.subject) else {
            continue;
        };
        let Ok(at) = meta.modified() else { continue };
        items.insert(
            item.id,
            (
                Extracted {
                    agent: agent.into(),
                    session: id.into(),
                    key: format!("task-{key}"),
                    title,
                    status: status.into(),
                    blocked: false,
                    source: source.into(),
                    updated_at: DateTime::<Utc>::from(at)
                        .to_rfc3339_opts(SecondsFormat::Millis, true),
                    topic_order: 0,
                },
                item.blocked_by,
            ),
        );
    }
    let incomplete: HashSet<_> = items
        .iter()
        .filter(|(_, (r, _))| r.status != "done")
        .map(|(k, _)| k.clone())
        .collect();
    items
        .into_values()
        .map(|(mut r, dependencies)| {
            r.blocked =
                r.status != "done" && dependencies.iter().any(|key| incomplete.contains(key));
            r
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_requests_keep_latest_turn_and_preserve_checklist_keys() {
        let mut items = vec![];
        for i in 0..70 {
            push_request(
                &mut items,
                "agent",
                "s",
                format!("步骤 {i}"),
                "at".into(),
                i,
            );
        }
        assert_eq!(items.len(), 64);
        let mut checked = vec![items[0].clone()];
        checked[0].key = "task-1".into();
        checked[0].status = "done".into();
        push_request(
            &mut items,
            "agent",
            "s",
            checked[0].title.clone(),
            "now".into(),
            99,
        );
        merge_requests(&mut checked, items);
        assert_eq!(checked.len(), 64);
        assert_eq!(checked[0].topic_order, 99);
        assert_eq!(checked[0].status, "done");
        assert_eq!(checked[0].key, "task-1");
        assert_eq!(checked[0].updated_at, "at");
    }

    #[test]
    fn checklist_values_do_not_turn_cancellation_into_completion() {
        use crate::extract::checklist_status;
        for s in ["in_progress", "in-progress", "inProgress"] {
            assert_eq!(checklist_status(s), Some("doing"));
        }
        for s in ["cancelled", "canceled", "abandoned", "已放弃"] {
            assert_eq!(checklist_status(s), Some("abandoned"));
        }
        for s in ["paused", "shelved", "已搁置"] {
            assert_eq!(checklist_status(s), Some("shelved"));
        }
        for s in ["failed", "blocked", "unknown", "deleted", ""] {
            assert_eq!(checklist_status(s), None);
        }
    }
}
