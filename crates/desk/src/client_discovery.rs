//! Bounded, read-only source discovery. A link is a hint, never a scan root.
use crate::{client_dirs as dirs, client_icons as icons};
use anyhow::{ensure, Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
};
use trellis_local::{
    client_paths as paths, clients,
    radar::{Radar, Rule},
    storage,
    vault::Vault,
};

#[derive(Clone, Debug)]
pub struct Choice {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub source: &'static str,
    pub evidence: String,
}
#[derive(Clone, Default)]
pub struct Client {
    pub id: String,
    pub name: String,
    pub roots: Vec<PathBuf>,
    pub related: Vec<(String, PathBuf)>,
    pub candidates: Vec<Choice>,
    pub restricted: Option<String>,
}

fn file(p: &Path) -> bool {
    p.parent().is_some_and(crate::cli::directory) && storage::regular(p, false).unwrap_or(false)
}

pub fn marker(id: &str, p: &Path) -> Option<&'static str> {
    let dir = |name: &str| crate::cli::directory(&p.join(name));
    let has = |name: &str| file(&p.join(name));
    match id {
        "codex" => Some("sessions 与会话索引"),
        "claude-code" => Some("projects 或桌面会话索引"),
        "doubao" => Some(".sessions 工作记录"),
        "antigravity" if dir("brain") => Some("brain"),
        "hermes" if has("state.db") || dir("sessions") => Some("state.db / sessions"),
        "myagents"
            if has("sessions.sqlite/index.db") || has("sessions.json") || dir("sessions-v2") =>
        {
            Some("sessions.json 或 sessions-v2")
        }
        "dsh"
            if dir("storages/session_projcache/sessions") || dir("storages/session_projcache") =>
        {
            Some("storages/session_projcache")
        }
        "gemini-cli"
            if has("GEMINI.md")
                || (has("projects.json")
                    && (p.ends_with(".gemini")
                        || dir("tmp")
                        || storage::read_json::<serde_json::Value>(
                            &p.join("projects.json"),
                            1024 * 1024,
                        )
                        .is_ok_and(|v| v["projects"].is_object())))
                || (dir("tmp")
                    && (p.ends_with(".gemini")
                        || has("settings.json")
                        || storage::entries(&p.join("tmp"), 64, &mut 0)
                            .iter()
                            .any(|e| crate::cli::directory(&e.path().join("chats"))))) =>
        {
            Some("Gemini 项目、指令或聊天目录")
        }
        "workbuddy" if has("workbuddy.db") => Some("workbuddy.db"),
        "workbuddy" if dir("projects") && !crate::workbuddy::transcripts(p).is_empty() => {
            Some("WorkBuddy 项目日志")
        }
        "opencode"
            if has("opencode.db")
                || has("opencode.json")
                || has("opencode.jsonc")
                || paths::variable("OPENCODE_DB").is_some_and(|s| {
                    let db = p.join(s);
                    db.parent() == Some(p) && file(&db)
                }) =>
        {
            Some("OpenCode 数据库或配置")
        }
        _ => None,
    }
}

fn registry_marker(rule: &Rule, p: &Path) -> Option<String> {
    let specific = match rule.id.as_str() {
        "cursor" | "windsurf" | "antigravity" | "kiro" => vec![
            "globalStorage/state.vscdb",
            "workspaceStorage",
            "extensions",
            "rules",
        ],
        "cline" => vec!["tasks", "settings/cline_mcp_settings.json"],
        "copilot" => vec!["session-state", "mcp-config.json"],
        "openclaw" => vec!["openclaw.json", "agents"],
        _ => vec![],
    };
    specific
        .into_iter()
        .chain(
            rule.session_hints
                .iter()
                .chain(&rule.skills_dirs)
                .chain(&rule.memory_globs)
                .chain(rule.mcp_configs.iter().map(|c| &c.path))
                .map(String::as_str),
        )
        .filter(|s| {
            !s.contains(['*', '?', '[', ':'])
                && !s.is_empty()
                && Path::new(s)
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
        })
        .take(64)
        .find(|s| {
            let child = p.join(s);
            paths::data_path(&child).is_ok() && (file(&child) || crate::cli::directory(&child))
        })
        .map(str::to_owned)
}

fn identify(rule: &Rule, path: &Path, source: &'static str) -> Result<Choice> {
    let path = dirs::checked(&rule.id, path)?;
    // A generic projects folder alone can belong to MyAgents or a user's
    // document collection. Require Claude evidence for automatic suggestions.
    if rule.id == "claude-code"
        && !path.ends_with("claude-code-sessions")
        && !path.ends_with(".claude")
    {
        let projects = path.join("projects");
        ensure!(
            file(&path.join("CLAUDE.md"))
                || file(&path.join("settings.json"))
                || storage::entries(&projects, 32, &mut 0)
                    .iter()
                    .any(|project| {
                        storage::entries(&project.path(), 32, &mut 0)
                            .iter()
                            .any(|entry| {
                                let p = entry.path();
                                p.extension().is_some_and(|e| e == "jsonl")
                                    && p.file_stem()
                                        .and_then(|s| s.to_str())
                                        .is_some_and(|s| uuid::Uuid::try_parse(s).is_ok())
                                    && file(&p)
                            })
                    }),
            "未识别到 Claude 项目记录"
        );
    }
    let evidence = marker(&rule.id, &path)
        .map(str::to_owned)
        .or_else(|| registry_marker(rule, &path))
        .context("未找到该客户端的数据指纹")?;
    Ok(Choice {
        id: rule.id.clone(),
        name: rule.name.clone(),
        path,
        source,
        evidence,
    })
}

fn one_hop(rule: &Rule, link: &Path) -> Result<Choice> {
    paths::data_path(link)?;
    ensure!(dirs::linked_root(link), "仅解析顶层联接或符号链接");
    let raw = fs::read_link(link).context("无法读取联接目标")?;
    let target = if raw.is_absolute() {
        raw
    } else {
        ensure!(
            raw.components().all(|c| matches!(
                c,
                std::path::Component::CurDir | std::path::Component::Normal(_)
            )),
            "联接目标不是规范本机路径"
        );
        link.parent().unwrap().join(raw)
    };
    #[cfg(windows)]
    let target = {
        let s = target.to_str().context("路径编码无效")?;
        PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(s))
    };
    // Verify all target ancestors without resolving any additional link.
    paths::data_path(&target)?;
    ensure!(
        storage::directory(&target).context("联接目标包含二次链接或不可读")?,
        "联接目标不存在"
    );
    identify(rule, &target, "目录联接目标")
}

pub fn active(id: &str) -> Vec<PathBuf> {
    if id != "opencode" {
        if let Some(p) = dirs::selected(id) {
            return vec![p];
        }
    }
    match id {
        "codex" => dirs::codex_home().into_iter().collect(),
        "myagents" => dirs::myagents().into_iter().collect(),
        "dsh" => dirs::dsh().into_iter().collect(),
        "gemini-cli" => dirs::gemini().into_iter().collect(),
        "workbuddy" => crate::workbuddy::roots(),
        "antigravity" => dirs::antigravity().into_iter().collect(),
        "hermes" => dirs::hermes().into_iter().collect(),
        "doubao" => crate::doubao::roots(),
        "claude-code" => dirs::claude_roots()
            .into_iter()
            .flat_map(|r| r.projects_home.into_iter().chain(r.index))
            .collect(),
        "opencode" => dirs::opencode_db()
            .ok()
            .flatten()
            .and_then(|p| p.parent().map(Path::to_owned))
            .into_iter()
            .chain(dirs::opencode_config())
            .collect(),
        _ => vec![],
    }
}

fn bases() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for name in ["APPDATA", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(name) {
            dirs.push(PathBuf::from(base))
        }
    }
    if let Some(home) = std::env::home_dir() {
        dirs.push(home.join(".config"));
        dirs.push(home.join("Library/Application Support"));
    }
    dirs
}

fn defaults(rule: &Rule, radar: &Radar) -> Vec<PathBuf> {
    let mut roots: Vec<_> = rule
        .data_roots
        .iter()
        .chain(&rule.candidate_roots)
        .filter_map(|p| radar.expand(p))
        .collect();
    if clients::builtin(&rule.id).is_some() {
        for base in bases() {
            for name in rule.binaries.iter().chain([&rule.name]) {
                if safe_name(name) {
                    roots.push(base.join(name));
                }
            }
            if rule.id == "claude-code" {
                roots.push(base.join("Claude/claude-code-sessions"));
            }
            if rule.id == "doubao" {
                roots.extend(
                    ["Doubao", "Doubao Work", "DoubaoWork", "豆包工作", "豆包"]
                        .map(|s| base.join(s)),
                )
            }
        }
    }
    roots
}

fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('.')
        && !s.ends_with([' ', '.'])
        && s.chars().all(|c| c.is_alphanumeric() || " -_.".contains(c))
}

fn declared(rule: &Rule, p: &Path, client: &mut Client) -> Vec<PathBuf> {
    let config = match rule.id.as_str() {
        "myagents" => "config.json",
        "claude-code" => "settings.json",
        _ => return vec![],
    };
    let Ok(v) = storage::read_json::<serde_json::Value>(&p.join(config), 2 * 1024 * 1024) else {
        return vec![];
    };
    let resolve = |s: &str| {
        let path = paths::expand_home(Path::new(s)).ok()?;
        let path = p.join(path);
        (paths::data_path(&path).is_ok() && crate::cli::directory(&path)).then_some(path)
    };
    if rule.id == "claude-code" && v["autoMemoryEnabled"] != false {
        if let Some(path) = v["autoMemoryDirectory"].as_str().and_then(resolve) {
            client.related.push(("autoMemoryDirectory".into(), path))
        }
    }
    let mut hints = vec![];
    if rule.id == "myagents" {
        for a in crate::records::rows(&v["agents"]).iter().take(64) {
            if let Some(path) = a["workspacePath"].as_str().and_then(resolve) {
                client.related.push(("workspacePath".into(), path.clone()));
                hints.push(path)
            }
        }
    }
    hints.extend(
        [
            "dataDir",
            "dataDirectory",
            "userDataDir",
            "configDir",
            "homeDir",
        ]
        .iter()
        .filter_map(|k| v[*k].as_str().and_then(resolve)),
    );
    hints
}

fn same(a: &Path, b: &Path) -> bool {
    a == b || cfg!(windows) && a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}
impl Client {
    fn offer(&mut self, c: Choice) {
        if !self.roots.iter().any(|p| same(p, &c.path))
            && !self.candidates.iter().any(|p| same(&p.path, &c.path))
        {
            self.candidates.push(c)
        }
    }
}

fn inspect(rule: &Rule, radar: &Radar, links: &[icons::Icon]) -> Client {
    let id = &rule.id;
    let mut client = Client {
        id: id.clone(),
        name: rule.name.clone(),
        ..Default::default()
    };
    let chosen = dirs::selected(id);
    let mut current = active(id);
    if chosen.is_none() && current.is_empty() {
        let problem = match id.as_str() {
            "codex" => dirs::codex_home().err(),
            "gemini-cli" => dirs::gemini().err(),
            "myagents" => dirs::myagents().err(),
            "dsh" => dirs::dsh().err(),
            "workbuddy" => dirs::workbuddy().err(),
            "claude-code" => dirs::claude_roots().err(),
            "opencode" => dirs::opencode_db().err(),
            _ => None,
        };
        client.restricted = problem.map(|e| e.to_string());
    }
    let defaults = defaults(rule, radar);
    if clients::builtin(id).is_none()
        && chosen.is_none()
        && !matches!(id.as_str(), "antigravity" | "hermes")
    {
        current.extend(rule.data_roots.iter().filter_map(|s| radar.expand(s)));
    }
    if id == "doubao" && chosen.is_none() {
        if let Some(p) = paths::variable("TRELLIS_DOUBAO_HOME")
            .and_then(|p| paths::expand_home(Path::new(&p)).ok())
        {
            current.push(p)
        }
    }
    let mut seen = Vec::<PathBuf>::new();
    let mut hints = Vec::new();
    for p in current
        .iter()
        .chain(defaults.iter().filter(|_| chosen.is_none()))
    {
        if seen.iter().any(|q| same(q, p)) {
            continue;
        }
        seen.push(p.clone());
        let in_use = current.contains(p);
        let result = (|| -> Result<()> {
            paths::data_path(p)?;
            if chosen.is_none() && dirs::linked_root(p) {
                client.offer(one_hop(rule, p)?);
                return Ok(());
            }
            if !storage::directory(p)? {
                ensure!(chosen.as_ref() != Some(p), "已选目录不存在");
                return Ok(());
            }
            fs::read_dir(p)?;
            if in_use {
                client.roots.push(p.clone());
                hints.extend(declared(rule, p, &mut client));
            } else if let Ok(c) = identify(rule, p, "其他默认位置") {
                if !client
                    .roots
                    .iter()
                    .any(|q| q.ancestors().any(|a| same(a, &c.path)))
                {
                    client.offer(c)
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            if in_use || paths::data_path(p).is_ok() {
                client.restricted = Some(format!("{} · {e:#}", p.display()))
            }
        }
    }
    if chosen.is_none() {
        for path in hints {
            if let Ok(c) = identify(rule, &path, "客户端配置") {
                client.offer(c)
            }
        }
        for link in links.iter().filter(|l| l.matches(rule)) {
            for c in portable(rule, link) {
                client.offer(c)
            }
        }
    }
    client
}

pub fn discover(v: &Vault) -> Result<Vec<Client>> {
    let radar = Radar::local()?;
    let rules = Radar::rules(v)?;
    let links = icons::known(&rules);
    let mut rows: Vec<_> = rules.iter().map(|r| inspect(r, &radar, &links)).collect();
    rows.sort_by_key(|r| {
        (
            r.candidates.is_empty(),
            r.roots.is_empty() && r.restricted.is_none() && r.candidates.is_empty(),
        )
    });
    Ok(rows)
}

fn portable(rule: &Rule, icon: &icons::Icon) -> Vec<Choice> {
    let mut choices = vec![];
    for (p, source) in icon.locations() {
        if let Ok(c) = identify(rule, &p, source) {
            if !choices.iter().any(|old: &Choice| same(&old.path, &c.path)) {
                choices.push(c)
            }
        }
    }
    choices
}
fn guess(name: &str, bases: &[PathBuf]) -> Vec<Choice> {
    if !safe_name(name) {
        return vec![];
    }
    let mut found = vec![];
    for base in bases {
        let path = base.join(name);
        if paths::data_path(&path).is_ok()
            && crate::cli::directory(&path)
            && !found.iter().any(|c: &Choice| same(&c.path, &path))
        {
            found.push(Choice {
                id: String::new(),
                name: name.into(),
                path,
                source: "通用目录",
                evidence: "与程序同名".into(),
            });
            if found.len() == 3 {
                break;
            }
        }
    }
    found
}

pub fn dropped(v: &Vault, p: &Path) -> Result<Vec<Choice>> {
    let rules = Radar::rules(v)?;
    storage::local_disk(p)?;
    let is_app =
        cfg!(target_os = "macos") && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app"));
    if !is_app {
        paths::data_path(p)?;
    }
    if !is_app && storage::directory(p).unwrap_or(false) {
        let mut matched = vec![];
        let radar = Radar::local()?;
        for rule in &rules {
            if clients::builtin(&rule.id).is_none()
                && !defaults(rule, &radar).iter().any(|q| same(p, q))
                && !p.file_name().is_some_and(|n| {
                    n.to_string_lossy()
                        .trim_start_matches('.')
                        .eq_ignore_ascii_case(&rule.id)
                })
            {
                continue;
            }
            if let Ok(c) = identify(rule, p, "拖入文件夹") {
                matched.push(c)
            }
        }
        if matched.is_empty() {
            matched.push(Choice {
                id: String::new(),
                name: "通用目录接入向导".into(),
                path: p.into(),
                source: "拖入文件夹",
                evidence: "未识别到已知客户端".into(),
            })
        }
        return Ok(matched);
    }
    let icon = icons::parse(p)?;
    for rule in &rules {
        if !icon.matches(rule) {
            continue;
        }
        let mut found = portable(rule, &icon);
        let client = inspect(rule, &Radar::local()?, &[]);
        found.extend(client.candidates);
        for root in client.roots {
            if let Ok(c) = identify(rule, &root, "本机配置或默认目录") {
                found.push(c)
            }
        }
        let mut seen = Vec::<PathBuf>::new();
        found.retain(|c| {
            if seen.iter().any(|p| same(p, &c.path)) {
                false
            } else {
                seen.push(c.path.clone());
                true
            }
        });
        ensure!(
            !found.is_empty(),
            "已识别 {}，请直接拖入该软件的数据文件夹",
            rule.name
        );
        return Ok(found);
    }
    let found = guess(&icon.name, &bases());
    ensure!(!found.is_empty(), "请直接拖入该软件的数据文件夹");
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::App;
    use serde_json::json;

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Result<Self> {
            let p = std::env::temp_dir()
                .canonicalize()?
                .join(uuid::Uuid::new_v4().to_string());
            fs::create_dir(&p)?;
            Ok(Self(p))
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn codex(p: &Path) -> Result<()> {
        fs::create_dir_all(p.join("sessions"))?;
        fs::write(p.join("session_index.jsonl"), "{}")?;
        Ok(())
    }
    fn link(p: &Path, to: &Path) -> Result<()> {
        #[cfg(unix)]
        std::os::unix::fs::symlink(to, p)?;
        #[cfg(windows)]
        {
            let status = std::process::Command::new("cmd.exe")
                .args(["/D", "/C", "mklink", "/J"])
                .arg(p)
                .arg(to)
                .stdout(std::process::Stdio::null())
                .status()?;
            ensure!(status.success(), "联接测试准备失败");
        }
        Ok(())
    }

    #[test]
    fn single_hop_rechecks_target_and_nested_components() -> Result<()> {
        let fixture = Fixture::new()?;
        let root = &fixture.0;
        let real = root.join("real");
        let first = root.join("first");
        let second = root.join("second");
        let rule = Rule {
            id: "codex".into(),
            ..Default::default()
        };
        fs::create_dir(&real)?;
        link(&first, &real)?;
        assert!(one_hop(&rule, &first).is_err());
        codex(&real)?;
        let c = one_hop(&rule, &first)?;
        assert_eq!(c.source, "目录联接目标");
        assert_eq!(fs::canonicalize(&c.path)?, real);
        link(&second, &first)?;
        assert!(one_hop(&rule, &second).is_err());
        let hidden = root.join(".ssh");
        codex(&hidden)?;
        let unsafe_link = root.join("hidden");
        link(&unsafe_link, &hidden)?;
        assert!(one_hop(&rule, &unsafe_link).is_err());
        fs::remove_dir(real.join("sessions"))?;
        link(&real.join("sessions"), &hidden.join("sessions"))?;
        assert!(one_hop(&rule, &first).is_err());
        Ok(())
    }
    #[test]
    fn reject_network_sensitive_and_whole_drive_before_io() {
        for p in [
            r"\\server\client",
            r"\\?\UNC\server\share",
            r"\\.\C:\test",
            r"C:\Windows\Temp",
            r"C:\",
            r"C:\Users\sample-user\.aws",
            r"C:\a\..\x",
            "/Network/a",
            "/net/x",
            "/System/Library",
            "/",
            "//server/share",
        ] {
            assert!(paths::data_path(Path::new(p)).is_err(), "{p}");
        }
        assert!(paths::variable("PATH").is_none());
    }

    #[test]
    fn declared_paths_distinguish_workspace_and_home() -> Result<()> {
        let tmp = Fixture::new()?;
        let home = &tmp.0;
        let workspace = home.join("project");
        let moved = home.join("data");
        fs::create_dir(&workspace)?;
        fs::create_dir_all(moved.join("sessions-v2"))?;
        fs::write(home.join("config.json"),json!({"dataDir":"data","agents":[{"workspacePath":workspace},{"workspacePath":"../outside"}]}).to_string())?;
        let rule = Rule {
            id: "myagents".into(),
            ..Default::default()
        };
        let mut row = Client::default();
        let hints = declared(&rule, home, &mut row);
        assert_eq!(
            row.related,
            vec![("workspacePath".to_string(), workspace.clone())]
        );
        assert_eq!(
            hints
                .iter()
                .filter(|p| identify(&rule, p, "客户端配置").is_ok())
                .count(),
            1
        );
        fs::write(
            home.join("settings.json"),
            json!({"autoMemoryDirectory":workspace}).to_string(),
        )?;
        let rule = Rule {
            id: "claude-code".into(),
            ..Default::default()
        };
        assert!(declared(&rule, home, &mut row).is_empty());
        assert_eq!(row.related.last().unwrap().0, "autoMemoryDirectory");
        Ok(())
    }

    #[test]
    fn unknown_app_uses_only_exact_names_and_three_results() -> Result<()> {
        let tmp = Fixture::new()?;
        let bases = ["one", "two", "three", "four"].map(|d| tmp.0.join(d));
        for base in &bases {
            fs::create_dir_all(base.join("New Agent"))?;
        }
        assert_eq!(guess("New Agent", &bases).len(), 3);
        assert!(guess("New", &bases).is_empty());
        assert!(guess("../New Agent", &bases).is_empty());
        let vault = Vault::open(&tmp.0)?;
        let path = bases[0].join("New Agent");
        fs::create_dir(path.join("projects"))?;
        fs::write(path.join("projects.json"), "{}")?;
        let choices = dropped(&vault, &path)?;
        assert_eq!(choices.len(), 1);
        assert!(choices[0].id.is_empty());
        assert_eq!(choices[0].path, path);
        assert!(Radar::rules(&vault)?
            .iter()
            .all(|r| !r.id.starts_with("local-")));
        Ok(())
    }

    #[tokio::test]
    async fn custom_roots_round_trip_for_every_rule_and_reader() -> Result<()> {
        let key = "TRELLIS_TEST_ALL_ROOTS";
        let Some(dir) = std::env::var_os(key).map(PathBuf::from) else {
            // Isolate workspace-wide reader state from concurrent tests.
            let tmp = Fixture::new()?;
            let home = PathBuf::from(tmp.0.to_string_lossy().trim_start_matches(r"\\?\"));
            let status = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "client_discovery::tests::custom_roots_round_trip_for_every_rule_and_reader",
                    "--nocapture",
                ])
                .env(key, &home)
                .env("USERPROFILE", &home)
                .env("HOME", &home)
                .env("CODEX_HOME", home.join("process-priority"))
                .status()?;
            ensure!(status.success(), "客户端目录隔离测试失败");
            return Ok(());
        };
        assert_eq!(paths::codex()?, dir.join("process-priority"));
        let vault = Vault::open(&dir)?;
        let generic = dir.join("other");
        fs::create_dir(&generic)?;
        Radar::local()?.register(&vault, &generic)?;
        let app = App {
            runtime: tokio::runtime::Handle::current(),
            port: 0,
            dir: dir.clone(),
            demo: false,
            local: std::sync::Mutex::new(crate::local::open(&dir, false)?),
            cache: Default::default(),
            capabilities: Default::default(),
        };
        let rules = Radar::rules(&vault)?;
        for r in &rules {
            let p = dir.join(&r.id);
            fs::create_dir(&p)?;
            match r.id.as_str() {
                "codex" => codex(&p)?,
                "claude-code" => fs::create_dir(p.join("projects"))?,
                "doubao" => fs::create_dir(p.join(".sessions"))?,
                "myagents" => fs::create_dir(p.join("sessions-v2"))?,
                "dsh" => fs::create_dir_all(p.join("storages/session_projcache/sessions"))?,
                "gemini-cli" => fs::write(p.join("projects.json"), r#"{"projects":{}}"#)?,
                "opencode" => fs::write(p.join("opencode.db"), "")?,
                "workbuddy" => fs::write(p.join("workbuddy.db"), "")?,
                "hermes" => fs::write(p.join("state.db"), "")?,
                "antigravity" => fs::create_dir(p.join("brain"))?,
                _ => fs::write(p.join("AGENTS.md"), "demo")?,
            }
            app.command("client-root", json!({"id":r.id,"path":p}))?;
        }
        dirs::restore(&crate::local::open(&dir, false)?)?;
        let applied = crate::capture::rules(&vault, &json!({}))?;
        for rule in applied {
            let path = dir.join(&rule.id);
            assert_eq!(dirs::selected(&rule.id), Some(path.clone()));
            assert!(
                rule.data_roots.iter().any(|p| Path::new(p) == path),
                "{}",
                rule.id
            );
        }
        assert_eq!(dirs::myagents()?, dir.join("myagents"));
        assert_eq!(dirs::dsh()?, dir.join("dsh"));
        assert_eq!(dirs::workbuddy()?, dir.join("workbuddy"));
        assert_eq!(dirs::gemini()?, dir.join("gemini-cli"));
        assert_eq!(
            dirs::opencode_db()?.unwrap(),
            dir.join("opencode/opencode.db")
        );
        for rule in rules {
            app.command("client-root", json!({"id":rule.id,"reset":true}))?;
            assert!(dirs::selected(&rule.id).is_none());
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn shell_link_is_read_only_and_preserves_quoted_data_arguments() -> Result<()> {
        use windows::{
            core::{Interface, HSTRING},
            Win32::{
                System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER},
                UI::Shell::{IShellLinkW, ShellLink},
            },
        };
        let _com = trellis_windows_shell::Com::enter()?;
        let fixture = Fixture::new()?;
        let root = fixture.0.to_string_lossy();
        let root = Path::new(root.trim_start_matches(r"\\?\"));
        let exe = root.join("Codex.exe");
        fs::write(&exe, b"not executable")?;
        let shortcut = root.join("work.lnk");
        codex(&root.join("data"))?;
        codex(&root.join("work/Session Data"))?;
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(exe.as_os_str()))?;
            link.SetWorkingDirectory(&HSTRING::from(root.join("work").as_os_str()))?;
            link.SetArguments(&HSTRING::from(
                r#"--user-data-dir="Session Data" --data-dir other"#,
            ))?;
            let file: IPersistFile = link.cast()?;
            file.Save(&HSTRING::from(shortcut.as_os_str()), true)?;
        }
        let before = fs::read(&shortcut)?;
        let icon = icons::parse(&shortcut)?;
        let rule = Rule {
            id: "codex".into(),
            name: "Codex".into(),
            ..Default::default()
        };
        assert!(icon.matches(&rule));
        let found = portable(&rule, &icon);
        assert_eq!(found.len(), 2);
        assert!(same(&found[0].path, &root.join("work/Session Data")));
        assert!(same(&found[1].path, &root.join("data")));
        assert_eq!(before, fs::read(shortcut)?);
        assert_eq!(fs::read(exe)?, b"not executable");
        Ok(())
    }
}
