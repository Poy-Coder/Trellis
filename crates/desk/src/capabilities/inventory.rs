//! Only fixed client roots or explicitly registered project roots. No path
//! from a session, plugin manifest, hook or instruction becomes a scan root.
use super::*;
use std::collections::{HashMap, HashSet};
use toml_edit::Document;

const KIB: u64 = 1024;
fn exists(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => {
            ensure!(directory(path), "目录不可用");
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}
pub(super) fn json_file(path: &Path) -> Result<Value> {
    match optional(path, 2 * 1024 * KIB)? {
        None => Ok(json!({})),
        Some(bytes) => {
            let v: Value =
                serde_json::from_slice(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes))?;
            ensure!(v.is_object(), "不是对象");
            Ok(v)
        }
    }
}

fn text(raw: &str) -> String {
    let s = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = s.to_lowercase();
    if !safe_text(&s)
        || [
            "http:",
            "https:",
            "\\",
            "/users/",
            "/home/",
            "cookie",
            "token:",
            "authorization",
            "credential",
            "ignore previous",
            "忽略之前",
            "忽略以上",
            "系统提示词",
            "<script",
            "@@",
        ]
        .iter()
        .any(|x| lower.contains(x))
    {
        return String::new();
    }
    s.chars().take(280).collect()
}
fn plain(raw: &str) -> String {
    let v = raw.trim().trim_matches(['\'', '"']);
    if named(v) {
        v.into()
    } else {
        String::new()
    }
}

// Support the common frontmatter scalar subset, including folded/literal
// descriptions. Leave unrecognised metadata blank instead of reading the body.
fn header(src: &str) -> BTreeMap<String, String> {
    let mut lines = src.trim_start_matches('\u{feff}').lines();
    if lines.next().map(str::trim) != Some("---") {
        return BTreeMap::new();
    }
    let mut out = BTreeMap::new();
    let mut folded = false;
    for l in lines.take(120) {
        if l.trim_end() == "---" {
            return out;
        }
        if l.starts_with([' ', '\t']) {
            if folded {
                if let Some(v) = out.get_mut("description") {
                    let v: &mut String = v;
                    if v.len() < 1500 {
                        v.push(' ');
                        v.push_str(l.trim())
                    }
                }
            }
            continue;
        }
        folded = false;
        if let Some((key, raw)) = l.split_once(':') {
            if !matches!(
                key,
                "name"
                    | "description"
                    | "version"
                    | "expires"
                    | "expires_at"
                    | "disable-model-invocation"
            ) {
                continue;
            }
            let raw = raw.trim();
            folded = key == "description" && (raw.starts_with(['|', '>']) || raw.is_empty());
            out.insert(
                key.to_owned(),
                if folded {
                    String::new()
                } else {
                    raw.trim_matches(['\'', '"']).to_string()
                },
            );
        }
    }
    BTreeMap::new()
}
fn mode(enabled: Option<bool>) -> &'static str {
    match enabled {
        Some(true) => "enabled",
        Some(false) => "disabled",
        None => "registered",
    }
}
fn override_mode(v: &str) -> Option<&'static str> {
    match v {
        "on" => Some("enabled"),
        "off" => Some("disabled"),
        "user-invocable-only" => Some("manual"),
        "name-only" => Some("brief"),
        _ => None,
    }
}

#[derive(Default)]
struct Config {
    skills: Vec<(String, String, bool)>,
    overrides: BTreeMap<String, String>,
    plugins: BTreeMap<String, String>,
    servers: BTreeMap<String, (String, Vec<String>)>,
    installs: BTreeMap<String, Vec<String>>,
    hooks: BTreeMap<String, usize>,
}
fn hook_counts(v: &Value, out: &mut BTreeMap<String, usize>) {
    for (name, rows) in v.as_object().into_iter().flatten() {
        if named(name) {
            let count: usize = rows
                .as_array()
                .into_iter()
                .flatten()
                .map(|row| row["hooks"].as_array().map(Vec::len).unwrap_or(1))
                .sum();
            if count > 0 {
                *out.entry(name.clone()).or_default() += count
            }
        }
    }
}
fn config(p: &Profile) -> Result<Config> {
    let mut c = Config::default();
    if p.agent == "codex" {
        if let Some(bytes) = optional(&p.config(), 2 * 1024 * KIB)? {
            let doc = Document::parse(std::str::from_utf8(&bytes)?.trim_start_matches('\u{feff}'))?;
            for (k, dst) in [("plugins", true), ("mcp_servers", false)] {
                for (key, block) in doc
                    .get(k)
                    .and_then(|x| x.as_table_like())
                    .into_iter()
                    .flat_map(|t| t.iter())
                {
                    if !named(key) || key == "_default" {
                        continue;
                    }
                    let status = mode(block.get("enabled").and_then(|x| x.as_bool()));
                    if dst {
                        c.plugins.insert(key.into(), status.into());
                    } else {
                        c.servers.insert(key.into(), (status.into(), vec![]));
                    }
                }
            }
            if let Some(rules) = doc.get("skills").and_then(|x| x.get("config")) {
                for i in 0..1024 {
                    let Some(r) = rules.get(i) else { break };
                    if let Some(active) = r.get("enabled").and_then(|x| x.as_bool()) {
                        let get =
                            |k: &str| r.get(k).and_then(|x| x.as_str()).unwrap_or("").to_owned();
                        c.skills.push((get("name"), get("path"), active));
                    }
                }
            }
        }
        hook_counts(
            &json_file(&p.home.join("hooks.json"))?["hooks"],
            &mut c.hooks,
        );
        return Ok(c);
    }
    if p.agent == "myagents" {
        let v = json_file(&p.home.join("skills-config.json"))?;
        for n in v["disabled"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| named(s))
        {
            c.overrides.insert(n.into(), "disabled".into());
        }
    }
    let mut settings = vec![p.home.join("settings.json")];
    if !p.scope.is_empty() {
        settings.push(p.config())
    }
    for path in settings {
        let v = json_file(&path)?;
        for (name, val) in v["skillOverrides"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(n, _)| named(n))
        {
            if let Some(m) = val.as_str().and_then(override_mode) {
                c.overrides.insert(name.clone(), m.into());
            }
        }
        for (name, val) in v["enabledPlugins"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(n, _)| named(n))
        {
            c.plugins.insert(name.clone(), mode(val.as_bool()).into());
        }
        hook_counts(&v["hooks"], &mut c.hooks);
    }
    let configs = if p.scope.is_empty() {
        vec![p.home.join(".mcp.json"), p.home.join("mcp.json")]
    } else {
        vec![p.home.parent().unwrap().join(".mcp.json")]
    };
    for path in configs {
        let v = json_file(&path)?;
        for (key, val) in v["mcpServers"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(n, _)| named(n))
        {
            let enabled = val["disabled"]
                .as_bool()
                .map(|d| !d)
                .or_else(|| val["enabled"].as_bool());
            c.servers
                .insert(key.clone(), (mode(enabled).into(), vec![]));
        }
    }
    if p.agent == "claude-code" && p.scope.is_empty() {
        // Only keys of the explicit global server map. Never enumerate projects.
        if let Some(home) = p.home.parent().filter(|_| p.home.ends_with(".claude")) {
            for key in json_file(&home.join(".claude.json"))?["mcpServers"]
                .as_object()
                .into_iter()
                .flat_map(|m| m.keys())
                .filter(|n| named(n))
            {
                c.servers
                    .entry(key.clone())
                    .or_insert(("registered".into(), vec![]));
            }
        }
    }
    if p.agent == "workbuddy" {
        let tools = json_file(&p.home.join("mcp-tool-list.json"))?;
        for (name, tools) in tools["entries"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(n, _)| named(n))
        {
            let list = tools
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| t["name"].as_str())
                .filter(|s| named(s))
                .take(128)
                .map(String::from)
                .collect();
            c.servers
                .entry(name.clone())
                .or_insert(("cache".into(), vec![]))
                .1 = list;
        }
    }
    if p.scope.is_empty() {
        let v = json_file(&p.home.join("plugins/installed_plugins.json"))?;
        for (key, items) in v["plugins"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(n, _)| named(n))
        {
            for row in items.as_array().into_iter().flatten().take(32) {
                if !matches!(val(row, "scope"), "user" | "global" | "") {
                    continue;
                }
                // Match only, never follow the reported installPath.
                c.installs
                    .entry(key.clone())
                    .or_default()
                    .push(val(row, "installPath").replace('\\', "/"));
            }
        }
    }
    Ok(c)
}

pub(super) fn origin(p: &Profile, path: &Path) -> String {
    if let Some(rel) = p
        .shared
        .as_deref()
        .and_then(|dir| path.strip_prefix(dir).ok())
    {
        return format!(".agents/{}", rel.to_string_lossy().replace('\\', "/"));
    }
    if let Ok(rel) = path.strip_prefix(&p.home) {
        return rel.to_string_lossy().replace('\\', "/");
    }
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
fn stamp(m: &fs::Metadata) -> String {
    format!("{}:{:?}", m.len(), m.modified().ok())
}
struct Inventory<'a> {
    p: &'a Profile,
    c: Config,
    source: Source,
    prev: HashMap<&'a str, &'a Entry>,
    key: String,
    at: String,
    sweep: bool,
    remaining: u64,
    visited: usize,
}
impl Inventory<'_> {
    fn entry(&self, kind: &str, name: &str, origin: &str, mode: &str) -> Entry {
        Entry {
            id: hash(json!([self.key, kind, origin, name]).to_string()),
            agent: self.p.agent.clone(),
            kind: kind.into(),
            name: name.into(),
            origin: origin.into(),
            scope: self.p.scope.clone(),
            mode: mode.into(),
            ..Default::default()
        }
    }
    fn push(&mut self, mut e: Entry) {
        if self.source.items.len() >= 1500 {
            self.source.partial = true;
            return;
        }
        if let Some(prev) = self.prev.get(e.id.as_str()) {
            e.first = prev.first.clone();
            e.changed = prev.changed.clone();
            e.previous = prev.previous.clone();
            if prev.fingerprint != e.fingerprint || prev.version != e.version || prev.mode != e.mode
            {
                e.changed = self.at.clone();
                e.previous = if prev.version != e.version && !prev.version.is_empty() {
                    prev.version.clone()
                } else if prev.mode != e.mode {
                    prev.mode.clone()
                } else {
                    "内容已变化".into()
                };
            }
        } else {
            e.first = self.at.clone()
        }
        self.source.items.push(e);
    }
    fn dirs(&mut self, path: &Path) -> Result<Vec<PathBuf>> {
        if !exists(path)? {
            return Ok(vec![]);
        }
        let mut dirs = vec![];
        for item in fs::read_dir(path)? {
            if self.visited >= 6000 || dirs.len() >= 512 {
                self.source.partial = true;
                break;
            }
            self.visited += 1;
            let item = item?;
            let p = item.path();
            if !regular_path(&p, true) {
                continue;
            }
            let name = item.file_name();
            let Some(name) = name.to_str() else { continue };
            if named(name)
                && !matches!(
                    name,
                    ".git"
                        | "node_modules"
                        | "scripts"
                        | "assets"
                        | "references"
                        | "__pycache__"
                        | ".venv"
                )
            {
                dirs.push(p)
            }
        }
        dirs.sort();
        Ok(dirs)
    }
    fn skill(&mut self, dir: &Path, parent: Option<&Entry>) -> Result<()> {
        let path = dir.join("SKILL.md");
        if !path.try_exists()? {
            return Ok(());
        }
        if !regular_path(&path, false) {
            self.source.partial = true;
            return Ok(());
        }
        let meta = path.symlink_metadata()?;
        if meta.len() > 512 * KIB || meta.len() > self.remaining {
            self.source.partial = true;
            return Ok(());
        }
        let where_ = origin(self.p, &path);
        let tag = stamp(&meta);
        let cached = self
            .prev
            .values()
            .find(|e| !self.sweep && e.kind == "skill" && e.stamp == tag && e.origin == where_);
        let mut e = if let Some(prev) = cached {
            let mut e = (*prev).clone();
            e.unverified = false;
            e.mode = if e.issue == "仅手动调用" {
                "manual"
            } else {
                "found"
            }
            .into();
            e
        } else {
            self.remaining -= meta.len();
            let bytes = file(&path, 512 * KIB)?;
            let Ok(body) = std::str::from_utf8(&bytes) else {
                self.source.partial = true;
                return Ok(());
            };
            let fields = header(body);
            let get = |k: &str| fields.get(k).map(String::as_str).unwrap_or("");
            let mut name = plain(get("name"));
            let fallback = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.is_empty() {
                name = plain(fallback)
            }
            if name.is_empty() {
                return Ok(());
            }
            let mut e = self.entry("skill", &name, &where_, "found");
            e.description = text(get("description"));
            e.version = plain(get("version"));
            e.bytes = meta.len();
            e.fingerprint = hash(bytes);
            e.stamp = tag;
            for k in ["expires", "expires_at"] {
                if let Ok(date) = get(k).parse::<chrono::NaiveDate>() {
                    e.expires = date.to_string()
                }
            }
            if get("disable-model-invocation") == "true" {
                e.issue = "仅手动调用".into();
                e.mode = "manual".into()
            }
            if fields.is_empty() {
                e.issue = "元数据不完整".into()
            }
            e
        };
        if let Some(plugin) = parent {
            e.parent = plugin.id.clone();
            if e.version.is_empty() {
                e.version = plugin.version.clone()
            }
            if e.mode != "manual" || matches!(plugin.mode.as_str(), "disabled" | "cache") {
                e.mode = plugin.mode.clone()
            }
        } else {
            if let Some(v) = self.c.overrides.get(&e.name) {
                e.mode = v.clone()
            }
            if self.p.agent == "codex" {
                for (n, pt, active) in &self.c.skills {
                    if *n == e.name || (!pt.is_empty() && Path::new(pt) == path) {
                        e.mode = mode(Some(*active)).into()
                    }
                }
            }
        }
        self.push(e);
        Ok(())
    }
    fn skills(&mut self, path: &Path, parent: Option<&Entry>) -> Result<()> {
        for dir in self.dirs(path)? {
            self.skill(&dir, parent)?;
            for nested in self.dirs(&dir)? {
                self.skill(&nested, parent)?;
            }
        }
        Ok(())
    }
    fn hooks(&mut self, hooks: BTreeMap<String, usize>, parent: Option<&Entry>, where_: &str) {
        for (name, count) in hooks {
            let mut e = self.entry(
                "hook",
                &name,
                where_,
                parent.map(|p| p.mode.as_str()).unwrap_or("registered"),
            );
            e.description = format!("事件规则 {count} 条 · 未执行任何命令");
            if let Some(p) = parent {
                e.parent = p.id.clone()
            }
            self.push(e)
        }
    }
    fn rules(&mut self) -> Result<()> {
        let base = if self.p.scope.is_empty() {
            self.p.home.as_path()
        } else {
            self.p.home.parent().unwrap()
        };
        let names: &[&str] = match self.p.agent.as_str() {
            "codex" => &["AGENTS.md", "AGENTS.override.md"],
            "claude-code" if !self.p.scope.is_empty() => {
                &["CLAUDE.md", "CLAUDE.local.md", ".claude/CLAUDE.md"]
            }
            "workbuddy" => &["AGENTS.md", "WORKBUDDY.md"],
            _ => &["CLAUDE.md"],
        };
        for &name in names {
            let path = base.join(name);
            if let Some(bytes) = optional(&path, 512 * KIB)? {
                let mut e = self.entry("rule", name, name, "found");
                e.bytes = bytes.len() as u64;
                e.fingerprint = hash(bytes);
                e.description = "仅核对文件与内容指纹，实际生效范围由客户端决定".into();
                self.push(e);
            }
        }
        Ok(())
    }
    fn plugins(&mut self) -> Result<()> {
        let mut indexed = HashSet::new();
        let mut count = 0;
        for market in self.dirs(&self.p.home.join("plugins/cache"))? {
            for product in self.dirs(&market)? {
                let (Some(n), Some(m)) = (
                    product.file_name().and_then(|s| s.to_str()),
                    market.file_name().and_then(|s| s.to_str()),
                ) else {
                    continue;
                };
                let key = format!("{n}@{m}");
                if !named(&key) {
                    continue;
                }
                let versions = self.dirs(&product)?;
                for dir in &versions {
                    if count >= 256 {
                        self.source.partial = true;
                        return Ok(());
                    }
                    count += 1;
                    let Some(manifest) = [
                        ".codex-plugin",
                        ".claude-plugin",
                        ".codebuddy-plugin",
                        ".workbuddy-plugin",
                    ]
                    .iter()
                    .map(|sub| dir.join(sub).join("plugin.json"))
                    .find(|p| regular_path(p, false) && p.parent().is_some_and(directory)) else {
                        continue;
                    };
                    let meta = manifest.symlink_metadata()?;
                    if meta.len() > self.remaining || meta.len() > 256 * KIB {
                        self.source.partial = true;
                        continue;
                    }
                    self.remaining -= meta.len();
                    let bytes = file(&manifest, 256 * KIB)?;
                    let Ok(v) = serde_json::from_slice::<Value>(
                        bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes),
                    ) else {
                        self.source.partial = true;
                        continue;
                    };
                    let installed = self.c.installs.get(&key).is_some_and(|ps| {
                        ps.contains(&dir.to_string_lossy().replace('\\', "/").to_string())
                    });
                    let mut state = if installed { "registered" } else { "cache" };
                    if installed || (versions.len() == 1 && !self.c.installs.contains_key(&key)) {
                        if let Some(v) = self.c.plugins.get(&key) {
                            state = v
                        }
                    }
                    if state != "cache" {
                        indexed.insert(key.clone());
                    }
                    let loc = origin(self.p, dir);
                    let mut e = self.entry("plugin", &key, &loc, state);
                    e.description = text(val(&v, "description"));
                    e.fingerprint = hash(bytes);
                    e.version = plain(val(&v, "version"));
                    if e.version.is_empty() {
                        e.version = plain(dir.file_name().unwrap().to_string_lossy().as_ref())
                    }
                    self.skill(dir, Some(&e))?;
                    self.skills(&dir.join("skills"), Some(&e))?;
                    let mut hooks = BTreeMap::new();
                    hook_counts(&v["hooks"]["hooks"], &mut hooks);
                    if hooks.is_empty() {
                        hook_counts(&v["hooks"], &mut hooks)
                    }
                    for f in ["hooks.json", "hooks/hooks.json"] {
                        if hooks.is_empty() && regular_path(&dir.join(f), false) {
                            match json_file(&dir.join(f)) {
                                Ok(x) => hook_counts(&x["hooks"], &mut hooks),
                                Err(_) => self.source.partial = true,
                            }
                        }
                    }
                    self.hooks(hooks, Some(&e), &loc);
                    let mc = if v["mcpServers"].is_object() {
                        v["mcpServers"].clone()
                    } else if regular_path(&dir.join(".mcp.json"), false) {
                        match json_file(&dir.join(".mcp.json")) {
                            Ok(x) => x["mcpServers"].clone(),
                            Err(_) => {
                                self.source.partial = true;
                                Value::Null
                            }
                        }
                    } else {
                        Value::Null
                    };
                    for server in mc
                        .as_object()
                        .into_iter()
                        .flat_map(|m| m.keys())
                        .filter(|n| named(n))
                        .take(64)
                    {
                        let mut child = self.entry("mcp", server, &loc, &e.mode);
                        child.parent = e.id.clone();
                        self.push(child)
                    }
                    self.push(e)
                }
            }
        }
        for (name, state) in self.c.plugins.clone() {
            if !indexed.contains(&name) {
                let mut e = self.entry("plugin", &name, "plugins", &state);
                e.description = "仅有配置记录，未确认实际安装版本".into();
                self.push(e);
            }
        }
        Ok(())
    }
}

pub(super) fn collect(p: &Profile, prior: &Source, sweep: bool) -> Result<Source> {
    ensure!(p.home.is_absolute(), "需要绝对路径");
    if !p.scope.is_empty() {
        ensure!(p.home.parent().is_some_and(directory), "项目目录不可用")
    }
    let has_home = exists(&p.home)?;
    let has_shared = if let Some(s) = &p.shared {
        exists(s)?
    } else {
        false
    };
    if !has_home && !has_shared && p.scope.is_empty() {
        ensure!(prior.items.is_empty(), "已登记的来源暂时不可用");
        return Ok(Source::default());
    }
    let mut b = Inventory {
        p,
        c: config(p)?,
        source: Source::default(),
        prev: prior.items.iter().map(|e| (e.id.as_str(), e)).collect(),
        key: p.key(),
        at: now(),
        sweep,
        visited: 0,
        remaining: 24 * 1024 * KIB,
    };
    if let Some(root) = &p.shared {
        b.skills(&root.join("skills"), None)?
    }
    b.skills(&p.home.join("skills"), None)?;
    b.rules()?;
    let hooks = std::mem::take(&mut b.c.hooks);
    b.hooks(
        hooks,
        None,
        if p.agent == "codex" {
            "hooks.json"
        } else {
            "settings.json"
        },
    );
    for (name, (status, tools)) in std::mem::take(&mut b.c.servers) {
        let mut e = b.entry("mcp", &name, "mcp", &status);
        e.tools = tools;
        b.push(e);
    }
    b.plugins()?;
    let mut seen = HashSet::new();
    b.source.items.retain(|e| seen.insert(e.id.clone()));
    if b.source.partial {
        for e in &prior.items {
            if !seen.contains(&e.id) && b.source.items.len() < 1500 {
                b.source.items.push(Entry {
                    unverified: true,
                    ..e.clone()
                })
            }
        }
    }
    Ok(b.source)
}

// Resolve overrides on already inventoried user installations without treating
// a file path supplied by a project as a new source.
pub(super) fn overrides(
    p: &Profile,
    owner: &Profile,
    global: &Source,
) -> Result<BTreeMap<String, String>> {
    let mut map = BTreeMap::new();
    let cfg = config(p)?;
    for e in &global.items {
        if e.kind == "plugin" || !e.parent.is_empty() {
            let plugin = if e.kind == "plugin" {
                Some(e)
            } else {
                global.items.iter().find(|item| item.id == e.parent)
            };
            if let Some(status) = plugin
                .filter(|item| item.mode != "cache")
                .and_then(|item| cfg.plugins.get(&item.name))
            {
                map.insert(e.id.clone(), status.clone());
            }
            continue;
        }
        if e.kind != "skill" {
            continue;
        }
        if p.agent == "codex" {
            let Some(path) = (if let Some(rel) = e.origin.strip_prefix(".agents/") {
                owner.shared.as_ref().map(|root| root.join(rel))
            } else {
                Some(owner.home.join(&e.origin))
            }) else {
                continue;
            };
            for (name, target, enabled) in &cfg.skills {
                if *name == e.name || (!target.is_empty() && Path::new(target) == path) {
                    map.insert(e.id.clone(), mode(Some(*enabled)).into());
                }
            }
        } else if let Some(value) = cfg.overrides.get(&e.name) {
            map.insert(e.id.clone(), value.clone());
        }
    }
    Ok(map)
}
