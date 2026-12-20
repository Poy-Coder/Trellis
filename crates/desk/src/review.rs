//! Local incremental evidence. Never write to a client workspace, and never
//! treat a turn ending or a file timestamp as a completion receipt.
use crate::records::{field, rows};
use crate::{artifacts, handoff, identity, App};
use anyhow::{ensure, Result};
use chrono::{DateTime, Local, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    time::Duration,
};
use trellis_local::storage;

#[path = "review_index.rs"]
mod archive;
use archive::store;
#[derive(Default)]
pub(crate) struct View {
    pub summary: Value,
    schedule: Option<mpsc::Sender<u64>>,
    roots: BTreeMap<String, String>,
}
#[path = "release_evidence.rs"]
mod delivery;
pub(crate) const DEFAULT_INTERVAL: u64 = 120;
pub(crate) const POLICIES: [(u64, &str); 4] = [
    (DEFAULT_INTERVAL, "每 2 分钟"),
    (600, "每 10 分钟"),
    (1800, "每 30 分钟"),
    (0, "已暂停"),
];
pub(crate) fn valid_interval(sec: u64) -> bool {
    POLICIES.iter().any(|(s, _)| *s == sec)
}

// Transcripts also mention running services, databases and virtual disks.
// Changes to these files are routine activity, never project deliveries.
fn reviewable(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|v| v.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "pdf"
                    | "doc"
                    | "docx"
                    | "xls"
                    | "xlsx"
                    | "ppt"
                    | "pptx"
                    | "csv"
                    | "md"
                    | "html"
                    | "htm"
                    | "txt"
                    | "mp4"
                    | "mov"
                    | "webm"
                    | "mp3"
                    | "wav"
                    | "png"
                    | "jpeg"
                    | "jpg"
                    | "svg"
                    | "webp"
                    | "gif"
                    | "zip"
                    | "7z"
                    | "rar"
                    | "prg"
                    | "iq"
                    | "apk"
                    | "msi"
                    | "exe"
                    | "jar"
                    | "dmg"
                    | "py"
                    | "js"
                    | "ts"
                    | "vue"
                    | "jsx"
                    | "tsx"
                    | "css"
                    | "rs"
                    | "ps1"
                    | "mjs"
            )
        })
}

#[derive(Default, Serialize, Deserialize)]
struct Checkpoint {
    last: String,
    sweep: String,
    #[serde(default)]
    changed: usize,
    sources: BTreeMap<String, Cursor>,
    files: BTreeMap<String, String>,
    events: Vec<Value>,
    #[serde(default)]
    changes: BTreeMap<String, String>,
    #[serde(default)]
    coverage: archive::Coverage,
    #[serde(default)]
    rotation: usize,
    #[serde(default)]
    revision: String,
    #[serde(default)]
    indexed_items: usize,
    #[serde(default)]
    missing_since: BTreeMap<String, String>,
    #[serde(default)]
    hub_inputs: String,
    #[serde(default)]
    hub_partial: usize,
    #[serde(default)]
    hub_retry: i64,
}

#[derive(Default, Serialize, Deserialize)]
struct Cursor {
    stamp: String,
    hashes: Vec<u64>,
    #[serde(default)]
    indexed: bool,
    #[serde(default)]
    partial: bool,
}

fn text(s: &str) -> Option<String> {
    let s = s.trim().trim_matches('*').trim();
    (s.chars().count() <= 160 && handoff::review_safe(s)).then(|| s.to_owned())
}
fn action(line: &str) -> Option<(&'static str, String)> {
    let line = line
        .trim()
        .trim_start_matches(['-', '•', '*', ' '])
        .trim_matches('*');
    if line.contains(['？', '?']) || line.chars().count() > 180 || line.starts_with(['>', '#']) {
        return None;
    }
    for prefix in [
        "[ ]",
        "待办：",
        "待办:",
        "下一步：",
        "下一步:",
        "待续：",
        "TODO:",
    ] {
        if let Some(s) = line.strip_prefix(prefix) {
            return Some(("todo", text(s)?));
        }
    }
    if let Some(s) = line
        .strip_prefix("[x]")
        .or_else(|| line.strip_prefix("[X]"))
    {
        return Some(("checked", text(s)?));
    }
    let markers = [
        "已完成",
        "已经完成",
        "已解决",
        "已修复",
        "已交付",
        "已部署",
        "已上线",
        "已发布",
        "已验收",
        "验收通过",
        "测试通过",
        "评审通过",
        "已通过评审",
        "已生成",
        "已导出",
        "已提交",
        "已确认",
        "全部通过",
        "已恢复",
        "已落地",
        "已跑通",
        "已实现",
        "已处理",
        "完成了",
        "已核实",
        "完成验收",
        "已定稿",
        "已关闭",
    ];
    if [
        "尚未完成",
        "未完成",
        "未通过",
        "需返工",
        "重新打开",
        "验收失败",
        "仍需",
        "仍未",
        "尚未解决",
        "没有完成",
    ]
    .iter()
    .any(|m| line.contains(m))
    {
        return Some(("open", text(line)?));
    }
    if markers.iter().any(|m| line.contains(m)) {
        return Some(("done", text(line)?));
    }
    None
}

#[derive(Default)]
struct Evidence {
    partial: bool,
    parts: Vec<Value>,
    paths: Vec<String>,
}
impl Evidence {
    fn line(&mut self, line: &str, request: &str) {
        if self.paths.len() < 64 && line.contains('.') && crate::extract::safe_text(line) {
            self.paths.extend(
                artifacts::paths(line)
                    .into_iter()
                    .filter(|p| Path::new(p).is_absolute())
                    .take(8),
            );
        }
        if let Some((kind, title)) = action(line) {
            self.parts
                .push(json!({"kind":kind,"text":title,"request":request}));
        }
    }
    fn memory(content: &str) -> Self {
        let mut evidence = Self::default();
        let mut day = None;
        let mut ignored = 0;
        for line in trellis_local::privacy::scrub(content).lines() {
            if line.starts_with('#') {
                let depth = line.chars().take_while(|c| *c == '#').count();
                if ignored > 0 && depth > ignored {
                    continue;
                }
                let heading = line[depth..].trim();
                ignored = if [
                    "示例",
                    "模板",
                    "归档",
                    "历史归档",
                    "旧方案",
                    "已废弃",
                    "仅供参考",
                ]
                .iter()
                .any(|x| heading.contains(x))
                {
                    depth
                } else {
                    0
                };
                let date = heading
                    .as_bytes()
                    .windows(10)
                    .filter_map(|chunk| std::str::from_utf8(chunk).ok())
                    .find_map(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok());
                if date.is_some() || depth <= 2 {
                    day = date;
                }
            }
            if ignored == 0 && !line.trim_start().starts_with('>') {
                let before = evidence.parts.len();
                evidence.line(line, "");
                if let (Some(d), Some(part)) = (day, evidence.parts.get_mut(before)) {
                    part["at"] = json!(format!("{d}T12:00:00"));
                    part["precision"] = json!("day");
                }
            }
        }
        evidence
    }
    fn session(s: &Value, index: Option<&handoff::MyAgentIndex>) -> Self {
        let agent = field(s, "agent");
        let id = field(s, "id");
        let (messages, paths) = handoff::review_lines(agent, id, index);
        Self::from_lines(s, messages, paths)
    }
    fn from_lines(s: &Value, messages: Vec<handoff::ReviewLine>, paths: Vec<String>) -> Self {
        let mut evidence = Self {
            partial: !messages.iter().any(|(_, text, _)| !text.is_empty()),
            paths,
            ..Self::default()
        };
        let mut request = String::new();
        let mut request_at = None;
        for (user, message, at) in messages {
            if user {
                request_at = at.clone();
            }
            if user {
                let titles = crate::extract::request_titles(&message);
                request = if titles.len() == 1 {
                    text(&titles[0]).unwrap_or_default()
                } else {
                    String::new()
                };
            }
            // A user can explicitly confirm a result. Never interpret their
            // prompt as the answer to a different request in the same turn.
            if !user || !message.contains(['？', '?']) {
                let before = evidence.parts.len();
                // Only explicit, short human directives can affect maintenance
                // or hold a release. Never promote an assistant echo to intent.
                let directive = user
                    && ![
                        "是否",
                        "如果",
                        "例如",
                        "能否",
                        "假设",
                        "讨论",
                        "考虑",
                        "建议",
                        "也许",
                        "可能",
                        "计划",
                        "怎么",
                        "如何",
                        "为什么",
                    ]
                    .iter()
                    .any(|v| message.contains(v))
                    && [
                        "持续维护",
                        "长期维护",
                        "停止维护",
                        "不再维护",
                        "暂停发布",
                        "先别发",
                        "暂不发布",
                        "先不要发布",
                        "先不发布",
                        "先不发版",
                        "不要发版",
                        "等我确认再发",
                        "测完叫我确认",
                        "测完提醒我确认",
                        "测试通过后提醒我",
                        "测试后叫我确认",
                        "测试完通知我",
                        "不用提醒我",
                        "无需提醒我",
                        "不必提醒我",
                        "允许发布",
                        "可以发布了",
                        "解除暂停",
                        "恢复发布",
                        "避开系统盘",
                        "不要写系统盘",
                        "取消磁盘限制",
                        "可以使用系统盘",
                    ]
                    .iter()
                    .any(|v| message.contains(v));
                let closed = if user && at.is_some() {
                    crate::lifecycle::directive(&message)
                        .map(|(kind, subject)| json!({"kind":kind,"text":subject,"request":""}))
                } else {
                    None
                };
                if let Some(part) = closed {
                    evidence.parts.push(part);
                } else if let Some(intent) = text(&message).filter(|_| directive) {
                    evidence
                        .parts
                        .push(json!({"kind":"decision","text":intent,"request":""}));
                } else {
                    evidence.line(&message, if user { "" } else { &request });
                    if user
                        && s.is_null()
                        && at.is_some()
                        && before == evidence.parts.len()
                        && !request.is_empty()
                        && !message.contains("Trellis 增量复盘")
                        && request.chars().count() >= 5
                    {
                        evidence
                            .parts
                            .push(json!({"kind":"request","text":request,"request":request}));
                    }
                }
                if let Some(part) = evidence.parts.get_mut(before) {
                    part["role"] = json!(if user { "user" } else { "assistant" });
                    if let Some(time) = at {
                        part["at"] = json!(time);
                        part["precision"] = json!("event");
                    }
                    if !user && !request.is_empty() {
                        part["request_at"] = json!(request_at);
                    }
                }
            }
        }
        if evidence.parts.is_empty() {
            // Keep a contrary summary visible, without using it as a receipt.
            evidence.line(field(s, "detail"), "");
            for part in &mut evidence.parts {
                part["summary_only"] = json!(true);
            }
        }
        evidence
    }
}

struct Batch<'a> {
    db: &'a mut Checkpoint,
    first: bool,
    requested: HashSet<String>,
    now: String,
    touched: HashSet<String>,
    paths: HashSet<String>,
    index: archive::Updates,
    roots: BTreeMap<String, String>,
}

fn task_source(t: &Value) -> (String, &str, &str) {
    let (agent, session, key) = if t["key"].is_string() {
        (field(t, "agent"), field(t, "session"), field(t, "key"))
    } else {
        (
            field(t, "driver_agent"),
            field(t, "session_ref"),
            field(t, "id"),
        )
    };
    let k = json!(["task", agent, session, key]).to_string();
    (k, agent, session)
}

impl Batch<'_> {
    fn observe(
        &mut self,
        key: String,
        stamp: String,
        mut origin: Value,
        read: impl FnOnce() -> Option<Evidence>,
    ) {
        if !self.touched.insert(key.clone()) {
            return;
        }
        let old = self.db.sources.get(&key);
        if !self.requested.contains(&key) && old.is_some_and(|c| c.stamp == stamp && c.indexed) {
            return;
        }
        let Some(evidence) = read() else {
            self.db.coverage.unreadable += 1;
            return;
        };
        // A temporary failure can otherwise replace a usable snapshot with
        // only the session title. Keep the old stamp so this source is retried.
        if evidence.partial && old.is_some_and(|c| c.indexed && !c.partial) {
            self.db.coverage.unreadable += 1;
            return;
        }
        let backfill = self.first
            || (old.is_some_and(|c| !c.indexed) && old.is_some_and(|c| c.stamp == stamp))
            || origin["historical"] == true;
        let changed = old.is_none_or(|c| c.stamp != stamp);
        let previous: HashSet<_> = old
            .into_iter()
            .flat_map(|c| c.hashes.iter().copied())
            .collect();
        let mut hashes = Vec::new();
        let mut seen = HashSet::new();
        let mut references = vec![];
        let mut linked = Vec::new();
        for raw in evidence.paths.into_iter().take(64) {
            let Some(path) = artifacts::published_file(&raw) else {
                continue;
            };
            if reviewable(&path)
                && (self.db.files.len() < 4096 || self.db.files.contains_key(&path))
            {
                self.paths.insert(path.clone());
                if references.len() < 8 {
                    references.push(path.clone());
                }
            }
            linked.push(path);
        }
        if changed && !backfill {
            self.db.changed += 1;
            self.db.changes.insert(key.clone(), self.now.clone());
        }
        let source = identity::source(&key);
        origin["source"] = json!(&source);
        origin["files"] = json!(references);
        let mut snapshot = Vec::new();
        if !linked.is_empty() && origin["session"].is_string() {
            snapshot.push(json!({"kind":"reference","source":source,"session":origin["session"],"agent":origin["agent"],"context":origin["context"],"workspace":origin["workspace"],"files":linked}));
        }
        let skip = evidence.parts.len().saturating_sub(store::PER_SOURCE);
        for (position, part) in evidence.parts.into_iter().enumerate().skip(skip) {
            let digest = identity::text(&part.to_string());
            let mut event = origin.clone();
            for (name, value) in part.as_object().unwrap() {
                event[name] = value.clone();
            }
            event["sequence"] = json!(position);
            event["seen"] = json!(self.now);
            if seen.insert(digest) {
                hashes.push(digest);
                if !backfill && !previous.contains(&digest) {
                    self.db.events.push(event.clone());
                }
                snapshot.push(event);
            }
        }
        self.index.snapshots.insert(source, snapshot);
        self.db.sources.insert(
            key,
            Cursor {
                stamp,
                hashes,
                indexed: true,
                partial: evidence.partial,
            },
        );
    }

    fn state(&mut self, state: &Value) {
        for docs in [
            &state["hub"]["memory_docs"],
            &state["feed_docs"],
            &state["local"]["notes"],
        ] {
            for d in rows(docs) {
                let path = field(d, "rel_path");
                if ["gardener/", "molts/", "templates/", "feedback/"]
                    .iter()
                    .any(|s| path.contains(s))
                {
                    continue;
                }
                let agent = field(d, "source_id");
                let workspace = field(d, "workspace");
                store::remember(&mut self.roots, workspace);
                let key = json!([
                    "doc",
                    agent,
                    workspace,
                    if path.is_empty() {
                        field(d, "id")
                    } else {
                        path
                    }
                ])
                .to_string();
                let stamp = identity::text(field(d, "content")).to_string();
                let context = text(field(d, "title")).unwrap_or_default();
                self.observe(key,stamp,json!({"agent":agent,"workspace":workspace,"path":path,"context":context,"at":d["captured_at"],"session":field(d,"session")}),
                    ||Some(Evidence::memory(field(d,"content"))));
            }
        }
        let myagents = if rows(&state["sessions"])
            .iter()
            .any(|s| s["agent"] == "myagents")
        {
            handoff::MyAgentIndex::load()
        } else {
            None
        };
        // First upgrade only the sources needed for pending local work.
        // A higher precision timestamp is historical evidence, not new activity.
        let pending = rows(&state["extracted"])
            .iter()
            .chain(rows(&state["review"]["items"]))
            .filter(|t| !matches!(field(t, "status"), "done" | "review" | "hidden"))
            .map(|t| (field(t, "agent"), field(t, "session")))
            .collect::<HashSet<_>>();
        let mut sessions = rows(&state["sessions"])
            .iter()
            .map(|s| {
                let key = json!(["session", field(s, "agent"), field(s, "id")]).to_string();
                (key, s)
            })
            .collect::<Vec<_>>();
        // Explicit checks and previously indexed sources (including a
        // summary whose local body was restored) precede initial backfill.
        sessions.sort_by_key(|(key, _)| {
            if self.requested.contains(key) {
                0
            } else if self.db.sources.get(key).is_some_and(|c| c.partial) {
                1
            } else if self.db.sources.contains_key(key) {
                2
            } else {
                3
            }
        });
        for (k, s) in sessions {
            let agent = field(s, "agent");
            let id = field(s, "id");
            let updated = field(s, "updated_at");
            // Scheduled completion is not a project receipt. Keep it on the
            // automation timeline; manual work and errors stay independently visible.
            if s["routine"].is_string()
                || s["child"] == true
                || crate::records::is_task_reference(s)
            {
                continue;
            }
            store::remember(&mut self.roots, field(s, "workspace"));
            let access = if agent == "myagents" {
                myagents
                    .as_ref()
                    .map(|idx| idx.access(id))
                    .unwrap_or(handoff::Access::Unknown)
            } else {
                handoff::Access::Unknown
            };
            let mut stamp = identity::stamp((
                updated,
                field(s, "state"),
                field(s, "detail"),
                &s["messages"],
            ))
            .to_string();
            // The V2 body can be restored without changing the session date.
            let legacy_stamp = stamp.clone();
            match access {
                handoff::Access::Missing => stamp.push_str(":absent"),
                handoff::Access::Restricted => stamp.push_str(":restricted"),
                _ => {}
            }
            let recent = updated.parse::<DateTime<Utc>>().is_ok_and(|t| {
                t >= Utc::now() - chrono::Duration::days(2)
                    || self
                        .db
                        .last
                        .parse::<DateTime<Utc>>()
                        .is_ok_and(|last| t >= last)
            });
            if stamp != legacy_stamp {
                if let Some(cursor) = self
                    .db
                    .sources
                    .get_mut(&k)
                    .filter(|c| c.indexed && c.partial && c.stamp == legacy_stamp)
                {
                    // Adding a reason to an old summary is not new project activity.
                    cursor.stamp = stamp.clone();
                }
            }
            let old = self.db.sources.get(&k);
            let mut precision_upgrade = false;
            if (matches!(agent, "workbuddy" | "claude-code")
                || matches!(access, handoff::Access::Desktop))
                && (pending.contains(&(agent, id))
                    || old.is_some_and(|c| c.stamp.ends_with(":dated")))
            {
                precision_upgrade = old.is_some_and(|c| c.indexed && c.stamp == stamp);
                stamp.push_str(":dated");
            }
            if !self.requested.contains(&k) && old.is_some_and(|c| c.stamp == stamp && c.indexed) {
                self.touched.insert(k);
                if old.is_some_and(|c| c.partial) {
                    self.db.coverage.summary(access)
                } else {
                    self.db.coverage.checked += 1
                }
                continue;
            }
            let historical = precision_upgrade || (!recent && old.is_none_or(|c| !c.indexed));
            // Historical Codex records have a dedicated paged reader below.
            // Do not also read their tails, or charge for empty rollout paths.
            let paged = agent == "codex" && historical && !self.requested.contains(&k);
            let needs_body = !paged
                && !matches!(
                    access,
                    handoff::Access::Missing | handoff::Access::Restricted
                );
            if needs_body && !self.index.reserve(agent) {
                self.touched.insert(k);
                self.db.coverage.pending += 1;
                continue;
            }
            let context = text(field(s, "title")).unwrap_or_default();
            let unreadable = self.db.coverage.unreadable;
            self.observe(
                k.clone(),
                stamp,
                json!({"agent":agent,"session":id,"workspace":s["workspace"],"at":updated,"context":context,"precision":"session","historical":historical}),
                || Some(if paged {Evidence::from_lines(s,vec![],vec![])} else {Evidence::session(s,myagents.as_ref())}),
            );
            if self.db.coverage.unreadable > unreadable {
                continue;
            }
            if let Some(c) = self.db.sources.get(&k) {
                if c.partial {
                    self.db.coverage.summary(access)
                } else {
                    self.db.coverage.checked += 1
                }
            }
        }
        for tasks in [&state["extracted"], &state["hub"]["tasks"]] {
            for t in rows(tasks) {
                let (k, agent, session) = task_source(t);
                self.observe(
                    k,
                    identity::text(&t.to_string()).to_string(),
                    json!({"agent":agent,"session":session,"at":t["updated_at"]}),
                    || {
                        let mut e = Evidence::default();
                        if t["status"] == "done" && t["blocked"] != true {
                            if let Some(title) = text(field(t, "title")) {
                                e.parts
                                    .push(json!({"kind":"checked","text":title,"request":""}));
                            }
                        }
                        for name in ["title", "summary", "next_action"] {
                            e.paths.extend(artifacts::paths(field(t, name)));
                        }
                        Some(e)
                    },
                );
            }
        }
        for item in rows(&state["review"]["items"]) {
            for f in rows(&item["files"]) {
                if let Some(path) = f.as_str().and_then(artifacts::published_file) {
                    self.paths.insert(path);
                }
            }
        }
    }

    // Clear confirmed copies *before* observe's temporary-read safeguard.
    // An independent Desktop header may reuse the ID but has no right to
    // keep an earlier SDK body. Repeated scans retain its empty checkpoint.
    fn retire_sdk_copies(&mut self, excluded: &HashSet<String>, state: &Value) {
        if excluded.is_empty() {
            return;
        }
        let headers: HashSet<_> = rows(&state["sessions"])
            .iter()
            .filter(|s| s["agent"] == "claude-code" && !crate::records::is_task_reference(s))
            .map(|s| field(s, "id"))
            .collect();
        // A native checklist item and a user-created Hub task can point at
        // the same session. Keep every explicit task, including closed ones.
        let pinned: HashSet<_> = rows(&state["hub"]["tasks"])
            .iter()
            .filter(|t| t["driver_agent"] == "claude-code")
            .map(|t| task_source(t).0)
            .collect();
        self.db.sources.retain(|key, cursor| {
            if !(key.starts_with("[\"session\",\"claude-code\",")
                || key.starts_with("[\"task\",\"claude-code\","))
            {
                return true;
            }
            let Ok(parts) = serde_json::from_str::<Vec<String>>(key) else {
                return true;
            };
            let Some(id) = parts.get(2).filter(|id| excluded.contains(*id)) else {
                return true;
            };
            if pinned.contains(key)
                || (parts[0] == "session"
                    && headers.contains(id.as_str())
                    && cursor.partial
                    && cursor.hashes.is_empty())
            {
                return true;
            }
            self.db.missing_since.remove(key);
            self.db.changes.remove(key);
            self.index.retire.insert(identity::source(key));
            false
        });
    }

    fn retire_missing(&mut self, today: &str, disk_partial: bool, errors: &[Value]) {
        // The short client list may rotate, so never treat a single absence
        // as deletion. A good Codex inventory is authoritative for that client.
        self.db
            .missing_since
            .retain(|k, _| !self.touched.contains(k));
        self.db.sources.retain(|key, _| {
            if self.touched.contains(key) {
                return true;
            }
            let source = identity::source(key);
            if key.starts_with("disk:") {
                if disk_partial {
                    return true;
                }
            } else if key.starts_with("[\"session\",\"codex\",") {
                if self
                    .index
                    .active
                    .as_ref()
                    .is_none_or(|a| a.contains(&source))
                {
                    return true;
                }
            } else if key.starts_with("[\"doc\",") {
                if disk_partial || self.db.hub_partial > 0 || !errors.is_empty() {
                    return true;
                }
            } else {
                let agent = serde_json::from_str::<Vec<String>>(key)
                    .ok()
                    .and_then(|a| a.get(1).cloned())
                    .unwrap_or_default();
                if errors.iter().any(|e| field(e, "id") == agent) {
                    return true;
                }
                let since = self
                    .db
                    .missing_since
                    .entry(key.clone())
                    .or_insert_with(|| today.to_owned());
                if since.parse::<chrono::NaiveDate>().is_ok_and(|t| {
                    Local::now()
                        .date_naive()
                        .signed_duration_since(t)
                        .num_days()
                        < 7
                }) {
                    return true;
                }
            }
            self.db.missing_since.remove(key);
            self.db.changes.remove(key);
            self.index.retire.insert(source);
            false
        });
    }

    fn check_files(&mut self) {
        self.db.files.retain(|p, _| reviewable(p));
        self.db
            .changes
            .retain(|k, _| k.strip_prefix("file:").is_none_or(reviewable));
        self.db
            .events
            .retain(|e| e["kind"] != "file" || reviewable(field(e, "text")));
        self.paths.retain(|p| reviewable(p));
        self.paths.extend(self.db.files.keys().cloned());
        for path in self.paths.drain() {
            let Some((_, size, modified)) = artifacts::review_file(&path) else {
                if self.db.files.len() < 4096 || self.db.files.contains_key(&path) {
                    self.db.files.insert(path, String::new());
                }
                continue;
            };
            let stamp = format!("{size}:{modified}");
            if self.db.files.get(&path) == Some(&stamp)
                || (self.db.files.len() >= 4096 && !self.db.files.contains_key(&path))
            {
                continue;
            }
            if !self.first && size > 0 && modified.as_str() >= self.db.last.as_str() {
                self.db.changed += 1;
                self.db
                    .changes
                    .insert(format!("file:{path}"), self.now.clone());
                self.db.events.push(json!({"kind":"file","text":Path::new(&path).file_name().and_then(|v|v.to_str()),"files":[path],"at":modified,"seen":self.now}));
            }
            self.db.files.insert(path, stamp);
        }
    }
}

#[derive(Deserialize)]
struct Root {
    agent: String,
    path: PathBuf,
    #[serde(default)]
    outputs: Vec<String>,
}

// Additional project roots are configured locally, never taken from a
// transcript. Only dedicated memory directories and MEMORY.md are eligible.
fn project_files(
    dir: &Path,
    outputs: &mut HashSet<String>,
    missed: &mut usize,
) -> Result<Vec<(String, PathBuf, String)>> {
    let config = dir.join("review-roots.json");
    if !config.try_exists()? {
        return Ok(vec![]);
    }
    let entries: Vec<Value> = storage::read_json(&config, 64 * 1024)?;
    let roots = entries
        .into_iter()
        .take(32)
        .filter_map(|v| {
            serde_json::from_value::<Root>(v)
                .map_err(|_| {
                    *missed += 1;
                })
                .ok()
        })
        .collect::<Vec<_>>();
    let mut result = vec![];
    for root in roots.into_iter().take(32) {
        if !crate::cli::directory(&root.path) {
            *missed += 1;
            continue;
        }
        // Only metadata in explicitly configured immediate subdirectories.
        for name in root.outputs.iter().take(8) {
            if name.is_empty()
                || name.starts_with('.')
                || name.contains(['/', '\\', ':'])
                || crate::discovery::private(name)
            {
                continue;
            }
            let folder = root.path.join(name);
            for entry in storage::entries(&folder, 1024, missed) {
                let path = entry.path();
                let ext = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_lowercase();
                if matches!(
                    ext.as_str(),
                    "pdf"
                        | "doc"
                        | "docx"
                        | "xlsx"
                        | "pptx"
                        | "csv"
                        | "md"
                        | "html"
                        | "mp4"
                        | "png"
                        | "zip"
                        | "prg"
                        | "iq"
                        | "apk"
                        | "msi"
                        | "dmg"
                        | "exe"
                ) {
                    if let Some(p) = path.to_str().and_then(artifacts::published_file) {
                        outputs.insert(p);
                    }
                }
            }
        }
        let mut files = vec![root.path.join("MEMORY.md")];
        for name in ["memory", "memory/topics"] {
            let folder = root.path.join(name);
            for entry in storage::entries(&folder, 1500, missed) {
                let p = entry.path();
                if p.extension().is_some_and(|e| e == "md") {
                    files.push(p);
                }
            }
        }
        for path in files {
            match storage::regular(&path, false) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(_) => {
                    *missed += 1;
                    continue;
                }
            }
            let Ok(meta) = path.metadata() else {
                *missed += 1;
                continue;
            };
            let Ok(modified) = meta.modified() else {
                *missed += 1;
                continue;
            };
            if meta.len() > 2 * 1024 * 1024 {
                *missed += 1;
                continue;
            }
            result.push((
                root.agent.clone(),
                path,
                DateTime::<Utc>::from(modified)
                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            ));
        }
    }
    Ok(result)
}

impl Checkpoint {
    fn begin(&mut self, now: String, _sweep: bool) -> Batch<'_> {
        self.changed = 0;
        self.coverage = archive::Coverage::default();
        let first = self.last.is_empty();
        Batch {
            db: self,
            first,
            requested: HashSet::new(),
            now,
            touched: HashSet::new(),
            paths: HashSet::new(),
            index: archive::Updates::default(),
            roots: BTreeMap::new(),
        }
    }
    // Count latest changes only. No second log and no raw identifiers or
    // paths in the public day summaries.
    fn recent(&self) -> Vec<Value> {
        let mut days = BTreeMap::new();
        for (key, when) in &self.changes {
            let slot = if key.starts_with("file:") {
                3
            } else if key.starts_with("[\"session\",") {
                0
            } else if key.starts_with("[\"doc\",") {
                1
            } else if key.starts_with("[\"task\",") {
                2
            } else {
                continue;
            };
            let Ok(at) = when.parse::<DateTime<Utc>>() else {
                continue;
            };
            let day = at.with_timezone(&Local).date_naive();
            let counts = days.entry(day).or_insert([0usize; 4]);
            counts[slot] += 1;
        }
        days.into_iter().rev().take(7).map(|(day,[sessions,docs,tasks,files])|
            json!({"day":day.to_string(),"sessions":sessions,"docs":docs,"tasks":tasks,"files":files})).collect()
    }
    fn public(&self) -> Value {
        json!({"last":self.last,"sweep":self.sweep,"changed":self.changed,"sources":self.sources.len(),
            "recent":self.recent(),"files":self.files.len(),"coverage":self.coverage,"revision":self.revision,"indexed":self.indexed_items})
    }
    fn bound_events(&mut self) {
        let cutoff = Utc::now() - chrono::Duration::days(store::DAYS);
        let mut bytes = 0;
        let mut seen = HashSet::new();
        self.events.reverse();
        self.events.retain_mut(|e| {
            if !e.is_object()
                || !store::protect(e)
                || field(e, "seen")
                    .parse::<DateTime<Utc>>()
                    .is_ok_and(|t| t < cutoff)
                || !seen.insert(store::key(e))
            {
                return false;
            }
            let size = e.to_string().len();
            if size > 24 * 1024 || bytes + size > 2 * 1024 * 1024 || seen.len() > 2048 {
                return false;
            }
            bytes += size;
            true
        });
        self.events.reverse();
    }
    fn load(c: &Connection) -> Result<Self> {
        c.execute_batch("CREATE TABLE IF NOT EXISTS review_checkpoint (id INTEGER PRIMARY KEY, body TEXT NOT NULL)")?;
        let body: Option<String> = c
            .query_row("SELECT body FROM review_checkpoint WHERE id=1", [], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(match body {
            Some(s) => serde_json::from_str(&s)?,
            None => Self::default(),
        })
    }
    fn save(&self, c: &Connection) -> Result<()> {
        c.execute(
            "INSERT OR REPLACE INTO review_checkpoint(id,body) VALUES(1,?1)",
            [serde_json::to_string(self)?],
        )?;
        Ok(())
    }
}

pub(crate) fn migrate(c: &Connection) -> Result<()> {
    store::migrate(c)?;
    let mut cache = Checkpoint::load(c)?;
    if !cache.last.is_empty() {
        cache.bound_events();
        cache.indexed_items = store::count(c)?;
        cache.revision = uuid::Uuid::new_v4().to_string();
        cache.save(c)?;
    }
    Ok(())
}

// The poll and the headless worker only need coverage and a revision.
// Clients request observations once when that revision changes. Path
// references are queried separately by the artifact drawer.
pub(crate) fn evidence(app: &App) -> Result<Value> {
    let mut c = app.local.lock().unwrap();
    let tx = c.transaction()?;
    let mut cache = Checkpoint::load(&tx)?;
    store::events(&tx, &mut cache.events)?;
    tx.commit()?;
    drop(c);
    let view = app.review.lock().unwrap();
    for e in &mut cache.events {
        store::hydrate(e, &view.roots)
    }
    Ok(json!({"revision":cache.revision,"events":cache.events}))
}

#[cfg(test)]
pub(crate) fn replay_activity(c: &Connection) -> Result<Value> {
    let body: Option<String> = c
        .query_row("SELECT body FROM review_checkpoint WHERE id=1", [], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(if let Some(body) = body {
        let checkpoint: Checkpoint = serde_json::from_str(&body)?;
        let view = checkpoint.public();
        println!(
            "areas review dates={} latest_changes={}",
            rows(&view["recent"]).len(),
            checkpoint.changed
        );
        view
    } else {
        json!({})
    })
}
impl View {
    pub(crate) fn desktop_snapshot(&mut self, data: &Value) -> Value {
        // A paused restart has no in-memory path map. Rebuild only the
        // references of already visible sessions, without opening any files.
        if self.roots.is_empty() && !self.summary.is_null() {
            self.roots = visible_roots(data);
        }
        self.summary.clone()
    }
}
fn visible_roots(data: &Value) -> BTreeMap<String, String> {
    let mut roots = BTreeMap::new();
    for session in rows(&data["sessions"]) {
        store::remember(&mut roots, field(session, "workspace"));
    }
    roots
}

#[cfg(test)]
pub(crate) fn replay_links(c: &Connection, data: &Value) -> Result<Value> {
    store::links(c, &visible_roots(data))
}

pub(crate) fn links(app: &App) -> Result<Value> {
    let c = app.local.lock().unwrap();
    store::links(&c, &app.review.lock().unwrap().roots)
}

pub(crate) fn tick(app: &App) -> Result<()> {
    review(app, HashSet::new())
}
pub(crate) fn rescan(app: &App, p: &Value) -> Result<Value> {
    ensure!(!app.demo, "只支持本机正式工作台");
    let items = rows(&p["sessions"]);
    ensure!(items.len() <= 128, "请分批补查会话");
    let mut requested = HashSet::new();
    for row in items {
        let agent = field(row, "agent");
        let id = field(row, "id");
        ensure!(
            !agent.is_empty() && agent.len() <= 128 && !id.is_empty() && id.len() <= 256,
            "无效会话"
        );
        requested.insert(json!(["session", agent, id]).to_string());
    }
    review(app, requested)?;
    Ok(json!({"message":"已补查本批记录"}))
}
fn review(app: &App, requested: HashSet<String>) -> Result<()> {
    // The two checkpoints are independent. A missing client or a malformed
    // manifest must never prevent ordinary task reconciliation.
    let _ = crate::capabilities::refresh(app, false);
    let mut cache = Checkpoint::load(&app.local.lock().unwrap())?;
    let now = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let today = Local::now().date_naive().to_string();
    let sweep = cache.sweep != today;
    let mut outputs = HashSet::new();
    let mut missed = 0usize;
    let files = project_files(&app.dir, &mut outputs, &mut missed).unwrap_or_else(|_| {
        missed += 1;
        vec![]
    });
    let disk_partial = missed > 0;
    let mut inputs = files
        .iter()
        .map(|(_, p, s)| (p.to_string_lossy(), s))
        .collect::<Vec<_>>();
    inputs.sort_unstable();
    let signature = identity::stamp(inputs).to_string();
    // Keep the Hub sweep independent from client backfill. A failed client
    // or source must not repeat a whole memory scan every two minutes.
    let clock = Utc::now().timestamp();
    if sweep || signature != cache.hub_inputs || (cache.hub_partial > 0 && clock >= cache.hub_retry)
    {
        cache.hub_retry = clock + 3600;
        match app.hub_request("memory/scan", Some(&json!({"automatic":true}))) {
            Ok(res) => {
                cache.hub_inputs = signature;
                cache.hub_partial = res["unreadable"].as_u64().unwrap_or(0) as usize;
            }
            Err(_) => {
                cache.hub_partial = 1;
                cache.hub_inputs = signature;
            }
        }
    }
    missed += cache.hub_partial;
    let state = app.state(&json!({"capRev":"skip"}))?;
    let mut batch = cache.begin(now.clone(), sweep);
    batch.requested = requested;
    batch.paths.extend(outputs);
    batch.retire_sdk_copies(
        &app.cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cli
            .sdk_exclusions,
        &state,
    );
    batch.state(&state);
    // A busy or incompatible historical index must not discard the latest
    // human messages and memory changes from the other sources.
    if batch.extend_codex(app, &state).is_err() {
        missed += 1;
    }
    if missed > 0 {
        batch.db.coverage.total_unknown = true;
        batch.db.coverage.unreadable += missed;
    }
    for (agent, path, stamp) in files {
        let parent = path.parent().unwrap_or(&path);
        let base = if parent.ends_with("memory/topics") {
            parent.parent().and_then(Path::parent)
        } else if parent.ends_with("memory") {
            parent.parent()
        } else {
            Some(parent)
        }
        .unwrap_or(parent);
        let workspace = base
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let name = path
            .strip_prefix(base)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let key = format!("disk:{}", path.display());
        // A Hub snapshot and its on-disk original are one source.
        let doc = json!(["doc", agent, workspace, name]).to_string();
        if batch.touched.contains(&doc) {
            batch.touched.insert(key.clone());
            batch.db.sources.insert(
                key,
                Cursor {
                    stamp,
                    hashes: vec![],
                    indexed: true,
                    partial: false,
                },
            );
            continue;
        }
        let context = text(
            path.file_stem()
                .and_then(|v| v.to_str())
                .unwrap_or_default(),
        )
        .unwrap_or_default();
        batch.observe(
            key,
            stamp.clone(),
            json!({"agent":agent,"context":context,"workspace":workspace,"path":name,"at":stamp}),
            || {
                Some(Evidence::memory(
                    &storage::read_text(&path, 2 * 1024 * 1024).ok()?,
                ))
            },
        );
    }
    batch.check_files();
    batch.db.coverage.body_budget_mib = batch.index.used();
    if sweep {
        batch.retire_missing(&today, disk_partial, rows(&state["errors"]));
        batch.db.sweep = today;
        let keep = Utc::now() - chrono::Duration::days(45);
        batch
            .db
            .changes
            .retain(|_, stamp| stamp.parse::<DateTime<Utc>>().is_ok_and(|t| t >= keep));
    }
    let roots = std::mem::take(&mut batch.roots);
    let index = std::mem::take(&mut batch.index);
    let last = std::mem::replace(&mut cache.last, now);
    cache
        .events
        .retain(|e| !index.retire.contains(field(e, "source")));
    cache.bound_events();
    {
        // A headless catch-up can overlap the timer. The slower pass must
        // never overwrite the newer cursor or duplicate its receipts.
        let mut conn = app.local.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let stored = Checkpoint::load(&tx)?;
        if stored.last == last {
            if index.commit(&tx)? || cache.revision.is_empty() || cache.events != stored.events {
                cache.revision = uuid::Uuid::new_v4().to_string();
                cache.indexed_items = store::count(&tx)?;
            }
            cache.save(&tx)?;
        } else {
            cache = stored;
        }
        tx.commit()?;
    }
    publish(app, &cache, roots)
}

fn publish(app: &App, cache: &Checkpoint, roots: BTreeMap<String, String>) -> Result<()> {
    let mut view = cache.public();
    view["task_decisions"] = crate::lifecycle::decisions(&app.local.lock().unwrap())?;
    let products = cache
        .files
        .iter()
        .filter_map(|(path, stamp)| {
            let (size, at) = stamp.split_once(':')?;
            if size == "0"
                || !matches!(
                    Path::new(path)
                        .extension()?
                        .to_str()?
                        .to_ascii_lowercase()
                        .as_str(),
                    "prg" | "iq" | "apk" | "msi" | "exe" | "dmg"
                )
            {
                return None;
            }
            Some(json!({"path":path,"at":at}))
        })
        .collect::<Vec<_>>();
    view["products"] = json!(products);
    match delivery::read(&app.dir) {
        Ok(v) => view["deliveries"] = v,
        Err(_) => {
            view["delivery_error"] = json!("本机发布回执未能核实，暂时保留上次结果");
            view["deliveries"] = app.review.lock().unwrap().summary["deliveries"].clone();
        }
    }
    let mut state = app.review.lock().unwrap();
    state.summary = view;
    state.roots = roots;
    Ok(())
}

pub(crate) fn set_interval(app: &App, p: &Value) -> Result<Value> {
    let interval = p["seconds"]
        .as_u64()
        .ok_or_else(|| anyhow::anyhow!("缺少复盘频率"))?;
    let sender = app
        .review
        .lock()
        .unwrap()
        .schedule
        .clone()
        .ok_or_else(|| anyhow::anyhow!("桌面复盘未运行"))?;
    crate::local::set_review_interval(&app.local.lock().unwrap(), interval)?;
    sender
        .send(interval)
        .map_err(|_| anyhow::anyhow!("复盘设置已保存，重启后生效"))?;
    Ok(json!({"ok":true}))
}

// The desktop is the only owner of this sender. A paused worker sleeps
// indefinitely, exits when the app is dropped and wakes immediately on resume.
fn wait_next(rx: &mpsc::Receiver<u64>, period: &mut u64) -> bool {
    loop {
        if *period == 0 {
            let Ok(value) = rx.recv() else {
                return false;
            };
            *period = value;
            if value > 0 {
                return true;
            }
        } else {
            match rx.recv_timeout(Duration::from_secs(*period)) {
                Ok(value) => *period = value,
                Err(mpsc::RecvTimeoutError::Timeout) => return true,
                Err(mpsc::RecvTimeoutError::Disconnected) => return false,
            }
        }
    }
}
pub(crate) fn start(app: &Arc<App>) -> Result<()> {
    let mut period = crate::local::review_interval(&app.local.lock().unwrap())?;
    let (tx, rx) = mpsc::channel();
    app.review.lock().unwrap().schedule = Some(tx);
    if period == 0 {
        // Reconstruct the last known state without collecting new evidence.
        let saved = Checkpoint::load(&app.local.lock().unwrap());
        if saved
            .and_then(|cache| publish(app, &cache, BTreeMap::new()))
            .is_err()
        {
            app.review.lock().unwrap().summary = json!({"error":"上次复盘记录暂时无法读取"});
        }
    }
    let app = Arc::downgrade(app);
    std::thread::Builder::new()
        .name("desktop-review".to_owned())
        .spawn(move || {
            let mut due = period > 0;
            loop {
                if due {
                    let Some(app) = app.upgrade() else {
                        break;
                    };
                    if tick(&app).is_err() {
                        crate::diagnostics::event("review_failed");
                        let mut view = app.review.lock().unwrap();
                        view.summary["error"] = json!("本轮复盘未完成，保留上次记录");
                    }
                }
                if !wait_next(&rx, &mut period) {
                    break;
                }
                due = true;
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_view_restores_only_already_known_local_references() {
        let mut view = View {
            summary: json!({"last":"saved"}),
            ..View::default()
        };
        let data = json!({"sessions":[{"workspace":"E:/demo"},{"workspace":"https://example.invalid"},{"workspace":"relative"}]});
        assert_eq!(view.desktop_snapshot(&data), json!({"last":"saved"}));
        assert_eq!(view.roots.len(), 1);
        let mut e = json!({"workspace_ref":identity::source("E:/demo")});
        store::hydrate(&mut e, &view.roots);
        assert_eq!(e["workspace"], "E:/demo");
    }

    #[test]
    fn interval_changes_pause_or_resume_immediately_and_disconnection_exits() {
        let (tx, rx) = mpsc::channel();
        let mut secs = 120;
        tx.send(0).unwrap();
        tx.send(600).unwrap();
        drop(tx);
        assert!(wait_next(&rx, &mut secs));
        assert_eq!(secs, 600);
        assert!(!wait_next(&rx, &mut secs));
        secs = 0;
        assert!(!wait_next(&rx, &mut secs));
    }

    #[test]
    fn recent_groups_only_the_last_observation_without_identifiers() {
        let mut cp = Checkpoint::default();
        let task = json!(["task", "agent", "private", "id"]).to_string();
        cp.changes
            .insert(task.clone(), "2026-12-07T00:01:00Z".into());
        for key in [
            task,
            json!(["session", "a", "id"]).to_string(),
            json!(["doc", "p", "private"]).to_string(),
            "file:private".into(),
            "unknown".into(),
        ] {
            cp.changes.insert(key, "2026-12-08T01:02:03Z".into());
        }
        cp.changes.insert("file:invalid".into(), "unknown".into());
        let r = cp.recent();
        assert_eq!(r.len(), 1);
        for field in ["tasks", "sessions", "docs", "files"] {
            assert_eq!(r[0][field], 1);
        }
        assert!(!r[0].to_string().contains("private"));
        for day in 10..20 {
            cp.changes.insert(
                format!("file:private{day}"),
                format!("2026-12-{day}T01:02:03Z"),
            );
        }
        let r = cp.recent();
        assert_eq!(r.len(), 7);
        assert!(r.windows(2).all(|w| text_day(&w[0]) > text_day(&w[1])));
        fn text_day(v: &Value) -> &str {
            v["day"].as_str().unwrap()
        }
    }
    #[test]
    fn bad_root_does_not_mask_other_projects() -> Result<()> {
        use std::fs;
        let temp = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(temp.join("valid"))?;
        #[cfg(unix)]
        let temp = temp.canonicalize()?;
        let config = temp.join("review-roots.json");
        let mut outputs = HashSet::new();
        let mut missed = 0;
        fs::write(&config, "invalid")?;
        assert!(project_files(&temp, &mut outputs, &mut missed).is_err());
        fs::write(temp.join("valid/MEMORY.md"), "测试")?;
        fs::write(temp.join("valid/memory"), "不可读取为目录")?;
        fs::write(
            &config,
            serde_json::to_vec(&json!([
                {"missing":true},{"agent":"codex","path":temp.join("valid")},
                {"agent":"codex","path":temp.join("missing")}
            ]))?,
        )?;
        let files = project_files(&temp, &mut outputs, &mut missed)?;
        assert_eq!(files.len(), 1);
        assert!(missed >= 3);
        fs::remove_dir_all(temp)?;
        Ok(())
    }
    const TIME: &str = "2026-12-18T04:00:00.000Z";
    #[test]
    fn only_confirmed_sdk_copies_retire_from_the_claude_review_cache() {
        let mut cache = Checkpoint::default();
        let own = json!(["session", "myagents", "a"]).to_string();
        let mirror = json!(["session", "claude-code", "a"]).to_string();
        let desktop = json!(["session", "claude-code", "b"]).to_string();
        let unknown = json!(["session", "claude-code", "other"]).to_string();
        let stale_task = json!(["task", "claude-code", "a", "task-1"]).to_string();
        let linked = json!({"driver_agent":"claude-code","session_ref":"a","id":"t-kept"});
        let kept = task_source(&linked).0;
        for key in [&own, &mirror, &desktop, &unknown, &stale_task, &kept] {
            cache.sources.insert(key.clone(), Cursor::default());
        }
        cache.sources.insert(
            desktop.clone(),
            Cursor {
                stamp: "old".into(),
                hashes: vec![42],
                indexed: true,
                partial: false,
            },
        );
        let state = json!({"hub":{"tasks":[linked]},"sessions":[{"agent":"claude-code","id":"b","title":"核对月报","updated_at":TIME,"state":"unknown","detail":"Claude 桌面版 · 仅会话索引"}]});
        let excluded = HashSet::from(["a".to_owned(), "b".to_owned()]);
        let mut batch = cache.begin(TIME.into(), false);
        batch.retire_sdk_copies(&excluded, &state);
        batch.state(&state);
        assert_eq!(
            batch.index.retire,
            HashSet::from([
                identity::source(&mirror),
                identity::source(&desktop),
                identity::source(&stale_task)
            ])
        );
        assert!(!batch.db.sources.contains_key(&mirror));
        let header = &batch.db.sources[&desktop];
        assert!(header.indexed && header.partial && header.hashes.is_empty());
        assert_eq!(batch.db.coverage.unreadable, 0);
        for k in [own, unknown, kept] {
            assert!(batch.db.sources.contains_key(&k));
        }
        let mut again = cache.begin(TIME.into(), false);
        again.retire_sdk_copies(&excluded, &state);
        again.state(&state);
        assert!(again.index.retire.is_empty());
        assert!(again.index.snapshots.is_empty());
    }

    #[test]
    fn retirement_respects_partial_sources_and_grace_periods() {
        let mut cache = Checkpoint::default();
        let lost = json!(["session", "myagents", "missing"]).to_string();
        let busy = json!(["session", "workbuddy", "offline"]).to_string();
        let recent = json!(["session", "dsh", "absent"]).to_string();
        let codex = json!(["session", "codex", "archived"]).to_string();
        for key in [&lost, &busy, &recent, &codex] {
            cache.sources.insert(key.clone(), Cursor::default());
        }
        cache.sources.insert("disk:test".into(), Cursor::default());
        cache
            .missing_since
            .insert(lost.clone(), "2000-01-01".into());
        cache
            .missing_since
            .insert(busy.clone(), "2000-01-01".into());
        let today = Local::now().date_naive().to_string();
        let mut batch = cache.begin(TIME.into(), true);
        batch.retire_missing(&today, true, &[json!({"id":"workbuddy"})]);
        assert!(!batch.db.sources.contains_key(&lost));
        assert!(batch.index.retire.contains(&identity::source(&lost)));
        for k in [busy.as_str(), recent.as_str(), codex.as_str(), "disk:test"] {
            assert!(batch.db.sources.contains_key(k))
        }
        batch.touched.insert(busy.clone());
        batch.index.active = Some(HashSet::new());
        batch.retire_missing(&today, false, &[]);
        assert!(!batch.db.sources.contains_key(&codex));
        assert!(!batch.db.sources.contains_key("disk:test"));
        assert!(batch.db.sources.contains_key(&busy));
        assert!(!batch.db.missing_since.contains_key(&busy));
    }

    #[test]
    fn a_summary_alone_cannot_close_a_stage() {
        let summary = json!({"detail":"已完成：核对预算报表"});
        let e = Evidence::from_lines(&summary, vec![], vec![]);
        assert!(e.partial);
        assert_eq!(e.parts[0]["summary_only"], true);
        let mut c = archive::Coverage::default();
        for a in [
            handoff::Access::Missing,
            handoff::Access::Restricted,
            handoff::Access::Unknown,
        ] {
            c.summary(a)
        }
        assert_eq!(
            (c.partial, c.summary_missing, c.summary_restricted),
            (3, 1, 1)
        );
    }
    #[test]
    fn an_unreadable_change_keeps_the_last_good_source_and_retries() {
        let mut cache = Checkpoint::default();
        let mut batch = cache.begin(TIME.into(), false);
        batch.observe("s".into(), "a".into(), json!({}), || {
            Some(Evidence::default())
        });
        drop(batch);
        let mut again = cache.begin(TIME.into(), false);
        again.observe("s".into(), "b".into(), json!({}), || {
            Some(Evidence {
                partial: true,
                ..Evidence::default()
            })
        });
        assert_eq!(again.db.coverage.unreadable, 1);
        assert!(again.index.snapshots.is_empty());
        assert_eq!(again.db.sources["s"].stamp, "a");
    }
    #[test]
    fn historical_actions_and_directives_are_attributed_to_the_author() {
        let msg = |user: bool, body: &str| (user, body.to_owned(), Some(TIME.to_owned()));
        let e = Evidence::from_lines(
            &Value::Null,
            vec![
                msg(true, "生成星河预算报表"),
                msg(true, "取消：生成星河预算报表"),
                msg(true, "暂存：调整星河报表封面"),
                msg(true, "本次先不发布"),
                msg(false, "先不发布"),
                msg(true, "可以发布了吗？"),
            ],
            vec![],
        );
        let kinds = e.parts.iter().map(|v| field(v, "kind")).collect::<Vec<_>>();
        assert_eq!(kinds, vec!["request", "cancel", "defer", "decision"]);
        assert!(e
            .parts
            .iter()
            .all(|v| v["role"] == "user" && v["at"] == TIME));
        assert_eq!(e.parts[1]["text"], "生成星河预算报表");
    }
    #[test]
    fn same_name_and_timestamp_do_not_merge_outputs_from_distinct_folders() {
        let mut cache = Checkpoint::default();
        for folder in ["甲", "乙", "甲"] {
            cache
                .events
                .push(json!({"kind":"file","text":"说明.md","at":TIME,
                "files":[format!("/project/{folder}/说明.md")]}));
        }
        cache.bound_events();
        assert_eq!(cache.events.len(), 2);
        assert_ne!(cache.events[0]["files"], cache.events[1]["files"]);
    }
    #[test]
    fn ignore_runtime_files_even_when_previously_indexed() {
        let mut cache = Checkpoint::default();
        for name in ["ext4.vhdx", "backend.log", "desk.db", "state.json"] {
            cache.files.insert(name.into(), TIME.into());
            cache.changes.insert(format!("file:{name}"), TIME.into());
            cache.events.push(json!({"kind":"file","text":name}));
        }
        cache.begin(TIME.into(), false).check_files();
        assert!(cache.files.is_empty() && cache.changes.is_empty() && cache.events.is_empty());
        assert!(reviewable("安装包.PRG") && reviewable("最终稿.docx"));
    }
    fn snapshot(content: &str) -> Value {
        json!({"hub":{"memory_docs":[{"source_id":"m","title":"项目一","content":content,
            "workspace":"office","rel_path":"memory/topics/test.md","captured_at":TIME}]}})
    }
    #[test]
    fn persisted_cursor_reads_only_changes_and_daily_sweep_is_idempotent() -> Result<()> {
        let c = Connection::open_in_memory()?;
        let mut cache = Checkpoint::load(&c)?;
        cache
            .begin(TIME.into(), true)
            .state(&snapshot("- [ ] 核对采购台账"));
        assert!(cache.events.is_empty());
        cache.last = TIME.into();
        cache.save(&c)?;
        let mut cache = Checkpoint::load(&c)?;
        let key = cache.sources.keys().next().unwrap().clone();
        let stamp = cache.sources[&key].stamp.clone();
        cache
            .begin(TIME.into(), false)
            .observe(key, stamp, Value::Null, || panic!("unchanged body read"));
        cache
            .begin(TIME.into(), false)
            .state(&snapshot("- [x] 核对采购台账\n下一步：复核最终报表"));
        assert_eq!(cache.events.len(), 2);
        assert_eq!(cache.events[0]["kind"], "checked");
        assert_eq!(cache.events[1]["kind"], "todo");
        assert_eq!(cache.changes.len(), 1);
        let mut cache = {
            cache.save(&c)?;
            Checkpoint::load(&c)?
        };
        cache
            .begin(TIME.into(), true)
            .state(&snapshot("- [x] 核对采购台账\n下一步：复核最终报表"));
        assert_eq!(cache.changed, 0);
        assert_eq!(cache.events.len(), 2);
        Ok(())
    }
    #[test]
    fn precision_upgrade_is_scoped_silent_and_only_runs_once() {
        let mut cache = Checkpoint::default();
        // Test identifiers deliberately do not pass any source reader's ID check.
        let mut state = json!({"sessions":[
            {"agent":"workbuddy","id":"#open","state":"done","updated_at":TIME},
            {"agent":"workbuddy","id":"#closed","state":"done","updated_at":TIME}
        ]});
        cache.begin(TIME.into(), true).state(&state);
        cache.last = TIME.into();
        let key = |id: &str| json!(["session", "workbuddy", id]).to_string();
        state["review"]["items"] = json!([
            {"agent":"workbuddy","session":"#open","status":"doing"},
            {"agent":"workbuddy","session":"#closed","status":"done"}
        ]);
        let mut b = cache.begin(TIME.into(), false);
        b.state(&state);
        assert_eq!(b.index.snapshots.len(), 1);
        assert!(b.db.sources[&key("#open")].stamp.ends_with(":dated"));
        assert!(!b.db.sources[&key("#closed")].stamp.ends_with(":dated"));
        assert!(b.db.events.is_empty() && b.db.changes.is_empty());
        state["review"]["items"][0]["status"] = json!("done");
        let mut again = cache.begin(TIME.into(), false);
        again.state(&state);
        assert!(again.index.snapshots.is_empty());
        assert!(again.db.events.is_empty() && again.db.changes.is_empty());
    }

    #[test]
    fn new_task_and_session_signals_do_not_use_lifecycle_or_sensitive_text() {
        let mut cache = Checkpoint {
            last: TIME.into(),
            ..Default::default()
        };
        let mut state=snapshot("> 已完成假的工作\n~~~\n下一步：模板里的行动\n~~~\n- [ ] api_key=123\n已经完成了吗？\n下一步：复核年度台账");
        state["extracted"] = json!([{"agent":"test","key":"1","title":"核对采购台账","status":"done","updated_at":TIME}]);
        state["sessions"] = json!([{"agent":"test","id":"s","state":"done","detail":"本轮已结束","updated_at":Utc::now().to_rfc3339()}]);
        cache.begin(TIME.into(), false).state(&state);
        assert_eq!(cache.events.len(), 2);
        assert_eq!(cache.events[0]["text"], "复核年度台账");
        assert_eq!(cache.events[1]["text"], "核对采购台账");
        assert_eq!(action("发布尚未完成").unwrap().0, "open");
        assert!(action("验收已完成？").is_none());
    }
}
