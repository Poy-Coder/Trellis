use crate::{codex, dsh, myagents};
use anyhow::{ensure, Result};
use chrono::DateTime;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashSet, fs, io::Read, path::Path};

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
        !crate::cli::is_native(id),
        "该标识已用于内置来源，请为 JSON 上报使用其他文件名"
    );
    ensure!(
        (1..=48).contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
            && !matches!(
                id,
                "codex" | "myagents" | "dsh" | "all" | "local" | "__proto__" | "constructor"
            ),
        "文件名请使用独立的小写英文标识"
    );
    let mut data: External =
        serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))?;
    ensure!(
        !data.name.trim().is_empty() && data.name.chars().count() <= 48,
        "请提供 Agent 名称"
    );
    let mut ids = HashSet::new();
    for s in &mut data.sessions {
        ensure!(
            !s.id.trim().is_empty()
                && s.id == s.id.trim()
                && s.id.len() <= 1024
                && ids.insert(&s.id)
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
    }
    let mut mem_ids = HashSet::new();
    for t in &mut data.tasks {
        let Some(s) = data.sessions.iter().find(|s| s.id == t.session) else {
            anyhow::bail!("任务没有匹配的会话")
        };
        ensure!(
            !t.title.trim().is_empty()
                && !t.key.trim().is_empty()
                && matches!(t.status.as_str(), "" | "todo" | "doing" | "review" | "done"),
            "会话任务的标题、编号或状态无效"
        );
        t.agent = id.into();
        t.source = "客户端上报".into();
        t.updated_at = s.updated_at.clone();
    }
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
    let mut bytes = vec![];
    const LIMIT: u64 = 8 * 1024 * 1024;
    fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= LIMIT as usize, "文件超过 8 MiB");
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
        match crate::jobs::scan() {
            Ok(list) => jobs = list,
            Err(e) => errors.push(json!({"id":"myagents-jobs","error":e.to_string()})),
        }
        match dsh::scan_work(hub) {
            Ok((mut items, mut tasks)) => {
                sessions.append(&mut items);
                reported.append(&mut tasks);
            }
            Err(e) if not_installed(&e) => (),
            Err(e) => errors.push(json!({"id":"dsh","error":e.to_string()})),
        }
        for (id, result) in [("codex", codex::scan()), ("myagents", myagents::scan())] {
            match result {
                Ok(mut items) => sessions.append(&mut items),
                Err(e) if not_installed(&e) => (),
                Err(e) => errors.push(json!({"id":id,"error":e.to_string()})),
            }
        }
        let mut native = cache.lock().unwrap_or_else(|e| e.into_inner()).cli.read();
        sessions.append(&mut native.sessions);
        reported.append(&mut native.tasks);
        errors.append(&mut native.errors);
        extras.append(&mut native.docs);
        // A desktop upgrade can coexist with an older running Hub.
        for (id, name, _) in crate::cli::CLIENTS {
            if !hub["agents"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|a| a["id"] == id)
            {
                feeds.push(json!({"id":id, "name":name, "kind":"native"}));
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
    let extracted = cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .collect(&sessions, demo, reported);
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
                "演示会话 · 来自示例任务"
            } else {
                "来自 MCP 任务引用 · 时间为任务更新时间"
            }
            .into(),
        });
    }
    json!({"sessions":sessions,"extracted":extracted,"jobs":jobs,"feed_docs":extras,"feeds":feeds,"errors":errors,"directory":path})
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
                    "id":"s", "title":"demo", "state":"waiting", "shared_sdk":true,
                    "question_id":question, "updated_at":"2026-10-17T10:00:00Z"
                }]
            }))
            .unwrap()
        };
        let feed = decode_feed("new-agent", &input("turn_1.r:2")).unwrap();
        let hints = &feed.sessions[0].hints;
        assert_eq!(hints.question_id.as_deref(), Some("turn_1.r:2"));
        assert!(hints.shared_sdk.is_none());
        assert!(decode_feed("new-agent", &input("a\nb")).is_err());
        assert!(decode_feed("new-agent", &input(&"x".repeat(129))).is_err());
    }

    #[test]
    fn external_keys_are_isolated() {
        let data=br#"{"name":"Example","sessions":[{"id":"s","agent":"dsh","title":"demo","state":"waiting","updated_at":"2026-10-17T10:00:00Z"}]}"#;
        assert_eq!(
            decode_feed("new-agent", data).unwrap().sessions[0].agent,
            "new-agent"
        );
        assert!(decode_feed("dsh", data).is_err());
        for (id, _, _) in crate::cli::CLIENTS {
            assert!(decode_feed(id, data).is_err());
        }
        assert!(decode_feed("new-agent", &data[..33]).is_err());
    }
}
