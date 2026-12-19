//! Local Claude Code transcripts, including the CLI and the IDE clients that
//! share its store. Only the project transcripts and session task files are
//! opened. A message's cwd is a display value, never a new search root.
use crate::{
    extract::{ordinary_request, request_titles, safe_text},
    myagents::regular_path,
    Extracted, Session,
};
use anyhow::{Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{de::IgnoredAny, Deserialize};
use serde_json::value::RawValue;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

const AGENT: &str = "claude-code";
const KIB: usize = 1024;
const HEAD: usize = 64 * KIB;

pub fn scan() -> Result<(Vec<Session>, Vec<Extracted>)> {
    match crate::cli::claude_home() {
        Some(path) => scan_home(&path),
        None => Ok(Default::default()),
    }
}

fn scan_home(home: &Path) -> Result<(Vec<Session>, Vec<Extracted>)> {
    let root = home.join("projects");
    let mut files = crate::cli::project_transcripts(&root, |id| {
        id.len() == 36 && uuid::Uuid::try_parse(id).is_ok()
    })
    .context(
        "无法读取 Claude Code 目录。请将 CLAUDE_CONFIG_DIR 指向本机实际目录，避开软链接或目录联接",
    )?;
    files.sort_unstable_by(|a, b| b.cmp(a));
    let mut sessions = vec![];
    let mut rows = vec![];
    let mut seen = HashSet::new();
    let tasks = home.join("tasks");
    let mut budget = if regular_path(&tasks, true) {
        4 * 1024 * KIB
    } else {
        0
    };
    for (rank, (at, id, path)) in files.into_iter().take(128).enumerate() {
        if seen.contains(&id) {
            continue;
        }
        let limit = if rank < 8 { 4096 * KIB } else { 256 * KIB };
        let Some((session, mut requests)) = crate::file_cache::timed(
            &path,
            "claude-session",
            limit,
            || {
                let (data, gap) = sample(&path, limit).ok()?;
                parse(&id, &data, gap, at.into())
            },
            |pair| crate::file_cache::session_lifetime(&pair.0),
        ) else {
            continue;
        };
        seen.insert(id);
        let mut list = read_tasks(&tasks, &session.id, &mut budget, AGENT, "Claude Code 任务");
        // The task file is authoritative, but its mtime is not a topic switch.
        requests.retain(|r| {
            if let Some(t) = list.iter_mut().find(|t| t.title == r.title) {
                t.topic_order = r.topic_order;
                false
            } else {
                true
            }
        });
        sessions.push(session);
        rows.extend(list);
        rows.extend(requests);
    }
    Ok((sessions, rows))
}

// Preserve the opening title and recent turns. Discard both partial records
// around a gap and do not attempt to follow parent UUIDs across that gap.
pub(crate) fn sample(path: &Path, limit: usize) -> std::io::Result<(Vec<u8>, Option<usize>)> {
    let mut file = fs::File::open(path)?;
    let size = file.metadata()?.len();
    let mut data = vec![];
    if size <= limit as u64 {
        file.take(limit as u64).read_to_end(&mut data)?;
        return Ok((data, None));
    }
    (&mut file).take(HEAD as u64).read_to_end(&mut data)?;
    let gap = data.iter().rposition(|&b| b == b'\n').map_or(0, |n| n + 1);
    data.truncate(gap);
    let tail = (limit - HEAD) as u64;
    file.seek(SeekFrom::Start(size - tail))?;
    file.take(tail).read_to_end(&mut data)?;
    let first = data[gap..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(data.len(), |n| gap + n + 1);
    data.drain(gap..first);
    Ok((data, Some(gap)))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    uuid: Option<&'a str>,
    parent_uuid: Option<&'a str>,
    session_id: Option<&'a str>,
    is_sidechain: Option<bool>,
    team_name: Option<IgnoredAny>,
    is_meta: Option<bool>,
    is_compact_summary: Option<bool>,
    #[serde(rename = "isApiErrorMessage", alias = "isAPIErrorMessage")]
    api_error: Option<bool>,
    tool_use_result: Option<IgnoredAny>,
    cwd: Option<String>,
    timestamp: Option<&'a str>,
    custom_title: Option<String>,
    ai_title: Option<String>,
    summary: Option<String>,
    message: Option<Message<'a>>,
}

#[derive(Deserialize)]
struct Message<'a> {
    role: &'a str,
    stop_reason: Option<&'a str>,
    #[serde(borrow)]
    content: Option<&'a RawValue>,
}

fn user_text(raw: &RawValue) -> Option<String> {
    #[derive(Deserialize)]
    struct Part<'a> {
        #[serde(rename = "type")]
        kind: &'a str,
        text: Option<String>,
    }
    let text: String = if raw.get().starts_with('"') {
        serde_json::from_str(raw.get()).ok()?
    } else {
        let parts: Vec<Part> = serde_json::from_str(raw.get()).ok()?;
        // A user-role record can be a tool result with additional text.
        if parts
            .iter()
            .any(|p| !matches!(p.kind, "text" | "image" | "document"))
        {
            return None;
        }
        parts
            .into_iter()
            .filter(|p| p.kind == "text")
            .filter_map(|p| p.text)
            .collect::<Vec<_>>()
            .join("\n")
    };
    if text.len() <= 4096
        && !ordinary_request(&text)
        && safe_text(&text)
        && !text.trim_start().starts_with(['<', '{', '['])
        && (text.contains("://")
            || text.contains(":\\")
            || text.contains('@')
            || text.contains("/home/")
            || text.contains("/Users/"))
    {
        // Display the session, without turning a path, URL or mention into a title/task.
        return Some(String::new());
    }
    (text.len() <= 4096
        && ordinary_request(&text)
        && ![
            "<command-",
            "<local-command-",
            "<teammate-message",
            "<task-notification",
            "This session is being continued from a previous conversation",
        ]
        .iter()
        .any(|marker| text.contains(marker)))
    .then_some(text)
}

fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn label(v: &str) -> Option<String> {
    if !ordinary_request(v) {
        return None;
    }
    Some(v.trim().lines().next()?.chars().take(120).collect())
}

fn parse(
    id: &str,
    data: &[u8],
    gap: Option<usize>,
    modified: DateTime<Utc>,
) -> Option<(Session, Vec<Extracted>)> {
    parse_with_review(id, data, gap, modified, None)
}

pub(crate) fn review_lines(id: &str) -> Vec<(bool, String)> {
    let mut lines = vec![];
    if uuid::Uuid::try_parse(id).is_err() {
        return lines;
    }
    let Some(home) = crate::cli::claude_home() else {
        return lines;
    };
    let root = home.join("projects");
    if !crate::cli::directory(&root) {
        return lines;
    }
    for entry in fs::read_dir(&root)
        .into_iter()
        .flatten()
        .take(1024)
        .flatten()
    {
        let dir = entry.path();
        let path = dir.join(format!("{id}.jsonl"));
        if !regular_path(&dir, true) || !regular_path(&path, false) {
            continue;
        }
        if let Ok((data, gap)) = sample(&path, 2048 * KIB) {
            parse_with_review(id, &data, gap, Utc::now(), Some(&mut lines));
        }
        break;
    }
    lines
}

fn parse_with_review(
    id: &str,
    data: &[u8],
    gap: Option<usize>,
    modified: DateTime<Utc>,
    mut review: Option<&mut Vec<(bool, String)>>,
) -> Option<(Session, Vec<Extracted>)> {
    let mut custom = None;
    let mut generated = None;
    let mut summary = None;
    let mut first = None;
    let mut generic = false;
    let mut workspace = String::new();
    let mut messages = 0;
    let mut requests: Vec<Extracted> = Vec::new();
    let mut state = ("unknown", "本地会话记录");
    let now = Utc::now();
    let split = gap.unwrap_or_default();
    for bytes in [&data[..split], &data[split..]] {
        if gap.is_some() {
            if let Some(rows) = review.as_mut() {
                rows.push((true, String::new()));
            }
        }
        let mut records = vec![];
        for line in bytes.split(|b| *b == b'\n') {
            let Ok(r) = serde_json::from_slice::<Record>(line) else {
                continue;
            };
            if r.session_id.is_some_and(|sid| sid != id)
                || r.is_sidechain == Some(true)
                || r.team_name.is_some()
            {
                continue;
            }
            if matches!(r.kind, "custom-title" | "ai-title" | "summary") && r.is_meta != Some(true)
            {
                if let Some(v) = r.custom_title.as_deref().and_then(label) {
                    custom = Some(v)
                }
                if let Some(v) = r.ai_title.as_deref().and_then(label) {
                    generated = Some(v)
                }
                if let Some(v) = r.summary.as_deref().and_then(label) {
                    summary = Some(v)
                }
            }
            if r.uuid.is_some() || matches!(r.kind, "user" | "assistant") {
                records.push(r);
            }
        }
        // A rewind leaves the discarded branch in the same file. Follow the
        // last message's parent chain only where both ends are in this sample.
        let mut parent = None;
        let mut chain = vec![];
        let ids: HashSet<_> = records.iter().filter_map(|r| r.uuid).collect();
        for r in records.into_iter().rev() {
            let visible = matches!(r.kind, "user" | "assistant")
                && r.is_meta != Some(true)
                && r.is_compact_summary != Some(true)
                && r.tool_use_result.is_none();
            if let Some(wanted) = parent {
                if r.uuid != Some(wanted) {
                    continue;
                }
            } else if !visible {
                continue;
            }
            parent = r.parent_uuid.filter(|id| ids.contains(id));
            if visible {
                chain.push(r);
            }
        }
        for r in chain.into_iter().rev() {
            let Some(m) = r.message else { continue };
            if r.kind != m.role {
                continue;
            }
            let event_time = r.timestamp.and_then(|v| v.parse().ok());
            let at = event_time.unwrap_or(modified);
            if at > now + chrono::Duration::seconds(30) {
                continue;
            }
            match m.role {
                "user" => {
                    let Some(text) = m.content.and_then(user_text) else {
                        if let Some(rows) = review.as_mut() {
                            rows.push((true, String::new()));
                        }
                        continue;
                    };
                    if text.is_empty() {
                        generic = true;
                    }
                    if let Some(rows) = review.as_mut() {
                        rows.push((true, text.clone()));
                    }
                    if first.is_none() {
                        first = label(&text);
                    }
                    state = ("unknown", "已读取用户请求");
                    for title in request_titles(&text) {
                        // Keep the newest mention of up to 64 requests, without
                        // letting tool output or brief replies displace them.
                        if let Some(pos) = requests.iter().position(|r| r.title == title) {
                            requests.remove(pos);
                        } else if requests.len() == 64 {
                            requests.remove(0);
                        }
                        requests.push(Extracted {
                            agent: AGENT.into(),
                            session: id.into(),
                            key: format!("request-{:016x}", crate::identity::bytes(&title)),
                            title,
                            status: String::new(),
                            blocked: false,
                            source: "用户请求".into(),
                            updated_at: stamp(at),
                            topic_order: messages + 1,
                        });
                    }
                }
                "assistant" => {
                    if let Some(rows) = review.as_mut() {
                        if r.api_error != Some(true)
                            && matches!(m.stop_reason, Some("end_turn" | "stop_sequence"))
                        {
                            if let Some(text) = m.content.and_then(user_text) {
                                rows.push((false, text));
                            }
                        }
                    }
                    state = match (r.api_error, m.stop_reason) {
                        (Some(true), _) => ("failed", "本轮请求失败"),
                        (_, Some("end_turn" | "stop_sequence")) => ("done", "本轮已结束"),
                        (_, Some("tool_use"))
                            if event_time.is_some()
                                && trellis_local::recent_activity(
                                    now.timestamp_millis(),
                                    at.timestamp_millis(),
                                ) =>
                        {
                            ("active", "本轮有工具活动")
                        }
                        _ => ("unknown", "本地会话记录"),
                    };
                }
                _ => continue,
            }
            messages += 1;
            if workspace.is_empty() {
                if let Some(cwd) = r
                    .cwd
                    .filter(|v| v.len() <= 2048 && safe_text(v) && !v.chars().any(char::is_control))
                {
                    workspace = cwd;
                }
            }
        }
    }
    if messages == 0 {
        return None;
    }
    let title = custom.or(generated).or(summary).or(first).or_else(|| {
        generic.then(|| {
            format!(
                "Claude Code 会话 · {}",
                id.chars().take(8).collect::<String>()
            )
        })
    })?;
    Some((
        Session {
            agent: AGENT.into(),
            id: id.into(),
            title,
            workspace,
            updated_at: stamp(modified),
            state: state.0.into(),
            detail: state.1.into(),
            messages: gap.is_none().then_some(messages),
            hints: Default::default(),
        },
        requests,
    ))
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
            let bytes = trellis_local::storage::read_limited(&path, 64 * KIB as u64).ok()?;
            let item = serde_json::from_slice::<Item>(&bytes).ok()?;
            (safe_text(&item.subject) && item.id == key).then_some(item)
        }) else {
            continue;
        };
        if item.id != key {
            continue;
        }
        let status = match item.status.as_str() {
            "pending" => "todo",
            "in_progress" => "doing",
            "completed" => "done",
            _ => continue,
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
                    updated_at: stamp(at.into()),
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
    use serde_json::{json, Value};

    const ID: &str = "1b321c17-50ed-4ed1-b823-007d1932fdab";
    fn user(text: &str) -> Value {
        json!({"type":"user","sessionId":ID,"cwd":"/demo",
          "message":{"role":"user","content":text}})
    }
    fn log(rows: &[Value]) -> Vec<u8> {
        rows.iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            .into_bytes()
    }

    #[test]
    fn topics_follow_user_order_and_do_not_inherit_turn_completion() {
        let data = log(&[
            user("核对季度采购清单"),
            json!({"type":"custom-title","customTitle":"财务工作"}),
            json!({"type":"ai-title","aiTitle":"机器生成标题"}),
            json!({"type":"user","message":{"role":"user","content":[
                {"type":"image","source":{"data":"ignored"}},
                {"type":"text","text":"新任务：部署公司主页"}
            ]}}),
            user("继续"),
            json!({"type":"assistant","message":{"role":"assistant","stop_reason":"end_turn",
                "content":[{"type":"text","text":"起草商务合同"}]}}),
        ]);
        let (s, tasks) = parse(ID, &data, None, Utc::now()).unwrap();
        assert_eq!(s.title, "财务工作");
        assert_eq!(s.workspace, "/demo");
        assert_eq!(s.state, "done");
        assert_eq!(s.messages, Some(4));
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[1].title, "部署公司主页");
        assert!(tasks[1].topic_order > tasks[0].topic_order);
        assert!(tasks
            .iter()
            .all(|r| r.status.is_empty() && r.agent == AGENT && r.session == ID));
        let (_, repeated) = parse(
            ID,
            &log(&[
                user("部署公司主页"),
                user("核对季度采购清单"),
                user("部署公司主页"),
            ]),
            None,
            Utc::now(),
        )
        .unwrap();
        assert_eq!(repeated.len(), 2);
        assert_eq!(repeated[1].key, tasks[1].key);
        assert!(repeated[1].topic_order > repeated[0].topic_order);
    }

    #[test]
    fn tool_activity_needs_a_recent_message_time_and_errors_do_not_complete_work() {
        let mut reply =
            json!({"type":"assistant","message":{"role":"assistant","stop_reason":"tool_use"}});
        let check = |r: &Value| {
            let data = log(&[user("编制年度预算报告"), r.clone()]);
            let (s, tasks) = parse(ID, &data, None, Utc::now()).unwrap();
            assert!(tasks[0].status.is_empty());
            s.state
        };
        assert_eq!(check(&reply), "unknown");
        reply["timestamp"] = json!(Utc::now() - chrono::Duration::minutes(10));
        assert_eq!(check(&reply), "active");
        reply["timestamp"] = json!(Utc::now() - chrono::Duration::minutes(16));
        assert_eq!(check(&reply), "unknown");
        reply["timestamp"] = json!(Utc::now());
        assert_eq!(check(&reply), "active");
        reply["message"]["stop_reason"] = json!("end_turn");
        reply["isApiErrorMessage"] = json!(true);
        assert_eq!(check(&reply), "failed");
    }

    #[test]
    fn path_only_titles_are_generic_and_do_not_contain_the_prompt() {
        for value in [
            "请查看 https://example.invalid/a",
            "检查 @company",
            "打开 E:\\private\\sample",
        ] {
            let (s, tasks) = parse(ID, &log(&[user(value)]), None, Utc::now()).unwrap();
            assert!(s.title.starts_with("Claude Code 会话"));
            assert!(tasks.is_empty());
        }
    }
    #[test]
    fn skip_meta_cross_session_tools_and_private_prompts() {
        let mut hidden = vec![
            user("帮我检查密码和 token=private"),
            user("/clear"),
            user("<command-name>请整理销售报表</command-name>"),
            json!({"type":"user","message":{"role":"user","content":[
                {"type":"tool_result","content":"撰写客户报告"},
                {"type":"text","text":"部署公司主页"}]}}),
        ];
        for (field, value) in [
            ("isMeta", json!(true)),
            ("isCompactSummary", json!(true)),
            ("isSidechain", json!(true)),
            ("teamName", json!("team")),
            ("sessionId", json!("other")),
            ("toolUseResult", json!({})),
        ] {
            let mut record = user("核对年度财务报表");
            record[field] = value;
            hidden.push(record);
        }
        assert!(parse(ID, &log(&hidden), None, Utc::now()).is_none());
    }

    #[test]
    fn rewind_discards_old_branch_but_preserves_its_parent() {
        let mut a = user("起草产品手册");
        a["uuid"] = json!("a");
        let mut b = user("核对年度财务报表");
        b["uuid"] = json!("b");
        b["parentUuid"] = json!("a");
        let mut c = user("部署公司主页");
        c["parentUuid"] = json!("a");
        c["uuid"] = json!("c");
        let (_, rows) = parse(ID, &log(&[a, b, c]), None, Utc::now()).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "起草产品手册");
        assert_eq!(rows[1].title, "部署公司主页");
    }

    #[test]
    fn read_native_checklist_and_large_gapped_session_only() {
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("trellis-claude-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        assert!(scan_home(&dir).unwrap().0.is_empty());
        let project = dir.join("projects").join("-demo");
        fs::create_dir_all(&project).unwrap();
        let file = project.join(format!("{ID}.jsonl"));
        let data = log(&[
            user("核对季度采购清单"),
            json!({"type":"assistant","message":{"role":"assistant","content":"x".repeat(4200*KIB)}}),
            user("部署公司主页"),
        ]);
        fs::write(&file, &data).unwrap();
        fs::write(
            project.join("agent-worker.jsonl"),
            log(&[user("起草产品手册")]),
        )
        .unwrap();
        let list = dir.join("tasks").join(ID);
        fs::create_dir_all(&list).unwrap();
        let one = list.join("1.json");
        let save = |status: &str| {
            fs::write(
                &one,
                json!({"id":"1","status":status,"subject":"核对季度采购清单"}).to_string(),
            )
            .unwrap()
        };
        save("in_progress");
        fs::write(
            list.join("2.json"),
            json!({"id":"2","subject":"提交采购报告","status":"pending","blockedBy":["1"]})
                .to_string(),
        )
        .unwrap();
        fs::write(
            list.join("3.json"),
            json!({"id":"3","subject":"检查密码","status":"in_progress"}).to_string(),
        )
        .unwrap();
        fs::write(
            list.join("4.json"),
            json!({"id":"5","subject":"其他会话任务","status":"completed"}).to_string(),
        )
        .unwrap();
        let (sessions, items) = scan_home(&dir).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].messages, None);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].key, "task-1");
        assert_eq!(items[0].status, "doing");
        assert!(items[1].blocked);
        assert_eq!(items[2].title, "部署公司主页");
        assert!(items[2].topic_order > items[0].topic_order);
        save("completed");
        let (_, updates) = scan_home(&dir).unwrap();
        assert_eq!(items[0].key, updates[0].key);
        assert_eq!(updates[0].status, "done");
        assert!(!updates[1].blocked);
        assert_eq!(fs::read(&file).unwrap(), data);
        fs::remove_dir_all(&dir).unwrap();
    }
}
