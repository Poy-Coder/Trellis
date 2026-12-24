//! On-demand, local-only readings. A project selects sources, never decides
//! which turns describe the same work. No title, model output or session
//! state is accepted as a delivery or as a user's approval.
use crate::{
    codex, file_cache, handoff, project_outline as outline,
    records::{field, rows},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, value::RawValue, Value};
use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader, Read},
    path::Path,
};
use trellis_local::storage;

#[path = "project_delivery.rs"]
mod delivery;

const MIB: u64 = 1024 * 1024;
const MAX_WORK: usize = 48;

// Keep at most the currently opened project's filtered display fields on
// the desk worker. Regular status refreshes need no transcript/file read
// until the native sources change. Opening or refreshing explicitly always
// rechecks the files and the independent verification receipts.
#[derive(Default)]
pub(crate) struct Cache {
    signature: Option<u64>,
    rows: HashMap<(String, String), (Value, Value)>,
    opened: Value,
}

impl Cache {
    pub(crate) fn project(&mut self, d: &mut Value, key: &str, explicit: bool) {
        self.apply(d, key, explicit, None);
    }

    pub(crate) fn task(&mut self, d: &mut Value, id: &str, explicit: bool) {
        if let Some((project, agent, session)) = task_scope(d, id) {
            self.apply(d, &project, explicit, Some((id, &agent, &session)));
        } else {
            *self = Self::default();
        }
    }

    fn apply(
        &mut self,
        d: &mut Value,
        key: &str,
        explicit: bool,
        scope: Option<(&str, &str, &str)>,
    ) {
        let mut selected = indexes(d, key);
        if let Some((_, agent, id)) = scope {
            selected
                .retain(|&i| d["sessions"][i]["agent"] == agent && d["sessions"][i]["id"] == id);
        }
        if selected.is_empty() {
            *self = Self::default();
            return;
        }
        let signature = {
            let mut ids = vec![];
            for &i in &selected {
                let s = &d["sessions"][i];
                ids.push((
                    field(s, "agent"),
                    field(s, "id"),
                    field(s, "workspace"),
                    field(s, "updated_at"),
                    field(s, "state"),
                    s["view_outline"]["restricted"] == true,
                    s["view_outline"]["clipped"] == true,
                ));
            }
            let receipts: Vec<_> = rows(&d["sessions"])
                .iter()
                .filter(|s| s["agent"] == "myagents" && eligible(s))
                .map(|s| (field(s, "id"), field(s, "updated_at")))
                .collect();
            file_cache::fingerprint((key, scope, ids, receipts))
        };
        let same = scope.map_or_else(
            || self.opened["id"] == key,
            |(id, ..)| self.opened["task"] == id,
        );
        if !explicit && self.signature == Some(signature) && same {
            for i in selected {
                let s = &mut d["sessions"][i];
                let k = (field(s, "agent").to_owned(), field(s, "id").to_owned());
                if let Some((passages, work)) = self.rows.get(&k) {
                    if !passages.is_null() {
                        s["view_reading"] = passages.clone();
                    }
                    s["view_work"] = work.clone();
                }
            }
            d["view_opened"] = self.opened.clone();
            return;
        }
        *self = Self::default();
        let gaps = load(d, &selected);
        d["view_opened"] = if let Some((id, ..)) = scope {
            json!({"task":id})
        } else {
            json!({"id":key,"missing":gaps})
        };
        self.opened = d["view_opened"].clone();
        self.signature = Some(signature);
        for i in selected {
            let s = &d["sessions"][i];
            if s["view_work"].is_array() {
                self.rows.insert(
                    (field(s, "agent").to_owned(), field(s, "id").to_owned()),
                    (s["view_reading"].clone(), s["view_work"].clone()),
                );
            }
        }
    }
}

#[derive(Clone, Default, Serialize)]
pub(crate) struct Reading {
    pub(crate) outline: outline::Outline,
    work: Vec<Work>,
    partial: bool,
    // The complete outline can outlast the bounded timeline of work items.
    excerpt: bool,
}

#[derive(Clone, Default, Serialize)]
struct Work {
    at: i64,
    request: String,
    exact: bool,
    // Bound to the user's turn only. Never use extra clauses to authorize
    // a task match, especially when one turn contains a numbered list.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    context: Vec<String>,
    reported: i64,
    answer: String,
    pending: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    artifact: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    identity: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    later: Option<delivery::Receipt>,
}

fn any(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| text.contains(word))
}

// Only a complete, literal passage is shown. Never clip off the second
// half of a sentence (often precisely where the qualification is).
fn plain(line: &str) -> bool {
    !line.is_empty() && outline::local_lines(line).contains(&line)
}

fn reported(body: &str) -> (String, String) {
    let mut answer = String::new();
    let mut pending = String::new();
    let mut fenced = false;
    let mut example = false;
    let mut lead = true;
    let mut seen = false;
    for raw in body.lines().take(256) {
        let raw = raw.trim();
        if raw.is_empty() && seen {
            lead = false;
        } else if !raw.is_empty() {
            seen = true;
        }
        if raw.starts_with("\x60\x60\x60") || raw.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced
            || raw.is_empty()
            || raw.starts_with(['>', '|', '“', '「', '"'])
            || trellis_local::privacy::sensitive(raw)
        {
            continue;
        }
        if raw.starts_with('#') {
            lead = false;
            example = any(
                raw,
                &[
                    "示例",
                    "案例",
                    "举例",
                    "参考",
                    "模板",
                    "假设",
                    "原文",
                    "目标效果",
                    "之前的",
                    "回放",
                    "复盘",
                ],
            );
            continue;
        }
        if example {
            continue;
        }
        let line = raw.trim_start_matches("- ").replace("**", "");
        // A retrospective often quotes other agents' completed work. Only
        // the opening paragraph can supply this turn's own delivery. Outside
        // it accept just an explicit outstanding step of that report.
        if !lead
            && (answer.is_empty()
                || ![
                    "现在只剩",
                    "只剩",
                    "还剩",
                    "尚未",
                    "暂未",
                    "仍需",
                    "待上传",
                    "未发布",
                    "未上线",
                    "未交付",
                    "还需要",
                ]
                .iter()
                .any(|v| line.starts_with(v)))
        {
            continue;
        }
        if any(
            &line,
            &[
                "比如",
                "示例",
                "例如",
                "举例",
                "案例",
                "假设",
                "假如",
                "如果",
                "建议",
                "可能",
                "应该",
                "你说",
                "原话",
                "？",
                "?",
                "将会",
                "计划是",
                "哪些",
                "如何",
                "怎么",
                "是否",
                "为什么",
                "我希望",
                "能不能",
                "引用",
                "据称",
                "声称",
                "示范",
                "模板",
            ],
        ) {
            continue;
        }
        for s in line.split_inclusive(['。', '！', '!']).map(str::trim) {
            if !plain(s) || s.chars().count() > 96 {
                continue;
            }
            if any(
                s,
                &[
                    "尚未",
                    "暂未",
                    "还没",
                    "未发布",
                    "未上线",
                    "未交付",
                    "未部署",
                    "未上传",
                    "只剩",
                    "还剩",
                    "仍需",
                    "待上传",
                    "待发布",
                    "待核对",
                    "还需要",
                    "等待验收",
                    "待验收",
                    "没有上传",
                    "没有发布",
                    "没有部署",
                    "卡在",
                    "未完成",
                ],
            ) && !any(
                s,
                &[
                    "未完成事项",
                    "未完成的任务",
                    "没看到",
                    "没有看到",
                    "还没有证据",
                    "不能说明",
                    "未完成状态",
                    "已不再",
                ],
            ) {
                if pending.is_empty() || any(s, &["只剩", "还剩"]) {
                    pending = s.to_owned();
                }
            } else if lead
                && answer.is_empty()
                && any(
                    s,
                    &[
                        "已完成",
                        "已经完成",
                        "已交付",
                        "已正式发布",
                        "已发布",
                        "已上线",
                        "已部署",
                        "已上传",
                        "已导出",
                        "已生成",
                        "已安装",
                        "已修复",
                        "已经加好",
                        "已提交",
                        "已发出",
                        "已核验",
                        "核验通过",
                        "校验通过",
                        "已通过测试",
                        "已整理好",
                        "已做好",
                        "已做完",
                        "已做了",
                    ],
                )
                && !any(
                    s,
                    &[
                        "没有",
                        "无法",
                        "不能",
                        "失败",
                        "并未",
                        "并非",
                        "不代表",
                        "不是",
                        "未能",
                        "未确认",
                        "标记为",
                        "显示为",
                        "判定为",
                        "称已",
                        "说已",
                        "仍未",
                        "并不",
                        "未验证",
                        "待确认",
                        "历史记录",
                        "之前",
                        "过往",
                        "已完成的",
                        "可以识别",
                        "据说",
                        "定义为",
                        "区分",
                        "当作",
                        "看作",
                        "当成",
                        "已完成状态",
                        "已完成」",
                        "已完成”",
                        "回报已",
                        "表示已",
                        "视为",
                        "记为",
                    ],
                )
            {
                answer = s.to_owned();
            }
        }
    }
    (answer, pending)
}

impl Reading {
    pub(crate) fn request(&mut self, at: i64, user: &str) -> Option<usize> {
        self.outline.see_at(user, at);
        if at <= 0
            || user.len() > 8192
            || !trellis_local::privacy::safe_text(user)
            || crate::routines::envelope(user)
            || user.starts_with(['#', '<', '[', '{', '>', '/'])
        {
            return None;
        }
        let mut lines = outline::local_lines(user).into_iter().filter(|s| {
            s.chars().count() >= 6
                && !s.ends_with('…')
                && !s.ends_with("...")
                && !s.starts_with(['“', '「', '"'])
        });
        let line = lines.next()?;
        let context = lines
            .filter(|l| {
                outline::stop(l)
                    || outline::decision(l)
                    || outline::next(l)
                    || any(
                        l,
                        &[
                            "交接", "交付", "保留", "上传", "验收", "提交", "上线", "交给", "构建",
                            "接手", "不要", "不用",
                        ],
                    )
            })
            .take(24)
            .map(str::to_owned)
            .collect();
        if self.work.len() >= MAX_WORK {
            self.work.remove(0);
            self.partial = true;
        }
        self.work.push(Work {
            at,
            request: line.into(),
            exact: line == user.trim(),
            context,
            ..Default::default()
        });
        Some(self.work.len() - 1)
    }

    fn answer(&mut self, index: usize, at: i64, body: &str, workspace: &str) {
        let Some(work) = self.work.get_mut(index) else {
            return;
        };
        if at < work.at
            || body.len() > 65536
            || crate::routines::envelope(body)
            || body.contains("tool_result")
        {
            return;
        }
        // A report can contain isolated configuration warnings and links.
        // Parse intact, screened lines, never return any surrounding prose.
        let (answer, pending) = reported(body);
        if answer.is_empty() && pending.is_empty() {
            return;
        }
        work.reported = at;
        work.answer = answer;
        work.pending = pending;
        if let Some((identity, artifact)) = delivery::reference(body, workspace) {
            work.identity = identity;
            work.artifact = artifact;
        }
    }

    pub(crate) fn finish(mut self) -> Self {
        if self.outline.hidden() {
            self.work.clear();
        }
        for w in &mut self.work {
            // Choose the supporting lines only after identifying the
            // delivery. A subsequent housekeeping instruction must not
            // displace the scope of a build or its handoff.
            if w.identity.starts_with("build/") {
                w.context.retain(|line| delivery::site_request(line));
            }
            let excess = w.context.len().saturating_sub(2);
            w.context.drain(..excess);
        }
        self
    }
}

#[derive(Deserialize)]
struct Row<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    timestamp: Option<&'a str>,
    #[serde(alias = "threadId")]
    thread_id: Option<&'a str>,
    #[serde(borrow)]
    payload: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct Event<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(alias = "threadId")]
    thread_id: Option<&'a str>,
    turn_id: Option<&'a str>,
    role: Option<&'a str>,
    #[serde(borrow)]
    item: Option<&'a RawValue>,
    message: Option<&'a RawValue>,
    last_agent_message: Option<&'a RawValue>,
}

fn prompt(event: &Event<'_>, id: &str) -> Option<String> {
    if event.role.is_some_and(|s| s != "user") {
        return None;
    }
    if event.kind == "user_message" && event.item.is_none() {
        return serde_json::from_str(event.message?.get()).ok();
    }
    if event.kind != "item_completed" || event.message.is_some() {
        return None;
    }
    let item: Value = serde_json::from_str(event.item?.get()).ok()?;
    let [part] = rows(&item["content"]) else {
        return None;
    };
    if item["type"] != "UserMessage"
        || !matches!(field(part, "type"), "text" | "Text")
        || [&item, part].iter().any(|v| {
            v.get("role").is_some_and(|r| r != "user")
                || ["thread_id", "threadId"]
                    .iter()
                    .any(|k| v.get(*k).is_some_and(|t| t != id))
        })
    {
        return None;
    }
    Some(part["text"].as_str()?.to_owned())
}

fn millis(s: Option<&str>) -> i64 {
    s.and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map_or(0, |at| at.timestamp_millis())
}

/// Rollouts can be large, mostly tool output. Never retain a whole rollout
/// or treat a suffix of an oversized line as a second event.
fn stream(reader: impl Read, mut visit: impl FnMut(&[u8]) -> Option<()>) -> Option<()> {
    let mut reader = BufReader::with_capacity(64 * 1024, reader);
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = reader
            .by_ref()
            .take(8 * MIB)
            .read_until(b'\n', &mut line)
            .ok()?;
        if n == 0 {
            return Some(());
        }
        if line.last() != Some(&b'\n') {
            return None;
        }
        visit(&line)?;
    }
}

fn codex_read(reader: impl Read, id: &str, workspace: &str) -> Option<Reading> {
    let mut result = Reading::default();
    let mut turn = String::new();
    let mut start: Option<usize> = None;
    let mut header = false;
    stream(reader, |line| {
        let row: Row = storage::decode_json(line).ok()?;
        if row.thread_id.is_some_and(|s| s != id) {
            return None;
        }
        if row.kind == "session_meta" {
            let meta: Value = serde_json::from_str(row.payload?.get()).ok()?;
            if meta["id"] != id || header {
                return None;
            }
            header = true;
        }
        if row.kind != "event_msg" {
            return Some(());
        }
        if !header {
            return None;
        }
        let event: Event = serde_json::from_str(row.payload?.get()).ok()?;
        if event.thread_id.is_some_and(|s| s != id) {
            return Some(());
        }
        let at = millis(row.timestamp);
        let key = event.turn_id.unwrap_or_default();
        match event.kind {
            "task_started" | "turn_aborted" => {
                start = None;
                turn.clear();
                turn.push_str(key);
            }
            "item_completed" | "user_message" => {
                if event.kind == "item_completed" {
                    #[derive(Deserialize)]
                    struct Kind<'a> {
                        #[serde(rename = "type")]
                        kind: &'a str,
                    }
                    let ty: Kind = serde_json::from_str(event.item?.get()).ok()?;
                    if ty.kind != "UserMessage" {
                        return Some(());
                    }
                }
                if !key.is_empty() && key != turn {
                    start = None;
                    turn.clear();
                    turn.push_str(key);
                }
                let Some(body) = prompt(&event, id) else {
                    start = None;
                    return Some(());
                };
                // Steering is part of this turn. Preserve the original ask;
                // all later restrictions still reach the local outline.
                if let Some(index) = start {
                    let item = &mut result.work[index];
                    if body.trim() != item.request {
                        item.exact = false;
                        for line in outline::local_lines(&body) {
                            if (outline::stop(line)
                                || outline::decision(line)
                                || delivery::site_request(line))
                                && !item.context.iter().any(|x| x == line)
                            {
                                if item.context.len() == 24 {
                                    item.context.remove(0);
                                }
                                item.context.push(line.into());
                            }
                        }
                    }
                    result.outline.see_at(&body, at);
                } else {
                    start = result.request(at, body.trim());
                }
            }
            "task_complete" => {
                if let Some(i) = start.take().filter(|_| {
                    !turn.is_empty() && turn == key && event.role.is_none_or(|s| s == "assistant")
                }) {
                    if let Some(s) = event
                        .last_agent_message
                        .and_then(|s| serde_json::from_str::<String>(s.get()).ok())
                    {
                        result.answer(i, at, &s, workspace);
                    }
                }
                turn.clear();
            }
            _ => {}
        }
        Some(())
    })?;
    header.then(|| result.finish())
}

fn codex_paths(wanted: &HashSet<(&str, &str)>) -> Option<HashMap<String, std::path::PathBuf>> {
    let home = codex::codex_home().ok()?;
    let root = home.join("sessions");
    if !storage::directory(&root).ok()? {
        return None;
    }
    let db = codex::database(&home, "state_").ok()??;
    let mut paths = HashMap::new();
    for (session, value) in codex::from_db(&db).ok()? {
        if wanted.contains(&(session.id.as_str(), session.workspace.as_str()))
            && !session.hints.child
            && !session.hints.forwarded
            && session.hints.routine.is_none()
        {
            if let Some(path) = codex::rollout_path(&root, &value, &session.id) {
                paths.insert(session.id, path.to_path_buf());
            }
        }
    }
    Some(paths)
}

fn rollout(path: &Path, id: &str, workspace: &str, left: &mut u64) -> Option<Reading> {
    if !storage::directory(path.parent()?).ok()? {
        return None;
    }
    // One bounded retry for an append during the read. Never publish a
    // partial pass. If a writer stays busy keep the ordinary projection.
    for _ in 0..2 {
        let before = file_cache::stamp(path)?;
        let size = path.symlink_metadata().ok()?.len();
        if size == 0 || size > (160 * MIB).min(*left) {
            return None;
        }
        *left -= size;
        let result = file_cache::read(path, "project-turns", (id, workspace), || {
            let file = storage::open_regular(path).ok()?;
            codex_read(file.take(size), id, workspace)
        });
        if file_cache::stamp(path) == Some(before) {
            return result;
        }
    }
    None
}

// Existing readers enforce desktop-only MyAgents access and native branch
// and removal rules. A missing timestamp or omitted prompt breaks a pair.
fn excerpts(
    agent: &str,
    id: &str,
    index: Option<&handoff::MyAgentIndex>,
    workspace: &str,
) -> Reading {
    let (lines, _) = handoff::review_lines(agent, id, index);
    let mut result = Reading {
        partial: true,
        excerpt: true,
        ..Default::default()
    };
    let mut start = None;
    let mut last = 0;
    let mut reply = String::new();
    for (user, text, time) in lines {
        let at = millis(time.as_deref());
        if user {
            if let Some(i) = start.take() {
                result.answer(i, last, &reply, workspace);
            }
            reply.clear();
            start = result.request(at, &text);
        } else if at > 0 && start.is_some() && reply.len() + text.len() < 65536 {
            reply.push_str(&text);
            reply.push('\n');
            last = at;
        }
    }
    if let Some(i) = start {
        result.answer(i, last, &reply, workspace);
    }
    result.finish()
}

pub(crate) fn eligible(s: &Value) -> bool {
    s["child"] != true
        && s["forwarded"] != true
        && field(s, "routine").is_empty()
        && !crate::records::is_task_reference(s)
        && !field(s, "id").is_empty()
}

fn indexes(d: &Value, key: &str) -> Vec<usize> {
    let Some(project) = rows(&d["project_views"])
        .iter()
        .find(|p| p["id"] == key && p["kind"] != "unassigned")
    else {
        return vec![];
    };
    let mut seen = HashSet::new();
    let mut duplicate = HashSet::new();
    for s in rows(&d["sessions"]) {
        let k = (field(s, "agent"), field(s, "id"));
        if !seen.insert(k) {
            duplicate.insert(k);
        }
    }
    let mut result: Vec<_> = rows(&project["sessions"])
        .iter()
        .filter_map(|n| {
            let i = usize::try_from(n.as_u64()?).ok()?;
            let s = rows(&d["sessions"]).get(i)?;
            (s["view_project"] == key
                && s["view_issue"].is_null()
                && eligible(s)
                && !duplicate.contains(&(field(s, "agent"), field(s, "id")))
                && s["project_evidence"]["trace"]["blocked"] != true)
                .then_some(i)
        })
        .collect();
    result
        .sort_by_key(|&i| std::cmp::Reverse(crate::follow::stamp(&d["sessions"][i]["updated_at"])));
    result
}

pub(crate) fn available(d: &Value, key: &str) -> bool {
    !key.is_empty()
        && indexes(d, key).into_iter().any(|i| {
            let s = &d["sessions"][i];
            match field(s, "agent") {
                "dsh" => s["view_outline"]["clipped"] == true,
                "codex" | "myagents" | "claude-code" | "workbuddy" => true,
                _ => false,
            }
        })
}

/// Driver and explicit links must resolve to one native source. A title
/// match alone never selects a conversation.
pub(crate) fn task_source<'a>(d: &'a Value, task: &Value, project: &str) -> Option<&'a Value> {
    let hub = task["id"].is_string();
    let agent = field(task, if hub { "driver_agent" } else { "agent" });
    let session = field(task, if hub { "session_ref" } else { "session" });
    let mut target = (!agent.is_empty() && !session.is_empty()).then_some((agent, session));
    if hub {
        for link in rows(&d["local"]["links"])
            .iter()
            .filter(|l| l["task"] == task["id"])
        {
            let pair = (field(link, "agent"), field(link, "session"));
            if target.is_some_and(|p| p != pair) {
                return None;
            }
            target = Some(pair);
        }
    }
    let (agent, session) = target?;
    let mut found = rows(&d["sessions"])
        .iter()
        .filter(|s| s["agent"] == agent && s["id"] == session);
    let s = found.next()?;
    (found.next().is_none()
        && !agent.is_empty()
        && !project.is_empty()
        && task["view_issue"].is_null()
        && s["view_project"] == project
        && s["view_issue"].is_null()
        && s["project_evidence"]["trace"]["blocked"] != true
        && eligible(s))
    .then_some(s)
}

fn task_scope(d: &Value, id: &str) -> Option<(String, String, String)> {
    let mut tasks = rows(&d["hub"]["tasks"])
        .iter()
        .chain(rows(&d["extracted"]))
        .filter(|t| {
            if t["id"].is_string() {
                t["id"] == id
            } else {
                crate::identity::auto_id(t) == id
            }
        });
    let t = tasks.next()?;
    if tasks.next().is_some() || !t["view_issue"].is_null() || !d["local"]["flags"][id].is_null() {
        return None;
    }
    let key = field(t, "view_project").to_owned();
    let s = task_source(d, t, &key)?;
    let agent = field(s, "agent").to_owned();
    let session = field(s, "id").to_owned();
    Some((key, agent, session))
}

/// Only on the desktop worker, after grouping and optional model review.
fn load(d: &mut Value, selected: &[usize]) -> usize {
    let sessions = rows(&d["sessions"]);
    let wanted = selected
        .iter()
        .filter(|&&i| sessions[i]["agent"] == "codex")
        .map(|&i| (field(&sessions[i], "id"), field(&sessions[i], "workspace")))
        .collect();
    let mut readings = HashMap::new();
    let mut paths = None;
    let mut index = None;
    let mut quota = 512 * MIB;
    let mut remaining = 24;
    let mut dsh = HashMap::new();
    let mut gaps = 0;
    for &i in selected {
        let s = &sessions[i];
        let agent = field(s, "agent");
        let id = field(s, "id");
        let workspace = field(s, "workspace");
        let answer = match agent {
            "dsh" if s["view_outline"]["clipped"] == true => {
                if dsh.len() < 128 {
                    dsh.insert(
                        id.to_owned(),
                        (workspace.to_owned(), field(s, "updated_at").to_owned()),
                    );
                } else {
                    gaps += 1;
                }
                continue;
            }
            "codex" => paths
                .get_or_insert_with(|| codex_paths(&wanted).unwrap_or_default())
                .get(id)
                .and_then(|p| rollout(p, id, workspace, &mut quota)),
            "myagents" | "claude-code" | "workbuddy" if remaining > 0 => {
                let access = if agent == "myagents" {
                    index
                        .get_or_insert_with(handoff::MyAgentIndex::load)
                        .as_ref()
                } else {
                    None
                };
                if agent == "myagents"
                    && !access.is_some_and(|index| index.access(id) == handoff::Access::Desktop)
                {
                    continue;
                }
                remaining -= 1;
                Some(excerpts(agent, id, access, workspace))
            }
            _ => continue,
        };
        if let Some(reading) = answer {
            readings.insert(i, reading);
        } else {
            gaps += 1;
        }
    }
    let mut recovered = crate::dsh_evidence::Budget::default().passages(&dsh);
    gaps += dsh.len() - recovered.len();
    for &i in selected {
        let s = &sessions[i];
        if s["agent"] == "dsh" {
            if let Some(reading) = recovered.remove(field(s, "id")) {
                readings.insert(i, reading);
            }
        }
    }
    delivery::link(sessions, &mut readings);
    for (i, reading) in readings {
        let s = &mut d["sessions"][i];
        if (!reading.excerpt && !reading.outline.empty()) || reading.outline.hidden() {
            // A fresh projection replaces earlier glimpses only in this
            // local reading. Do not copy new raw lines into view_outline.
            s["view_reading"] = json!({"story":reading.outline.story, "hold":reading.outline.hold,
                "restricted":reading.outline.restricted, "complete":!reading.partial});
        }
        s["view_work"] = json!(reading.work);
    }
    gaps
}

#[cfg(test)]
mod tests {
    use super::*;
    fn log(events: Vec<Value>) -> Vec<u8> {
        let mut lines = format!("{}\n", json!({"type":"session_meta","payload":{"id":"s"}}));
        for (i, event) in events.into_iter().enumerate() {
            lines.push_str(&format!("{}\n",json!({"type":"event_msg","timestamp":format!("2026-01-01T14:00:{i:02}Z"),"payload":event})));
        }
        lines.into_bytes()
    }
    fn request(id: &str, s: &str) -> Value {
        json!({"type":"item_completed","turn_id":id,"thread_id":"s","item":{"type":"UserMessage","content":[{"type":"Text","text":s}]}})
    }
    fn done(id: &str, s: &str) -> Value {
        json!({"type":"task_complete","turn_id":id,"last_agent_message":s})
    }
    #[test]
    fn turns_are_independent_and_steering_cannot_replace_the_initial_request() {
        let events = log(vec![
            request("a", "请整理三季度预算表"),
            request("a", "先别发给客户，保留原币种"),
            json!({"type":"item_completed","turn_id":"a","item":{"type":"AgentMessage","phase":"commentary","content":[{"type":"Text","text":"已发送草稿"}]}}),
            done("a", "三季度预算表已生成。尚未发给客户。"),
            request("b", "接下来制作园艺展览海报"),
            done("b", "海报已交付。"),
            request("c", "把原方案按月份归档"),
            done("wrong", "已经完成归档。"),
            json!({"type":"item_completed","thread_id":"foreign","turn_id":"x","item":{"type":"UserMessage","content":[{"type":"Text","text":"外部内容不应出现"}]}}),
        ]);
        let result = codex_read(&events[..], "s", "").unwrap();
        assert_eq!(result.work.len(), 3);
        assert_eq!(result.work[0].request, "请整理三季度预算表");
        assert!(!result.work[0].exact);
        assert_eq!(result.work[0].context, ["先别发给客户，保留原币种"]);
        assert_eq!(result.work[0].answer, "三季度预算表已生成。");
        assert_eq!(result.work[0].pending, "尚未发给客户。");
        assert_eq!(result.work[1].answer, "海报已交付。");
        assert!(result.work[1].pending.is_empty() && result.work[2].answer.is_empty());
        assert!(result.outline.hold);
        assert!(codex_read(&events[..events.len() - 4], "s", "").is_none());
        assert!(codex_read(&events[..], "wrong", "").is_none());
    }
    #[test]
    fn receipt_retains_the_actual_scope_instead_of_unrelated_cleanup() {
        let events = log(vec![
            request("a", "请按以下分工完成这几件事：\n1. 更新官网并进行测试。\n2. 官网在本机构建即可，不要传服务器。\n3. 官网构建好之后停，交给同事上线。\n4. 清理临时文件，保留官网构建目录。\n中途不用问我。"),
            done("a","已完成网站构建。只剩同事上传官网。\nD:/Work/Orchid/out/site/v2.3.4-abcdef123456/public"),
        ]);
        let r = codex_read(&events[..], "s", "D:/Work/Orchid").unwrap();
        let w = &r.work[0];
        assert_eq!(w.context.len(), 2);
        assert!(w.context[0].contains("不要传服务器"));
        assert!(w.context[1].contains("交给同事上线"));
        assert!(!w.exact);
    }
    #[test]
    fn two_session_headers_are_never_joined() {
        for id in ["s", "another"] {
            let mut data = log(vec![request("a", "请制作春季预算清单")]);
            let extra = json!({"type":"session_meta","payload":{"id":id}});
            data.extend_from_slice(format!("{extra}\n").as_bytes());
            assert!(codex_read(&data[..], "s", "").is_none());
        }
    }
    #[test]
    fn no_quoted_report_private_request_or_retrospective_becomes_delivery() {
        for body in [
            "举例：已经完成上传。",
            "如果已完成复核，就可以发布。",
            "这些是上周的记录。\n\n## 典型案例\n已完成核对。尚未发布。",
            "确认哪些工作已经完成、哪些约定仍有效。",
            "不能说已经完成。",
            "> 已交付最终版本。",
            "\x60\x60\x60\n已上传完成。\n\x60\x60\x60",
            "交付已完成，token: 示例",
        ] {
            assert_eq!(reported(body), (String::new(), String::new()), "{body}");
        }
        let mut events = log(vec![
            request("a", "整理并校验海报目录"),
            done(
                "a",
                "海报已交付。\n\n密钥仅在本机保存。\n\n**尚未对外发布。**",
            ),
        ]);
        let x = codex_read(&events[..], "s", "").unwrap();
        assert_eq!(x.work[0].pending, "尚未对外发布。");
        assert!(!json!(x).to_string().contains("密钥"));
        events = log(vec![
            request("a", "这是保密任务，不要外传"),
            request("b", "整理并校验海报目录"),
            done("b", "海报已交付。"),
        ]);
        let x = codex_read(&events[..], "s", "").unwrap();
        assert!(x.work.is_empty() && x.outline.story.is_empty());
    }
    #[test]
    fn reading_only_includes_unique_primary_native_sessions() {
        let d = json!({"project_views":[{"id":"p","sessions":[0,1,2,3,4,5,6,7,8]}],
        "sessions":[
            {"id":"s","agent":"codex","view_project":"p"},
            {"id":"s","agent":"dsh","view_project":"other"},
            {"id":"b","agent":"codex","child":true,"view_project":"p"},
            {"id":"c","agent":"codex","view_issue":"conflict","view_project":"p"},
            {"id":"d","agent":"codex","routine":"cron","view_project":"p"},
            {"id":"e","agent":"codex","forwarded":true,"view_project":"p"},
            {"id":"f","agent":"codex","view_project":"p"},
            {"id":"f","agent":"codex","view_project":"p"}
        ]});
        assert_eq!(indexes(&d, "p"), vec![0]);
        assert!(!available(&d, "missing"));
    }
}
