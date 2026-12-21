//! Claude Code project transcripts and the independent Claude Desktop Code
//! session index. Client paths and titles never supply new search roots.
#[path = "claude_desktop.rs"]
mod desktop;
#[path = "claude_origin.rs"]
pub(crate) mod origin;

use crate::{
    extract::{public_message, request_label as label, request_titles, safe_text},
    myagents::regular_path,
    transcripts::{self, sample},
    Extracted, Session,
};
use anyhow::{Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{de::IgnoredAny, Deserialize};
use serde_json::value::RawValue;
use std::{collections::HashSet, fs, path::Path};

const AGENT: &str = "claude-code";
const KIB: usize = 1024;
pub fn scan() -> Result<(Vec<Session>, Vec<Extracted>)> {
    scan_excluding_sdk(&mut HashSet::new())
}

pub(crate) fn scan_excluding_sdk(
    excluded: &mut HashSet<String>,
) -> Result<(Vec<Session>, Vec<Extracted>)> {
    let roots = crate::client_dirs::claude_roots()?;
    let metadata = desktop::read(roots.index.as_deref());
    let bodies = roots
        .projects_home
        .as_deref()
        .map(|home| {
            let index = origin::Index::new(metadata.as_deref().unwrap_or_default());
            scan_home(home, &index, excluded)
        })
        .transpose();
    // If one store is missing or not readable, keep valid rows from the other.
    let (mut sessions, tasks) = match bodies {
        Ok(pair) => pair.unwrap_or_default(),
        Err(_) if metadata.as_ref().is_ok_and(|r| !r.is_empty()) => Default::default(),
        Err(e) => return Err(e),
    };
    let records = match metadata {
        Ok(records) => records,
        Err(_) if !sessions.is_empty() => Vec::new(),
        Err(e) => return Err(e),
    };
    let mut seen: HashSet<_> = sessions.iter().map(|s| s.id.to_ascii_lowercase()).collect();
    for row in records {
        if seen.insert(row.session.id.to_ascii_lowercase()) {
            sessions.push(row.session);
        }
    }
    sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok((sessions, tasks))
}

pub fn desktop_id(id: &str) -> Option<String> {
    let root = crate::client_dirs::claude_roots().ok()?.index?;
    desktop::read(Some(&root))
        .ok()?
        .into_iter()
        .find(|e| e.session.id.eq_ignore_ascii_case(id))
        .map(|e| e.local_id)
}

fn scan_home(
    home: &Path,
    index: &origin::Index,
    excluded: &mut HashSet<String>,
) -> Result<(Vec<Session>, Vec<Extracted>)> {
    let files = index.files(home, 128, excluded).context(
        "无法读取 Claude Code 目录。请将 CLAUDE_CONFIG_DIR 指向本机实际目录，避开软链接或目录联接",
    )?;
    let found = !files.is_empty();
    let mut sessions = vec![];
    let mut rows = vec![];
    let mut seen = HashSet::new();
    let tasks = home.join("tasks");
    let mut budget = if regular_path(&tasks, true) {
        4 * 1024 * KIB
    } else {
        0
    };
    for (rank, (at, id, path)) in files.into_iter().enumerate() {
        if seen.contains(&id) {
            continue;
        }
        let limit = transcripts::window(rank);
        let policy = index.policy(&id);
        let Some((session, requests)) = crate::file_cache::timed(
            &path,
            "claude-session",
            (limit, policy),
            || {
                let (data, gap) = sample(&path, limit).ok()?;
                parse_with_review(&id, &data, gap, at.into(), policy, None)
            },
            |pair| crate::file_cache::session_lifetime(&pair.0),
        ) else {
            continue;
        };
        seen.insert(id);
        // Per-ID checklist files have no entrypoint. Do not borrow them
        // from MyAgents when a native client later resumes that same log.
        let mut list = if policy.is_shared(Some(&session.workspace)) {
            vec![]
        } else {
            transcripts::read_tasks(&tasks, &session.id, &mut budget, AGENT, "Claude Code 任务")
        };
        transcripts::merge_requests(&mut list, requests);
        sessions.push(session);
        rows.extend(list);
    }
    if found && sessions.is_empty() {
        anyhow::bail!("找到了 Claude Code 记录，未读到可显示的请求，请核对目录和权限");
    }
    Ok((sessions, rows))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    uuid: Option<&'a str>,
    parent_uuid: Option<&'a str>,
    session_id: Option<&'a str>,
    entrypoint: Option<&'a str>,
    is_sidechain: Option<bool>,
    team_name: Option<IgnoredAny>,
    is_meta: Option<bool>,
    is_compact_summary: Option<bool>,
    #[serde(rename = "isApiErrorMessage", alias = "isAPIErrorMessage")]
    api_error: Option<bool>,
    tool_use_result: Option<IgnoredAny>,
    cwd: Option<String>,
    #[serde(default, deserialize_with = "crate::source_time::optional")]
    timestamp: Option<DateTime<Utc>>,
    custom_title: Option<String>,
    ai_title: Option<String>,
    summary: Option<String>,
    message: Option<Message<'a>>,
}

impl Record<'_> {
    fn main_thread(&self, id: &str) -> bool {
        self.session_id
            .is_none_or(|sid| sid.eq_ignore_ascii_case(id))
            && self.is_sidechain != Some(true)
            && self.team_name.is_none()
    }
}

#[derive(Deserialize)]
struct Message<'a> {
    role: Option<&'a str>,
    stop_reason: Option<&'a str>,
    #[serde(borrow)]
    content: Option<&'a RawValue>,
}

fn user_text(
    raw: &RawValue,
    scope: Option<(&mut crate::sources::SessionHints, i64)>,
) -> Option<String> {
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
    if text.len() > 4096 {
        return None;
    }
    let wrapper = [
        "<command-",
        "<local-command-",
        "<teammate-message",
        "<task-notification",
        "This session is being continued from a previous conversation",
    ]
    .iter()
    .any(|marker| text.contains(marker));
    // A directory may be valid for local grouping even though the public
    // message filter below deliberately keeps it out of the title and review.
    if let Some((scope, at)) = scope.filter(|_| !wrapper) {
        scope.scope.observe(&text);
        scope.outline.see_at(&text, at);
    }
    let public = public_message(&text);
    if !public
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
    (public && !wrapper).then_some(text)
}

fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

#[cfg(test)]
fn parse(
    id: &str,
    data: &[u8],
    gap: Option<usize>,
    modified: DateTime<Utc>,
) -> Option<(Session, Vec<Extracted>)> {
    parse_with_review(id, data, gap, modified, origin::Policy::default(), None)
}

pub(crate) fn review_lines(id: &str) -> Vec<crate::handoff::ReviewLine> {
    let mut lines = vec![];
    if uuid::Uuid::try_parse(id).is_err() {
        return lines;
    }
    let Ok(Some(home)) = crate::client_dirs::claude_roots().map(|r| r.projects_home) else {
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
            let index = origin::Index::for_home(&home);
            parse_with_review(
                id,
                &data,
                gap,
                Utc::now(),
                index.policy(id),
                Some(&mut lines),
            );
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
    policy: origin::Policy<'_>,
    mut review: Option<&mut Vec<crate::handoff::ReviewLine>>,
) -> Option<(Session, Vec<Extracted>)> {
    let mut custom = None;
    let mut generated = None;
    let mut summary = None;
    let mut first = None;
    let mut generic = false;
    let mut workspace = String::new();
    let mut messages = 0;
    let mut hints = crate::sources::SessionHints::default();
    let mut requests: Vec<Extracted> = Vec::new();
    let mut state = ("unknown", "本地会话记录");
    let now = Utc::now();
    let split = gap.unwrap_or_default();
    for bytes in [&data[..split], &data[split..]] {
        if gap.is_some() {
            if let Some(rows) = review.as_mut() {
                rows.push((true, String::new(), None));
            }
        }
        let mut records = vec![];
        for line in bytes.split(|b| *b == b'\n') {
            let Ok(r) = trellis_local::storage::decode_json::<Record>(line) else {
                continue;
            };
            if !r.main_thread(id) || !policy.allows(r.entrypoint, r.cwd.as_deref()) {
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
            if m.role.is_some_and(|role| r.kind != role) {
                continue;
            }
            let event_time = r.timestamp;
            let at = event_time.unwrap_or(modified);
            if at > now + chrono::Duration::seconds(30) {
                continue;
            }
            match r.kind {
                "user" => {
                    let scope = (review.is_none() && r.api_error != Some(true))
                        .then_some((&mut hints, event_time.map_or(0, |t| t.timestamp_millis())));
                    let Some(text) = m.content.and_then(|raw| user_text(raw, scope)) else {
                        if let Some(rows) = review.as_mut() {
                            rows.push((true, String::new(), None));
                        }
                        continue;
                    };
                    if text.is_empty() {
                        generic = true;
                    }
                    if let Some(rows) = review.as_mut() {
                        rows.push((true, text.clone(), event_time.map(stamp)));
                    }
                    if first.is_none() {
                        first = label(&text);
                    }
                    state = ("unknown", "已读取用户请求");
                    for title in request_titles(&text) {
                        transcripts::push_request(
                            &mut requests,
                            AGENT,
                            id,
                            title,
                            stamp(at),
                            messages + 1,
                        );
                    }
                }
                "assistant" => {
                    if let Some(rows) = review.as_mut() {
                        if r.api_error != Some(true)
                            && matches!(m.stop_reason, Some("end_turn" | "stop_sequence"))
                        {
                            if let Some(text) = m.content.and_then(|raw| user_text(raw, None)) {
                                rows.push((false, text, event_time.map(stamp)));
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
    if review.is_none() && gap.is_none() {
        hints.project_evidence = crate::sdk_evidence::native(id, data, &workspace);
    }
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
            hints,
        },
        requests,
    ))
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
    fn a_dated_stop_is_evidence_and_does_not_become_an_extra_task() {
        let mut u = user("搁置：核对年度预算");
        u["timestamp"] = json!("2026-02-18T10:00:00+08:00");
        let mut review = vec![];
        let (_, tasks) = parse_with_review(
            ID,
            &log(&[user("请核对年度预算"), u]),
            None,
            Utc::now(),
            origin::Policy::default(),
            Some(&mut review),
        )
        .unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(
            review[1],
            (
                true,
                "搁置：核对年度预算".into(),
                Some("2026-02-18T02:00:00.000Z".into())
            )
        );
    }

    #[test]
    fn sdk_rows_require_an_owner_and_do_not_leak_between_clients() {
        let mut sdk = user("检查后台任务的执行日志");
        sdk["entrypoint"] = json!("sdk-ts");
        sdk["uuid"] = json!("sdk");
        let mut native = user("请整理季度工作简报");
        native["entrypoint"] = json!("claude-desktop");
        native["parentUuid"] = json!("sdk");
        native["uuid"] = json!("own");
        let data = log(&[sdk.clone(), native.clone()]);
        let mut lines = vec![];
        let (s, tasks) = parse_with_review(
            ID,
            &data,
            None,
            Utc::now(),
            origin::Policy::default(),
            Some(&mut lines),
        )
        .unwrap();
        assert_eq!(s.title, "请整理季度工作简报");
        assert_eq!(s.messages, Some(1));
        assert_eq!(lines, vec![(true, s.title.clone(), None)]);
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].title, s.title);
        for entry in ["sdk-ts", "sdk-py", "sdk", "myagents"] {
            sdk["entrypoint"] = json!(entry);
            assert!(parse(ID, &log(&[sdk.clone()]), None, Utc::now()).is_none());
        }
        for entry in ["cli", "sdk-cli", "claude-desktop", "claude-vscode"] {
            native["entrypoint"] = json!(entry);
            assert!(parse(ID, &log(&[native.clone()]), None, Utc::now()).is_some());
        }
    }

    #[test]
    fn newer_sdk_copies_do_not_hide_an_older_cli_request() -> Result<()> {
        let dir = std::env::temp_dir()
            .canonicalize()?
            .join(format!("trellis-origins-{}", uuid::Uuid::new_v4()));
        let project = dir.join("projects/-example");
        fs::create_dir_all(&project)?;
        let write = |n: u128, entry: &str| -> Result<()> {
            let id = uuid::Uuid::from_u128(n).to_string();
            let file = project.join(format!("{id}.jsonl"));
            let mut value = user("核对季度采购清单");
            value["sessionId"] = json!(id);
            value["entrypoint"] = json!(entry);
            fs::write(&file, log(&[value]))?;
            fs::File::options().write(true).open(&file)?.set_modified(
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + n as u64),
            )?;
            Ok(())
        };
        let index = origin::Index::default();
        for i in 2..=132 {
            write(i, "sdk-ts")?;
        }
        assert!(scan_home(&dir, &index, &mut HashSet::new())?.0.is_empty());
        write(1, "cli")?;
        let (sessions, tasks) = scan_home(&dir, &index, &mut HashSet::new())?;
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, uuid::Uuid::from_u128(1).to_string());
        assert_eq!(tasks.len(), 1);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn project_scope_keeps_later_user_text_and_skips_rewound_or_tool_turns() {
        let mut a = user("核对交付清单");
        a["uuid"] = json!("a");
        let mut b = user("项目目录：D:/Clients/Other");
        b["uuid"] = json!("b");
        b["parentUuid"] = json!("a");
        let mut c = user(r"项目目录：D:\Clients\Lily");
        c["uuid"] = json!("c");
        c["parentUuid"] = json!("a");
        let other = "项目目录：D:/Clients/Other";
        let (s, _) = parse(ID, &log(&[
            a,b,c,
            json!({"type":"assistant","message":{"role":"assistant","content":other}}),
            json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result"},{"type":"text","text":other}]}}),
        ]), None, Utc::now()).unwrap();
        assert_eq!(
            s.hints.scope,
            crate::project_scope::Scope::Directory(crate::identity::hint(&[
                "folder",
                "d:/clients/lily"
            ]))
        );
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
        assert!(
            scan_home(&dir, &origin::Index::default(), &mut HashSet::new())
                .unwrap()
                .0
                .is_empty()
        );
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
        let (sessions, items) =
            scan_home(&dir, &origin::Index::default(), &mut HashSet::new()).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].messages, None);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].key, "task-1");
        assert_eq!(items[0].status, "doing");
        assert!(items[1].blocked);
        assert_eq!(items[2].title, "部署公司主页");
        assert!(items[2].topic_order > items[0].topic_order);
        save("completed");
        let (_, updates) = scan_home(&dir, &origin::Index::default(), &mut HashSet::new()).unwrap();
        assert_eq!(items[0].key, updates[0].key);
        assert_eq!(updates[0].status, "done");
        assert!(!updates[1].blocked);
        assert_eq!(fs::read(&file).unwrap(), data);
        fs::remove_dir_all(&dir).unwrap();
    }
}
