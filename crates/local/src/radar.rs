//! Metadata-only discovery. A registry entry is never permission to launch a program.
use crate::{
    files::*,
    storage,
    vault::{Batch, Capability, Memory, Session, Vault},
};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub binaries: Vec<String>,
    pub data_roots: Vec<String>,
    /// Probe for fingerprints only. Never include these in a scan without consent.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidate_roots: Vec<String>,
    pub memory_globs: Vec<String>,
    pub skills_dirs: Vec<String>,
    pub mcp_configs: Vec<Config>,
    pub cache_dirs: Vec<String>,
    pub session_hints: Vec<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Config {
    pub path: String,
    pub format: String,
    #[serde(alias = "key_path")]
    pub key: String,
}
#[derive(Debug, Clone, Copy, Default)]
pub struct ReadCounts {
    pub sessions: usize,
    pub memories: usize,
    pub tools: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct Gap {
    pub agent: String,
    pub path: PathBuf,
    pub reason: String,
}
#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub gaps: Vec<Gap>,
    #[serde(skip)]
    pub counts: BTreeMap<String, ReadCounts>,
    pub found: Vec<Found>,
    pub batch: Batch,
    pub warnings: Vec<String>,
    pub configs: Vec<Server>,
    pub caches: Vec<Cache>,
}
#[derive(Debug, Serialize)]
pub struct Found {
    pub id: String,
    pub name: String,
    pub deep: bool,
    pub roots: Vec<PathBuf>,
    pub binaries: Vec<PathBuf>,
}
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Server {
    pub agent: String,
    pub file: PathBuf,
    pub key: String,
    pub name: String,
    pub format: String,
    pub revision: String,
    pub issues: Vec<String>,
    pub fingerprint: String,
}
#[derive(Debug, Serialize, Clone)]
pub struct Cache {
    pub agent: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub age_days: u64,
    pub protected: bool,
}
impl Cache {
    pub fn eligible(&self) -> bool {
        !self.protected && self.bytes > 0 && self.age_days >= 30
    }
}
#[derive(Clone)]
pub struct Radar {
    pub home: PathBuf,
    pub search: Vec<PathBuf>,
    pub vars: BTreeMap<String, PathBuf>,
}
fn local_file(path: &Path) -> bool {
    path.parent()
        .is_some_and(|p| storage::directory(p).unwrap_or(false))
        && storage::regular(path, false).unwrap_or(false)
}
impl Radar {
    pub fn local() -> Result<Self> {
        let home = std::env::home_dir().context("无法定位主目录")?;
        let vars = BTreeMap::from_iter(
            ["APPDATA", "LOCALAPPDATA", "PROGRAMFILES"]
                .into_iter()
                .filter_map(|k| Some((k.into(), PathBuf::from(std::env::var_os(k)?)))),
        );
        let mut search: Vec<_> =
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                .filter(|p| p.is_absolute())
                .collect();
        search.extend([".local/bin", "bin", ".cargo/bin", ".npm-global/bin"].map(|p| home.join(p)));
        search.extend(["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin"].map(PathBuf::from));
        if let Some(dir) = vars.get("APPDATA") {
            search.push(dir.join("npm"))
        }
        Ok(Self { home, search, vars })
    }
    pub fn expand(&self, p: &str) -> Option<PathBuf> {
        if let Some(t) = p.strip_prefix("~/") {
            return Some(self.home.join(t));
        }
        if let Some((k, rest)) = p.strip_prefix('%').and_then(|s| s.split_once('%')) {
            return Some(self.vars.get(k)?.join(rest.trim_start_matches(['/', '\\'])));
        }
        Some(PathBuf::from(p))
    }
    fn binaries(&self, bin: &str) -> Vec<PathBuf> {
        if name(bin).is_err() {
            return vec![];
        }
        let mut paths = vec![];
        for dir in &self.search {
            if !storage::directory(dir).unwrap_or(false) {
                continue;
            }
            for ext in ["", ".exe", ".cmd", ".ps1", ".bat"] {
                let p = dir.join(format!("{bin}{ext}"));
                if storage::regular(&p, false).unwrap_or(false) {
                    paths.push(p);
                    break;
                }
            }
        }
        for base in ["LOCALAPPDATA", "PROGRAMFILES"] {
            if let Some(dir) = self.vars.get(base) {
                for rel in [
                    format!("Programs/{bin}/{bin}.exe"),
                    format!("{bin}/{bin}.exe"),
                ] {
                    let p = dir.join(rel);
                    if local_file(&p) {
                        paths.push(p);
                    }
                }
            }
        }
        let mac = PathBuf::from(format!("/Applications/{bin}.app/Contents/MacOS/{bin}"));
        if local_file(&mac) {
            paths.push(mac);
        }
        paths
    }
    pub fn rules(v: &Vault) -> Result<Vec<Rule>> {
        let mut rules: Vec<Rule> = serde_json::from_str(include_str!("../agents-registry.json"))?;
        let local: Vec<Rule> = load(&v.root.join("agents-registry.local.json"))?;
        Self::validate_rules(&local)?;
        for r in local {
            if let Some(entry) = rules.iter_mut().find(|e| e.id == r.id) {
                *entry = r
            } else {
                rules.push(r)
            }
        }
        Ok(rules)
    }
    pub(crate) fn validate_rules(local: &[Rule]) -> Result<()> {
        for r in local {
            name(&r.id)?;
            ensure!(
                matches!(r.kind.as_str(), "desktop" | "cli" | "ide"),
                "未知客户端类型"
            );
        }
        Ok(())
    }
    pub fn preview_directory(&self, root: &Path) -> Result<Rule> {
        ensure!(
            crate::client_paths::data_path(root).is_ok()
                && root != self.home
                && root.parent().is_some()
                && storage::directory(root)?,
            "请选择单个工具目录"
        );
        let mut rule = Self::base_rule()?;
        rule.id = format!("local-{}", &hash(root.to_string_lossy().as_bytes())[..12]);
        rule.name = root.file_name().unwrap().to_string_lossy().to_string();
        rule.data_roots = vec![root.to_string_lossy().to_string()];
        rule.binaries.clear();
        rule.candidate_roots.clear();
        rule.memory_globs = vec!["**/*.md".into()];
        rule.session_hints.clear();
        rule.mcp_configs.clear();
        rule.skills_dirs.clear();
        rule.cache_dirs.clear();
        walk(root, &mut 3000, 0, &mut |p, is_dir| {
            let rel = p
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let leaf = p.file_name().unwrap().to_string_lossy().to_lowercase();
            if is_dir {
                if leaf == "skills" {
                    rule.skills_dirs.push(rel);
                    return false;
                }
                if matches!(&*leaf, "cache" | "logs" | "versions" | "old-bin") {
                    rule.cache_dirs.push(rel);
                    return false;
                }
            } else {
                let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
                if matches!(ext, "json" | "toml") {
                    for key in ["mcpServers", "mcp_servers", "mcp", "servers"] {
                        if config_entries(p, ext, key).is_ok_and(|s| !s.is_empty()) {
                            rule.mcp_configs.push(Config {
                                path: rel.clone(),
                                format: ext.into(),
                                key: key.into(),
                            });
                            return false;
                        }
                    }
                }
                if matches!(ext, "jsonl" | "sqlite" | "sqlite3" | "db")
                    || ext == "json" && leaf.contains("session")
                {
                    rule.session_hints.push(rel);
                }
            }
            true
        });
        Ok(rule)
    }
    fn base_rule() -> Result<Rule> {
        Ok(serde_json::from_str::<Vec<Rule>>(include_str!("../agents-registry.json"))?.remove(0))
    }
    pub fn register(&self, v: &Vault, root: &Path) -> Result<Rule> {
        let rule = self.preview_directory(root)?;
        self.register_preview(v, root, &rule)?;
        Ok(rule)
    }
    pub fn register_preview(&self, v: &Vault, root: &Path, rule: &Rule) -> Result<()> {
        ensure!(
            crate::client_paths::data_path(root).is_ok()
                && root != self.home
                && root.parent().is_some()
                && storage::directory(root)?
                && rule.id == format!("local-{}", &hash(root.to_string_lossy().as_bytes())[..12])
                && rule.data_roots == [root.to_string_lossy().to_string()],
            "目录与预览不一致"
        );
        let _g = v.guard()?;
        let file = v.root.join("agents-registry.local.json");
        let mut local: Vec<Rule> = load(&file)?;
        local.retain(|r| r.id != rule.id);
        local.push(rule.clone());
        save(&file, &local)
    }
    pub fn scan(&self, rules: &[Rule], events: &[Value]) -> Report {
        let mut report = self.discover(rules);
        assess(&mut report, events);
        report
            .caches
            .sort_by_key(|c| std::cmp::Reverse((c.bytes, c.age_days)));
        report
    }
    pub fn discover(&self, rules: &[Rule]) -> Report {
        let mut report = Report::default();
        for rule in rules {
            let deep = crate::clients::builtin(&rule.id).is_some()
                || matches!(rule.id.as_str(), "antigravity" | "hermes");
            let binaries = rule
                .binaries
                .iter()
                .flat_map(|b| self.binaries(b))
                .collect::<Vec<_>>();
            let roots: Vec<_> = rule
                .data_roots
                .iter()
                .filter_map(|s| self.expand(s))
                .filter(|p| {
                    crate::client_paths::data_path(p).is_ok()
                        && p != &self.home
                        && storage::directory(p).unwrap_or_else(|e| {
                            report.gaps.push(Gap {
                                agent: rule.id.clone(),
                                path: p.clone(),
                                reason: format!("目录不可访问或为联接 · {e}"),
                            });
                            report.warnings.push(format!("{} · {e}", rule.id));
                            false
                        })
                })
                .collect();
            if roots.is_empty() && binaries.is_empty() {
                continue;
            }
            report.batch.agents.push(rule.id.clone());
            for root in &roots {
                if let Err(e) = self.read_root(rule, root, deep, &mut report) {
                    report.gaps.push(Gap {
                        agent: rule.id.clone(),
                        path: root.clone(),
                        reason: format!("读取中断 · {e}"),
                    });
                    report.warnings.push(format!("{}: {e}", rule.id))
                }
            }
            report.found.push(Found {
                id: rule.id.clone(),
                name: rule.name.clone(),
                deep,
                roots,
                binaries,
            });
        }
        report
    }
    fn read_root(&self, r: &Rule, root: &Path, deep: bool, out: &mut Report) -> Result<()> {
        let agent = &r.id;
        let patterns = r
            .memory_globs
            .iter()
            .map(|s| glob::Pattern::new(s))
            .collect::<Result<Vec<_>, _>>()?;
        if !patterns.is_empty() {
            let mut remaining = 4000;
            let mut bytes = 16 * 1024 * 1024usize;
            walk(root, &mut remaining, 0, &mut |p, d| {
                let rel = p.strip_prefix(root).unwrap();
                if d {
                    // Avoid walking unrelated application trees for anchored globs.
                    if !r.memory_globs.iter().any(|glob| {
                        let head = glob.split('/').next().unwrap_or("");
                        head.contains(['*', '?', '[']) || rel.starts_with(head)
                    }) {
                        return false;
                    }
                    return !matches!(
                        p.file_name().unwrap().to_str(),
                        Some(
                            "skills"
                                | "cache"
                                | "logs"
                                | "sessions"
                                | "plugins"
                                | "Cache"
                                | "versions"
                        )
                    );
                }
                if bytes > 0
                    && p.extension().is_some_and(|x| x == "md")
                    && patterns.iter().any(|pattern| pattern.matches_path(rel))
                {
                    if let Ok(raw) = storage::read_text(p, 512 * 1024) {
                        bytes = bytes.saturating_sub(raw.len());
                        out.batch.memories.push(Memory {
                            agent: agent.clone(),
                            path: p.display().to_string(),
                            text: crate::privacy::scrub(&raw),
                            date: modified(p),
                            ..Default::default()
                        });
                    }
                }
                false
            });
            if remaining == 0 || bytes == 0 {
                out.warnings.push(format!(
                    "{agent} · 原生记忆目录超限或不可读，已保留部分结果"
                ));
            }
        }
        for sub in &r.skills_dirs {
            let base = path(root, Path::new(sub))?;
            let mut installs = Vec::new();
            for p in children(&base)?.into_iter().filter(|p| p.is_dir()) {
                if !storage::regular(&p.join("SKILL.md"), false).unwrap_or(false) {
                    let nested = storage::entries(&p, 512, &mut 0)
                        .into_iter()
                        .map(|e| e.path())
                        .filter(|dir| {
                            storage::regular(dir, true).unwrap_or(false)
                                && storage::regular(&dir.join("SKILL.md"), false).unwrap_or(false)
                        })
                        .collect::<Vec<_>>();
                    if !nested.is_empty()
                        || p.file_name().is_some_and(|s| s == ".system")
                        || storage::regular(&p.join(".codex-system-skills.marker"), false)
                            .unwrap_or(false)
                    {
                        installs.extend(nested);
                        continue;
                    }
                }
                installs.push(p);
            }
            for p in installs {
                let file = p.join("SKILL.md");
                let mut issues = vec![];
                let s = storage::read_text(&file, 2 * 1024 * 1024).unwrap_or_default();
                if s.trim().is_empty()
                    || !s.starts_with("---")
                    || !s.contains("name:")
                    || !s.contains("description:")
                {
                    issues.push("broken".into())
                }
                let mut cap = Capability {
                    agent: agent.clone(),
                    kind: "skill".into(),
                    name: p.file_name().unwrap().to_string_lossy().to_string(),
                    path: p.display().to_string(),
                    fingerprint: hash(&s),
                    bytes: s.len() as u64,
                    issues,
                    ..Default::default()
                };
                if s.chars().count() > 12000 {
                    cap.issues.push("high_chars".into())
                }
                out.batch.capabilities.push(cap);
            }
        }
        if agent == "hermes" {
            // Only presence and size. YAML can contain inline provider credentials.
            let file = root.join("config.yaml");
            if local_file(&file) {
                out.batch.capabilities.push(Capability {
                    agent: agent.clone(),
                    kind: "config".into(),
                    name: "config.yaml".into(),
                    path: file.display().to_string(),
                    bytes: fs::symlink_metadata(file)?.len(),
                    ..Default::default()
                });
            }
        }
        for cfg in &r.mcp_configs {
            let file = if cfg.path == "~/.claude.json" && agent == "claude-code" {
                self.home.join(".claude.json")
            } else {
                path(root, Path::new(&cfg.path))?
            };
            if !local_file(&file) {
                continue;
            }
            let entries = match config_entries(&file, &cfg.format, &cfg.key) {
                Ok(e) => e,
                Err(e) => {
                    let reason = if e.is::<serde_json::Error>() || e.is::<toml_edit::TomlError>() {
                        "MCP 配置语法错误"
                    } else {
                        "MCP 配置不可读或暂不支持此结构，仅只读跳过"
                    };
                    out.warnings.push(format!("{reason} {}", file.display()));
                    continue;
                }
            };
            let entries = match entries {
                Servers::Map(map) => map,
                Servers::Array(names) => {
                    // Arrays are inventory only. Never hand them to object-key cleanup.
                    for name in names {
                        out.batch.capabilities.push(Capability {
                            agent: agent.clone(),
                            kind: "mcp".into(),
                            name,
                            path: file.display().to_string(),
                            issues: vec!["array_readonly".into()],
                            ..Default::default()
                        });
                    }
                    continue;
                }
            };
            let revision = hash(storage::read_limited(&file, 2 * 1024 * 1024)?);
            for (key, value) in entries {
                let mut issues = vec![];
                let cmd = value["command"].as_str().unwrap_or("");
                let mut args = Vec::new();
                for part in value["command"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .chain(value["args"].as_array().into_iter().flatten())
                {
                    if let Some(s) = part.as_str() {
                        args.push(s)
                    }
                }
                let program = if cmd.is_empty() {
                    args.first().copied().unwrap_or("")
                } else {
                    cmd
                };
                let missing = |arg: &str| {
                    if arg.starts_with('-') || arg.contains("://") || arg.contains('$') {
                        return false;
                    }
                    let p = self.expand(arg).unwrap_or_else(|| PathBuf::from(arg));
                    if p.is_absolute() {
                        !local_file(&p)
                    } else if arg.contains(['\\', '/'])
                        || arg.ends_with(".js")
                        || arg.ends_with(".py")
                    {
                        !local_file(&file.parent().unwrap().join(p))
                    } else {
                        arg == program && self.binaries(arg).is_empty()
                    }
                };
                if !program.is_empty()
                    && (missing(program)
                        || args.iter().any(|s| {
                            (s.ends_with(".js")
                                || s.ends_with(".py")
                                || s.ends_with(".mjs")
                                || s.ends_with(".exe"))
                                && missing(s)
                        }))
                {
                    issues.push("missing_path".into());
                }
                if program.is_empty()
                    && value["url"]
                        .as_str()
                        .or_else(|| value["httpUrl"].as_str())
                        .is_none()
                {
                    issues.push("invalid".into());
                }
                let fingerprint =
                    hash(json!([program, args, value["url"], value["httpUrl"]]).to_string());
                out.configs.push(Server {
                    agent: agent.clone(),
                    file: file.clone(),
                    key: cfg.key.clone(),
                    name: key.clone(),
                    format: cfg.format.clone(),
                    revision: revision.clone(),
                    issues: issues.clone(),
                    fingerprint: fingerprint.clone(),
                });
                out.batch.capabilities.push(Capability {
                    agent: agent.clone(),
                    kind: "mcp".into(),
                    name: key,
                    path: file.display().to_string(),
                    fingerprint,
                    issues,
                    ..Default::default()
                });
            }
        }
        for sub in &r.cache_dirs {
            let p = path(root, Path::new(sub))?;
            if !fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir())
                || out.caches.iter().any(|c| same_location(&c.path, &p))
            {
                continue;
            }
            match cache_inventory(agent, &p) {
                Ok(entries) => out.caches.extend(entries),
                Err(_) => out
                    .warnings
                    .push(format!("缓存未完整读取，已跳过 {}", p.display())),
            }
        }
        if !deep {
            for hint in &r.session_hints {
                let p = path(root, Path::new(hint))?;
                if p.is_dir() {
                    walk(&p, &mut 2000, 0, &mut |file, d| {
                        if !d {
                            read_sessions(agent, file, out)
                        }
                        true
                    });
                } else if local_file(&p) {
                    read_sessions(agent, &p, out);
                }
            }
        }
        Ok(())
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum CacheLocation {
    #[cfg(unix)]
    Directory(u64, u64),
    Path(PathBuf),
}

fn cache_location(path: &Path) -> CacheLocation {
    // Case sensitivity belongs to the volume. Never resolve a link to its target.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(meta) = fs::symlink_metadata(path) {
            if meta.is_dir() {
                return CacheLocation::Directory(meta.dev(), meta.ino());
            }
        }
    }
    #[cfg(windows)]
    if let Some(name) = path.to_str() {
        return CacheLocation::Path(PathBuf::from(name.to_lowercase()));
    }
    // Keep distinct paths distinct if metadata is unavailable.
    CacheLocation::Path(path.to_owned())
}

fn same_location(a: &Path, b: &Path) -> bool {
    a == b || cache_location(a) == cache_location(b)
}

fn version(p: &Path) -> Option<Vec<u64>> {
    let name = p
        .file_name()?
        .to_str()?
        .trim_start_matches('v')
        .trim_end_matches(".exe");
    let parts = name
        .split('.')
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    (2..=4).contains(&parts.len()).then_some(parts)
}
// Unlike a discovery walk, a cleanup estimate cannot skip nested caches,
// developer folders, inaccessible entries or the newest installed binary.
fn cache_inventory(agent: &str, root: &Path) -> Result<Vec<Cache>> {
    let versions = root
        .file_name()
        .is_some_and(|f| f.eq_ignore_ascii_case("versions"));
    let paths = if versions {
        children(root)?
    } else {
        vec![root.to_owned()]
    };
    let highest = paths.iter().filter_map(|p| version(p)).max();
    let mut remaining = 20_000usize;
    let mut out = Vec::new();
    for dir in paths {
        let mut stack = vec![dir.clone()];
        let mut bytes = 0u64;
        let mut age = None;
        let mut protected = versions && (version(&dir).is_none() || version(&dir) == highest);
        while let Some(p) = stack.pop() {
            ensure!(remaining > 0 && !crate::budget::expired(), "缓存读取超限");
            remaining -= 1;
            let meta = fs::symlink_metadata(&p)?;
            ensure!(storage::regular(&p, meta.is_dir())?, "缓存目录已变更");
            if p.file_name().is_some_and(|f| {
                matches!(
                    f.to_string_lossy().to_ascii_lowercase().as_str(),
                    ".git"
                        | ".ssh"
                        | ".gnupg"
                        | ".aws"
                        | "skills"
                        | "memories"
                        | "sessions"
                        | "vault.json"
                        | "agents.md"
                        | "claude.md"
                        | "skill.md"
                )
            }) {
                protected = true;
            }
            if meta.is_dir() {
                for entry in fs::read_dir(&p)? {
                    ensure!(stack.len() < remaining, "缓存目录过大");
                    stack.push(entry?.path());
                }
            } else {
                bytes = bytes.saturating_add(meta.len());
                let days = meta
                    .modified()?
                    .elapsed()
                    .map_or(0, |t| t.as_secs() / 86_400);
                age = Some(age.map_or(days, |prev: u64| prev.min(days)));
            }
        }
        out.push(Cache {
            agent: agent.into(),
            path: dir,
            bytes,
            age_days: age.unwrap_or(0),
            protected,
        });
    }
    Ok(out)
}

pub(crate) fn walk(
    root: &Path,
    budget: &mut usize,
    depth: usize,
    visit: &mut impl FnMut(&Path, bool) -> bool,
) {
    if *budget == 0 || depth > 10 || !storage::directory(root).unwrap_or(false) {
        *budget = 0;
        return;
    }
    let Ok(items) = fs::read_dir(root) else {
        *budget = 0;
        return;
    };
    for item in items {
        let Ok(item) = item else {
            *budget = 0;
            break;
        };
        if crate::budget::expired() {
            *budget = 0;
        }
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let path = item.path();
        if matches!(
            item.file_name().to_str(),
            Some(".git" | ".ssh" | ".aws" | "node_modules" | "target" | ".venv" | ".gnupg")
        ) {
            continue;
        }
        let Ok(ty) = item.file_type() else { continue };
        if !storage::regular(&path, ty.is_dir()).unwrap_or(false) {
            continue;
        }
        if visit(&path, ty.is_dir()) && ty.is_dir() {
            walk(&path, budget, depth + 1, visit);
        }
    }
}
pub(crate) fn age_days(p: &Path) -> u64 {
    p.metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .map_or(0, |d| d.as_secs() / 86400)
}
fn modified(p: &Path) -> String {
    p.metadata()
        .and_then(|m| m.modified())
        .map(|t| DateTime::<Utc>::from(t).to_rfc3339())
        .unwrap_or_else(|_| now())
}
enum Servers {
    Map(BTreeMap<String, Value>),
    Array(Vec<String>),
}
impl Servers {
    fn is_empty(&self) -> bool {
        match self {
            Self::Map(m) => m.is_empty(),
            Self::Array(a) => a.is_empty(),
        }
    }
}
fn config_entries(p: &Path, format: &str, key: &str) -> Result<Servers> {
    let raw = storage::read_text(p, 2 * 1024 * 1024)?;
    let mut out = BTreeMap::new();
    match format {
        "json" => {
            let v: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))?;
            let mut item = &v;
            for k in key.split('.') {
                let Some(n) = item.get(k) else {
                    return Ok(Servers::Map(out));
                };
                item = n;
            }
            if let Some(array) = item.as_array() {
                let names = array
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        ["name", "id"]
                            .into_iter()
                            .filter_map(|k| s[k].as_str())
                            .find(|n| !n.trim().is_empty() && !crate::privacy::sensitive(n))
                            .map(|n| clean(n, 128))
                            .unwrap_or_else(|| format!("MCP #{}", i + 1))
                    })
                    .collect();
                return Ok(Servers::Array(names));
            }
            for (name, server) in item.as_object().context("服务器列表应为对象")? {
                out.insert(name.clone(), server.clone());
            }
        }
        "toml" => {
            let doc = raw.parse::<toml_edit::DocumentMut>()?;
            let mut item = doc.as_item();
            for k in key.split('.') {
                let Some(n) = item.get(k) else {
                    return Ok(Servers::Map(out));
                };
                item = n;
            }
            for (name, server) in item.as_table_like().context("服务器列表应为表")?.iter() {
                let mut v = json!({});
                for key in ["command", "args", "url", "httpUrl"] {
                    if let Some(item) = server.get(key) {
                        if let Some(arr) = item.as_array() {
                            v[key] =
                                json!(arr.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>())
                        } else {
                            v[key] = json!(item.as_str())
                        }
                    }
                }
                out.insert(name.into(), v);
            }
        }
        _ => anyhow::bail!("MCP 仅支持 JSON/TOML"),
    }
    Ok(Servers::Map(out))
}
pub fn digest(problem: &str, conclusion: &str) -> String {
    let p = clean(problem, 240);
    let c = clean(conclusion, 390);
    match (p.is_empty(), c.is_empty()) {
        (true, true) => String::new(),
        (false, true) => format!("问题 · {p}"),
        (true, false) => format!("结论 · {c}"),
        _ => format!("问题 · {p}\n结论 · {c}"),
    }
}
fn read_sessions(agent: &str, p: &Path, out: &mut Report) {
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
    let mut append = |v: &Value| {
        let field = |keys: &[&str]| {
            keys.iter()
                .find_map(|k| v[*k].as_str().or_else(|| v[*k]["content"].as_str()))
                .unwrap_or("")
        };
        let mut title = field(&["title", "name", "subject"]);
        let messages = v["messages"].as_array();
        let last =
            |role: &str| messages?.iter().rev().find(|m| m["role"] == role)?["content"].as_str();
        let problem = last("user").unwrap_or_else(|| field(&["question", "problem", "prompt"]));
        if title.is_empty() {
            title = problem
        }
        if title.trim().is_empty() {
            return;
        }
        let mut id = field(&["session_id", "id", "sessionId", "thread_id"]).to_string();
        if id.is_empty() {
            id = format!("gen-{}", &hash(format!("{}{}", p.display(), title))[..16])
        }
        let mut date = field(&["date", "updated_at", "timestamp", "created_at", "time"]).to_owned();
        if date.len() < 10 || date.bytes().all(|b| b.is_ascii_digit()) {
            date = ["timestamp", "updated_at", "created_at", "time"]
                .iter()
                .find_map(|k| v[*k].as_i64().or_else(|| v[*k].as_str()?.parse().ok()))
                .and_then(|n| {
                    DateTime::from_timestamp_millis(if n < 10_000_000_000 {
                        n.saturating_mul(1000)
                    } else {
                        n
                    })
                })
                .map(|t| t.to_rfc3339())
                .unwrap_or_else(|| modified(p));
        }
        let conclusion = last("assistant")
            .unwrap_or_else(|| field(&["digest", "summary", "conclusion", "answer", "response"]));
        out.batch.sessions.push(Session {
            agent: agent.into(),
            session_id: id,
            title: clean(title, 240),
            digest: digest(problem, conclusion),
            date,
            workspace: field(&["cwd", "workspace", "directory"]).into(),
            project: field(&["project"]).into(),
            ..Default::default()
        });
    };

    let result = (|| -> Result<()> {
        match ext {
            "jsonl" | "json" => {
                let input = storage::read_text(p, 8 * 1024 * 1024)?;
                if ext == "jsonl" {
                    for line in input.lines().take(4000) {
                        if let Ok(v) = serde_json::from_str(line) {
                            append(&v)
                        }
                    }
                } else {
                    let v: Value = serde_json::from_str(&input)?;
                    if let Some(entries) = v.as_array().or_else(|| v["sessions"].as_array()) {
                        for row in entries.iter().take(4000) {
                            append(row)
                        }
                    } else {
                        append(&v)
                    }
                }
            }
            "db" | "sqlite" | "sqlite3" => {
                let db = storage::open_local(p)?.context("无法打开只读索引")?;
                for table in ["sessions", "session", "conversations", "threads"] {
                    if !db.table_exists(None, table)? {
                        continue;
                    }
                    let q = db.prepare(&format!("SELECT * FROM {table} LIMIT 0"))?;
                    let names = q.column_names();
                    let fields = [
                        "id",
                        "session_id",
                        "title",
                        "subject",
                        "name",
                        "created_at",
                        "updated_at",
                        "date",
                        "timestamp",
                        "cwd",
                        "workspace",
                        "project",
                        "summary",
                        "digest",
                        "conclusion",
                        "question",
                    ]
                    .into_iter()
                    .filter(|k| names.contains(k))
                    .collect::<Vec<_>>();
                    if fields.is_empty() {
                        continue;
                    }
                    let sql = fields
                        .iter()
                        .map(|k| format!("substr(\"{k}\",1,2048)"))
                        .collect::<Vec<_>>()
                        .join(",");
                    let mut q = db.prepare(&format!("SELECT {sql} FROM {table} LIMIT 2000"))?;
                    let mut rows = q.query([])?;
                    while let Some(row) = rows.next()? {
                        let mut v = json!({});
                        for (i, k) in fields.iter().enumerate() {
                            let s = row.get::<_, String>(i).unwrap_or_default();
                            v[*k] = json!(s);
                        }
                        append(&v);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    })();
    if result.is_err() {
        out.warnings
            .push(format!("无法读取会话索引 {}", p.display()));
    }
}
pub fn assess(out: &mut Report, events: &[Value]) {
    // Several registries may point to the same directory. Count a physical
    // cache once and never offer overlapping parents and children together.
    out.caches.sort_by_key(|c| c.path.components().count());
    let mut roots = BTreeSet::new();
    out.caches.retain(|c| {
        if c.path
            .ancestors()
            .skip(1)
            .any(|p| roots.contains(&cache_location(p)))
        {
            return false;
        }
        roots.insert(cache_location(&c.path))
    });
    out.caches
        .sort_by_key(|c| std::cmp::Reverse((c.bytes, c.age_days)));
    let mut usage = BTreeMap::new();
    for e in events {
        let (Some(agent), Some(kind), Some(name)) =
            (e["agent"].as_str(), e["kind"].as_str(), e["name"].as_str())
        else {
            continue;
        };
        let (loaded, last) = usage.entry((agent, kind, name)).or_insert((false, None));
        match e["action"].as_str() {
            Some("load" | "read" | "available" | "visible") => *loaded = true,
            Some("invoke" | "ok" | "fail") => {
                let time = e["at"]
                    .as_str()
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok());
                *last = (*last).max(time);
            }
            _ => (),
        }
    }
    let mut copies = BTreeMap::<_, BTreeSet<_>>::new();
    for item in &out.batch.capabilities {
        copies
            .entry((item.kind.clone(), item.fingerprint.clone()))
            .or_default()
            .insert((item.path.clone(), item.name.clone()));
    }
    for item in &mut out.batch.capabilities {
        if !item.fingerprint.is_empty()
            && item.fingerprint != hash("")
            && copies[&(item.kind.clone(), item.fingerprint.clone())].len() > 1
        {
            item.issues.push("duplicate".into())
        }
        let (loaded, last) = usage
            .get(&(item.agent.as_str(), item.kind.as_str(), item.name.as_str()))
            .copied()
            .unwrap_or_default();
        item.last_used = last.map(|t| t.to_rfc3339()).unwrap_or_default();
        if last.is_some_and(|t| Utc::now().signed_duration_since(t) > chrono::Duration::days(90)) {
            item.issues.push("unused_90d".into());
        }
        if item.kind == "skill" && Path::new(&item.path).is_absolute() {
            let file = Path::new(&item.path).join("SKILL.md");
            if storage::open_regular(&file)
                .ok()
                .and_then(|f| f.metadata().ok())
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age.as_secs() > 90 * 86400)
            {
                item.issues.push("old_file".into());
            }
        }
        if loaded && last.is_none() && item.issues.iter().any(|s| s == "high_chars") {
            item.issues.push("loaded_only".into())
        }
        if item.kind == "mcp" {
            for server in &mut out.configs {
                if server.file == Path::new(&item.path) && server.name == item.name {
                    server.issues = item.issues.clone();
                }
            }
        }
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    #[test]
    fn cache_aliases_and_nested_roots_follow_volume_case_sensitivity() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let lower = temp.path().join("cache");
        let upper = temp.path().join("Cache");
        fs::create_dir(&lower)?;
        let distinct = match fs::create_dir(&upper) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
            Err(e) => return Err(e.into()),
        };
        assert_eq!(same_location(&lower, &upper), !distinct);
        let child = upper.join("node_modules");
        fs::create_dir(&child)?;
        let mut report = Report::default();
        for path in [&child, &lower] {
            report.caches.extend(cache_inventory("test", path)?);
        }
        assess(&mut report, &[]);
        assert_eq!(report.caches.len(), if distinct { 2 } else { 1 });
        assert_eq!(report.caches[0].path, lower);
        report.caches.extend(cache_inventory("test", &upper)?);
        assess(&mut report, &[]);
        assert_eq!(report.caches.len(), if distinct { 2 } else { 1 });
        assert!(report.caches.iter().all(|c| c.path != child));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn cache_identity_does_not_follow_a_symlink() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let link = temp.path().join("alias");
        std::os::unix::fs::symlink(temp.path(), &link)?;
        assert!(!same_location(temp.path(), &link));
        Ok(())
    }
}
