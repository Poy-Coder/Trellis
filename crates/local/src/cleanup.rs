//! Local only. Discovery never mutates sources. A candidate is bound to the
//! scanned root, revision, and operation, not a path supplied over MCP.
use crate::{
    files::*,
    radar::{self, Report},
    storage,
    vault::{Notice, Vault},
};
use anyhow::{bail, ensure, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    root: PathBuf,
    target: PathBuf,
    kind: String,
    label: String,
    issues: Vec<String>,
    bytes: u64,
    protected: bool,
    related: Vec<PathBuf>,
    retained: Vec<Retained>,
    revision: String,
    config: Option<radar::Server>,
    repo: Option<PathBuf>,
    agent: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct Retained {
    pub path: PathBuf,
    pub reason: &'static str,
    revision: String,
}
impl Candidate {
    pub fn target(&self) -> &Path {
        &self.target
    }
    pub fn kind(&self) -> &str {
        &self.kind
    }
    pub fn protected(&self) -> bool {
        self.protected
    }
    pub fn issues(&self) -> &[String] {
        &self.issues
    }
    pub fn retained(&self) -> &[Retained] {
        &self.retained
    }
    fn check_retained(&self) -> Result<()> {
        for kept in &self.retained {
            validate(&self.root, &kept.path)?;
            ensure!(
                kept.path != self.target
                    && fingerprint(&kept.path).is_ok_and(|(revision, _)| revision == kept.revision),
                "保留版本缺失或已修改，未处理当前文件，请重新扫描"
            );
        }
        Ok(())
    }
    /// Read only the selected text draft and, if requested, one related file
    /// from the same scan. The model sees basenames and scrubbed excerpts.
    pub fn documents(&self, other: Option<&Path>) -> Result<Vec<crate::review::Document>> {
        ensure!(
            self.kind == "file" && other.is_none_or(|p| self.related.iter().any(|r| r == p)),
            "请选择扫描清单内的文稿"
        );
        std::iter::once(self.target.as_path())
            .chain(other)
            .map(|p| {
                validate(&self.root, p)?;
                let name = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .context("文件名无效")?;
                let ext = p
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                ensure!(
                    !crate::git_sync::excluded(name)
                        && matches!(ext.as_str(), "txt" | "md" | "csv" | "tmp" | "bak"),
                    "仅支持不含凭据的 Markdown、纯文本、CSV 和文本草稿"
                );
                let raw = storage::read_limited(p, 1024 * 1024)?;
                if p == self.target {
                    ensure!(hash(&raw) == self.revision, "稿件已变化，请重新扫描");
                }
                let body =
                    std::str::from_utf8(storage::without_bom(&raw)).context("仅支持 UTF-8 文稿")?;
                ensure!(!body.contains('\0'), "不支持二进制稿件");
                let excerpt = crate::review::compact(body, 500);
                ensure!(
                    !excerpt.is_empty()
                        && excerpt != crate::privacy::HIDDEN
                        && excerpt != crate::privacy::CODE,
                    "文稿没有可用的脱敏摘录"
                );
                Ok(crate::review::Document {
                    name: clean(name, 120),
                    bytes: raw.len() as u64,
                    modified: DateTime::<Utc>::from(fs::metadata(p)?.modified()?).to_rfc3339(),
                    excerpt,
                })
            })
            .collect()
    }
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub original: PathBuf,
    pub kind: String,
    pub at: String,
    pub restored: bool,
    root: PathBuf,
    revision: String,
    after: String,
    repo: Option<PathBuf>,
    pub purged: bool,
}
#[path = "cleanup_pins.rs"]
mod pins;
#[path = "cleanup_retention.rs"]
mod retention;
pub use pins::Pin;
#[derive(Clone, Copy, PartialEq)]
pub enum Destination {
    Quarantine,
    Recycle,
}
fn git(root: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let out = cmd
        .current_dir(root)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .args(["-c", "core.fsmonitor=false", "-c", "core.quotepath=false"])
        .args(args)
        .stdin(Stdio::null())
        .output()?;
    ensure!(out.status.success(), "Git {} 失败，已停止操作", args[0]);
    Ok(String::from_utf8(out.stdout)?.trim_end().to_owned())
}
fn utf(p: &Path) -> Result<&str> {
    p.to_str().context("路径编码无效")
}
fn tracked(root: &Path, p: &Path) -> Result<bool> {
    let mut base = None;
    for dir in root.ancestors() {
        if dir.join(".git").try_exists()? {
            base = Some(dir);
            break;
        }
    }
    let Some(root) = base else { return Ok(false) };
    Ok(!git(
        root,
        &[
            "--literal-pathspecs",
            "ls-files",
            "-z",
            "--",
            utf(p.strip_prefix(root)?)?,
        ],
    )?
    .is_empty())
}

// One Git process per scanned root. Decisions that move files always repeat
// the live, literal-path check after the user has selected the target.
#[derive(Default)]
struct Tracked(BTreeSet<PathBuf>);
impl Tracked {
    fn read(root: &Path) -> Result<Self> {
        for base in root.ancestors() {
            if base.join(".git").try_exists()? {
                let files = git(root, &["--literal-pathspecs", "ls-files", "-z", "--", "."])?;
                let mut set = BTreeSet::new();
                for rel in files.split('\0').filter(|s| !s.is_empty()) {
                    let mut p = Path::new(rel);
                    while !p.as_os_str().is_empty() && set.insert(Self::key(p)) {
                        let Some(parent) = p.parent() else { break };
                        p = parent;
                    }
                }
                return Ok(Self(set));
            }
        }
        Ok(Self::default())
    }
    fn key(p: &Path) -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(p.to_string_lossy().to_lowercase())
        } else {
            p.to_path_buf()
        }
    }
    fn contains(&self, root: &Path, path: &Path) -> Result<bool> {
        Ok(self.0.contains(&Self::key(path.strip_prefix(root)?)))
    }
}
fn validate(root: &Path, p: &Path) -> Result<()> {
    ensure!(
        root.parent().is_some() && storage::directory(root)?,
        "必须指定本机授权目录"
    );
    let rel = p.strip_prefix(root)?;
    ensure!(
        !rel.components()
            .any(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case(".git")),
        "不处理 Git 元数据"
    );
    path(root, rel)?;
    Ok(())
}
fn fingerprint(p: &Path) -> Result<(String, u64)> {
    check(p)?;
    let mut h = Sha256::new();
    let mut size = 0;
    let mut remaining = 200000usize;
    let mut queue = vec![p.to_path_buf()];
    while let Some(item) = queue.pop() {
        ensure!(!crate::budget::expired(), "指纹扫描超时");
        remaining = remaining
            .checked_sub(1)
            .context("目录过大，拒绝不完整检查")?;
        let meta = fs::symlink_metadata(&item)?;
        if meta.is_dir() {
            h.update(b"d");
            h.update(utf(item.strip_prefix(p)?)?.as_bytes());
            queue.extend(children(&item)?);
        } else {
            if item != p {
                h.update(b"f");
                h.update(utf(item.strip_prefix(p)?)?.as_bytes());
                h.update(meta.len().to_le_bytes());
            }
            let mut f = storage::open_regular(&item)?;
            let mut buf = [0u8; 65536];
            loop {
                ensure!(!crate::budget::expired(), "文件扫描超时");
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
                size += n as u64;
            }
        }
    }
    Ok((format!("{:x}", h.finalize()), size))
}
fn make(
    root: &Path,
    p: &Path,
    kind: &str,
    issues: Vec<String>,
    protected: bool,
) -> Result<Candidate> {
    validate(root, p)?;
    let (revision, bytes) = fingerprint(p)?;
    Ok(Candidate {
        root: root.into(),
        target: p.into(),
        label: p.file_name().unwrap().to_string_lossy().into_owned(),
        kind: kind.into(),
        issues,
        protected,
        related: vec![],
        retained: vec![],
        bytes,
        revision,
        agent: String::new(),
        repo: None,
        config: None,
    })
}
fn stem(p: &Path) -> String {
    let base = p
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let mut s = base
        .trim_end_matches([' ', ')', '）'])
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .trim_end_matches(['(', '（', ' ', '-', '_']);
    if s.ends_with('v') && s != base {
        s = s.trim_end_matches('v');
    }
    let key = s
        .trim_end_matches(['_', '-', ' '])
        .trim_end_matches("copy")
        .trim_end_matches("副本")
        .trim_end_matches(['_', '-', ' ']);
    if key.is_empty() {
        base
    } else {
        key.to_owned()
    }
}

fn retain_one(out: &mut [Candidate], group: &[usize], modified: &[std::time::SystemTime]) {
    let Some(&best) = group.iter().max_by_key(|&&i| {
        let c = &out[i];
        let stem = c.target.file_stem().unwrap_or_default().to_string_lossy();
        let version = stem
            .trim_end_matches([')', '）'])
            .rsplit(|c: char| !c.is_ascii_digit())
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        (c.protected, modified[i], version, &c.target)
    }) else {
        return;
    };
    let keep = Retained {
        path: out[best].target.clone(),
        revision: out[best].revision.clone(),
        reason: if out[best].issues.iter().any(|s| s == "keep") {
            "已跟踪或标记保留"
        } else {
            "优先保留较新版本"
        },
    };
    out[best].protected = true;
    for &i in group {
        if i != best && !out[i].retained.iter().any(|k| k.path == keep.path) {
            out[i].retained.push(keep.clone());
            if !out[i].related.contains(&keep.path) {
                out[i].related.push(keep.path.clone());
            }
        }
    }
}
pub fn scan_project(
    root: &Path,
    starred: &BTreeSet<PathBuf>,
    delivered: &BTreeSet<PathBuf>,
) -> Result<Vec<Candidate>> {
    ensure!(
        root.parent().is_some() && storage::directory(root)?,
        "无效工作区"
    );
    let mut out = vec![];
    let tracked = Tracked::read(root)?;
    let mut dirs = vec![root.to_owned()];
    let mut budget = 30000;
    let mut deps = BTreeMap::<String, Vec<usize>>::new();
    let mut hashes = BTreeMap::<String, Vec<usize>>::new();
    let mut versions = BTreeMap::<_, Vec<usize>>::new();
    while let Some(d) = dirs.pop() {
        for entry in fs::read_dir(&d)? {
            ensure!(!crate::budget::expired(), "工作区扫描超时");
            if budget == 0 {
                bail!("工作区超出扫描上限，请缩小范围")
            }
            budget -= 1;
            let p = entry?.path();
            let file = p.file_name().unwrap().to_string_lossy().to_lowercase();
            if validate(root, &p).is_err()
                || matches!(
                    file.as_str(),
                    ".git"
                        | ".ssh"
                        | ".aws"
                        | ".gnupg"
                        | "quarantine"
                        | "vault"
                        | ".codex"
                        | ".claude"
                        | ".agents"
                        | "skills"
                        | "memories"
                        | "memory"
                )
            {
                continue;
            }
            if p.is_dir() {
                if p.join(".git").try_exists()? {
                    continue;
                }
                if matches!(file.as_str(), "node_modules" | "target" | ".venv")
                    || p.ends_with(".next/cache")
                {
                    let mut issues = vec![];
                    if radar::age_days(&p) >= 90 {
                        issues.push("sleeping".into())
                    }
                    if let Ok(c) = make(root, &p, "dependency", issues, tracked.contains(root, &p)?)
                    {
                        deps.entry(file).or_default().push(out.len());
                        out.push(c);
                    }
                } else if p.strip_prefix(root)?.components().count() < 10 {
                    dirs.push(p)
                }
                continue;
            }
            let ext = p
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            if file.starts_with('.')
                || matches!(
                    file.as_str(),
                    "agents.md" | "claude.md" | "gemini.md" | "memory.md" | "skill.md"
                )
                || !matches!(
                    ext.as_str(),
                    "md" | "txt"
                        | "docx"
                        | "pdf"
                        | "pptx"
                        | "xlsx"
                        | "csv"
                        | "tmp"
                        | "log"
                        | "bak"
                        | "py"
                        | "ps1"
                        | "sh"
                        | "js"
                        | "part"
                        | "zip"
                        | "tar"
                        | "bin"
                )
            {
                continue;
            }
            let protected =
                starred.contains(&p) || delivered.contains(&p) || tracked.contains(root, &p)?;
            let Ok(mut c) = make(root, &p, "file", vec![], protected) else {
                continue;
            };
            if protected {
                c.issues.push("keep".into())
            }
            if matches!(ext.as_str(), "tmp" | "log" | "bak" | "part")
                || file.contains("temp")
                || file.contains("draft")
                || file.contains("草稿")
                || file.contains("copy")
            {
                c.issues.push("draft".into())
            }
            if matches!(ext.as_str(), "py" | "ps1" | "sh" | "js")
                && !protected
                && (c.issues.iter().any(|s| s == "draft")
                    || ["scratch", "tmp-", "tmp_", "临时", "一次性"]
                        .iter()
                        .any(|s| file.starts_with(s)))
            {
                c.issues.push("untracked_script".into())
            }
            if c.bytes >= 32 * 1024 * 1024 {
                c.issues.push("large".into())
            }
            hashes
                .entry(c.revision.clone())
                .or_default()
                .push(out.len());
            versions
                .entry((d.clone(), stem(&p), ext))
                .or_default()
                .push(out.len());
            out.push(c);
        }
    }
    let modified = out
        .iter()
        .map(|c| fs::metadata(&c.target)?.modified())
        .collect::<std::io::Result<Vec<_>>>()?;
    for (map, tag) in [(&deps, "duplicate_dependency"), (&hashes, "duplicate")] {
        for indices in map.values().filter(|v| v.len() > 1) {
            for &i in indices {
                out[i].issues.push(tag.into());
                out[i].related = indices
                    .iter()
                    .filter(|&&j| j != i)
                    .take(32)
                    .map(|&j| out[j].target.clone())
                    .collect();
            }
        }
    }
    for group in versions.values().filter(|v| v.len() > 1) {
        for &i in group {
            out[i].issues.push("version".into());
            for &j in group.iter().filter(|&&j| j != i).take(32) {
                let path = out[j].target.clone();
                if !out[i].related.contains(&path) {
                    out[i].related.push(path);
                }
            }
        }
        retain_one(&mut out, group, &modified);
    }
    for group in hashes.values().filter(|v| v.len() > 1) {
        retain_one(&mut out, group, &modified);
    }
    out.retain(|c| !c.issues.is_empty() || c.kind == "dependency");
    out.sort_by_key(|c| std::cmp::Reverse(c.bytes));
    Ok(out)
}
pub fn worktrees(repo: &Path) -> Result<Vec<Candidate>> {
    ensure!(
        storage::directory(repo)? && storage::directory(&repo.join(".git"))?,
        "请从主工作树扫描"
    );
    let raw = git(repo, &["worktree", "list", "--porcelain", "-z"])?;
    let mut out = vec![];
    for row in raw.split("\0\0").skip(1) {
        let Some(p) = row
            .split('\0')
            .next()
            .and_then(|s| s.strip_prefix("worktree "))
        else {
            continue;
        };
        let p = PathBuf::from(p);
        if !storage::directory(&p)? {
            continue;
        }
        let head = git(&p, &["rev-parse", "HEAD"])?;
        let merged = git(repo, &["merge-base", "--is-ancestor", &head, "HEAD"]).is_ok();
        if !merged && radar::age_days(&p) < 90 {
            continue;
        }
        let mut c = make(
            p.parent().context("根目录")?,
            &p,
            "worktree",
            vec![if merged {
                "merged".into()
            } else {
                "inactive".into()
            }],
            row.contains("\0locked") || !clean_tree(&p)?,
        )?;
        c.repo = Some(repo.to_owned());
        out.push(c);
    }
    Ok(out)
}
fn clean_tree(p: &Path) -> Result<bool> {
    Ok(git(p, &["status", "--porcelain=v1", "--untracked-files=all"])?.is_empty())
}
pub fn scan_tools(report: &Report) -> Result<Vec<Candidate>> {
    let n = report.batch.capabilities.len() + report.configs.len() + report.caches.len();
    (0..n)
        .filter_map(|i| scan_tool(report, i).transpose())
        .collect()
}
pub fn scan_tool(report: &Report, index: usize) -> Result<Option<Candidate>> {
    if let Some(cap) = report.batch.capabilities.get(index) {
        if cap.kind != "skill" || !cap.cleanup_issue() {
            return Ok(None);
        }
        let p = Path::new(&cap.path);
        // Hidden containers such as Codex skills/.system manage multiple
        // built-ins and are never an individually removable Skill.
        if p.file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'))
        {
            return Ok(None);
        }
        let root = p.parent().context("Skill 目录无效")?;
        if !root
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("skills"))
        {
            return Ok(None);
        }
        let mut c = make(root, p, "skill", cap.issues.clone(), false)?;
        c.related = report
            .batch
            .capabilities
            .iter()
            .filter(|other| {
                other.kind == "skill"
                    && other.path != cap.path
                    && other.fingerprint == cap.fingerprint
            })
            .map(|other| PathBuf::from(&other.path))
            .collect();
        c.agent = cap.agent.clone();
        return Ok(Some(c));
    }
    let index = index - report.batch.capabilities.len();
    if let Some(server) = report.configs.get(index) {
        ensure!(
            matches!(
                server.key.rsplit('.').next(),
                Some("mcpServers" | "mcp" | "mcp_servers" | "servers")
            ),
            "非公开 MCP 键"
        );
        let mut c = make(
            server.file.parent().context("配置目录无效")?,
            &server.file,
            "mcp",
            server.issues.clone(),
            false,
        )?;
        ensure!(c.revision == server.revision, "配置已变化，请重新扫描");
        c.related = report
            .configs
            .iter()
            .filter(|other| other.file != server.file && other.fingerprint == server.fingerprint)
            .map(|other| other.file.clone())
            .collect();
        let raw = storage::read_limited(&server.file, 2 * 1024 * 1024)?;
        c.bytes = raw
            .len()
            .saturating_sub(without_server(server, &raw)?.len()) as u64;
        c.config = Some(server.clone());
        c.label = server.name.clone();
        c.agent = server.agent.clone();
        return Ok(Some(c));
    }
    if let Some(cache) = report.caches.get(index - report.configs.len()) {
        if cache.eligible() {
            if let Ok(mut c) = make(
                cache.path.parent().context("缓存路径无效")?,
                &cache.path,
                "cache",
                vec!["old_cache".into()],
                false,
            ) {
                c.agent = cache.agent.clone();
                return Ok(Some(c));
            }
        }
    }
    Ok(None)
}
fn without_server(cfg: &radar::Server, raw: &[u8]) -> Result<Vec<u8>> {
    let s = std::str::from_utf8(raw)?;
    let bom = if s.starts_with('\u{feff}') {
        "\u{feff}"
    } else {
        ""
    };
    let s = s.trim_start_matches('\u{feff}');
    let ext = cfg
        .file
        .extension()
        .unwrap_or_default()
        .to_str()
        .unwrap_or_default();
    ensure!(
        matches!(ext, "json" | "toml") && ext == cfg.format,
        "仅允许公开的 JSON 或 TOML 配置"
    );
    let body = match ext {
        "toml" => {
            let mut doc = s.parse::<toml_edit::DocumentMut>()?;
            let mut item = doc.as_item_mut();
            for k in cfg.key.split('.') {
                item = item.get_mut(k).context("服务器列表已变化")?;
            }
            item.as_table_like_mut()
                .context("无效服务器列表")?
                .remove(&cfg.name)
                .context("服务器已移除")?;
            if s.contains("\r\n") {
                doc.to_string().replace("\r\n", "\n").replace("\n", "\r\n")
            } else {
                doc.to_string()
            }
        }
        "json" => {
            let mut value: Value = serde_json::from_str(s)?;
            let mut node = &mut value;
            for k in cfg.key.split('.') {
                node = node.get_mut(k).context("配置已变化")?;
            }
            node.as_object_mut()
                .context("无效服务器列表")?
                .remove(&cfg.name)
                .context("服务器已移除")?;
            let mut keys = cfg.key.split('.').collect::<Vec<_>>();
            keys.push(&cfg.name);
            let result = json_remove(s, &keys)?;
            ensure!(
                serde_json::from_str::<Value>(&result)? == value,
                "其他配置发生变化"
            );
            result
        }
        _ => unreachable!(),
    };
    Ok(format!("{bom}{body}").into_bytes())
}

/// Tracks edits from one reviewed selection. Multiple services can share
/// a file. Accept only the exact bytes produced by our previous removal.
#[derive(Default)]
pub struct Selection {
    configs: BTreeMap<PathBuf, (String, String)>,
}
impl Selection {
    pub fn apply(
        &mut self,
        engine: &Engine<'_>,
        candidate: &Candidate,
        dest: Destination,
        reviewed: &Checklist,
    ) -> Result<Notice> {
        let Some(config) = &candidate.config else {
            return engine.apply_confirmed(candidate, dest, reviewed);
        };
        let mut current = candidate.clone();
        let mut plan = reviewed.clone();
        let raw = storage::read_limited(candidate.target(), 2 * 1024 * 1024)?;
        if let Some((original, after)) = self.configs.get(candidate.target()) {
            ensure!(
                original == &candidate.revision
                    && hash(&raw) == *after
                    && reviewed.source_revision == *original,
                "配置已变化，请重新核对"
            );
            current.revision = after.clone();
            current.config.as_mut().unwrap().revision = after.clone();
            plan.source_revision = after.clone();
            plan.modified =
                DateTime::<Utc>::from(fs::metadata(candidate.target())?.modified()?).to_rfc3339();
        }
        ensure!(hash(&raw) == current.revision, "原配置已变更");
        let after = hash(without_server(config, &raw)?);
        let notice = engine.apply_confirmed(&current, dest, &plan)?;
        self.configs
            .insert(current.target, (candidate.revision.clone(), after));
        Ok(notice)
    }
}
pub struct Engine<'a> {
    v: &'a Vault,
    box_dir: PathBuf,
}
impl<'a> Engine<'a> {
    pub fn new(v: &'a Vault) -> Result<Self> {
        let box_dir = v.state().join("quarantine");
        dir(&box_dir)?;
        Ok(Self { v, box_dir })
    }
    pub fn entries(&self) -> Result<Vec<Entry>> {
        let p = self.box_dir.join("manifest.json");
        if p.try_exists()? {
            load(&p)
        } else {
            Ok(vec![])
        }
    }
    fn backup(&self, e: &Entry) -> Result<PathBuf> {
        let class = if e.kind == "mcp" { "configs" } else { "items" };
        path(
            &self.box_dir,
            &PathBuf::from(format!("{class}/{}/original", name(&e.id)?)),
        )
    }
    fn notice(
        &self,
        c: &Candidate,
        id: &str,
        reason: &str,
        replacement: Option<String>,
        restorable: bool,
    ) -> Result<Notice> {
        let batch = self.v.snapshot(&self.v.device)?;
        let mut agents = BTreeSet::new();
        let mut pairs = BTreeSet::new();
        if !c.agent.is_empty() && c.agent != "shared" {
            agents.insert(c.agent.clone());
        }
        let full = utf(&c.target)?.replace('\\', "/").to_lowercase();
        let relative = utf(c.target.strip_prefix(&c.root)?)?
            .replace('\\', "/")
            .to_lowercase();
        let label = c.label.to_lowercase();
        let directory = c.kind != "file";
        let hit = |s: &str| {
            // Removing one server does not invalidate the entire config file.
            if c.kind == "mcp" {
                return refers_to(s, &label, &c.kind);
            }
            let line = s.replace('\\', "/").to_lowercase();
            mentions(&line, &full, directory)
                || mentions(&line, &relative, directory)
                || (label != relative && mentions(&line, &label, directory))
        };
        for a in batch.artifacts.iter().filter(|_| c.kind != "mcp") {
            if equivalent(&a.path, utf(&c.target)?)
                || a.path
                    .replace('\\', "/")
                    .to_lowercase()
                    .starts_with(&format!("{full}/"))
            {
                agents.insert(a.agent.clone());
                if !a.session_id.is_empty() {
                    pairs.insert((a.agent.clone(), a.session_id.clone()));
                }
            }
        }
        for s in batch.sessions {
            if s.references.iter().any(|r| hit(r)) || hit(&s.digest) || hit(&s.title) {
                agents.insert(s.agent.clone());
                pairs.insert((s.agent, s.session_id));
            }
        }
        let mut refs = vec![];
        for m in batch.memories {
            for (i, line) in m.text.lines().enumerate() {
                if hit(line) {
                    agents.insert(m.agent.clone());
                    if !m.session_id.is_empty() {
                        pairs.insert((m.agent.clone(), m.session_id.clone()));
                    }
                    refs.push(json!({"agent":m.agent,"path":m.path,"line":i+1,
                        "session_id":m.session_id,"line_revision":hash(line)}));
                }
            }
        }
        Ok(Notice {
            id: id.into(),
            kind: c.kind.clone(),
            target: if c.kind == "mcp" {
                c.label.clone()
            } else {
                utf(&c.target)?.into()
            },
            reason: clean(reason, 240),
            replacement: replacement.map(|s| clean(&s, 1024)),
            restorable,
            at: now(),
            project: utf(&c.root)?.into(),
            agents: agents.into_iter().collect(),
            sessions: pairs
                .into_iter()
                .map(|(agent, session_id)| json!({"agent":agent,"session_id":session_id}))
                .collect(),
            stale_memory_refs: refs,
            ..Default::default()
        })
    }
    pub fn apply(
        &self,
        c: &Candidate,
        dest: Destination,
        reason: &str,
        replacement: Option<String>,
    ) -> Result<Notice> {
        self.apply_local(c, dest, reason, replacement, None)
    }

    /// Local action for a human who has reviewed this specific item. Neither
    /// a model suggestion nor an MCP acknowledgement can invoke this path.
    pub fn apply_confirmed(
        &self,
        c: &Candidate,
        dest: Destination,
        reviewed: &Checklist,
    ) -> Result<Notice> {
        let reason = reviewed
            .reasons
            .get(c.issues.len())
            .map(String::as_str)
            .unwrap_or("");
        self.apply_local(
            c,
            dest,
            reason,
            reviewed.replacement.clone(),
            Some(reviewed),
        )
    }

    fn apply_local(
        &self,
        c: &Candidate,
        dest: Destination,
        reason: &str,
        replacement: Option<String>,
        reviewed: Option<&Checklist>,
    ) -> Result<Notice> {
        let _guard = lock(&self.box_dir.join("cleanup.lock"))?;
        validate(&c.root, &c.target)?;
        ensure!(
            !c.target.starts_with(&self.v.data)
                && !self.v.data.starts_with(&c.target)
                && !c.target.starts_with(&self.v.root)
                && !self.v.root.starts_with(&c.target),
            "不清理 Trellis 自身数据"
        );
        let plan = self.plan(c, reason, replacement.clone())?;
        ensure!(!plan.protected, "此项目已受保护");
        if let Some(shown) = reviewed {
            ensure!(shown == &plan, "目标、属性或归属已变化，请刷新后重新核对");
        } else {
            ensure!(
                plan.owner.is_none(),
                "有主项可由你确认后直接清理，或交回原 Agent 核对"
            );
        }
        // A dispatched agent may already be working on this file or config.
        ensure!(
            !self.pending()?.iter().any(|p| p.item.target == c.target),
            "此目标已经交给原 Agent 核对，请勿同时操作"
        );
        if matches!(c.kind.as_str(), "file" | "dependency") {
            ensure!(!tracked(&c.root, &c.target)?, "已纳入 Git 跟踪")
        }
        if let Some(repo) = &c.repo {
            ensure!(
                dest == Destination::Quarantine && clean_tree(&c.target)?,
                "工作树有修改或不支持此操作"
            );
            ensure!(
                git(repo, &["worktree", "list", "--porcelain", "-z"])?
                    .split('\0')
                    .filter_map(|s| s.strip_prefix("worktree "))
                    .any(|s| Path::new(s) == c.target),
                "工作树已改变"
            );
        }
        ensure!(fingerprint(&c.target)?.0 == c.revision, "扫描后文件已变化");
        let id = format!("{}-{}", Utc::now().format("%Y%m%d%H%M%S"), id());
        let reason = if reason.is_empty() {
            plan.reasons.join("、")
        } else {
            reason.to_owned()
        };
        let notice = self.notice(
            c,
            &id,
            &reason,
            replacement,
            dest == Destination::Quarantine,
        )?;
        let manifest = self.box_dir.join("manifest.json");
        let mut entries = self.entries()?;
        let mut e = Entry {
            id,
            original: c.target.clone(),
            kind: c.kind.clone(),
            root: c.root.clone(),
            revision: c.revision.clone(),
            after: String::new(),
            at: now(),
            repo: c.repo.clone(),
            restored: false,
            purged: false,
        };
        let backup = self.backup(&e)?;
        let edited = if let Some(cfg) = &c.config {
            ensure!(
                dest == Destination::Quarantine,
                "MCP 配置只支持可回滚的隔离备份"
            );
            let raw = storage::read_limited(&c.target, 2 * 1024 * 1024)?;
            ensure!(hash(&raw) == c.revision, "原配置已变更");
            let changed = without_server(cfg, &raw)?;
            atomic(&backup, &raw)?;
            ensure!(
                hash(storage::read_limited(&backup, 2 * 1024 * 1024)?) == c.revision,
                "配置备份验证失败"
            );
            e.after = hash(&changed);
            Some(changed)
        } else {
            None
        };
        if dest == Destination::Quarantine {
            dir(backup.parent().unwrap())?;
            entries.push(e.clone());
            save(&manifest, &entries)?;
        }
        // Serialize against acknowledgements. Prepare the record and verify the
        // source again after possibly expensive reverse lookup.
        let result = self.v.update_ledger(|rows| {
            c.check_retained()?;
            ensure!(
                fingerprint(&c.target)?.0 == c.revision,
                "源文件已改变，请刷新"
            );
            if let Some(bytes) = edited {
                atomic(&c.target, bytes)?;
            } else if let Some(repo) = &c.repo {
                ensure!(clean_tree(&c.target)?, "工作树有未提交改动，操作已中止");
                git(repo, &["worktree", "move", utf(&c.target)?, utf(&backup)?])?;
            } else if dest == Destination::Recycle {
                recycle(&c.target)?;
            } else {
                fs::rename(&c.target, &backup).context("隔离失败，请检查占用或使用同一文件系统")?;
            }
            rows.push(notice.clone());
            Ok(())
        });
        if let Err(err) = result {
            if dest == Destination::Quarantine {
                if backup.exists()
                    && (!c.target.exists()
                        || (!e.after.is_empty() && fingerprint(&c.target)?.0 == e.after))
                {
                    self.put_back(&e, &backup)
                        .context("账本更新失败，已保留隔离清单供恢复")?;
                }
                entries.pop();
                save(&manifest, &entries)?;
            }
            return Err(err);
        }
        Ok(notice)
    }
    fn put_back(&self, e: &Entry, backup: &Path) -> Result<()> {
        validate(&e.root, &e.original)?;
        ensure!(fingerprint(backup)?.0 == e.revision, "隔离原件校验失败");
        if e.kind == "mcp" {
            ensure!(
                fingerprint(&e.original)?.0 == e.after,
                "配置在清理后有新变化，请先合并，未覆盖"
            );
            atomic(&e.original, storage::read_limited(backup, 2 * 1024 * 1024)?)?;
        } else {
            ensure!(!e.original.try_exists()?, "原路径已存在，未覆盖");
            if let Some(repo) = &e.repo {
                ensure!(clean_tree(backup)?, "隔离工作树内存在新改动");
                git(repo, &["worktree", "move", utf(backup)?, utf(&e.original)?])?;
            } else {
                fs::rename(backup, &e.original)?;
            }
        }
        Ok(())
    }
}
pub fn message(n: &Notice) -> String {
    let alt = n
        .replacement
        .as_deref()
        .map(|p| format!("请改用 {p}。"))
        .unwrap_or_default();
    format!(
        "Trellis 已清理 {}。{}请停止引用旧位置。",
        clip(&n.target, 140),
        alt
    )
}
pub fn jump(n: &Notice, agent: &str) -> Option<Value> {
    n.sessions
        .iter()
        .find(|v| v["agent"] == agent)
        .map(|s| json!({"agent":agent,"session":s["session_id"]}))
}
#[path = "cleanup_anchor.rs"]
mod rules;
pub use rules::{Anchor, RulePlan, RuleScope};
#[cfg(windows)]
fn recycle(p: &Path) -> Result<()> {
    use windows::{
        core::HSTRING,
        Win32::{System::Com::*, UI::Shell::*},
    };
    let p = p.to_owned();
    // Dedicated STA, a single shell item, no permanent-delete fallback.
    std::thread::spawn(move || -> Result<()> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let result = (|| -> Result<()> {
                let op: IFileOperation =
                    CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
                op.SetOperationFlags(
                    FOFX_RECYCLEONDELETE
                        | FOF_ALLOWUNDO
                        | FOF_NOERRORUI
                        | FOF_SILENT
                        | FOF_NOCONFIRMATION,
                )?;
                let item: IShellItem =
                    SHCreateItemFromParsingName(&HSTRING::from(p.as_os_str()), None)?;
                op.DeleteItem(&item, None)?;
                op.PerformOperations()?;
                ensure!(
                    !op.GetAnyOperationsAborted()?.as_bool() && !p.try_exists()?,
                    "回收操作未完成"
                );
                Ok(())
            })();
            CoUninitialize();
            result
        }
    })
    .join()
    .map_err(|_| anyhow::anyhow!("系统回收站不可用"))?
}
#[cfg(target_os = "macos")]
fn recycle(p: &Path) -> Result<()> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let s = NSString::from_str(utf(p)?);
    unsafe {
        let url = NSURL::fileURLWithPath(&s);
        NSFileManager::defaultManager()
            .trashItemAtURL_resultingItemURL_error(&url, None)
            .map_err(|_| anyhow::anyhow!("移至废纸篓失败"))
    }
}
#[cfg(not(any(windows, target_os = "macos")))]
fn recycle(_: &Path) -> Result<()> {
    bail!("请使用本机隔离箱")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Checklist {
    #[serde(default)]
    pub source_revision: String,
    pub target: PathBuf,
    pub kind: String,
    pub name: String,
    pub bytes: u64,
    pub modified: String,
    pub git_tracked: bool,
    pub related: Vec<PathBuf>,
    pub reasons: Vec<String>,
    pub replacement: Option<String>,
    pub owner: Option<String>,
    pub sessions: Vec<String>,
    pub unowned_reason: Option<String>,
    pub protected: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Pending {
    item: Checklist,
    entry: Entry,
    notice: Notice,
    backup: PathBuf,
    config: Option<radar::Server>,
}
/// Local desktop projection. Never include backup paths or configuration
/// details in the cross-device ledger.
#[derive(Clone)]
pub struct Assigned {
    pub id: String,
    pub item: Checklist,
    pub at: String,
}
impl Pending {
    fn public(&self) -> Value {
        json!({"id":self.entry.id,"item":self.item,"quarantine":self.backup,
 "instruction":if self.item.kind=="mcp"{"请核对配置版本，已备份原件。仅移除指定服务，保留其他配置，再调用 ack_cleanup_notice。"}else{"核对归属、内容及版本后，仅将该项移入指定本机隔离位置或系统回收站，然后调用 ack_cleanup_notice。"},
 "source_revision":self.entry.revision})
    }
}
impl Engine<'_> {
    pub fn plan(
        &self,
        c: &Candidate,
        reason: &str,
        replacement: Option<String>,
    ) -> Result<Checklist> {
        let batch = self.v.activity(&self.v.device)?;
        let mut item =
            self.plan_from(&batch, c, reason, replacement, tracked(&c.root, &c.target)?)?;
        item.protected |= self.pins()?.iter().any(|p| p.protects(c));
        Ok(item)
    }

    /// Use one device snapshot to display the list. apply_confirmed and
    /// send_back still re-read current ownership before every action.
    pub fn inspect(
        &self,
        mut candidates: Vec<Candidate>,
    ) -> Result<Vec<Result<(Candidate, Checklist)>>> {
        let batch = self.v.activity(&self.v.device)?;
        let pins = self.pins()?;
        for c in &mut candidates {
            c.protected |= pins.iter().any(|p| p.protects(c));
        }
        pins::preserve_skills(&mut candidates);
        let mut tracking = BTreeMap::new();
        Ok(candidates
            .into_iter()
            .map(|c| {
                let paths = tracking
                    .entry(c.root.clone())
                    .or_insert_with(|| Tracked::read(&c.root));
                let tracked = paths
                    .as_ref()
                    .map_err(|e| anyhow::anyhow!("{e}"))?
                    .contains(&c.root, &c.target)?;
                let plan = self.plan_from(&batch, &c, "", None, tracked)?;
                Ok((c, plan))
            })
            .collect())
    }

    fn plan_from(
        &self,
        batch: &crate::vault::Batch,
        c: &Candidate,
        reason: &str,
        replacement: Option<String>,
        git_tracked: bool,
    ) -> Result<Checklist> {
        validate(&c.root, &c.target)?;
        let mut owners = BTreeMap::<String, BTreeSet<String>>::new();
        let mut protected = c.protected;
        if c.kind == "file" {
            for a in &batch.artifacts {
                if equivalent(&a.path, utf(&c.target)?) {
                    if matches!(
                        a.status.as_str(),
                        "delivered" | "final" | "kept" | "keep" | "verified" | "交付"
                    ) {
                        protected = true;
                    }
                    if !a.agent.is_empty() {
                        let ids = owners.entry(a.agent.clone()).or_default();
                        if !a.session_id.is_empty() {
                            ids.insert(a.session_id.clone());
                        }
                    }
                }
            }
            for s in &batch.sessions {
                if s.references
                    .iter()
                    .any(|r| equivalent(r, &c.target.to_string_lossy()))
                {
                    owners
                        .entry(s.agent.clone())
                        .or_default()
                        .insert(s.session_id.clone());
                }
            }
        } else if matches!(c.kind.as_str(), "mcp" | "skill")
            && !matches!(c.agent.as_str(), "" | "shared")
        {
            let ids = owners.entry(c.agent.clone()).or_default();
            for s in batch
                .sessions
                .iter()
                .filter(|s| s.agent == c.agent && s.references.iter().any(|r| r == &c.label))
            {
                ids.insert(s.session_id.clone());
            }
        }
        if owners.len() > 1 {
            protected = true;
        }
        let missing = if owners.is_empty() {
            Some(
                match c.kind.as_str() {
                    "dependency" => "工作区共享依赖",
                    "worktree" => "仓库工作树",
                    "cache" => "客户端存储缓存",
                    "skill" => "共享目录，无明确私有安装端",
                    "mcp" => "共享配置，无明确私有安装端",
                    _ => "未发现匹配的原始交付或会话引用",
                }
                .into(),
            )
        } else {
            None
        };
        let owner = owners.keys().next().cloned();
        let sessions = owners.into_values().flatten().collect();
        let modified = DateTime::<Utc>::from(fs::metadata(&c.target)?.modified()?).to_rfc3339();
        let mut reasons = c.issues.clone();
        if !reason.is_empty() {
            reasons.push(clean(reason, 400));
        }
        Ok(Checklist {
            source_revision: c.revision.clone(),
            target: c.target.clone(),
            kind: c.kind.clone(),
            name: c.label.clone(),
            bytes: c.bytes,
            modified,
            git_tracked,
            related: c.related.clone(),
            reasons,
            replacement,
            owner,
            sessions,
            unowned_reason: missing,
            protected: protected || git_tracked,
        })
    }
    fn pending(&self) -> Result<Vec<Pending>> {
        let p = self.box_dir.join("pending.json");
        if p.try_exists()? {
            load(&p)
        } else {
            Ok(vec![])
        }
    }
    pub fn checklists(&self, agent: &str) -> Result<Vec<Value>> {
        Ok(self
            .pending()?
            .into_iter()
            .filter(|p| p.item.owner.as_deref() == Some(agent))
            .map(|p| p.public())
            .collect())
    }
    pub fn assigned(&self) -> Result<Vec<Assigned>> {
        Ok(self
            .pending()?
            .into_iter()
            .map(|p| Assigned {
                id: p.entry.id,
                item: p.item,
                at: p.entry.at,
            })
            .collect())
    }
    pub fn copy_and_jump(&self, id: &str) -> Result<Value> {
        let p = self
            .pending()?
            .into_iter()
            .find(|p| p.entry.id == id)
            .context("清单不存在")?;
        let item = p.item;
        let target = item.target.display();
        let jump = item
            .sessions
            .first()
            .map(|s| json!({"agent":item.owner,"session":s}));
        let action = if item.kind == "mcp" {
            format!("配置已备份，仅移除服务 {}", item.name)
        } else {
            format!("移至系统回收站或 {}", p.backup.display())
        };
        let text = format!(
            "请核对 {target}（{} B，{}）。替代稿 {}。确认无用后{action}，完成后告知。",
            item.bytes,
            item.reasons.join("、"),
            item.replacement.as_deref().unwrap_or("未指定")
        );
        Ok(json!({"text":text,"jump":jump}))
    }
    pub fn send_back(
        &self,
        c: &Candidate,
        reason: &str,
        replacement: Option<String>,
    ) -> Result<Value> {
        let _guard = lock(&self.box_dir.join("cleanup.lock"))?;
        let item = self.plan(c, reason, replacement.clone())?;
        ensure!(
            !item.protected && item.owner.is_some(),
            "当前项不适合交由单一原端核对"
        );
        ensure!(
            !c.target.starts_with(&self.v.data)
                && !self.v.data.starts_with(&c.target)
                && !c.target.starts_with(&self.v.root)
                && !self.v.root.starts_with(&c.target),
            "不处理 Trellis 自身数据"
        );
        ensure!(fingerprint(&c.target)?.0 == c.revision, "目标已变化");
        c.check_retained()?;
        let mut pending = self.pending()?;
        if let Some(existing) = pending
            .iter()
            .find(|e| e.item.target == item.target && e.item.name == item.name)
        {
            ensure!(
                existing.entry.revision == c.revision
                    && existing.item.replacement == item.replacement,
                "已派回清单的版本或替代稿不同，请先核对原清单"
            );
            return Ok(existing.public());
        }
        ensure!(
            !pending.iter().any(|p| p.item.target == item.target),
            "同一配置已有待核对服务，请先完成该项再重新扫描"
        );
        let id = format!("{}-{}", Utc::now().format("%Y%m%d%H%M%S"), id());
        let notice = self.notice(c, &id, reason, replacement, true)?;
        let mut entry = Entry {
            id,
            original: c.target.clone(),
            kind: c.kind.clone(),
            root: c.root.clone(),
            revision: c.revision.clone(),
            after: String::new(),
            at: now(),
            repo: None,
            restored: false,
            purged: false,
        };
        let backup = self.backup(&entry)?;
        dir(backup.parent().unwrap())?;
        if let Some(cfg) = &c.config {
            let raw = storage::read_limited(&c.target, 2 * 1024 * 1024)?;
            ensure!(hash(&raw) == c.revision, "原配置已改变");
            entry.after = hash(without_server(cfg, &raw)?);
            atomic(&backup, &raw)?;
            ensure!(fingerprint(&backup)?.0 == c.revision, "备份校验失败");
        }
        let p = Pending {
            item,
            entry,
            notice,
            backup,
            config: c.config.clone(),
        };
        let result = p.public();
        pending.push(p);
        save(&self.box_dir.join("pending.json"), &pending)?;
        Ok(result)
    }
    // The caller supplies only an ID. Never trust a reported path or success flag.
    pub fn verify(
        &self,
        agent: &str,
        ids: &[String],
        memory_updated: bool,
    ) -> Result<(usize, Vec<String>)> {
        self.verify_with(agent, ids, memory_updated, false)
    }
    /// The desktop user can check a closed client's work. Never fabricate an
    /// MCP receipt, and never let a manual check change another device's slot.
    pub fn verify_manual(&self, agent: &str, id: &str) -> Result<bool> {
        ensure!(!crate::supports_mcp(agent), "请由已接入的原端回执");
        Ok(self.verify_with(agent, &[id.to_owned()], false, true)?.0 > 0)
    }
    fn verify_with(
        &self,
        agent: &str,
        ids: &[String],
        memory_updated: bool,
        manual: bool,
    ) -> Result<(usize, Vec<String>)> {
        let _guard = lock(&self.box_dir.join("cleanup.lock"))?;
        let mut entries = self.entries()?;
        let mut remaining = vec![];
        let mut open = vec![];
        let mut done = vec![];
        for mut p in self.pending()? {
            if p.item.owner.as_deref() != Some(agent) || !ids.contains(&p.entry.id) {
                remaining.push(p);
                continue;
            }
            validate(&p.entry.root, &p.entry.original)?;
            let backup = self.backup(&p.entry)?;
            ensure!(backup == p.backup, "隔离路径不一致");
            let saved = backup.try_exists()?;
            if saved {
                ensure!(
                    fingerprint(&backup)?.0 == p.entry.revision,
                    "隔离原件与清单不符，不能确认完成"
                );
            }
            let matches = if p.item.kind == "mcp" {
                if !saved || !p.entry.original.try_exists()? {
                    false
                } else {
                    let actual = storage::read_limited(&p.entry.original, 2 * 1024 * 1024)?;
                    if hash(&actual) == p.entry.after {
                        true
                    } else if let Some(server) = p.config.as_ref().filter(|s| s.format == "json") {
                        let expected = without_server(
                            server,
                            &storage::read_limited(&backup, 2 * 1024 * 1024)?,
                        )?;
                        let parsed = serde_json::from_slice::<Value>(&actual);
                        let ok = parsed.is_ok_and(|v| {
                            serde_json::from_slice::<Value>(&expected).is_ok_and(|e| e == v)
                        });
                        if ok {
                            p.entry.after = hash(&actual);
                        }
                        ok
                    } else {
                        false
                    }
                }
            } else {
                !p.entry.original.try_exists()?
                    && storage::directory(p.entry.original.parent().unwrap())?
            };
            if !matches {
                open.push(p.entry.id.clone());
                remaining.push(p);
                continue;
            }
            p.notice.at = now();
            p.notice.restorable = saved;
            p.notice.acknowledgements.insert(
                agent.into(),
                json!({"at":now(),"memory_updated":memory_updated,"locally_verified":true,"manual":manual}),
            );
            if saved && !entries.iter().any(|e| e.id == p.entry.id) {
                entries.push(p.entry);
            }
            done.push(p.notice);
        }
        let n = done.len();
        if n > 0 {
            save(&self.box_dir.join("manifest.json"), &entries)?;
            self.v.update_ledger(|rows| {
                for item in done {
                    if !rows.iter().any(|e| e.id == item.id) {
                        rows.push(item);
                    }
                }
                Ok(())
            })?;
            save(&self.box_dir.join("pending.json"), &remaining)?;
        }
        Ok((n, open))
    }
}
fn equivalent(left: &str, right: &str) -> bool {
    let a = left.replace('\\', "/");
    let b = right.replace('\\', "/");
    if cfg!(windows) {
        a.eq_ignore_ascii_case(&b)
    } else {
        a == b
    }
}

// A name inside a different filename, path, or service identifier is not
// evidence. Keep punctuation at the end of a sentence outside the token.
fn mentions(line: &str, name: &str, directory: bool) -> bool {
    if name.is_empty() {
        return false;
    }
    let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    line.match_indices(name).any(|(i, _)| {
        let left = &line[..i];
        let left = left.strip_suffix("./").unwrap_or(left);
        if left
            .chars()
            .next_back()
            .is_some_and(|c| word(c) || matches!(c, '/' | '.'))
        {
            return false;
        }
        let mut right = line[i + name.len()..].chars();
        match right.next() {
            Some('/') => directory,
            Some('.') => right.next().is_none_or(|c| !word(c) && c != '/'),
            Some(c) => !word(c),
            None => true,
        }
    })
}

pub fn refers_to(text: &str, target: &str, kind: &str) -> bool {
    let line = text.replace('\\', "/").to_lowercase();
    let name = target.replace('\\', "/").to_lowercase();
    if kind == "mcp"
        && name.chars().count() < 3
        && !["mcp", "server", "服务"]
            .iter()
            .any(|prefix| line.contains(prefix))
    {
        return line.trim() == name;
    }
    mentions(&line, &name, !matches!(kind, "file" | "mcp"))
}

// Use serde_json to parse every key and value. Splice one member out of the
// original string so unrelated indentation, ordering, escapes and numbers survive.
fn json_remove(s: &str, keys: &[&str]) -> Result<String> {
    let start = s.find('{').context("需要 JSON 对象")?;
    ensure!(s[..start].trim().is_empty(), "需要 JSON 对象");
    let mut cursor = start + 1;
    let mut previous = None;
    let mut selected = None;
    let mut seen = BTreeSet::new();
    let mut edits = None;
    loop {
        let part = s[cursor..].trim_start();
        let key_at = s.len() - part.len();
        if part.starts_with('}') {
            break;
        }
        let mut key = serde_json::Deserializer::from_str(part).into_iter::<String>();
        let field = key.next().context("无效 JSON 键")??;
        ensure!(seen.insert(field.clone()), "配置存在重复键，拒绝修改");
        let rest = part[key.byte_offset()..]
            .trim_start()
            .strip_prefix(':')
            .context("配置格式无效")?
            .trim_start();
        let value_at = s.len() - rest.len();
        let mut value =
            serde_json::Deserializer::from_str(rest).into_iter::<serde::de::IgnoredAny>();
        value.next().context("无效 JSON 值")??;
        let end = value_at + value.byte_offset();
        let tail = s[end..].trim_start();
        let delim = s.len() - tail.len();
        if field == keys[0] {
            if keys.len() > 1 {
                let nested = json_remove(&s[value_at..end], &keys[1..])?;
                edits = Some((value_at, end, nested));
            } else {
                selected = Some(if tail.starts_with(',') {
                    (key_at, delim + 1)
                } else {
                    (previous.unwrap_or(key_at), end)
                });
            }
        }
        if tail.starts_with('}') {
            break;
        }
        ensure!(tail.starts_with(','), "无效分隔符");
        previous = Some(delim);
        cursor = delim + 1;
    }
    let mut out = s.to_owned();
    if let Some((a, b, replacement)) = edits {
        out.replace_range(a..b, &replacement)
    } else {
        let (a, b) = selected.context("目标已消失")?;
        out.replace_range(a..b, "");
    }
    Ok(out)
}

#[test]
fn remove_one_json_member_preserves_every_unrelated_byte() -> Result<()> {
    let source="{\r\n  \"label\" : \"示例\", \"mcpServers\": { \"old\": {\"x\":[1,2]}, \"keep\" : { \"n\":1.00e3 } }\r\n}\r\n";
    let output = json_remove(source, &["mcpServers", "old"])?;
    assert_eq!(output, source.replace("\"old\": {\"x\":[1,2]},", ""));
    let last = json_remove(&output, &["mcpServers", "keep"])?;
    assert_eq!(
        serde_json::from_str::<Value>(&last)?["mcpServers"],
        json!({})
    );
    assert!(json_remove(r#"{"x":1,"x":2}"#, &["x"]).is_err());
    Ok(())
}
