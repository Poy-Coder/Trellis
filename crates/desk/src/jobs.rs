//! MyAgents maintains a separate, read-only task index. The "running" flag on
//! a recurring job means scheduling is enabled, not that a turn is in flight.
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Job {
    id: String,
    name: Option<String>,
    status: Option<String>,
    deleted: Option<bool>,
    execution_mode: Option<String>,
    managed_kind: Option<String>,
    #[serde(default, deserialize_with = "crate::source_time::optional")]
    updated_at: Option<DateTime<Utc>>,
    execution_count: Option<u64>,
    last_execution: Option<Run>,
    #[serde(default)]
    session_ids: Vec<String>,
    workspace_path: Option<String>,
}

#[derive(Clone, Deserialize, Serialize, Hash)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Run {
    #[serde(deserialize_with = "crate::source_time::required")]
    pub at: DateTime<Utc>,
    pub success: bool,
    pub session_id: Option<String>,
}

#[derive(Clone, Default, Serialize)]
pub(crate) struct Index {
    pub rows: Vec<Value>,
    pub executions: BTreeMap<String, Run>,
    #[serde(skip)]
    pub schedules: BTreeMap<String, (String, String)>,
}

pub(crate) fn scan() -> Result<Index> {
    let home = crate::myagents::home_dir().context("未找到 MyAgents 目录")?;
    let path = home.join("tasks.jsonl");
    if !trellis_local::storage::directory(&home)? || !trellis_local::storage::regular(&path, false)?
    {
        return Ok(Index::default());
    }
    crate::file_cache::read(&path, "myagents-jobs", (), || {
        parse(&crate::myagents::read_index(path.clone()).ok()?).ok()
    })
    .context("无法解析 MyAgents 计划任务")
}

pub(crate) fn parse(data: &str) -> Result<Index> {
    let mut out = Index::default();
    let mut parsed = false;
    // MyAgents can append a newer copy, including a deletion. A superseded
    // execution must not reappear in either the board or the session list.
    let mut seen = std::collections::HashSet::new();
    for line in data.trim_start_matches('\u{feff}').lines().rev() {
        let Ok(mut j) = serde_json::from_str::<Job>(line) else {
            continue;
        };
        parsed = true;
        if j.id.trim().is_empty() || !seen.insert(j.id.clone()) {
            continue;
        }
        // A tombstone can still describe the run type of a historical session.
        // Nothing from a deleted schedule is published or treated as a new run.
        out.schedules.insert(
            j.id.clone(),
            (
                j.execution_mode.clone().unwrap_or_default(),
                j.managed_kind.clone().unwrap_or_default(),
            ),
        );
        if j.deleted == Some(true) || j.status.as_deref() == Some("deleted") {
            continue;
        }
        let run = j.last_execution.map(|r| {
            if let Some(sid) = r.session_id.as_ref().filter(|id| !id.is_empty()) {
                if !j.session_ids.contains(sid) {
                    j.session_ids.push(sid.clone())
                }
            }
            let last = json!({"at":r.at, "ok":r.success, "session":r.session_id});
            out.executions.insert(j.id.clone(), r);
            last
        });
        // A partial execution can still inform a matching session, but
        // cannot stand in for the schedule's own name, status or timestamp.
        let (Some(name), Some(status), Some(mode), Some(at)) =
            (j.name, j.status, j.execution_mode, j.updated_at)
        else {
            continue;
        };
        out.rows.push(json!({
            "id":j.id,"name":name,"agent":"myagents","status":status,
            "mode":mode,"updated_at":at,"workspace":j.workspace_path,
            "count":j.execution_count,"sessions":j.session_ids,"last":run
        }));
    }
    ensure!(
        parsed || data.trim().is_empty(),
        "无法解析 MyAgents 任务索引"
    );
    out.rows.reverse();
    Ok(out)
}

#[test]
fn only_job_metadata_and_no_deleted_entries() {
    let row = r#"{"id":"j","name":"Report","status":"running","executionMode":"recurring","updatedAt":1700000000000,"description":"private","lastExecution":{"at":1700000000000,"success":false,"sessionId":"s","error":"private"}}"#;
    let data = format!("{}\nbroken\n{row}", row.replace("running", "deleted"));
    let jobs = parse(&data).unwrap().rows;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["sessions"], json!(["s"]));
    assert_eq!(jobs[0]["last"]["ok"], false);
    assert!(!jobs[0].to_string().contains("private"));
}

#[test]
fn schedule_and_session_share_updates_and_tombstones() {
    let row = r#"{"id":"j","name":"日报","status":"running","executionMode":"recurring","updatedAt":"1700000000","lastExecution":{"at":"2023-11-14T22:13:20Z","success":true,"sessionId":"s"}}"#;
    let index = parse(&format!("{row}\n{row}")).unwrap();
    assert_eq!(index.rows.len(), 1);
    assert_eq!(index.executions["j"].at.timestamp(), 1700000000);
    assert_eq!(index.rows[0]["updated_at"], index.rows[0]["last"]["at"]);
    for deleted in [
        r#"{"id":"j","deleted":true}"#,
        r#"{"id":"j","status":"deleted"}"#,
    ] {
        let index = parse(&format!("{row}\n{deleted}\nbroken")).unwrap();
        assert!(index.rows.is_empty() && index.executions.is_empty());
    }
}
