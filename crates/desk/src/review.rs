//! Local incremental evidence. Never write to a client workspace, and never
//! treat a turn ending or a file timestamp as a completion receipt.
use crate::{artifacts, handoff, App};
use anyhow::{ensure, Result};
use chrono::{DateTime, Local, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const PERIOD: u64 = 120;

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
}

#[derive(Default, Serialize, Deserialize)]
struct Cursor {
    stamp: String,
    hashes: Vec<u64>,
}

fn hash(s: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}
fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn rows(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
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
        let mut code = false;
        for line in content.lines() {
            if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
                code = !code;
                continue;
            }
            if !code && !line.trim_start().starts_with('>') {
                evidence.line(line, "");
            }
        }
        evidence
    }
    fn session(s: &Value) -> Self {
        let agent = field(s, "agent");
        let id = field(s, "id");
        let (messages, paths) = handoff::review_lines(agent, id);
        let mut evidence = Self {
            paths,
            ..Self::default()
        };
        let mut request = String::new();
        for (user, message) in messages {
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
                evidence.line(&message, if user { "" } else { &request });
            }
        }
        evidence.line(field(s, "detail"), "");
        evidence
    }
}

struct Batch<'a> {
    db: &'a mut Checkpoint,
    first: bool,
    sweep: bool,
    now: String,
    touched: HashSet<String>,
    paths: HashSet<String>,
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
        if !self.sweep && old.is_some_and(|c| c.stamp == stamp) {
            return;
        }
        let Some(evidence) = read() else { return };
        let changed = old.is_none_or(|c| c.stamp != stamp);
        let previous: HashSet<_> = old
            .into_iter()
            .flat_map(|c| c.hashes.iter().copied())
            .collect();
        let mut hashes = Vec::new();
        let mut seen = HashSet::new();
        let mut references = vec![];
        for raw in evidence.paths.into_iter().take(64) {
            if let Some(path) = artifacts::published_file(&raw).filter(|p| reviewable(p)) {
                if self.db.files.len() < 4096 || self.db.files.contains_key(&path) {
                    self.paths.insert(path.clone());
                    if references.len() < 8 {
                        references.push(path);
                    }
                }
            }
        }
        if changed && !self.first {
            self.db.changed += 1;
            self.db.changes.insert(key.clone(), self.now.clone());
        }
        let source = format!("{:016x}", hash(&key));
        origin["source"] = json!(source);
        origin["files"] = json!(references);
        for part in evidence
            .parts
            .into_iter()
            .rev()
            .take(256)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            let digest = hash(part.to_string());
            if !seen.insert(digest) {
                continue;
            }
            hashes.push(digest);
            if self.first || previous.contains(&digest) {
                continue;
            }
            let mut event = origin.clone();
            event["kind"] = part["kind"].clone();
            event["text"] = part["text"].clone();
            event["request"] = part["request"].clone();
            event["seen"] = json!(self.now);
            self.db.events.push(event);
        }
        self.db.sources.insert(key, Cursor { stamp, hashes });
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
                let stamp = hash(field(d, "content")).to_string();
                let context = text(field(d, "title")).unwrap_or_default();
                self.observe(key,stamp,json!({"agent":agent,"workspace":workspace,"path":path,"context":context,"at":d["captured_at"],"session":field(d,"session")}),
                    ||Some(Evidence::memory(field(d,"content"))));
            }
        }
        for s in rows(&state["sessions"]) {
            let agent = field(s, "agent");
            let id = field(s, "id");
            let updated = field(s, "updated_at");
            if field(s, "title").starts_with("子 Agent · ")
                || field(s, "detail").starts_with("来自 MCP 任务引用")
            {
                continue;
            }
            let k = json!(["session", agent, id]).to_string();
            let stamp = hash((
                updated,
                field(s, "state"),
                field(s, "detail"),
                &s["messages"],
            ))
            .to_string();
            // Avoid importing distant history as fresh evidence on the first
            // pass or when an old archive enters a client's display window.
            let recent = updated.parse::<DateTime<Utc>>().is_ok_and(|t| {
                t >= Utc::now() - chrono::Duration::days(2)
                    || self
                        .db
                        .last
                        .parse::<DateTime<Utc>>()
                        .is_ok_and(|last| t >= last)
            });
            if !recent && !self.db.sources.contains_key(&k) {
                self.db.sources.insert(
                    k.clone(),
                    Cursor {
                        stamp: stamp.clone(),
                        hashes: vec![],
                    },
                );
            }
            if !recent && self.db.sources.get(&k).is_some_and(|c| c.stamp == stamp) {
                self.touched.insert(k);
                continue;
            }
            let context = text(field(s, "title")).unwrap_or_default();
            self.observe(
                k,
                stamp,
                json!({"agent":agent,"session":id,"at":updated,"context":context}),
                || Some(Evidence::session(s)),
            );
        }
        for tasks in [&state["extracted"], &state["hub"]["tasks"]] {
            for t in rows(tasks) {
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
                self.observe(
                    k,
                    hash(t.to_string()).to_string(),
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
                if self.db.files.len() < 4096 {
                    self.db.files.entry(path).or_default();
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
) -> Result<Vec<(String, PathBuf, String)>> {
    let config = dir.join("review-roots.json");
    if !config.try_exists()? {
        return Ok(vec![]);
    }
    ensure!(
        crate::myagents::regular_path(&config, false) && config.metadata()?.len() <= 64 * 1024,
        "复盘目录配置无效"
    );
    let roots: Vec<Root> = serde_json::from_slice(&fs::read(config)?)?;
    let mut result = vec![];
    for root in roots.into_iter().take(32) {
        if !crate::cli::directory(&root.path) {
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
            if !crate::cli::directory(&folder) {
                continue;
            }
            for entry in fs::read_dir(folder)?.take(1024).flatten() {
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
            if !crate::cli::directory(&folder) {
                continue;
            }
            for entry in fs::read_dir(&folder)?.take(1500).flatten() {
                let p = entry.path();
                if p.extension().is_some_and(|e| e == "md") {
                    files.push(p);
                }
            }
        }
        for path in files {
            if !crate::myagents::regular_path(&path, false) {
                continue;
            }
            let meta = path.metadata()?;
            if meta.len() > 2 * 1024 * 1024 {
                continue;
            }
            result.push((
                root.agent.clone(),
                path,
                DateTime::<Utc>::from(meta.modified()?)
                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            ));
        }
    }
    Ok(result)
}

impl Checkpoint {
    fn begin(&mut self, now: String, sweep: bool) -> Batch<'_> {
        self.changed = 0;
        let first = self.last.is_empty();
        Batch {
            db: self,
            first,
            sweep,
            now,
            touched: HashSet::new(),
            paths: HashSet::new(),
        }
    }
    fn public(&self) -> Value {
        json!({"last":self.last,"sweep":self.sweep,"changed":self.changed,"sources":self.sources.len(),"files":self.files.len(),"events":self.events})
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

pub(crate) fn tick(app: &App) -> Result<()> {
    // The two checkpoints are independent. A missing client or a malformed
    // manifest must never prevent ordinary task reconciliation.
    let _ = crate::capabilities::refresh(app, false);
    let mut cache = Checkpoint::load(&app.local.lock().unwrap())?;
    let now = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let today = Local::now().date_naive().to_string();
    let sweep = cache.sweep != today;
    let mut outputs = HashSet::new();
    let files = project_files(&app.dir, &mut outputs)?;
    let roots_changed = files.iter().any(|(_, path, stamp)| {
        cache
            .sources
            .get(&format!("disk:{}", path.display()))
            .is_none_or(|c| c.stamp != *stamp)
    });
    if sweep || roots_changed {
        app.hub_request("memory/scan", Some(&json!({})))?;
    }
    let state = app.state(&json!({"capRev":"skip"}))?;
    let mut batch = cache.begin(now.clone(), sweep);
    batch.paths.extend(outputs);
    batch.state(&state);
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
            || Some(Evidence::memory(&fs::read_to_string(&path).ok()?)),
        );
    }
    batch.check_files();
    if sweep {
        batch.db.sources.retain(|k, _| batch.touched.contains(k));
        batch.db.sweep = today;
        let keep = Utc::now() - chrono::Duration::days(45);
        batch
            .db
            .changes
            .retain(|_, stamp| stamp.parse::<DateTime<Utc>>().is_ok_and(|t| t >= keep));
    }
    let last = std::mem::replace(&mut cache.last, now);
    if cache.events.len() > 2048 {
        cache.events.drain(..cache.events.len() - 2048);
    }
    {
        // A headless catch-up can overlap the timer. The slower pass must
        // never overwrite the newer cursor or duplicate its receipts.
        let mut conn = app.local.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let stored = Checkpoint::load(&tx)?;
        if stored.last == last {
            cache.save(&tx)?;
        } else {
            cache = stored;
        }
        tx.commit()?;
    }
    *app.review.lock().unwrap() = cache.public();
    Ok(())
}

pub(crate) fn start(app: &Arc<App>) {
    let app = Arc::downgrade(app);
    std::thread::spawn(move || loop {
        {
            let Some(app) = app.upgrade() else { break };
            if tick(&app).is_err() {
                crate::diagnostics::event("review_failed");
                let mut state = app.review.lock().unwrap();
                if state.is_null() {
                    *state = json!({"events":[]});
                }
                state["error"] = json!("本轮复盘未完成，稍后自动重试");
            }
        }
        std::thread::sleep(Duration::from_secs(PERIOD));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    const TIME: &str = "2026-12-18T04:00:00.000Z";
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
