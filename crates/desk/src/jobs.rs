//! MyAgents maintains a separate, read-only task index. The "running" flag on
//! a recurring job means scheduling is enabled, not that a turn is in flight.
use anyhow::{ensure, Context, Result};
use chrono::DateTime;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{env, fs::File, io::Read, path::PathBuf};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Job {
    id: String,
    name: String,
    status: String,
    deleted: Option<bool>,
    execution_mode: String,
    updated_at: i64,
    execution_count: Option<u64>,
    last_execution: Option<Run>,
    #[serde(default)]
    session_ids: Vec<String>,
    workspace_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    at: i64,
    success: bool,
    session_id: Option<String>,
}

pub fn scan() -> Result<Vec<Value>> {
    let home = env::var_os("MYAGENTS_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|p| p.join(".myagents")))
        .context("未找到 MyAgents 目录")?;
    let path = home.join("tasks.jsonl");
    if !path.try_exists()? {
        return Ok(vec![]);
    }
    let mut data = String::new();
    const LIMIT: u64 = 16 * 1024 * 1024;
    File::open(path)?
        .take(LIMIT + 1)
        .read_to_string(&mut data)?;
    ensure!((data.len() as u64) <= LIMIT, "MyAgents 任务文件过大");
    parse(&data)
}

fn parse(data: &str) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    let mut parsed = false;
    for line in data.trim_start_matches('\u{feff}').lines() {
        let Ok(mut j) = serde_json::from_str::<Job>(line) else {
            continue;
        };
        parsed = true;
        if j.deleted == Some(true) || j.status == "deleted" || j.id.is_empty() {
            continue;
        }
        let Some(t) = DateTime::from_timestamp_millis(j.updated_at) else {
            continue;
        };
        if let Some(sid) = j
            .last_execution
            .as_ref()
            .and_then(|r| r.session_id.as_ref())
        {
            if !j.session_ids.contains(sid) {
                j.session_ids.push(sid.clone())
            }
        }
        let run = j.last_execution.map(|r| {
            json!({
                "at":DateTime::from_timestamp_millis(r.at),"ok":r.success,"session":r.session_id
            })
        });
        rows.push(json!({
            "id":j.id,"name":j.name,"agent":"myagents","status":j.status,
            "mode":j.execution_mode,"updated_at":t,"workspace":j.workspace_path,
            "count":j.execution_count,"sessions":j.session_ids,"last":run
        }));
    }
    ensure!(
        parsed || data.trim().is_empty(),
        "无法解析 MyAgents 任务索引"
    );
    Ok(rows)
}

#[test]
fn only_job_metadata_and_no_deleted_entries() {
    let row = r#"{"id":"j","name":"Report","status":"running","executionMode":"recurring","updatedAt":1700000000000,"description":"private","lastExecution":{"at":1700000000000,"success":false,"sessionId":"s","error":"private"}}"#;
    let data = format!("{}\nbroken\n{row}", row.replace("running", "deleted"));
    let jobs = parse(&data).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["sessions"], json!(["s"]));
    assert_eq!(jobs[0]["last"]["ok"], false);
    assert!(!jobs[0].to_string().contains("private"));
}
