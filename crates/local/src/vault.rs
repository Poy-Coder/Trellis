//! Vault files are authoritative. SQLite contains only disposable projections.
use crate::{files::*, privacy, storage};
use anyhow::{bail, ensure, Context, Result};
use chrono::Utc;
use hub_core::{ExperienceCard, ExperienceStatus, SourceRef};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

#[derive(Debug, Clone)]
pub struct Vault {
    pub root: PathBuf,
    pub data: PathBuf,
    pub device: String,
    state: PathBuf,
}
#[path = "vault_browse.rs"]
mod browse;
#[path = "vault_events.rs"]
mod events;
#[path = "vault_index.rs"]
mod index;
pub use browse::Browse;
#[path = "vault_switch.rs"]
mod switching;
pub use switching::SwitchPlan;
#[path = "vault_transfer.rs"]
mod transfer;
pub use transfer::MigrationPlan;
pub(crate) use transfer::SnapshotCheck;

/// Input includes cache hits and writes. Total is the client's own counter
/// when available. Never add cached or reasoning tokens to an inclusive count.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub total: u64,
}
impl TokenUsage {
    pub fn combine(self, other: Self) -> Self {
        Self {
            input: self.input.saturating_add(other.input),
            output: self.output.saturating_add(other.output),
            cache_read: self.cache_read.saturating_add(other.cache_read),
            cache_write: self.cache_write.saturating_add(other.cache_write),
            total: self.total.saturating_add(other.total),
        }
    }
}

#[test]
fn sessions_without_usage_stay_unmetered() {
    let old = r#"{"id":"legacy","agent":"doubao","updated_at":"2026-01-02"}"#;
    let mut s: Session = serde_json::from_str(old).unwrap();
    assert_eq!(s.tokens, None);
    assert!(serde_json::to_value(&s).unwrap().get("tokens").is_none());
    s.tokens = Some(TokenUsage {
        input: 5,
        output: 2,
        cache_read: 3,
        cache_write: 1,
        total: 7,
    });
    assert_eq!(
        serde_json::from_value::<Session>(serde_json::to_value(&s).unwrap())
            .unwrap()
            .tokens,
        s.tokens
    );
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Session {
    #[serde(alias = "id")]
    pub session_id: String,
    pub agent: String,
    pub title: String,
    #[serde(alias = "updated_at")]
    pub date: String,
    pub project: String,
    pub workspace: String,
    pub remote: String,
    pub digest: String,
    pub references: Vec<String>,
    pub model_digest: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub child: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<TokenUsage>,
}
impl Session {
    pub fn derived(&self) -> bool {
        // Older Codex imports used this reserved display prefix before
        // the index flag was persisted. Explicit flags always take priority.
        self.child
            .unwrap_or_else(|| self.agent == "codex" && self.title.starts_with("子 Agent · "))
    }
}
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Memory {
    pub agent: String,
    pub path: String,
    pub project: String,
    pub session_id: String,
    pub date: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
    #[serde(alias = "content")]
    pub text: String,
}
// Resolve CLI aliases against paths from this device only, without opening
// client files or equating documents just because their bodies are identical.
fn merge_memories(rows: Vec<Memory>) -> Vec<Memory> {
    use std::hash::{Hash, Hasher};
    let mut aliases = BTreeMap::new();
    for m in &rows {
        if m.path.starts_with("cli:") {
            continue;
        }
        let Some(file) = m.path.rsplit(['/', '\\']).next().filter(|x| !x.is_empty()) else {
            continue;
        };
        for path in [
            m.path.clone(),
            m.path.replace('\\', "/"),
            m.path.replace('/', "\\"),
        ] {
            let mut h = siphasher::sip::SipHasher13::new();
            path.hash(&mut h);
            aliases.insert(
                format!("cli:{}:{:016x}/{file}", m.agent, h.finish()),
                m.path.clone(),
            );
        }
    }
    let mut merged = BTreeMap::new();
    for mut m in rows {
        let cli = m.path.starts_with("cli:");
        if let Some(path) = aliases.get(&m.path) {
            m.path.clone_from(path);
        } else if let Some(file) = m.path.strip_prefix(&format!("cli:{}:", m.agent)) {
            if file.starts_with('/') || file.as_bytes().get(1) == Some(&b':') {
                m.path = file.to_owned();
            }
        }
        if m.sources.is_empty() && !m.path.is_empty() {
            m.sources.push(if cli { "CLI" } else { "文件" }.into());
        }
        let mut path = m.path.clone();
        if path.as_bytes().get(1) == Some(&b':') || path.starts_with(r"\\?\") {
            path = path
                .trim_start_matches(r"\\?\")
                .replace('\\', "/")
                .to_lowercase();
        }
        let project = match m.project.as_str() {
            "全局指令" | "长期记忆" if !m.path.starts_with("cli:") => "",
            other => other,
        };
        let key = (
            m.agent.clone(),
            path,
            m.session_id.clone(),
            project.to_owned(),
            if m.path.is_empty() {
                m.text.clone()
            } else {
                String::new()
            },
        );
        if let Some(mut old) = merged.remove(&key) {
            let old: &mut Memory = &mut old;
            if old.date > m.date {
                std::mem::swap(old, &mut m);
            }
            if m.project.is_empty() {
                m.project.clone_from(&old.project);
            }
            m.sources.append(&mut old.sources);
            m.sources.sort();
            m.sources.dedup();
        }
        merged.insert(key, m);
    }
    merged
        .into_values()
        .map(|mut m| {
            if m.sources.len() == 1 {
                m.sources.clear();
            }
            m
        })
        .collect()
}
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Artifact {
    pub agent: String,
    pub session_id: String,
    pub date: String,
    pub project: String,
    pub path: String,
    pub size: u64,
    pub hash: String,
    pub kind: String,
    pub status: String,
}
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Capability {
    pub agent: String,
    pub name: String,
    pub kind: String,
    pub path: String,
    pub fingerprint: String,
    pub bytes: u64,
    pub last_used: String,
    pub issues: Vec<String>,
}
impl Capability {
    pub fn cleanup_issue(&self) -> bool {
        self.issues.iter().any(|s| {
            matches!(s.as_str(), "broken" | "duplicate" | "high_chars")
                || (s == "unused_90d" && !self.last_used.is_empty())
        })
    }
    pub fn shared_skill(&self) -> bool {
        self.kind == "skill"
            && (self.agent == "shared"
                || self
                    .path
                    .replace('\\', "/")
                    .to_lowercase()
                    .contains(".agents/skills/"))
    }
}
#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TimelineEvent {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
    pub agent: String,
    pub session_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub date: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub project: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    pub line: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub role: String,
    pub digest: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
}
impl TimelineEvent {
    pub fn validate(&self) -> Result<()> {
        name(&self.agent)?;
        ensure!(
            !self.session_id.is_empty()
                && self.session_id.len() <= 512
                && !self.digest.is_empty()
                && self.digest.len() <= 32768
                && self.body.len() <= 65536
                && self.line > 0,
            "事件缺少来源或超限"
        );
        ensure!(
            self.date.len() <= 128
                && self.project.len() <= 4096
                && self.kind.len() <= 512
                && self.role.len() <= 512
                && self.source.len() <= 32768,
            "事件元数据超限"
        );
        Ok(())
    }
}
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Batch {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<TimelineEvent>,
    pub agents: Vec<String>,
    pub sessions: Vec<Session>,
    pub memories: Vec<Memory>,
    pub artifacts: Vec<Artifact>,
    pub capabilities: Vec<Capability>,
    pub aliases: BTreeMap<String, String>,
}
#[derive(Debug, Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct ProjectMap {
    pub remote: String,
    pub aliases: Vec<String>,
}
#[derive(Debug, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Project {
    pub name: String,
    pub summary: String,
    pub decisions: Vec<String>,
    pub host: String,
    pub port: Option<u16>,
    pub directory: String,
    pub service: String,
    pub commands: Vec<String>,
    pub credentials: Vec<Location>,
}
#[derive(Debug, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Location {
    pub name: String,
    pub location: String,
    pub devices: Vec<String>,
    pub agents: Vec<String>,
}
#[derive(Debug, Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct Notice {
    pub id: String,
    pub kind: String,
    pub target: String,
    pub reason: String,
    pub replacement: Option<String>,
    pub restorable: bool,
    pub at: String,
    pub project: String,
    pub agents: Vec<String>,
    pub sessions: Vec<Value>,
    pub stale_memory_refs: Vec<Value>,
    pub acknowledgements: BTreeMap<String, Value>,
    pub restored: bool,
}
pub fn normalize_remote(s: &str) -> String {
    let x = s
        .trim()
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('/')
        .trim_end_matches(".git");
    let x = x.split_once("://").map_or(x, |(_, p)| p);
    x.rsplit('@')
        .next()
        .unwrap_or("")
        .replace(':', "/")
        .to_lowercase()
}
fn basename(s: &str) -> String {
    s.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .trim()
        .to_lowercase()
}
fn filter(s: &str, q: &str) -> bool {
    s.to_lowercase().contains(&q.to_lowercase())
}
fn val<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
pub fn date_of(s: &str) -> &str {
    s.get(..10).unwrap_or(s)
}
/// Group offset timestamps by the calendar shown on this desktop. A bare
/// YYYY-MM-DD already denotes a day, not an instant at midnight UTC.
pub fn local_time(s: &str) -> Option<chrono::NaiveDateTime> {
    if let Ok(time) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(time.with_timezone(&chrono::Local).naive_local());
    }
    for pattern in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(time) = chrono::NaiveDateTime::parse_from_str(s, pattern) {
            return Some(time);
        }
    }
    chrono::NaiveDate::parse_from_str(date_of(s), "%Y-%m-%d")
        .ok()?
        .and_hms_opt(0, 0, 0)
}
pub fn local_day(s: &str) -> Option<chrono::NaiveDate> {
    local_time(s).map(|d| d.date())
}
pub fn range(date: &str, since: &str, until: &str) -> bool {
    if since.is_empty() && until.is_empty() {
        return true;
    }
    let Some(day) = local_day(date) else {
        return false;
    };
    (since.is_empty() || local_day(since).is_some_and(|first| day >= first))
        && (until.is_empty() || local_day(until).is_some_and(|last| day <= last))
}
impl Vault {
    pub fn open(data: &Path) -> Result<Self> {
        let data = std::path::absolute(data)?;
        let cfg = data.join("vault-path.txt");
        let root = if cfg.try_exists()? {
            let selected = PathBuf::from(text(&cfg)?.trim());
            ensure!(
                storage::directory(&selected)? && selected.join("vault.json").try_exists()?,
                "已选 Vault 不可用。请检查磁盘或同步目录，未创建替代库"
            );
            selected
        } else {
            data.join("vault")
        };
        Self::at(&data, &root)
    }
    pub fn configure(data: &Path, root: &Path) -> Result<Self> {
        let v = Self::at(data, root)?;
        atomic(
            &v.data.join("vault-path.txt"),
            root.to_str().context("目录编码不支持")?,
        )?;
        Ok(v)
    }
    pub fn at(data: &Path, root: &Path) -> Result<Self> {
        Self::validate_location(data, root)?;
        dir(data)?;
        dir(root)?;
        let _guard = lock(&data.join("vault.lock"))?;
        let file = data.join("device-id");
        if !file.try_exists()? {
            atomic(&file, format!("{}-{}", std::env::consts::OS, &id()[..12]))?;
        }
        let device = text(&file)?.trim().to_string();
        name(&device)?;
        ensure!(!device.starts_with("remote-"), "设备编号保留");
        let mut v = Self {
            root: root.to_owned(),
            data: data.to_owned(),
            device,
            state: data.to_owned(),
        };
        let _lock = v.guard()?;
        let metadata = root.join("vault.json");
        if metadata.try_exists()? {
            Self::read_id(root)?;
        }
        for sub in ["projects", "reviews", "experiences", "devices"] {
            dir(&root.join(sub))?;
        }
        for (file, value) in [
            (
                "vault.json",
                json!({"vault_id":id(),"schema_version":2,"created_at":now()}),
            ),
            ("projects.json", json!({})),
            ("agents-registry.local.json", json!([])),
        ] {
            let p = root.join(file);
            check(&p)?;
            if !p.try_exists()? {
                save(&p, &value)?;
            }
        }
        let id = Self::read_id(root)?;
        v.state = Self::state_dir(data, &id)?;
        if !root.join("me.md").try_exists()? {
            atomic(&root.join("me.md"),"# 个人说明\n\n我在家里和另一台电脑上交替工作，也会让不同的 AI 接续同一个项目。请用中文，先给结论，再说明关键依据、风险和下一步。接手前先看项目档案、已验证的经验和相关会话，区分我确认过的决定与尚待核实的推测。两台设备的目录、工具版本和访问权限可能不同，操作前请核对当前设备与实际路径。\n\n涉及删除、覆盖或对外发送时，请先确认授权范围，保留可恢复的原件。凭据只记录存放位置，不展示内容。请勿把本说明写入其他客户端的私有记忆。完成后简述改动、验证结果和未解决的问题。\n")?;
        }
        Ok(v)
    }
    pub(crate) fn guard(&self) -> Result<fs::File> {
        lock(&self.root.join(".trellis.lock"))
    }
    pub fn me(&self) -> Result<String> {
        let p = self.root.join("me.md");
        if !p.try_exists()? {
            return Ok(String::new());
        }
        let s = text(&p)?;
        if privacy::credential_in(&s) {
            return Ok("〔个人说明中检测到疑似凭据，已暂停注入。请在 Trellis 中核对。〕".into());
        }
        let mut result = clip(&s, 1200);
        if s.len() > result.len() {
            result.push_str("\n[个人说明过长，仅展示前 1200 字符]");
        }
        Ok(result)
    }
    pub fn read_note(&self, rel: &str) -> Result<String> {
        ensure!(
            rel == "me.md" || rel.starts_with("reviews/") || rel.starts_with("projects/"),
            "未知文档"
        );
        // Local editors must still let the owner repair an unsafe note.
        if rel.starts_with("projects/") {
            return Ok(String::from_utf8(portable_bytes(&self.root, rel)?)?);
        }
        ensure!(portable(rel), "未知文档");
        text(&path(&self.root, Path::new(rel))?)
    }
    pub fn save_note(&self, rel: &str, original: &str, body: &str) -> Result<()> {
        let _g = self.guard()?;
        ensure!(
            rel == "me.md" || rel.starts_with("reviews/") || rel.starts_with("projects/"),
            "只读文档"
        );
        ensure!(
            self.read_note(rel)? == original,
            "文件已从外部修改，请重新打开核对"
        );
        check_content(rel, body)?;
        atomic(&self.root.join(rel), body)
    }
    /// Start from user-edited Markdown and never replace an existing project.
    pub fn create_project(&self, key: &str, body: &str) -> Result<String> {
        let rel = format!("projects/{}.md", name(key.trim())?);
        ensure!(
            portable(&rel) && !body.trim().is_empty(),
            "项目名称或正文无效"
        );
        check_content(&rel, body)?;
        let _guard = self.guard()?;
        let file = path(&self.root, Path::new(&rel))?;
        ensure!(!file.try_exists()?, "项目档案已存在，请在列表中选择它");
        stage(&file, body)?.persist_noclobber(&file)?;
        Ok(rel)
    }
    pub fn notices(&self, device: &str) -> Result<Vec<Notice>> {
        lines(&self.slot(device)?.join("cleanup-ledger.jsonl"))
    }
    pub fn device_label(&self, device: &str) -> String {
        let demo = self.data.ends_with("demo-v2");
        if !demo && !device.starts_with("remote-") {
            if let Some(label) = self.custom_label(device) {
                return label;
            }
        }
        if device == self.device {
            return if demo { "家里电脑" } else { "本机" }.into();
        }
        if demo && device == "office" {
            return "单位工作机".into();
        }
        if let Some(agent) = device.strip_prefix("remote-") {
            return format!(
                "远程 · {}",
                crate::clients::builtin(agent).map_or(agent, |a| a.name.as_str())
            );
        }
        if let Some((os, suffix)) = device.rsplit_once('-') {
            if suffix.len() == 12 && suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
                let n = self
                    .devices()
                    .unwrap_or_default()
                    .iter()
                    .position(|id| id == device)
                    .unwrap_or(0)
                    + 1;
                return format!(
                    "{} 设备 {n}",
                    match os {
                        "windows" => "Windows",
                        "macos" => "Mac",
                        _ => os,
                    }
                );
            }
        }
        device.into()
    }
    fn custom_label(&self, device: &str) -> Option<String> {
        let meta: Value = load(&self.slot(device).ok()?.join("device.json")).ok()?;
        let label = val(&meta, "name").trim();
        (label != device
            && !label.is_empty()
            && label.chars().count() <= 24
            && !label.chars().any(char::is_control)
            && !privacy::sensitive(label))
        .then(|| label.to_owned())
    }
    pub fn rename_local(&self, label: &str) -> Result<()> {
        let label = label.trim();
        ensure!(
            !label.is_empty()
                && label.chars().count() <= 24
                && !label.chars().any(char::is_control),
            "设备名称应为 1 至 24 个字符"
        );
        plain(label)?;
        let _guard = self.guard()?;
        let file = self.slot(&self.device)?.join("device.json");
        let mut meta: Value = if file.try_exists()? {
            load(&file)?
        } else {
            json!({"device_id":self.device,"os":std::env::consts::OS,"agents":[],"aliases":{}})
        };
        ensure!(
            meta["device_id"] == self.device,
            "设备编号不匹配，未更改名称"
        );
        meta["name"] = json!(label);
        save(&file, &meta)
    }
    pub fn last_seen(&self, device: &str) -> Result<String> {
        let file = self.slot(device)?.join("device.json");
        if !file.try_exists()? {
            return Ok(String::new());
        }
        Ok(val(&load(&file)?, "last_sync").into())
    }
    pub fn devices(&self) -> Result<Vec<String>> {
        let mut list = vec![];
        for p in children(&self.root.join("devices"))? {
            if p.is_dir() {
                list.push(
                    name(p.file_name().unwrap().to_str().context("设备标识无效")?)?.to_owned(),
                );
            }
        }
        Ok(list)
    }
    pub fn slot(&self, device: &str) -> Result<PathBuf> {
        path(&self.root, &Path::new("devices").join(name(device)?))
    }
    /// Summaries and ownership checks need no Markdown bodies or tool snapshots.
    pub fn activity(&self, device: &str) -> Result<Batch> {
        let root = self.slot(device)?;
        let mut batch = Batch {
            sessions: lines(&root.join("sessions.jsonl"))?,
            events: self.events(device, None)?,
            artifacts: lines(&root.join("artifacts.jsonl"))?,
            ..Default::default()
        };
        if root.join("device.json").try_exists()? {
            let meta: Value = load(&root.join("device.json"))?;
            batch.agents = serde_json::from_value(meta["agents"].clone()).unwrap_or_default();
            batch.aliases = serde_json::from_value(meta["aliases"].clone()).unwrap_or_default();
        }
        Ok(batch)
    }
    pub fn snapshot(&self, device: &str) -> Result<Batch> {
        let mut batch = self.activity(device)?;
        let root = self.slot(device)?;
        if root.join("capabilities.json").try_exists()? {
            batch.capabilities = load(&root.join("capabilities.json"))?;
        }
        batch.memories = self.memories(device, |_| true)?;
        Ok(batch)
    }
    pub fn record(&self, batch: Batch) -> Result<()> {
        self.record_with(batch, |_, _| Ok(()))
    }
    pub fn record_with(
        &self,
        batch: Batch,
        progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<()> {
        self.record_as(None, batch, progress)
    }
    pub fn remote(&self, agent: &str, batch: Batch) -> Result<()> {
        ensure!(crate::supports_mcp(agent), "未注册客户端");
        self.record_as(Some(agent), batch, |_, _| Ok(()))
    }
    fn record_as(
        &self,
        agent: Option<&str>,
        mut batch: Batch,
        mut progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<()> {
        let _guard = self.guard()?;
        let device = agent.map_or_else(|| self.device.clone(), |a| format!("remote-{a}"));
        let root = self.slot(&device)?;
        events::migrate(&root)?;
        let mut prev = self.activity(&device)?;
        if agent.is_some()
            && batch.capabilities.is_empty()
            && root.join("capabilities.json").try_exists()?
        {
            prev.capabilities = load(&root.join("capabilities.json"))?;
        }
        let mut agents: BTreeSet<_> = prev.agents.drain(..).collect();
        if let Some(a) = agent {
            agents.insert(a.to_owned());
            batch.aliases.clear();
        } else {
            for a in &batch.agents {
                agents.insert(name(a)?.to_string());
            }
        }
        let mut assign = |a: &mut String| -> Result<()> {
            if let Some(server) = agent {
                *a = server.into();
            }
            agents.insert(name(a)?.to_owned());
            Ok(())
        };
        ensure!(
            agent.is_none() || batch.events.is_empty(),
            "外部写入不支持原生事件"
        );
        for event in &batch.events {
            event.validate()?;
        }
        for s in &mut batch.sessions {
            assign(&mut s.agent)?;
            if agent.is_some() {
                s.model_digest = false;
                s.tokens = None;
            }
            ensure!(
                !s.session_id.trim().is_empty()
                    && s.session_id.len() <= 512
                    && !s.title.trim().is_empty(),
                "缺少会话 ID 或标题"
            );
            if s.date.is_empty() {
                s.date = now()
            }
            chrono::NaiveDate::parse_from_str(date_of(&s.date), "%Y-%m-%d")?;
            s.title = clean(&s.title, 240);
            s.digest = clean(&s.digest, 680);
            s.project = clean(&s.project, 128);
            s.remote = normalize_remote(&s.remote);
            s.workspace = clean(&s.workspace, 1024);
            s.references.retain(|r| !privacy::sensitive(r));
            s.references.truncate(128);
        }
        for a in &mut batch.artifacts {
            assign(&mut a.agent)?;
            a.path = clean(&a.path, 2048);
            a.project = clean(&a.project, 256);
            a.kind = clean(&a.kind, 80);
            a.status = clean(&a.status, 80);
            if a.date.is_empty() {
                a.date = now()
            }
        }
        for c in &mut batch.capabilities {
            assign(&mut c.agent)?;
            c.path = clean(&c.path, 1024);
            c.name = clean(&c.name, 256);
            c.issues = c.issues.iter().map(|s| clean(s, 200)).collect();
        }
        for m in &mut batch.memories {
            assign(&mut m.agent)?;
            m.text = privacy::scrub(&m.text);
            m.path = clean(&m.path, 2048);
            m.project = clean(&m.project, 1024);
            if m.date.is_empty() {
                m.date = now()
            }
        }
        // Remote adapters may supply identifiers, metadata or nested aliases
        // that are not free text. Reject credentials there instead of silently
        // changing an identifier used for attribution.
        ensure!(
            !privacy::credential_in(&serde_json::to_string(&batch)?),
            "采集元数据疑似含有凭据，请检查来源"
        );
        let mut sessions = BTreeMap::new();
        for mut s in prev.sessions.into_iter().chain(batch.sessions) {
            let key = (s.agent.clone(), s.session_id.clone());
            if let Some(old) = sessions.get(&key) {
                let old: &Session = old;
                let ordering = match (
                    chrono::DateTime::parse_from_rfc3339(&old.date),
                    chrono::DateTime::parse_from_rfc3339(&s.date),
                ) {
                    (Ok(a), Ok(b)) => a.cmp(&b),
                    _ => old.date.cmp(&s.date),
                };
                if ordering.is_gt() {
                    continue;
                }
                if ordering.is_eq() && s.tokens.is_none() {
                    s.tokens = old.tokens;
                }
                if ordering.is_eq() && old.model_digest {
                    s.model_digest = true;
                    s.digest = old.digest.clone();
                }
            }
            sessions.insert(key, s);
        }
        let mut artifacts = BTreeMap::new();
        for a in prev.artifacts.into_iter().chain(batch.artifacts) {
            artifacts.insert((a.agent.clone(), a.session_id.clone(), a.path.clone()), a);
        }
        // Previous immutable objects already have content addresses. Merging
        // their index must not open, rehash and rewrite every old document.
        let mut memories = Vec::new();
        for m in lines::<Memory>(&root.join("memories/index.jsonl"))? {
            ensure!(crate::is_sha256(&m.text), "记忆索引损坏");
            memories.push(m);
        }
        let mut bodies = BTreeMap::new();
        for mut m in batch.memories {
            let digest = hash(&m.text);
            let body = std::mem::replace(&mut m.text, digest.clone());
            bodies.entry(digest).or_insert(body);
            memories.push(m);
        }
        // Stage immutable Markdown objects before changing any visible index.
        // Flushing small files individually can otherwise dominate the first scan.
        let mut entries = vec![];
        let mut pending = BTreeMap::new();
        for m in merge_memories(memories) {
            let file = path(&root, &PathBuf::from(format!("memories/{}.md", m.text)))?;
            if !pending.contains_key(&file) && !storage::regular(&file, false)? {
                pending.insert(
                    file,
                    bodies
                        .remove(&m.text)
                        .context("记忆原文缺失，保留原索引，请先完成同步")?,
                );
            }
            entries.push(m);
        }
        let pending = pending.into_iter().collect::<Vec<_>>();
        let mut staged = Vec::with_capacity(pending.len());
        for chunk in pending.chunks(8) {
            progress(staged.len(), pending.len())?;
            std::thread::scope(|scope| -> Result<()> {
                let jobs = chunk
                    .iter()
                    .map(|(file, body)| scope.spawn(move || stage(file, body.as_bytes())))
                    .collect::<Vec<_>>();
                for job in jobs {
                    staged.push(
                        job.join()
                            .map_err(|_| anyhow::anyhow!("写入记忆文件失败"))??
                            .into_temp_path(),
                    );
                }
                Ok(())
            })?;
        }
        progress(staged.len(), pending.len())?;
        // No cancellation between publishing the objects and their indexes.
        for (tmp, (file, _)) in staged.into_iter().zip(pending) {
            check(&file)?;
            tmp.persist_noclobber(file)?;
        }
        if !batch.events.is_empty() {
            // Replace complete timelines by source. Missing/unreadable clients retain their last snapshot.
            let refreshed: BTreeSet<_> = batch
                .events
                .iter()
                .map(|e| (&e.agent, &e.session_id))
                .collect();
            prev.events
                .retain(|e| !refreshed.contains(&(&e.agent, &e.session_id)));
            prev.events.append(&mut batch.events);
            events::write(&root, prev.events)?;
        }
        if !batch.capabilities.is_empty() || agent.is_none() {
            prev.capabilities = batch.capabilities;
        }
        prev.aliases.extend(batch.aliases);
        jsonl(
            &root.join("sessions.jsonl"),
            &sessions.into_values().collect::<Vec<_>>(),
        )?;
        jsonl(
            &root.join("artifacts.jsonl"),
            &artifacts.into_values().collect::<Vec<_>>(),
        )?;
        jsonl(&root.join("memories/index.jsonl"), &entries)?;
        save(&root.join("capabilities.json"), &prev.capabilities)?;
        let ledger = root.join("cleanup-ledger.jsonl");
        if !ledger.try_exists()? {
            atomic(&ledger, "")?;
        }
        let label = self.custom_label(&device).unwrap_or_else(|| device.clone());
        save(
            &root.join("device.json"),
            &json!({"device_id":device,"name":label,"os":if agent.is_some(){"remote"}else{std::env::consts::OS},"last_sync":now(),"agents":agents,"aliases":prev.aliases}),
        )
    }
    pub fn merged(&self) -> Result<Vec<(String, Batch)>> {
        self.collect_devices("", |device| self.snapshot(device))
    }
    pub(crate) fn report_activity(&self, only: &str) -> Result<Vec<(String, Batch)>> {
        self.collect_devices(only, |device| self.activity(device))
    }
    fn collect_devices(
        &self,
        only: &str,
        read: impl Fn(&str) -> Result<Batch>,
    ) -> Result<Vec<(String, Batch)>> {
        let map: BTreeMap<String, ProjectMap> = load(&self.root.join("projects.json"))?;
        self.project_devices(&map, only, read)
    }
    fn project_devices(
        &self,
        map: &BTreeMap<String, ProjectMap>,
        only: &str,
        mut read: impl FnMut(&str) -> Result<Batch>,
    ) -> Result<Vec<(String, Batch)>> {
        let mut sets = vec![];
        let mut origins = BTreeMap::new();
        for (k, r) in map {
            if !r.remote.is_empty() {
                origins.insert(normalize_remote(&r.remote), k.clone());
            }
        }
        for device in self
            .devices()?
            .into_iter()
            .filter(|id| only.is_empty() || id.eq_ignore_ascii_case(only))
        {
            let mut b = read(&device)?;
            let mut projects = BTreeMap::new();
            let resolve = |workspace: &str, project: &str| {
                let base = basename(if project.is_empty() {
                    workspace
                } else {
                    project
                });
                b.aliases
                    .get(workspace)
                    .cloned()
                    .or_else(|| {
                        map.iter()
                            .find(|(_, p)| {
                                p.aliases.iter().any(|a| {
                                    !a.is_empty()
                                        && (a == workspace
                                            || a == &format!("{device}:{workspace}")
                                            || a.to_lowercase() == base)
                                })
                            })
                            .map(|(key, _)| key.clone())
                    })
                    .unwrap_or(base)
            };
            for s in &mut b.sessions {
                s.project = resolve(&s.workspace, &s.project);
                if !s.remote.is_empty() {
                    let remote = normalize_remote(&s.remote);
                    s.project = origins
                        .entry(remote.clone())
                        .or_insert_with(|| basename(&remote))
                        .clone();
                }
            }
            for s in &b.sessions {
                if !s.project.is_empty() {
                    projects.insert(
                        (s.agent.as_str(), s.session_id.as_str()),
                        s.project.as_str(),
                    );
                }
            }
            let session_map: BTreeMap<_, _> = b
                .sessions
                .iter()
                .map(|s| ((&s.agent, &s.session_id), s))
                .collect();
            for e in &mut b.events {
                if let Some(s) = session_map.get(&(&e.agent, &e.session_id)).filter(|s| {
                    e.project == basename(&s.workspace) || e.project == basename(&s.remote)
                }) {
                    e.project = s.project.clone();
                } else if e.project.is_empty() {
                    if let Some(key) = projects.get(&(e.agent.as_str(), e.session_id.as_str())) {
                        e.project = (*key).into();
                    }
                } else {
                    e.project = resolve("", &e.project);
                }
            }
            // Attach related evidence to the same cross-device project. A
            // session ID is only meaningful inside its device and client.
            for (agent, session, project) in b
                .memories
                .iter_mut()
                .map(|m| (&m.agent, &m.session_id, &mut m.project))
                .chain(
                    b.artifacts
                        .iter_mut()
                        .map(|a| (&a.agent, &a.session_id, &mut a.project)),
                )
            {
                if let Some(resolved) = projects.get(&(agent.as_str(), session.as_str())) {
                    *project = (*resolved).to_owned();
                } else if !project.is_empty() {
                    *project = resolve(project, project);
                }
            }
            sets.push((device, b));
        }
        Ok(sets)
    }

    pub fn write_project(&self, key: &str, p: &Project) -> Result<()> {
        let _g = self.guard()?;
        let file = self
            .root
            .join("projects")
            .join(format!("{}.md", name(key)?));
        let mut body=format!("# {}\n\n{}\n\n## 关键决定\n\n{}\n\n## 环境与密钥位置索引\n\n### 运维配置\n\n主机 {}　端口 {}　服务 {}\n\n部署目录 {}\n\n{}\n\n### 凭据位置\n\n|凭据名称|位置|设备|Agent|\n|---|---|---|---|\n",
 p.name,p.summary,p.decisions.join("\n"),p.host,p.port.map(|v|v.to_string()).unwrap_or_default(),p.service,p.directory,p.commands.join("\n"));
        for value in [&p.name, &p.host, &p.directory, &p.service, &p.summary]
            .into_iter()
            .chain(&p.decisions)
            .chain(&p.commands)
        {
            plain(value)?;
        }
        for loc in &p.credentials {
            let place = loc.location.trim();
            check_location(place)?;
            for s in [&loc.name]
                .into_iter()
                .chain(&loc.devices)
                .chain(&loc.agents)
            {
                name(s)?;
                ensure!(
                    !s.starts_with("sk-")
                        && !s.contains("-----")
                        && !privacy::github_token_prefix(&s.to_lowercase()),
                    "凭据名称无效"
                );
            }
            body.push_str(&format!(
                "|{}|{}|{}|{}|\n",
                loc.name,
                place,
                loc.devices.join("、"),
                loc.agents.join("、")
            ));
        }
        check_project(&body)?;
        atomic(&file, body)
    }
    pub fn propose(
        &self,
        title: &str,
        body: &str,
        project: Option<String>,
        tags: Vec<String>,
        sources: Vec<SourceRef>,
    ) -> Result<ExperienceCard> {
        ensure!(
            !title.trim().is_empty()
                && !body.trim().is_empty()
                && title.len() <= 1024
                && body.len() <= 65536,
            "经验标题或正文无效"
        );
        plain(title)?;
        plain(body)?;
        let stamp = now();
        let c = ExperienceCard {
            id: format!("exp-{}-{}", Utc::now().format("%Y%m%d"), &id()[..12]),
            title: title.trim().into(),
            project,
            tags,
            sources,
            status: ExperienceStatus::Draft,
            created_at: stamp.clone(),
            updated_at: stamp.clone(),
            markdown: body.to_owned(),
        };
        let _g = self.guard()?;
        let path = self
            .root
            .join("experiences")
            .join(format!("{}-{}.md", date_of(&stamp), c.id));
        write_card(&path, &c)?;
        Ok(c)
    }
    fn entries(&self, issues: &mut Vec<String>) -> Result<Vec<(PathBuf, ExperienceCard)>> {
        let mut found = BTreeSet::new();
        let mut duplicates = BTreeSet::new();
        let mut out = vec![];
        for path in children(&self.root.join("experiences"))? {
            if path.extension().is_some_and(|v| v == "md") {
                let Ok(c) = text(&path).and_then(|s| parse_card(&s)) else {
                    issues.push(format!("经验格式错误 · {}", path.display()));
                    continue;
                };
                if !found.insert(c.id.clone()) {
                    duplicates.insert(c.id.clone());
                    issues.push(format!("经验 ID 重复 · {}", path.display()));
                }
                out.push((path, c));
            }
        }
        out.retain(|(_, c)| !duplicates.contains(&c.id));
        Ok(out)
    }
    fn readable_cards(&self, issues: &mut Vec<String>) -> Result<Vec<ExperienceCard>> {
        Ok(self.entries(issues)?.into_iter().map(|(_, c)| c).collect())
    }
    pub fn cards(&self) -> Result<Vec<ExperienceCard>> {
        let mut issues = vec![];
        let cards = self.readable_cards(&mut issues)?;
        if let Some(issue) = issues.first() {
            bail!("{issue}")
        }
        Ok(cards)
    }
    // Desktop only. The MCP surface never accepts a status change.
    pub fn edit_card(&self, c: ExperienceCard) -> Result<()> {
        self.save_card(c, None)
    }
    pub fn edit_card_checked(&self, original: &ExperienceCard, c: ExperienceCard) -> Result<()> {
        self.save_card(c, Some(original))
    }
    fn save_card(&self, mut c: ExperienceCard, original: Option<&ExperienceCard>) -> Result<()> {
        let _g = self.guard()?;
        let (path, old) = self
            .entries(&mut vec![])?
            .into_iter()
            .find(|(_, a)| a.id == c.id)
            .context("经验不存在")?;
        ensure!(
            old.updated_at == c.updated_at && original.is_none_or(|seen| *seen == old),
            "经验已从外部更改，请刷新后重新核对"
        );
        c.created_at = old.created_at;
        c.updated_at = Utc::now().to_rfc3339();
        write_card(&path, &c)
    }
    pub fn export_cards(&self, ids: &[String], file: &Path) -> Result<()> {
        let _guard = self.guard()?;
        let format = file
            .file_name()
            .and_then(|s| s.to_str())
            .context("文件名无效")?;
        ensure!(
            matches!(format, "AGENTS.md" | "CLAUDE.md" | "SKILL.md"),
            "不支持的格式"
        );
        check(file)?;
        ensure!(!file.try_exists()?, "请选择空的导出位置，以免覆盖已有规则");
        let mut out = String::new();
        if format == "SKILL.md" {
            out.push_str("---\nname: trellis-experience\ndescription: 处理相关项目时查阅已验证的工作经验和边界\n---\n\n");
        }
        let selected: BTreeSet<_> = ids.iter().collect();
        let mut count = 0;
        for c in self.cards()? {
            if c.status == ExperienceStatus::Verified
                && (selected.is_empty() || selected.contains(&c.id))
            {
                ensure!(shareable(&c), "所选经验疑似包含凭据，请先编辑");
                count += 1;
                out += &format!("# {}\n\n{}\n\n", c.title, c.markdown);
            }
        }
        ensure!(count > 0, "没有选中已验证的经验");
        ensure!(
            selected.is_empty() || count == selected.len(),
            "选中的经验已变化，请刷新后重新导出"
        );
        stage(file, out)?.persist_noclobber(file)?;
        Ok(())
    }
    pub fn search_history(&self, args: &Value) -> Result<Vec<Value>> {
        let mut out = vec![];
        let q = val(args, "query");
        let matches = |d: &str, a: &str, p: &str, date: &str| {
            [("device", d), ("agent", a), ("project", p)]
                .iter()
                .all(|(key, v)| val(args, key).is_empty() || val(args, key).eq_ignore_ascii_case(v))
                && range(date, val(args, "since"), val(args, "until"))
        };
        let batches = self.collect_devices(val(args, "device"), |d| {
            let mut batch = self.activity(d)?;
            batch.memories = self.memories(d, |m| {
                (val(args, "agent").is_empty() || m.agent.eq_ignore_ascii_case(val(args, "agent")))
                    && range(&m.date, val(args, "since"), val(args, "until"))
            })?;
            Ok(batch)
        })?;
        for (d, b) in batches {
            for e in &b.events {
                if matches(&d, &e.agent, &e.project, &e.date)
                    && q.split_whitespace().all(|term| {
                        [
                            &e.digest,
                            &e.body,
                            &e.project,
                            &e.kind,
                            &e.agent,
                            &e.session_id,
                            &e.source,
                        ]
                        .iter()
                        .any(|s| filter(s, term))
                            || b.artifacts.iter().any(|a| {
                                a.agent == e.agent
                                    && a.session_id == e.session_id
                                    && filter(&a.path, term)
                            })
                    })
                {
                    out.push(json!({"kind":"event","device":d,"agent":e.agent,"date":e.date,"session_id":e.session_id,"project":e.project,"title":e.kind,"digest":e.digest,"excerpt":excerpt(&e.body,q),"line":e.line,"source":e.source,"role":e.role}));
                }
            }
            for s in b.sessions {
                if matches(&d, &s.agent, &s.project, &s.date)
                    && q.split_whitespace().all(|term| {
                        [&s.title, &s.digest, &s.project, &s.agent, &s.session_id]
                            .iter()
                            .any(|v| filter(v, term))
                    })
                    && !privacy::credential_in(&s.title)
                    && !privacy::credential_in(&s.digest)
                {
                    out.push(json!({"kind":"session","device":d,"agent":s.agent,"date":s.date,"session_id":s.session_id,"project":s.project,"title":s.title,"digest":s.digest}));
                }
            }
            for m in b.memories {
                if matches(&d, &m.agent, &m.project, &m.date)
                    && q.split_whitespace().all(|term| {
                        [&m.text, &m.path, &m.project, &m.agent]
                            .iter()
                            .any(|v| filter(v, term))
                    })
                {
                    out.push(json!({"kind":"memory","device":d,"agent":m.agent,"date":m.date,"session_id":m.session_id,"project":m.project,"path":m.path,"excerpt":excerpt(&m.text,q)}));
                }
            }
        }
        for file in children(&self.root.join("projects"))? {
            if file.extension().is_none_or(|v| v != "md") {
                continue;
            }
            let key = file.file_stem().unwrap().to_string_lossy();
            let doc = text(&file)?;
            if check_project(&doc).is_err() {
                continue;
            }
            if matches("", "", &key, "") && (filter(&doc, q) || filter(&key, q)) {
                out.push(json!({"kind":"project","project":key,"path":format!("projects/{key}.md"),"excerpt":excerpt(&doc,q)}));
            }
        }
        // Mirrored files may have been edited outside the app. Check the
        // complete outgoing record, including paths and session identifiers.
        out.retain(|item| !privacy::credential_in(&item.to_string()));
        out.sort_by_cached_key(|item| std::cmp::Reverse(local_time(val(item, "date"))));
        out.truncate(100);
        Ok(out)
    }
    pub fn ledger(&self) -> Result<Vec<Notice>> {
        lines(&self.slot(&self.device)?.join("cleanup-ledger.jsonl"))
    }
    pub(crate) fn update_ledger(
        &self,
        change: impl FnOnce(&mut Vec<Notice>) -> Result<()>,
    ) -> Result<()> {
        let _g = self.guard()?;
        let mut ledger = self.ledger()?;
        change(&mut ledger)?;
        jsonl(
            &self.slot(&self.device)?.join("cleanup-ledger.jsonl"),
            &ledger,
        )
    }
    pub fn ack(&self, agent: &str, ids: &[String], memory_updated: bool) -> Result<usize> {
        self.acknowledge(agent, ids, memory_updated, false)
    }
    pub fn mark_informed(&self, agent: &str, id: &str) -> Result<()> {
        ensure!(!crate::supports_mcp(agent), "MCP 通知需要原端回执");
        ensure!(
            self.acknowledge(agent, &[id.to_owned()], false, true)? == 1,
            "此告知已更新，请刷新"
        );
        Ok(())
    }
    fn acknowledge(
        &self,
        agent: &str,
        ids: &[String],
        memory_updated: bool,
        manual: bool,
    ) -> Result<usize> {
        ensure!(!ids.is_empty(), "请选择清理通知");
        let mut count = 0;
        self.update_ledger(|rows| {
            for n in rows.iter_mut().filter(|n| {
                !n.restored && ids.contains(&n.id) && n.agents.iter().any(|a| a == agent)
            }) {
                if !n.acknowledgements.contains_key(agent) {
                    n.acknowledgements.insert(
                        agent.into(),
                        json!({"at":now(),"memory_updated":memory_updated,"manual":manual}),
                    );
                    count += 1;
                }
            }
            Ok(())
        })?;
        Ok(count)
    }
    pub fn tool(&self, agent: &str, tool: &str, args: &Value) -> Result<Value> {
        let q = val(args, "query");
        let project = val(args, "project");
        let tags = || -> Result<Vec<String>> {
            Ok(serde_json::from_value(
                args.get("tags").cloned().unwrap_or(json!([])),
            )?)
        };
        match tool {
            "get_briefing" | "search_experiences" => {
                let brief = tool == "get_briefing";
                let tags = tags()?;
                let mut cards = vec![];
                for c in self.readable_cards(&mut vec![])? {
                    if c.status != ExperienceStatus::Verified
                        || !shareable(&c)
                        || (!project.is_empty() && c.project.as_deref() != Some(project))
                        || !tags.iter().all(|s| c.tags.contains(s))
                        || !(filter(&c.title, q)
                            || filter(&c.markdown, q)
                            || c.tags.iter().any(|s| filter(s, q)))
                    {
                        continue;
                    }
                    let mut item = json!({"id":c.id,"title":c.title});
                    if !brief {
                        item["summary"] = json!(clip(&c.markdown, 560));
                        item["tags"] = json!(c.tags);
                        item["project"] = json!(c.project);
                    }
                    cards.push(item);
                }
                cards.reverse();
                cards.truncate(if brief { 24 } else { 80 });
                if brief {
                    let mut notices = vec![];
                    for mut n in self.ledger()?.into_iter().filter(|n| {
                        !n.restored
                            && n.agents.iter().any(|a| a == agent)
                            && !n.acknowledgements.contains_key(agent)
                    }) {
                        n.sessions.retain(|v| v["agent"] == agent);
                        n.stale_memory_refs
                            .retain(|v| v["agent"] == agent && v["model_stale"] != false);
                        for r in &mut n.stale_memory_refs {
                            if let Some(fields) = r.as_object_mut() {
                                fields.remove("line_revision");
                            }
                        }
                        n.agents = vec![agent.into()];
                        n.acknowledgements.clear();
                        if !privacy::credential_in(&serde_json::to_string(&n)?) {
                            notices.push(n);
                        }
                    }
                    let mut checklists = crate::cleanup::Engine::new(self)?.checklists(agent)?;
                    checklists.retain(|item| !privacy::credential_in(&item.to_string()));
                    Ok(
                        json!({"me":self.me()?,"experiences":cards,"cleanup_notices":notices,"cleanup_checklists":checklists}),
                    )
                } else {
                    Ok(json!({"experiences":cards}))
                }
            }
            "read_experience" => Ok(json!(self
                .readable_cards(&mut vec![])?
                .into_iter()
                .find(|c| c.id == val(args, "id")
                    && c.status == ExperienceStatus::Verified
                    && shareable(c))
                .context("没有可读的已验证经验")?)),
            "ack_cleanup_notice" => {
                let ids = serde_json::from_value::<Vec<String>>(args["cleanup_ids"].clone())?;
                let updated = args["memory_updated"] == true;
                let (verified, pending) =
                    crate::cleanup::Engine::new(self)?.verify(agent, &ids, updated)?;
                let acknowledged = self.ack(agent, &ids, updated)?;
                Ok(
                    json!({"acknowledged":acknowledged+verified,"verified":verified,"still_present":pending}),
                )
            }
            "search_work_history" => Ok(json!({"results":self.search_history(args)?})),
            "propose_experience" => {
                ensure!(args.get("status").is_none(), "不能设置验证状态");
                let card = self.propose(
                    val(args, "title"),
                    val(args, "markdown"),
                    args["project"].as_str().map(str::to_owned),
                    tags()?,
                    vec![SourceRef {
                        device: self.device.clone(),
                        agent: agent.into(),
                        session_id: val(args, "session_id").into(),
                        date: chrono::Local::now().date_naive().to_string(),
                    }],
                )?;
                Ok(json!({"id":card.id,"status":"draft"}))
            }
            _ => bail!("未知工具"),
        }
    }
    pub fn files(&self) -> Result<Vec<String>> {
        let mut list = vec![];
        let mut dirs = vec![self.root.clone()];
        while let Some(d) = dirs.pop() {
            for p in children(&d)? {
                let rel = p
                    .strip_prefix(&self.root)?
                    .to_str()
                    .context("路径无效")?
                    .replace('\\', "/");
                if rel == ".git" || rel.starts_with(".trellis") || rel == ".gitignore" {
                    continue;
                }
                if p.is_dir() {
                    if matches!(
                        rel.split('/').next(),
                        Some("experiences" | "projects" | "devices" | "reviews")
                    ) {
                        dirs.push(p)
                    }
                } else if portable(&rel) {
                    list.push(rel)
                }
            }
        }
        list.sort();
        Ok(list)
    }
    pub fn export_zip(&self, dest: &Path) -> Result<()> {
        self.export_zip_with(dest, None, |_, _| Ok(()))
    }
    pub fn import_zip(src: &Path, root: &Path) -> Result<()> {
        Self::import_zip_with(src, root, |_, _| Ok(()))
    }
    pub fn import_zip_with(
        src: &Path,
        root: &Path,
        mut progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<()> {
        check(root)?;
        ensure!(!root.try_exists()?, "请选择新的 Vault 目录");
        let parent = root.parent().unwrap();
        ensure!(storage::directory(parent)?, "目标父目录不存在");
        let staging = tempfile::tempdir_in(parent)?;
        let mut zip = ZipArchive::new(storage::open_regular(src)?)?;
        ensure!(zip.len() <= transfer::MAX_FILES, "迁移包文件过多");
        let mut budget = transfer::MAX_BYTES;
        let mut manifest = SnapshotCheck::default();
        let mut pending = Vec::new();
        let mut batch_bytes = 0;
        for i in 0..zip.len() {
            progress(i, zip.len())?;
            let mut item = zip.by_index(i)?;
            let rel = item.name()?.into_owned();
            ensure!(
                portable(&rel)
                    && item.enclosed_name().is_some()
                    && item.unix_mode().is_none_or(|m| m & 0o170000 != 0o120000),
                "迁移包路径不安全"
            );
            let p = path(staging.path(), Path::new(&rel))?;
            ensure!(!p.try_exists()?, "迁移包重名文件");
            let mut buf = vec![];
            let max = budget.min(64 * 1024 * 1024);
            item.by_ref().take(max + 1).read_to_end(&mut buf)?;
            ensure!(buf.len() as u64 <= max, "迁移包超过大小限制");
            budget -= buf.len() as u64;
            check_content(&rel, std::str::from_utf8(&buf)?)?;
            manifest.inspect(&rel, &buf)?;
            batch_bytes += buf.len();
            pending.push((p, buf));
            if pending.len() == 8 || batch_bytes >= 8 * 1024 * 1024 {
                transfer::stage_files(&mut pending)?;
                batch_bytes = 0;
            }
        }
        manifest.finish()?;
        transfer::stage_files(&mut pending)?;
        for device in children(&staging.path().join("devices"))? {
            events::migrate(&device)?;
        }
        progress(zip.len(), zip.len())?;
        ensure!(!root.try_exists()?, "目标目录已存在，未覆盖");
        fs::rename(staging.path(), root)?;
        Ok(())
    }
}
pub fn portable(rel: &str) -> bool {
    if matches!(
        rel,
        "vault.json" | "me.md" | "projects.json" | "agents-registry.local.json"
    ) {
        return true;
    }
    let parts: Vec<_> = rel.split('/').collect();
    if parts
        .iter()
        .any(|s| name(s).is_err() || crate::git_sync::excluded(s))
    {
        return false;
    }
    match parts.as_slice() {
        ["projects" | "experiences" | "reviews", file] => file.ends_with(".md"),
        ["devices", _, "device.json"
        | "sessions.jsonl"
        | "events.jsonl"
        | "capabilities.json"
        | "artifacts.jsonl"
        | "cleanup-ledger.jsonl"] => true,
        ["devices", _, "events", file] => events::valid_name(file),
        ["devices", _, "memories", file] => *file == "index.jsonl" || file.ends_with(".md"),
        _ => false,
    }
}
// Shared notes may have been edited outside Trellis. Accept credential labels
// only inside the location table. Never send a suspect note to a client.
fn is_location(place: &str) -> bool {
    place.contains(['\\', '/'])
        || ["keychain:", "manager:", "钥匙串:", "密码管理器:"]
            .iter()
            .any(|prefix| {
                place
                    .strip_prefix(prefix)
                    .is_some_and(|tail| !tail.trim().is_empty())
            })
}
fn check_location(place: &str) -> Result<()> {
    ensure!(
        is_location(place)
            && !place.contains(['=', '@', '|', '\n', '\r', '?'])
            && !place.contains("://"),
        "仅允许存放位置或凭据管理器条目名"
    );
    ensure!(
        !privacy::sensitive(&place.replace("密码管理器:", "")),
        "位置疑似包含凭据"
    );
    Ok(())
}
fn check_project(doc: &str) -> Result<()> {
    let mut locations = false;
    for line in doc.lines().map(str::trim) {
        if line.is_empty() {
            continue;
        }
        if line.starts_with('#') {
            locations = line.trim_start_matches('#').trim() == "凭据位置";
        }
        if line == "## 环境与密钥位置索引" || line == "### 凭据位置" {
            continue;
        }
        if line.len() > 1 && line.starts_with('|') && line.ends_with('|') {
            let cells: Vec<_> = line[1..line.len() - 1].split('|').map(str::trim).collect();
            if locations
                && (cells == ["凭据名称", "位置", "设备", "Agent"]
                    || (cells.len() == 4
                        && cells
                            .iter()
                            .all(|s| s.trim_matches(':').chars().all(|c| c == '-'))))
            {
                continue;
            }
            if cells.len() == 4 && (locations || is_location(cells[1])) {
                name(cells[0])?;
                check_location(cells[1])?;
                for word in cells[0].split_whitespace() {
                    ensure!(!privacy::opaque_token(word), "疑似凭据内容");
                }
                for label in cells[2..]
                    .iter()
                    .flat_map(|s| s.split(['、', ',', '，']))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    name(label)?;
                }
                plain(&cells[1..].join("|").replace("密码管理器:", ""))?;
                continue;
            }
        }
        ensure!(
            !locations,
            "凭据位置请按名称、位置、设备、Agent 四列填写，不记录明文"
        );
        plain(line)?;
    }
    Ok(())
}
pub(crate) fn check_content(rel: &str, value: &str) -> Result<()> {
    ensure!(!value.contains('\0'), "文档含无效字符 {rel}");
    if rel.starts_with("projects/") {
        check_project(value)?;
    } else {
        ensure!(
            !privacy::credential_in(value),
            "疑似包含明文凭据，请检查 {rel}"
        );
    }
    if rel.contains("/memories/") && rel.ends_with(".md") {
        ensure!(
            privacy::scrub(value) == value,
            "发现未脱敏记忆 {rel}，请重新采集"
        );
    }
    Ok(())
}
pub(crate) fn portable_bytes(root: &Path, rel: &str) -> Result<Vec<u8>> {
    ensure!(portable(rel), "文件不在同步范围");
    let p = path(root, Path::new(rel))?;
    let data = storage::read_limited(&p, 64 * 1024 * 1024)?;
    let value = std::str::from_utf8(&data)?;
    check_content(rel, value)?;
    Ok(data)
}
pub fn parse_card(raw: &str) -> Result<ExperienceCard> {
    let s = raw.replace("\r\n", "\n");
    let (header, body) = s
        .strip_prefix("---\n")
        .and_then(|s| s.split_once("\n---\n"))
        .context("缺少 YAML 元信息")?;
    let mut fields: Value = serde_yaml_ng::from_str(header)?;
    ensure!(fields.is_object(), "经验元信息应为字段表");
    fields["markdown"] = json!(body.trim_start_matches('\n'));
    let c: ExperienceCard = serde_json::from_value(fields)?;
    name(&c.id)?;
    Ok(c)
}
fn shareable(c: &ExperienceCard) -> bool {
    [&c.markdown, &c.title, &c.id, &c.created_at, &c.updated_at]
        .iter()
        .all(|v| !privacy::credential_in(v))
        && c.project
            .iter()
            .chain(&c.tags)
            .all(|v| !privacy::credential_in(v))
        && c.sources.iter().all(|s| {
            [&s.session_id, &s.device, &s.agent, &s.date]
                .iter()
                .all(|v| !privacy::credential_in(v))
        })
}
fn write_card(path: &Path, c: &ExperienceCard) -> Result<()> {
    ensure!(shareable(c), "经验中疑似含有凭据，请只记录存放位置");
    ensure!(
        !c.title.trim().is_empty()
            && !c.markdown.trim().is_empty()
            && c.title.len() <= 1024
            && c.markdown.len() <= 65536,
        "标题或正文为空或过长"
    );
    let mut fields = json!(c);
    fields.as_object_mut().unwrap().remove("markdown");
    // Obsidian users may have added their own metadata fields.
    if path.try_exists()? {
        let raw = text(path)?.replace("\r\n", "\n");
        let (header, _) = raw
            .strip_prefix("---\n")
            .and_then(|s| s.split_once("\n---\n"))
            .context("经验格式已变更")?;
        let mut existing: BTreeMap<String, Value> = serde_yaml_ng::from_str(header)?;
        existing.remove("markdown");
        for (k, v) in existing {
            fields.as_object_mut().unwrap().entry(k).or_insert(v);
        }
    }
    let header = serde_yaml_ng::to_string(&fields)?;
    let doc = format!("---\n{header}---\n\n{}", c.markdown);
    ensure!(
        !privacy::credential_in(&doc),
        "请先移除经验元数据中的疑似凭据"
    );
    atomic(path, doc)
}
fn excerpt(s: &str, q: &str) -> String {
    let line = s
        .lines()
        .find(|l| !q.is_empty() && filter(l, q))
        .unwrap_or(s);
    let mut out = clip(line, 680);
    if line.len() < s.len() && !out.is_empty() {
        out += &format!("\n{}", clip(s, 520));
    }
    out
}
