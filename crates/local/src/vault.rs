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
}
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Memory {
    pub agent: String,
    pub path: String,
    pub project: String,
    pub session_id: String,
    pub date: String,
    #[serde(alias = "content")]
    pub text: String,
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
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Batch {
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
    let x = s.trim().trim_end_matches('/').trim_end_matches(".git");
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
pub fn range(date: &str, since: &str, until: &str) -> bool {
    (since.is_empty() || date_of(date) >= date_of(since))
        && (until.is_empty() || date_of(date) <= date_of(until))
}
impl Vault {
    pub fn open(data: &Path) -> Result<Self> {
        let data = std::path::absolute(data)?;
        let cfg = data.join("vault-path.txt");
        let root = if cfg.try_exists()? {
            PathBuf::from(text(&cfg)?.trim())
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
        ensure!(
            root.is_absolute()
                && data.is_absolute()
                && !data.starts_with(root)
                && !root.starts_with(data.join("quarantine")),
            "Vault 必须与隔离箱和本机数据分开"
        );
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
        let v = Self {
            root: root.to_owned(),
            data: data.to_owned(),
            device,
        };
        let _lock = v.guard()?;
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
        let meta: Value = load(&root.join("vault.json"))?;
        ensure!(
            meta["schema_version"] == 2 && meta["vault_id"].is_string(),
            "不支持的 Vault 格式"
        );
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
        Ok(String::from_utf8(portable_bytes(&self.root, rel)?)?)
    }
    pub fn save_note(&self, rel: &str, original: &str, body: &str) -> Result<()> {
        let _g = self.guard()?;
        ensure!(rel == "me.md" || rel.starts_with("reviews/"), "只读文档");
        ensure!(
            self.read_note(rel)? == original,
            "文件已从外部修改，请重新打开核对"
        );
        anyhow::ensure!(!body.contains('\0'), "正文无效");
        atomic(&self.root.join(rel), body)
    }
    pub fn notices(&self, device: &str) -> Result<Vec<Notice>> {
        lines(&self.slot(device)?.join("cleanup-ledger.jsonl"))
    }
    pub fn device_label(&self, device: &str) -> String {
        let demo = self.data.ends_with("demo-v2");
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
    pub fn snapshot(&self, device: &str) -> Result<Batch> {
        let root = self.slot(device)?;
        let mut batch = Batch {
            sessions: lines(&root.join("sessions.jsonl"))?,
            artifacts: lines(&root.join("artifacts.jsonl"))?,
            ..Default::default()
        };
        if root.join("device.json").try_exists()? {
            let meta: Value = load(&root.join("device.json"))?;
            batch.agents = serde_json::from_value(meta["agents"].clone()).unwrap_or_default();
            batch.aliases = serde_json::from_value(meta["aliases"].clone()).unwrap_or_default();
        }
        if root.join("capabilities.json").try_exists()? {
            batch.capabilities = load(&root.join("capabilities.json"))?;
        }
        for mut m in lines::<Memory>(&root.join("memories/index.jsonl"))? {
            ensure!(crate::is_sha256(&m.text), "记忆索引损坏");
            let p = path(&root, &PathBuf::from(format!("memories/{}.md", m.text)))?;
            m.text = privacy::scrub(&text(&p)?);
            batch.memories.push(m);
        }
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
        let mut prev = self.snapshot(&device)?;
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
        for s in &mut batch.sessions {
            assign(&mut s.agent)?;
            if agent.is_some() {
                s.model_digest = false;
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
            if a.date.is_empty() {
                a.date = now()
            }
        }
        for c in &mut batch.capabilities {
            assign(&mut c.agent)?;
            c.path = clean(&c.path, 1024);
        }
        for m in &mut batch.memories {
            assign(&mut m.agent)?;
            m.text = privacy::scrub(&m.text);
            m.path = clean(&m.path, 2048);
            if m.date.is_empty() {
                m.date = now()
            }
        }
        let mut sessions = BTreeMap::new();
        for mut s in prev.sessions.into_iter().chain(batch.sessions) {
            let key = (s.agent.clone(), s.session_id.clone());
            if let Some(old) = sessions.get(&key) {
                let old: &Session = old;
                if old.date > s.date {
                    continue;
                }
                if old.date == s.date && old.model_digest {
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
        let mut memories = BTreeMap::new();
        for m in prev.memories.drain(..).chain(batch.memories) {
            memories.insert(
                (
                    m.agent.clone(),
                    m.path.clone(),
                    m.session_id.clone(),
                    if m.path.is_empty() {
                        hash(&m.text)
                    } else {
                        String::new()
                    },
                ),
                m,
            );
        }
        // Stage immutable Markdown objects before changing any visible index.
        // Flushing small files individually can otherwise dominate the first scan.
        let mut entries = vec![];
        let mut pending = BTreeMap::new();
        for mut m in memories.into_values() {
            let digest = hash(&m.text);
            let file = path(&root, &PathBuf::from(format!("memories/{digest}.md")))?;
            if !file.try_exists()? {
                pending.insert(file, m.text);
            }
            m.text = digest;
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
        save(
            &root.join("device.json"),
            &json!({"device_id":device,"name":device,"os":if agent.is_some(){"remote"}else{std::env::consts::OS},"last_sync":now(),"agents":agents,"aliases":prev.aliases}),
        )
    }
    pub fn merged(&self) -> Result<Vec<(String, Batch)>> {
        let map: BTreeMap<String, ProjectMap> = load(&self.root.join("projects.json"))?;
        let mut sets = vec![];
        let mut origins = BTreeMap::new();
        for (k, r) in &map {
            if !r.remote.is_empty() {
                origins.insert(normalize_remote(&r.remote), k.clone());
            }
        }
        for device in self.devices()? {
            let mut b = self.snapshot(&device)?;
            for s in &mut b.sessions {
                let base = if s.project.is_empty() {
                    basename(&s.workspace)
                } else {
                    basename(&s.project)
                };
                let alias = b.aliases.get(&s.workspace).cloned().or_else(|| {
                    map.iter()
                        .find(|(_, p)| {
                            p.aliases.iter().any(|a| {
                                a == &s.workspace
                                    || a == &format!("{device}:{}", s.workspace)
                                    || a.to_lowercase() == base
                            })
                        })
                        .map(|(k, _)| k.clone())
                });
                s.project = alias.unwrap_or(base);
                if !s.remote.is_empty() {
                    let remote = normalize_remote(&s.remote);
                    s.project = origins
                        .entry(remote.clone())
                        .or_insert_with(|| basename(&remote))
                        .clone();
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
            ensure!(
                !place.contains(['=', '@', '|', '\n', '\r', '?'])
                    && !place.contains("://")
                    && (place.contains(['\\', '/'])
                        || place.starts_with("钥匙串:")
                        || place.starts_with("密码管理器:")
                        || place.starts_with("keychain:")
                        || place.starts_with("manager:")),
                "仅允许位置或凭据管理器条目名"
            );
            ensure!(
                !privacy::sensitive(&place.replace("密码管理器:", "")),
                "位置疑似包含凭据"
            );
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
    fn entries(&self) -> Result<Vec<(PathBuf, ExperienceCard)>> {
        let mut found = BTreeSet::new();
        let mut out = vec![];
        for path in children(&self.root.join("experiences"))? {
            if path.extension().is_some_and(|v| v == "md") {
                let c = parse_card(&text(&path)?)
                    .with_context(|| format!("经验格式错误 {}", path.display()))?;
                ensure!(found.insert(c.id.clone()), "经验 ID 重复");
                out.push((path, c));
            }
        }
        Ok(out)
    }
    pub fn cards(&self) -> Result<Vec<ExperienceCard>> {
        Ok(self.entries()?.into_iter().map(|(_, c)| c).collect())
    }
    // Desktop only. The MCP surface never accepts a status change.
    pub fn edit_card(&self, mut c: ExperienceCard) -> Result<()> {
        let _g = self.guard()?;
        let (path, old) = self
            .entries()?
            .into_iter()
            .find(|(_, a)| a.id == c.id)
            .context("经验不存在")?;
        ensure!(old.updated_at == c.updated_at, "经验已更改，请刷新");
        c.created_at = old.created_at;
        c.updated_at = Utc::now().to_rfc3339();
        write_card(&path, &c)
    }
    pub fn export_cards(&self, ids: &[String], file: &Path) -> Result<()> {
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
        let mut count = 0;
        for c in self.cards()? {
            if c.status == ExperienceStatus::Verified && (ids.is_empty() || ids.contains(&c.id)) {
                count += 1;
                out += &format!("# {}\n\n{}\n\n", c.title, c.markdown);
            }
        }
        ensure!(count > 0, "没有选中已验证的经验");
        let mut f = storage::private_file(file)?;
        f.write_all(out.as_bytes())?;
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
        for (d, b) in self.merged()? {
            for s in b.sessions {
                if matches(&d, &s.agent, &s.project, &s.date)
                    && [&s.title, &s.digest, &s.project]
                        .iter()
                        .any(|v| filter(v, q))
                {
                    out.push(json!({"kind":"session","device":d,"agent":s.agent,"date":s.date,"session_id":s.session_id,"project":s.project,"title":s.title,"digest":s.digest}));
                }
            }
            for m in b.memories {
                if matches(&d, &m.agent, &m.project, &m.date)
                    && (filter(&m.text, q) || filter(&m.path, q))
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
        out.sort_by(|a, b| val(b, "date").cmp(val(a, "date")));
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
        ensure!(!ids.is_empty(), "请选择清理通知");
        let mut count = 0;
        self.update_ledger(|rows| {
            for n in rows
                .iter_mut()
                .filter(|n| ids.contains(&n.id) && n.agents.iter().any(|a| a == agent))
            {
                if !n.acknowledgements.contains_key(agent) {
                    n.acknowledgements.insert(
                        agent.into(),
                        json!({"at":now(),"memory_updated":memory_updated}),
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
                for c in self.cards()? {
                    if c.status != ExperienceStatus::Verified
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
                        n.agents = vec![agent.into()];
                        n.acknowledgements.clear();
                        notices.push(n);
                    }
                    Ok(
                        json!({"me":self.me()?,"experiences":cards,"cleanup_notices":notices,"cleanup_checklists":crate::cleanup::Engine::new(self)?.checklists(agent)?}),
                    )
                } else {
                    Ok(json!({"experiences":cards}))
                }
            }
            "read_experience" => Ok(json!(self
                .cards()?
                .into_iter()
                .find(|c| c.id == val(args, "id") && c.status == ExperienceStatus::Verified)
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
                        date: date_of(&now()).into(),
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
    pub fn rebuild(&self) -> Result<usize> {
        self.rebuild_with(|_, _| Ok(()))
    }
    pub fn rebuild_with(
        &self,
        mut progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<usize> {
        let _g = self.guard()?;
        let dbfile = self.data.join("index.db");
        check(&dbfile)?;
        let mut db = rusqlite::Connection::open(dbfile)?;
        let tx = db.transaction()?;
        tx.execute_batch("DROP TABLE IF EXISTS documents; CREATE TABLE documents(path TEXT PRIMARY KEY,kind TEXT,body TEXT NOT NULL); CREATE INDEX idx_kind ON documents(kind);")?;
        let files = self.files()?;
        for (index, rel) in files.iter().enumerate() {
            progress(index, files.len())?;
            let file = path(&self.root, Path::new(rel))?;
            let body = String::from_utf8(storage::read_limited(&file, 64 * 1024 * 1024)?)?;
            tx.execute(
                "INSERT INTO documents VALUES(?1,?2,?3)",
                rusqlite::params![rel, rel.split('/').next(), body],
            )?;
        }
        tx.commit()?;
        Ok(files.len())
    }
    pub fn export_zip(&self, dest: &Path) -> Result<()> {
        let _g = self.guard()?;
        check(dest)?;
        ensure!(!dest.starts_with(&self.root), "请将迁移包放在 Vault 外");
        let mut tmp = tempfile::NamedTempFile::new_in(dest.parent().unwrap())?;
        let mut zip = ZipWriter::new(tmp.as_file_mut());
        for rel in self.files()? {
            let data = portable_bytes(&self.root, &rel)?;
            zip.start_file(
                &rel,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
            )?;
            zip.write_all(&data)?;
        }
        zip.finish()?;
        tmp.persist_noclobber(dest)?;
        Ok(())
    }
    pub fn import_zip(src: &Path, root: &Path) -> Result<()> {
        check(root)?;
        ensure!(!root.try_exists()?, "请选择新的 Vault 目录");
        let parent = root.parent().unwrap();
        ensure!(storage::directory(parent)?, "目标父目录不存在");
        let staging = tempfile::tempdir_in(parent)?;
        let mut zip = ZipArchive::new(storage::open_regular(src)?)?;
        ensure!(zip.len() <= 50000, "迁移包文件过多");
        let mut budget = 512 * 1024 * 1024u64;
        for i in 0..zip.len() {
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
            atomic(&p, buf)?;
        }
        let meta: Value = load(&staging.path().join("vault.json"))?;
        ensure!(
            meta["schema_version"] == 2 && meta["vault_id"].is_string(),
            "迁移包版本无效"
        );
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
        | "capabilities.json"
        | "artifacts.jsonl"
        | "cleanup-ledger.jsonl"] => true,
        ["devices", _, "memories", file] => *file == "index.jsonl" || file.ends_with(".md"),
        _ => false,
    }
}
// Shared notes may have been edited outside Trellis. Accept credential labels
// only inside the location table. Never send a suspect note to a client.
fn check_project(doc: &str) -> Result<()> {
    for line in doc.lines() {
        if line == "## 环境与密钥位置索引" {
            continue;
        }
        if line.len() > 1 && line.starts_with('|') && line.ends_with('|') {
            let cells: Vec<_> = line[1..line.len() - 1].split('|').collect();
            if cells.len() == 4
                && (cells[1].contains(['/', '\\'])
                    || ["keychain:", "manager:", "钥匙串:", "密码管理器:"]
                        .iter()
                        .any(|prefix| cells[1].starts_with(prefix)))
            {
                name(cells[0])?;
                ensure!(
                    !cells[1].contains(['@', '=', '?']) && !cells[1].contains("://"),
                    "请勿在位置中填写明文凭据"
                );
                for word in cells[0].split_whitespace() {
                    ensure!(!privacy::opaque_token(word), "疑似凭据内容");
                }
                plain(&cells[1..].join("|").replace("密码管理器:", ""))?;
                continue;
            }
        }
        plain(line)?;
    }
    Ok(())
}
pub(crate) fn check_content(rel: &str, value: &str) -> Result<()> {
    if rel.starts_with("projects/") {
        check_project(value)?;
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
    fields["markdown"] = json!(body.trim_start_matches('\n'));
    let c: ExperienceCard = serde_json::from_value(fields)?;
    name(&c.id)?;
    Ok(c)
}
fn write_card(path: &Path, c: &ExperienceCard) -> Result<()> {
    ensure!(
        !c.title.trim().is_empty() && !c.markdown.trim().is_empty(),
        "空白经验"
    );
    let mut fields = json!(c);
    fields.as_object_mut().unwrap().remove("markdown");
    let header = serde_yaml_ng::to_string(&fields)?;
    atomic(path, format!("---\n{header}---\n\n{}", c.markdown))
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
