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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<trellis_local::vault::TokenUsage>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub digest: String,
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
        s.hints.tokens = None;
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

#[test]
fn only_native_measurements_reach_the_vault() {
    let mut data = json!({"name":"external","sessions":[{"id":"test","agent":"codex","title":"核对测试记录","state":"done","updated_at":"2026-01-01T08:00:00Z","tokens":{"input":7,"output":3,"cache_read":2,"cache_write":1,"total":10}}]});
    let feed = decode_feed("outside", &serde_json::to_vec(&data).unwrap()).unwrap();
    assert!(feed.sessions[0].hints.tokens.is_none());
    let native: Session = serde_json::from_value(data["sessions"][0].take()).unwrap();
    let batch = crate::capture::project(
        &json!({"sessions":[native]}),
        &Value::Null,
        &Value::Null,
        false,
    );
    assert_eq!(batch.sessions[0].tokens.unwrap().total, 10);
}

fn load_feed(path: &Path, id: &str) -> Result<External> {
    let bytes = trellis_local::storage::read_limited(path, 8 * 1024 * 1024)?;
    decode_feed(id, &bytes)
}

pub fn scan(dir: &Path, demo: bool, cache: &std::sync::Mutex<crate::cli::Cache>) -> Value {
    let mut sessions = vec![];
    let mut extras = vec![];
    let mut errors = vec![];
    let mut feeds = vec![];
    let path = dir.join(if demo { "demo-feeds" } else { "feeds" });
    if !demo {
        for (id, result) in [
            ("codex", codex::scan()),
            ("myagents", myagents::scan()),
            ("dsh", dsh::scan()),
        ] {
            match result {
                Ok(mut items) => sessions.append(&mut items),
                Err(e) if not_installed(&e) => (),
                Err(e) => errors.push(json!({"id":id,"error":e.to_string()})),
            }
        }
        let mut native = cache.lock().unwrap_or_else(|e| e.into_inner()).read();
        sessions.append(&mut native.sessions);
        crate::sdk_evidence::collect(&mut sessions);
        // On-demand inventory only. Stay within the native DSH evidence budget.
        let selected = sessions
            .iter()
            .filter(|s| s.agent == "dsh" && !s.hints.child)
            .take(128)
            .map(|s| s.id.clone())
            .collect();
        let mut evidence = crate::dsh_evidence::Budget::default().collect(&selected);
        for s in sessions.iter_mut().filter(|s| s.agent == "dsh") {
            s.hints.project_evidence = evidence.remove(&s.id);
        }
        errors.append(&mut native.errors);
        extras.append(&mut native.docs);
    }
    read_feeds(path, &mut sessions, &mut extras, &mut errors, &mut feeds);
    let roots = crate::client_dirs::status(&sessions, demo);
    sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    json!({"sessions":sessions,"memories":extras,"errors":errors,"feeds":feeds,"client_roots":roots})
}

pub(crate) fn read_feeds(
    path: std::path::PathBuf,
    sessions: &mut Vec<Session>,
    extras: &mut Vec<Value>,
    errors: &mut Vec<Value>,
    feeds: &mut Vec<Value>,
) {
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries
            .take(512)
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

                    extras.extend(data.memories.into_iter().map(|m|json!({
                        "source_id":id,"id":format!("feed:{id}:{}",m.id),"title":m.title,
                        "content":m.content,"session":m.session,"captured_at":m.updated_at,"kind":"feed"
                    })));
                }
                Err(e)=>errors.push(json!({"id":id,"error":format!("{} · {e}",entry.file_name().to_string_lossy())}))
            }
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
pub(crate) fn not_installed(e: &anyhow::Error) -> bool {
    e.downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// On-demand excerpts from a native index, never from a user-supplied path.
pub(crate) fn outline(selection: &Value) -> anyhow::Result<Value> {
    let id = crate::records::field(selection, "id");
    let mut outline = crate::project_outline::Outline::default();
    match crate::records::field(selection, "agent") {
        "claude-code" => {
            for (user, line, at) in crate::claude::review_lines(id) {
                if user {
                    let ms = at
                        .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
                        .map(|t| t.timestamp_millis())
                        .unwrap_or_default();
                    outline.see_at(&line, ms);
                }
            }
        }
        "dsh" => {
            let session = dsh::scan()?
                .into_iter()
                .find(|s| s.id == id && !s.hints.child)
                .ok_or_else(|| anyhow::anyhow!("未找到本机会话"))?;
            let wanted = HashMap::from([(session.id, (session.workspace, session.updated_at))]);
            outline = crate::dsh_evidence::Budget::default()
                .passages(&wanted)
                .remove(id)
                .unwrap_or_default();
        }
        _ => anyhow::bail!("当前客户端不支持按需读取摘录"),
    }
    Ok(json!(outline))
}
