use crate::{codex, dsh, myagents};
use anyhow::{ensure, Result};
use chrono::DateTime;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    #[serde(default)]
    pub agent: String,
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub workspace: String,
    pub updated_at: String,
    pub state: String,
    #[serde(default)]
    pub detail: String,
    pub messages: Option<u64>,
    #[serde(flatten)]
    pub hints: SessionHints,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionHints {
    // Kept out of generic session serialization and external imports.
    #[serde(skip)]
    pub(crate) outline: crate::project_outline::Outline,
    // Only native indexes can identify background threads. File feeds have
    // this cleared below, but cached native sessions must round-trip the flag.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub child: bool,
    /// WorkBuddy may provision a playground directory for an ordinary user chat.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub playground: bool,
    /// Only a native user turn may specify a different project directory.
    #[serde(default, skip_serializing_if = "crate::project_scope::Scope::is_empty")]
    pub(crate) scope: crate::project_scope::Scope,
    /// Only counts of distinct files per shared output branch, no paths.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) output_counts: Vec<usize>,
    /// Native evidence only. No prompts, commands, or absolute file paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) project_evidence: Option<crate::project_scope::Evidence>,
    /// Structured native scheduling metadata. Never inferred from the caption.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routine: Option<String>,
    /// The native session_send surface identifies a relay, not a scheduled job.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub forwarded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_sdk: Option<bool>,
}

#[derive(Deserialize)]
struct External {
    name: String,
    sessions: Vec<Session>,
    #[serde(default)]
    tasks: Vec<crate::Extracted>,
    #[serde(default)]
    memories: Vec<Memory>,
}

#[derive(Deserialize)]
struct Memory {
    id: String,
    title: String,
    content: String,
    updated_at: String,
    #[serde(default)]
    session: String,
}

fn decode_feed(id: &str, bytes: &[u8]) -> Result<External> {
    ensure!(
        !trellis_local::reserved_source(id),
        "该标识已保留，请为 JSON 上报使用其他文件名"
    );
    ensure!(
        (1..=48).contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_'),
        "文件名请使用独立的小写英文标识"
    );
    let mut data: External = trellis_local::storage::decode_json(bytes)?;
    ensure!(
        !data.name.trim().is_empty() && data.name.chars().count() <= 48,
        "请提供 Agent 名称"
    );
    let mut sessions = HashMap::new();
    for s in &mut data.sessions {
        ensure!(
            !s.id.trim().is_empty()
                && s.id == s.id.trim()
                && s.id.len() <= 1024
                && !s.title.trim().is_empty(),
            "会话标识重复或缺少标题"
        );
        ensure!(
            matches!(
                s.state.as_str(),
                "active" | "waiting" | "done" | "failed" | "idle" | "unknown"
            ),
            "未识别的会话状态"
        );
        DateTime::parse_from_rfc3339(&s.updated_at)?;
        // Only a native adapter can attest to a shared SDK session.
        s.hints.shared_sdk = None;
        s.hints.child = false;
        s.hints.routine = None;
        s.hints.forwarded = false;
        s.hints.playground = false;
        s.hints.scope = Default::default();
        s.hints.output_counts.clear();
        s.hints.project_evidence = None;
        if let Some(key) = &s.hints.question_id {
            ensure!(
                (1..=128).contains(&key.len())
                    && key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b)),
                "问题标识无效"
            );
        }
        s.agent = id.to_owned();
        s.expire_activity();
        ensure!(
            sessions.insert(&s.id, &s.updated_at).is_none(),
            "会话标识重复"
        );
    }
    let mut task_keys = HashSet::new();
    for t in &mut data.tasks {
        let Some(&at) = sessions.get(&t.session) else {
            anyhow::bail!("任务没有匹配的会话")
        };
        ensure!(
            task_keys.insert((&t.session, &t.key)),
            "同一会话内的任务编号重复"
        );
        ensure!(
            !t.title.trim().is_empty()
                && !t.key.trim().is_empty()
                && (t.status.is_empty() || hub_core::TaskStatus::canonical(&t.status).is_some()),
            "会话任务的标题、编号或状态无效"
        );
        t.agent = id.into();
        t.source = "客户端上报".into();
        t.updated_at.clone_from(at);
    }
    let mut mem_ids = HashSet::new();
    for m in &data.memories {
        ensure!(
            !m.id.is_empty() && mem_ids.insert(&m.id) && !m.title.trim().is_empty(),
            "记忆标识重复或缺少标题"
        );
        DateTime::parse_from_rfc3339(&m.updated_at)?;
    }
    Ok(data)
}

fn load_feed(path: &Path, id: &str) -> Result<External> {
    let bytes = trellis_local::storage::read_limited(path, 8 * 1024 * 1024)?;
    decode_feed(id, &bytes)
}

pub fn scan(
    dir: &Path,
    hub: &Value,
    demo: bool,
    cache: &std::sync::Mutex<crate::extract::Cache>,
) -> Value {
    let mut reported = vec![];
    let mut sessions = vec![];
    let mut extras = vec![];
    let mut errors = vec![];
    let mut feeds = vec![];
    let mut jobs = vec![];
    let path = dir.join(if demo { "demo-feeds" } else { "feeds" });
    if !demo {
        let index = crate::jobs::scan().unwrap_or_else(|e| {
            errors.push(json!({"id":"myagents-jobs","error":e.to_string()}));
            Default::default()
        });
        let myagents = myagents::scan_with_jobs(&index);
        jobs = index.rows;
        match dsh::scan_work(hub) {
            Ok((mut items, mut tasks)) => {
                sessions.append(&mut items);
                reported.append(&mut tasks);
            }
            Err(e) if not_installed(&e) => (),
            Err(e) => errors.push(json!({"id":"dsh","error":e.to_string()})),
        }
        for (id, result) in [("codex", codex::scan()), ("myagents", myagents)] {
            match result {
                Ok(mut items) => sessions.append(&mut items),
                Err(e) if not_installed(&e) => (),
                Err(e) => errors.push(json!({"id":id,"error":e.to_string()})),
            }
        }
        let mut native = cache.lock().unwrap_or_else(|e| e.into_inner()).cli.read();
        sessions.append(&mut native.sessions);
        crate::sdk_evidence::collect(&mut sessions);
        reported.append(&mut native.tasks);
        errors.append(&mut native.errors);
        extras.append(&mut native.docs);
        // A desktop upgrade can coexist with an older running Hub.
        for client in trellis_local::clients::BUILTINS.iter() {
            let id = client.id.as_str();
            if !hub["agents"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|a| a["id"] == id)
            {
                feeds.push(json!({"id":id, "name":client.name, "kind":"native"}));
            }
        }
    }
    if let Ok(entries) = fs::read_dir(&path) {
        for entry in entries
            .flatten()
            .filter(|ent| {
                ent.file_type().is_ok_and(|t| t.is_file())
                    && ent.path().extension().and_then(|s| s.to_str()) == Some("json")
            })
            .take(64)
        {
            let file = entry.path();
            let Some(id) = file.file_stem().and_then(|n| n.to_str()) else {
                continue;
            };
            match load_feed(&file,id){
                Ok(mut data)=>{
                    feeds.push(json!({"id":id,"name":data.name,"kind":"feed"}));
                    sessions.append(&mut data.sessions);
                    reported.append(&mut data.tasks);
                    extras.extend(data.memories.into_iter().map(|m|json!({
                        "source_id":id,"id":format!("feed:{id}:{}",m.id),"title":m.title,
                        "content":m.content,"session":m.session,"captured_at":m.updated_at,"kind":"feed"
                    })));
                }
                Err(e)=>errors.push(json!({"id":id,"error":format!("{} · {e}",entry.file_name().to_string_lossy())}))
            }
        }
    }
    let (extracted, work_signals) = {
        let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
        let rows = cache.collect(&mut sessions, demo, reported);
        (
            rows,
            if demo {
                json!({})
            } else {
                json!(cache.work_signals)
            },
        )
    };
    // Count only records read from clients. An MCP reference still belongs in
    // the timeline, but it cannot establish access to a local transcript.
    let local_count = sessions.len();
    // Preserve explicit MCP references even when the native client has no public index.
    let mut known: HashSet<_> = sessions
        .iter()
        .map(|s| (s.agent.clone(), s.id.clone()))
        .collect();
    let mut tasks: Vec<_> = hub["tasks"].as_array().into_iter().flatten().collect();
    tasks.sort_by_key(|t| std::cmp::Reverse(t["updated_at"].as_str()));
    for t in tasks {
        let Some(agent) = t["driver_agent"].as_str() else {
            continue;
        };
        let Some(id) = t["session_ref"].as_str().filter(|v| !v.is_empty()) else {
            continue;
        };
        if !known.insert((agent.into(), id.into())) {
            continue;
        }
        sessions.push(Session {
            agent: agent.into(),
            id: id.into(),
            title: t["title"].as_str().unwrap_or(id).into(),
            updated_at: t["updated_at"].as_str().unwrap_or_default().into(),
            workspace: String::new(),
            messages: None,
            hints: Default::default(),
            state: "unknown".into(),
            detail: if demo {
                "演示会话 · 来自示例任务".into()
            } else {
                format!("{} · 时间为任务更新时间", crate::records::MCP_REFERENCE)
            },
        });
    }
    let indexed = if demo {
        &sessions[..]
    } else {
        &sessions[..local_count]
    };
    let client_roots = crate::client_dirs::status(indexed, demo);
    if !demo {
        // Only shorten the local display copy, after extracting work.
        for session in &mut sessions[..local_count] {
            if let Some(caption) = trellis_local::experience::invite_caption(&session.title) {
                session.title = caption;
            }
        }
        merge_activity(&mut sessions, hub, chrono::Utc::now().timestamp_millis());
    }
    let mut display = json!(sessions);
    // Connect the local projection only after native adapters and external-feed
    // validation. This is never part of a shared session or a memory document.
    if !demo {
        for (s, row) in sessions
            .iter()
            .zip(display.as_array_mut().unwrap())
            .take(local_count)
        {
            if trellis_local::clients::builtin(&s.agent).is_none()
                || s.hints.child
                || s.hints.forwarded
                || s.hints.routine.is_some()
            {
                continue;
            }
            let outline = s
                .hints
                .project_evidence
                .as_ref()
                .map(|e| &e.outline)
                .filter(|line| !line.empty() && !s.hints.outline.restricted)
                .unwrap_or(&s.hints.outline);
            if !outline.empty() {
                row["view_outline"] = json!(outline);
            }
        }
    }
    json!({"sessions":display,"client_roots":client_roots,"work_signals":work_signals,"extracted":extracted,"jobs":jobs,"feed_docs":extras,"feeds":feeds,"errors":errors,"directory":path})
}

// Opt-in diagnostic. Only export ordinal references, native states and times.
#[test]
#[ignore = "reads installed clients' local work records"]
fn replay_native_checklists() {
    let input = scan(Path::new("."), &json!({}), false, &Default::default());
    let tasks = input["extracted"].as_array().unwrap();
    for (i, s) in input["sessions"].as_array().unwrap().iter().enumerate() {
        let rows: Vec<_> = tasks
            .iter()
            .filter(|t| t["agent"] == s["agent"] && t["session"] == s["id"])
            .map(|t| {
                json!([
                    t["source"],
                    t["status"],
                    t["blocked"],
                    t["updated_at"],
                    t["topic_order"]
                ])
            })
            .collect();
        if s["agent"]
            .as_str()
            .and_then(trellis_local::clients::builtin)
            .is_some()
        {
            println!(
                "CHECK {}",
                json!([i, s["agent"], s["state"], s["updated_at"], rows])
            );
        }
    }
}

impl Session {
    pub(crate) fn expire_activity(&mut self) {
        if self.state == "active"
            && !DateTime::parse_from_rfc3339(&self.updated_at).is_ok_and(|at| {
                trellis_local::recent_activity(
                    chrono::Utc::now().timestamp_millis(),
                    at.timestamp_millis(),
                )
            })
        {
            self.state = "unknown".into();
            self.detail = format!("近期未收到执行信号 · {}", self.detail);
        }
    }
}

fn merge_activity(sessions: &mut Vec<Session>, hub: &Value, now: i64) {
    if hub["session_activity"].as_array().is_none_or(Vec::is_empty) {
        return;
    }
    let mut index: std::collections::HashMap<_, _> = sessions
        .iter()
        .enumerate()
        .map(|(i, s)| ((s.agent.clone(), s.id.clone()), i))
        .collect();
    for pulse in hub["session_activity"].as_array().into_iter().flatten() {
        let (Some(agent), Some(id), Some(state), Some(seen)) = (
            pulse["agent"].as_str(),
            pulse["id"].as_str(),
            pulse["state"].as_str(),
            pulse["seen"].as_i64(),
        ) else {
            continue;
        };
        if !trellis_local::recent_activity(now, seen) {
            continue;
        }
        let Some(at) = DateTime::from_timestamp_millis(seen) else {
            continue;
        };
        let updated_at = at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let detail = if pulse["task"].is_string() {
            "MCP 任务执行信号"
        } else {
            "MCP 会话上报"
        };
        let key = (agent.to_owned(), id.to_owned());
        if let Some(&i) = index.get(&key) {
            let s = &mut sessions[i];
            // Don't obscure pending questions or a newer native outcome.
            if s.state == "waiting"
                || (s.state != "unknown"
                    && DateTime::parse_from_rfc3339(&s.updated_at)
                        .is_ok_and(|t| t.timestamp_millis() >= seen))
            {
                continue;
            }
            s.state = state.into();
            if DateTime::parse_from_rfc3339(&s.updated_at)
                .is_ok_and(|t| t.timestamp_millis() < seen)
            {
                s.updated_at = updated_at;
            }
            s.detail = detail.into();
        } else {
            index.insert(key, sessions.len());
            sessions.push(Session {
                agent: agent.into(),
                id: id.into(),
                title: format!("MCP 会话 · {}", id.chars().take(48).collect::<String>()),
                updated_at,
                workspace: String::new(),
                messages: None,
                hints: Default::default(),
                state: state.into(),
                detail: detail.into(),
            });
        }
    }
}

fn not_installed(e: &anyhow::Error) -> bool {
    e.downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn feed_accepts_question_identity_but_never_attests_to_sdk_links() {
        let input = |question: &str| {
            serde_json::to_vec(&json!({
                "name":"Example", "sessions":[{
                    "id":"s", "title":"demo", "state":"waiting", "shared_sdk":true, "child":true, "routine":"heartbeat", "forwarded":true,
                    "project_evidence":{"users":1,"writes":7}, "question_id":question, "updated_at":"2026-10-17T10:00:00Z"
                }]
            }))
            .unwrap()
        };
        let feed = decode_feed("new-agent", &input("turn_1.r:2")).unwrap();
        let hints = &feed.sessions[0].hints;
        assert_eq!(hints.question_id.as_deref(), Some("turn_1.r:2"));
        assert!(hints.shared_sdk.is_none());
        assert!(hints.project_evidence.is_none());
        assert!(!hints.child && !hints.forwarded);
        assert!(hints.routine.is_none());
        assert!(decode_feed("new-agent", &input("a\nb")).is_err());
        assert!(decode_feed("new-agent", &input(&"x".repeat(129))).is_err());
    }

    #[test]
    fn session_heartbeats_expire_without_overriding_native_outcomes() {
        let now = 1_800_000_000_000_i64;
        let mut sessions = vec![];
        let hub = json!({"session_activity":[
            {"agent":"dsh","id":"s","seen":now-600_000,"state":"active"},
            {"agent":"codex","id":"s","seen":now-500,"state":"active"},
            {"agent":"codex","id":"old","seen":now-900_001,"state":"active"},
            {"agent":"codex","id":"future","seen":now+1,"state":"active"}
        ]});
        merge_activity(&mut sessions, &hub, now);
        assert_eq!(sessions.len(), 2);
        sessions[0].state = "waiting".into();
        sessions[1].state = "done".into();
        sessions[1].updated_at = DateTime::from_timestamp_millis(now).unwrap().to_rfc3339();
        merge_activity(&mut sessions, &hub, now);
        assert_eq!(sessions[0].state, "waiting");
        assert_eq!(sessions[1].state, "done");
        sessions[1].state = "unknown".into();
        merge_activity(&mut sessions, &hub, now);
        assert_eq!(sessions[1].state, "active");
        assert_eq!(sessions.len(), 2);
    }

    #[test]
    fn feed_task_ids_are_scoped_and_cannot_shadow_native_hints() {
        let mut data = json!({
            "name":"test",
            "sessions":[
                {"id":"s1","title":"one","state":"idle","updated_at":"2026-01-01T00:00:00Z","child":true,"shared_sdk":true},
                {"id":"s2","title":"two","state":"done","updated_at":"2026-01-02T00:00:00Z"}
            ],
            "tasks":[{"key":"k","session":"s1","title":"draft"},{"key":"k","session":"s2","title":"verify"}]
        });
        let decode = |v: &Value| decode_feed("writer", v.to_string().as_bytes());
        let parsed = decode(&data).unwrap();
        assert!(!parsed.sessions[0].hints.child);
        assert_eq!(parsed.sessions[0].hints.shared_sdk, None);
        assert_eq!(parsed.tasks[1].updated_at, parsed.sessions[1].updated_at);
        data["tasks"][1]["session"] = json!("s1");
        assert!(decode(&data).is_err());
        data["tasks"][1]["session"] = json!("s3");
        assert!(decode(&data).is_err());
    }

    #[test]
    fn external_keys_are_isolated() {
        let data=br#"{"name":"Example","sessions":[{"id":"s","agent":"dsh","title":"demo","state":"waiting","updated_at":"2026-10-17T10:00:00Z"}]}"#;
        assert_eq!(
            decode_feed("new-agent", data).unwrap().sessions[0].agent,
            "new-agent"
        );
        assert!(decode_feed("mapped-0123456789abcdef", data).is_err());
        assert!(decode_feed("mapped-personal", data).is_ok());
        assert!(decode_feed("mcp-personal", data).is_ok());
        assert!(decode_feed("mcp-0123456789abcdef0123456789abcdef", data).is_err());
        let stale=br#"{"name":"Test","sessions":[{"id":"1","title":"task","state":"active","updated_at":"2001-01-01T00:00:00Z"}]}"#;
        assert_eq!(
            decode_feed("writer", stale).unwrap().sessions[0].state,
            "unknown"
        );
        for client in trellis_local::clients::BUILTINS.iter() {
            assert!(decode_feed(&client.id, data).is_err());
        }
        assert!(decode_feed("new-agent", &data[..33]).is_err());
    }
}
