//! A choice made in the desktop belongs to this workspace only. Never read
//! shell startup files, change the environment or follow client symlinks.
use crate::{doubao, App};
use anyhow::{ensure, Context, Result};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::RwLock,
};
use trellis_local::{client_paths, storage};

static SELECTED: RwLock<BTreeMap<String, PathBuf>> = RwLock::new(BTreeMap::new());
static CODEX_PRIOR: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());

fn load(c: &Connection) -> Result<BTreeMap<String, PathBuf>> {
    let mut q = c.prepare("SELECT client,root FROM client_roots_v1")?;
    let rows = q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            PathBuf::from(r.get::<_, String>(1)?),
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
pub fn restore(c: &Connection) -> Result<()> {
    let selected = load(c)?;
    let mut q =
        c.prepare("SELECT root FROM codex_root_history_v1 ORDER BY selected_at DESC,root LIMIT 8")?;
    let prior = q
        .query_map([], |r| r.get::<_, String>(0))?
        .map(|v| v.map(PathBuf::from))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    *SELECTED.write().unwrap() = selected;
    *CODEX_PRIOR.write().unwrap() = prior;
    Ok(())
}

pub fn selected(id: &str) -> Option<PathBuf> {
    SELECTED.read().unwrap().get(id).cloned()
}
pub(crate) fn linked_root(path: &Path) -> bool {
    // Inspect the entry itself only after verifying the parent chain.
    if !path
        .parent()
        .is_some_and(|p| storage::directory(p).unwrap_or(false))
    {
        return false;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.is_symlink()
}

fn resolve(id: &str, default: fn() -> Result<PathBuf>) -> Result<PathBuf> {
    let path = selected(id).map_or_else(default, Ok)?;
    client_paths::data_path(&path)?;
    Ok(path)
}

pub fn codex_home() -> Result<PathBuf> {
    resolve("codex", client_paths::codex)
}
pub fn myagents() -> Result<PathBuf> {
    resolve("myagents", client_paths::myagents)
}
pub fn antigravity() -> Result<PathBuf> {
    resolve("antigravity", || {
        if let Some(home) = client_paths::variable("ANTIGRAVITY_HOME")
            .or_else(|| client_paths::variable("AGY_HOME"))
        {
            return client_paths::expand_home(Path::new(&home));
        }
        client_paths::expand_home(Path::new("~/.gemini/antigravity"))
    })
}
pub fn hermes() -> Result<PathBuf> {
    resolve("hermes", || {
        client_paths::expand_home(Path::new(
            &client_paths::variable("HERMES_HOME").unwrap_or_else(|| "~/.hermes".into()),
        ))
    })
}
pub fn dsh() -> Result<PathBuf> {
    resolve("dsh", client_paths::dsh)
}
pub fn gemini() -> Result<PathBuf> {
    resolve("gemini-cli", client_paths::gemini)
}
pub fn workbuddy() -> Result<PathBuf> {
    resolve("workbuddy", client_paths::workbuddy)
}
pub fn opencode_data() -> Result<PathBuf> {
    resolve("opencode", client_paths::opencode_data)
}
pub fn opencode_config() -> Result<PathBuf> {
    if let Some(p) = selected("opencode").filter(|p| {
        crate::cli::directory(p)
            && ["opencode.json", "opencode.jsonc", "AGENTS.md"]
                .iter()
                .any(|name| storage::regular(&p.join(name), false).unwrap_or(false))
    }) {
        client_paths::data_path(&p)?;
        return Ok(p);
    }
    let p = client_paths::opencode_config()?;
    client_paths::data_path(&p)?;
    Ok(p)
}
pub fn opencode_db() -> Result<Option<PathBuf>> {
    let base = opencode_data()?;
    let file = client_paths::variable("OPENCODE_DB").map(PathBuf::from);
    if selected("opencode").is_none() && file.as_deref() == Some(Path::new(":memory:")) {
        return Ok(None);
    }
    let db = file
        .filter(|p| {
            selected("opencode").is_none()
                || p.parent() == Some(&base)
                || p.components().count() == 1 && p != Path::new(":memory:")
        })
        .map_or_else(|| base.join("opencode.db"), |p| base.join(p));
    client_paths::data_path(db.parent().context("无效 OpenCode 数据库路径")?)?;
    client_paths::data_path(&db)?;
    Ok(Some(db))
}

// Old roots are lexical prefixes ONLY. Never open or canonicalize them.
// A user-selected new root is required before accepting any mapped reference.
pub fn codex_prior(root: &Path) -> Vec<PathBuf> {
    if selected("codex").is_none_or(|home| home.join("sessions") != root) {
        return Vec::new();
    }
    let mut prior = CODEX_PRIOR.read().unwrap().clone();
    if let Ok(default) = client_paths::codex_default() {
        prior.push(default);
    }
    prior.into_iter().map(|p| p.join("sessions")).collect()
}

fn codex_marker(path: &Path) -> Result<bool> {
    if !storage::directory(path)? || !storage::directory(&path.join("sessions"))? {
        return Ok(false);
    }
    if storage::regular(&path.join("session_index.jsonl"), false)? {
        return Ok(true);
    }
    // Only a shallow, bounded inspection of index names. No account data.
    for entry in std::fs::read_dir(path)?.take(256) {
        let entry = entry?;
        let name = entry.file_name();
        let Some(version) = name
            .to_str()
            .and_then(|n| n.strip_prefix("state_"))
            .and_then(|n| n.strip_suffix(".sqlite"))
        else {
            continue;
        };
        if version.parse::<u32>().is_ok() && storage::regular(&entry.path(), false)? {
            return Ok(true);
        }
    }
    Ok(false)
}

const DESKTOP_INDEX: &str = "claude-code-sessions";
pub struct ClaudeRoots {
    pub projects_home: Option<PathBuf>,
    pub index: Option<PathBuf>,
}

// A manual location or a configured CLI home narrows the source to that
// location. Do not mix an explicit account with a different default one.
pub fn claude_roots() -> Result<ClaudeRoots> {
    let selected = selected("claude-code");
    let automatic = selected.is_none()
        && client_paths::variable("CLAUDE_CONFIG_DIR").is_none_or(|s| s.is_empty());
    let path = resolve("claude-code", client_paths::claude)?;
    if path.ends_with(DESKTOP_INDEX) {
        return Ok(ClaudeRoots {
            projects_home: None,
            index: Some(path),
        });
    }
    let index = if automatic {
        #[cfg(windows)]
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute());
        #[cfg(not(windows))]
        let base = std::env::home_dir().map(|h| h.join("Library/Application Support"));
        base.map(|p| p.join("Claude").join(DESKTOP_INDEX))
    } else {
        None
    };
    Ok(ClaudeRoots {
        projects_home: Some(claude_config(&path)?),
        index,
    })
}

// Accept both the config directory and its documented projects child.
pub fn claude_config(path: &Path) -> Result<PathBuf> {
    if path.ends_with("projects") && !storage::directory(&path.join("projects"))? {
        Ok(path
            .parent()
            .context("请选择 Claude Code 的配置目录")?
            .to_owned())
    } else {
        Ok(path.into())
    }
}

pub(crate) fn checked(id: &str, path: &Path) -> Result<PathBuf> {
    client_paths::data_path(path)?;
    ensure!(storage::directory(path)?, "目录不可用，请选择本机实际目录");
    std::fs::read_dir(path).context("目录不可读")?;
    let root = match id {
        "codex" => {
            ensure!(
                codex_marker(path)?,
                "请选择含 sessions 与 Codex 会话索引的实际目录"
            );
            // Normalize lexically; never follow a directory link.
            let normalized: PathBuf = path.components().collect();
            #[cfg(windows)]
            let normalized = PathBuf::from(
                normalized
                    .to_str()
                    .context("路径无法保存")?
                    .strip_prefix(r"\\?\")
                    .unwrap_or(normalized.to_str().unwrap()),
            );
            ensure!(storage::directory(&normalized)?, "目录不可用");
            normalized
        }
        "claude-code" => {
            let index = if path.ends_with(DESKTOP_INDEX) {
                path.to_owned()
            } else {
                path.join(DESKTOP_INDEX)
            };
            if storage::directory(&index)? {
                std::fs::read_dir(&index).context("无法读取 Claude 桌面版会话目录")?;
                index
            } else {
                let home = claude_config(path)?;
                let projects = home.join("projects");
                ensure!(
                    storage::directory(&projects)?,
                    "请选择 Claude 的 claude-code-sessions 或 .claude/projects"
                );
                std::fs::read_dir(&projects).context("无法读取 Claude Code 项目目录")?;
                home
            }
        }
        "doubao" => {
            let roots = doubao::custom_roots(path.to_owned());
            ensure!(
                !roots.is_empty(),
                "请选择含 .sessions 的工作目录或豆包工作配置目录"
            );
            for dir in roots {
                std::fs::read_dir(dir).context("无法读取豆包工作记录")?;
            }
            path.into()
        }
        "myagents" | "workbuddy" | "gemini-cli" | "dsh" | "opencode" | "hermes" | "antigravity" => {
            ensure!(
                crate::client_discovery::marker(id, path).is_some(),
                "未识别该客户端的会话或配置指纹"
            );
            path.into()
        }
        _ => path.into(),
    };
    ensure!(
        root.parent().is_some() && std::env::home_dir().as_ref() != Some(&root),
        "请选择客户端专用目录"
    );
    client_paths::data_path(&root)?;
    Ok(root)
}
pub fn status(sessions: &[crate::Session], demo: bool) -> Value {
    let mut counts = BTreeMap::new();
    for s in sessions {
        *counts.entry(s.agent.as_str()).or_insert(0usize) += 1;
    }
    let mut result = json!({"counts":counts});
    if demo {
        return result;
    }
    let configured = SELECTED.read().unwrap().clone();
    let builtin = trellis_local::clients::BUILTINS
        .iter()
        .map(|c| c.id.as_str());
    let additional = configured
        .keys()
        .map(String::as_str)
        .filter(|id| trellis_local::clients::builtin(id).is_none());
    for id in builtin.chain(additional) {
        let chosen = configured.get(id);
        let mut entry = json!({"custom":chosen.is_some()});
        if let Some(root) = chosen {
            entry["path"] = json!(root);
        }
        if !counts.contains_key(id) {
            let found = match id {
                "claude-code" => claude_roots().is_ok_and(|r| {
                    r.projects_home
                        .is_some_and(|p| crate::cli::directory(&p.join("projects")))
                        || r.index.is_some_and(|p| crate::cli::directory(&p))
                }),
                "codex" => codex_home().is_ok_and(|p| codex_marker(&p).unwrap_or(false)),
                "doubao" => !doubao::roots().is_empty(),
                _ => crate::client_discovery::active(id)
                    .iter()
                    .any(|p| checked(id, p).is_ok()),
            };
            entry["missing"] = json!(!found);
        }
        result["folders"][id] = entry;
    }
    result
}
pub fn update(app: &App, id: &str, p: &Value) -> Result<Value> {
    ensure!(
        !app.demo
            && (trellis_local::clients::builtin(id).is_some()
                || trellis_local::radar::Radar::rules(&trellis_local::vault::Vault::open(
                    &app.dir
                )?)?
                .iter()
                .any(|r| r.id == id)),
        "请在本机工作区设置来源"
    );
    let path = if p["reset"] == true {
        None
    } else {
        let raw = p["path"].as_str().context("请选择客户端目录")?;
        let path = client_paths::expand_home(Path::new(raw))?;
        Some(checked(id, &path)?)
    };
    {
        let mut c = app.local.lock().unwrap();
        let tx = c.transaction()?;
        if id == "codex" && path.is_some() {
            if let Some(old) = selected("codex").filter(|old| Some(old) != path.as_ref()) {
                tx.execute("INSERT OR REPLACE INTO codex_root_history_v1(root,selected_at) VALUES(?1,unixepoch())", [old.to_str().context("路径无法保存")?])?;
                tx.execute("DELETE FROM codex_root_history_v1 WHERE root NOT IN (SELECT root FROM codex_root_history_v1 ORDER BY selected_at DESC,root LIMIT 8)", [])?;
            }
        }
        if let Some(root) = path {
            tx.execute(
                "INSERT OR REPLACE INTO client_roots_v1(client,root) VALUES(?1,?2)",
                [id, root.to_str().context("路径无法保存")?],
            )?;
        } else {
            tx.execute("DELETE FROM client_roots_v1 WHERE client=?1", [id])?;
            if id == "codex" {
                tx.execute("DELETE FROM codex_root_history_v1", [])?;
            }
        }
        tx.commit()?;
        restore(&c)?;
    }
    app.reset_scan();
    Ok(json!({"message":"已更新本地目录"}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    const ID: &str = "ee751f10-adbf-4afd-ada3-5ab3b57994d4";
    #[tokio::test]
    async fn codex_explicit_migration_preserves_index_and_hub_path() -> Result<()> {
        let Some(base) = std::env::var_os("TRELLIS_TEST_CODEX_MOVE").map(PathBuf::from) else {
            let base =
                std::env::temp_dir().join(format!("trellis-codex-move-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&base)?;
            let result = Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "client_dirs::tests::codex_explicit_migration_preserves_index_and_hub_path",
                    "--nocapture",
                ])
                .env("TRELLIS_TEST_CODEX_MOVE", &base)
                .env("HOME", &base)
                .env("USERPROFILE", &base)
                .env_remove("CODEX_HOME")
                .status()?;
            fs::remove_dir_all(&base)?;
            ensure!(result.success(), "Codex 迁移测试失败");
            return Ok(());
        };
        let old = base.join("old-codex");
        let new = base.join("new-codex");
        let db_dir = base.join("desk");
        fs::create_dir_all(&db_dir)?;
        let tail = format!("2026/12/24/rollout-{ID}.jsonl");
        let prior_file = old.join("sessions").join(&tail);
        let current = new.join("sessions").join(&tail);
        for home in [&old, &new] {
            let file = home.join("sessions").join(&tail);
            fs::create_dir_all(file.parent().unwrap())?;
            fs::write(file, b"synthetic fixture\n")?;
            fs::write(home.join("session_index.jsonl"), br#"{"id":"synthetic"}"#)?;
        }
        let app = App {
            runtime: tokio::runtime::Handle::current(),
            port: 0,
            dir: db_dir.clone(),
            demo: false,
            local: std::sync::Mutex::new(crate::local::open(&db_dir, false)?),
            cache: Default::default(),
            capabilities: Default::default(),
        };
        update(&app, "codex", &json!({"path":old}))?;
        update(&app, "codex", &json!({"path":new}))?;
        // Model a true move: the index retains the old path but the original file no longer exists.
        fs::rename(&prior_file, old.join("retired-synthetic.jsonl"))?;
        assert!(!prior_file.exists());
        restore(&crate::local::open(&db_dir, false)?)?;
        assert_eq!(codex_home()?, new);
        assert_eq!(
            client_paths::configured_history_root(&db_dir, "codex")?,
            Some(new.clone())
        );
        assert_eq!(
            crate::codex::rollout_path(&new.join("sessions"), prior_file.to_str().unwrap(), ID),
            Some(current.clone())
        );
        assert_eq!(
            crate::codex::rollout_tail(
                &new.join("sessions"),
                prior_file.to_str().unwrap(),
                ID,
                128
            )
            .unwrap(),
            b"synthetic fixture\n"
        );
        // Only the new file contains the real synthetic user request. Index still points to old root.
        let event = json!({"type":"event_msg","timestamp":chrono::Utc::now(),"payload":{"type":"user_message","message":"整理合成会议纪要"}});
        fs::write(&current, format!("{event}\n"))?;
        {
            let index = Connection::open(new.join("state_1.sqlite"))?;
            index.execute_batch("CREATE TABLE threads(id TEXT,title TEXT,cwd TEXT,updated_at INTEGER,rollout_path TEXT,archived INTEGER)")?;
            index.execute(
                "INSERT INTO threads VALUES (?1,'合成会话','',?2,?3,0)",
                rusqlite::params![
                    ID,
                    chrono::Utc::now().timestamp(),
                    prior_file.to_str().unwrap()
                ],
            )?;
        }
        let sessions = crate::codex::scan()?;
        assert_eq!(sessions.len(), 1);

        let foreign = base.join("foreign/sessions").join(&tail);
        fs::create_dir_all(foreign.parent().unwrap())?;
        fs::write(&foreign, b"unrelated same filename")?;
        assert!(
            crate::codex::rollout_path(&new.join("sessions"), foreign.to_str().unwrap(), ID)
                .is_none()
        );
        assert!(crate::codex::rollout_path(
            &new.join("sessions"),
            prior_file.to_str().unwrap(),
            "wrong-id"
        )
        .is_none());
        assert!(checked("codex", &base).is_err());
        #[cfg(unix)]
        {
            let linked = base.join("linked-codex");
            std::os::unix::fs::symlink(&new, &linked)?;
            assert!(linked_root(&linked));
            assert!(!linked_root(&new));
            assert!(checked("codex", &linked).is_err());
        }
        #[cfg(windows)]
        {
            // No privileges needed for directory junction; only create it in our synthetic root.
            let linked = base.join("linked-codex");
            let status = Command::new("cmd.exe")
                .args(["/C", "mklink", "/J"])
                .stdout(std::process::Stdio::null())
                .arg(&linked)
                .arg(&new)
                .status()?;
            ensure!(status.success(), "未能创建合成联接");
            assert!(linked_root(&linked));
            assert!(!linked_root(&new));
            assert!(checked("codex", &linked).is_err());
            let nested = new.join("sessions").join("2027");
            let out = new.join("sessions").join("2026");
            let status = Command::new("cmd.exe")
                .args(["/C", "mklink", "/J"])
                .stdout(std::process::Stdio::null())
                .arg(&nested)
                .arg(&out)
                .status()?;
            ensure!(status.success(), "未能创建合成内部联接");
            let link_path = old
                .join("sessions/2027/12/24")
                .join(format!("rollout-{ID}.jsonl"));
            assert!(crate::codex::rollout_path(
                &new.join("sessions"),
                link_path.to_str().unwrap(),
                ID
            )
            .is_none());
        }
        update(&app, "codex", &json!({"reset":true}))?;
        assert!(selected("codex").is_none());
        assert!(client_paths::configured_history_root(&db_dir, "codex")?.is_none());
        assert!(crate::codex::rollout_path(
            &new.join("sessions"),
            prior_file.to_str().unwrap(),
            ID
        )
        .is_none());
        Ok(())
    }
    fn populated(home: &Path) -> Result<()> {
        let project = home.join(".claude/projects/-Users-example-中文 项目");
        fs::create_dir_all(&project)?;
        let raw = json!({"type":"user","sessionId":ID.to_uppercase(),
            "cwd":"/Users/example/中文 项目",
            "message":{"content":[{"type":"text","text":"请核对季度工作简报"}]}})
        .to_string();
        fs::write(
            project.join(format!("{ID}.jsonl")),
            format!("\u{feff}{raw}\n"),
        )?;
        let support = home.join("Library/Application Support");
        for (client, profile, dot, session, agent) in [
            ("DoubaoWork", "Default", ".doubaowork", "901", "m_120"),
            ("Doubao", "办公账户", ".doubao", ID, "main"),
        ] {
            let dir = support
                .join(client)
                .join(profile)
                .join(dot)
                .join("agent_mode/workspace/.sessions")
                .join(session)
                .join("agents")
                .join(agent)
                .join("system");
            fs::create_dir_all(&dir)?;
            fs::write(
                dir.join("assignment.md"),
                "## [2026-01-02T13:10:00Z] 需求\n请核对财务月报\n",
            )?;
        }
        Ok(())
    }

    // A fresh process is important here. Do not change HOME, per-workspace
    // overrides or any client's environment in the concurrent test process.
    #[tokio::test]
    async fn local_client_paths_in_finder_and_custom_workspaces() -> Result<()> {
        let Some(home) = std::env::var_os("TRELLIS_TEST_CLIENT_HOME").map(PathBuf::from) else {
            let home = std::env::temp_dir()
                .canonicalize()?
                .join(format!("trellis-mac-{}", uuid::Uuid::new_v4()));
            populated(&home)?;
            let support = home.join("Library/Application Support");
            let mut cmd = Command::new(std::env::current_exe()?);
            cmd.args([
                "--exact",
                "client_dirs::tests::local_client_paths_in_finder_and_custom_workspaces",
                "--nocapture",
            ])
            .env("TRELLIS_TEST_CLIENT_HOME", &home)
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("LOCALAPPDATA", &support)
            .env("APPDATA", &support)
            .env_remove("CODEX_HOME")
            .env_remove("MYAGENTS_HOME")
            .env_remove("TRELLIS_DSH_HOME")
            .env_remove("GEMINI_CLI_HOME")
            .env_remove("TRELLIS_WORKBUDDY_HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .env_remove("OPENCODE_DB")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("TRELLIS_DOUBAO_HOME");
            let status = cmd.status()?;
            fs::remove_dir_all(home)?;
            ensure!(status.success(), "客户端路径回归失败");
            return Ok(());
        };
        assert_eq!(std::env::home_dir().as_deref(), Some(home.as_path()));
        let app = App {
            runtime: tokio::runtime::Handle::current(),
            port: 0,
            dir: home.clone(),
            demo: false,
            local: std::sync::Mutex::new(crate::local::open(&home, false)?),
            cache: Default::default(),
            capabilities: Default::default(),
        };
        let scan = || crate::sources::scan(&home, false, &app.cache);
        let initial = scan();
        assert_eq!(initial["client_roots"]["counts"]["claude-code"], 1);
        assert_eq!(initial["client_roots"]["counts"]["doubao"], 2);
        let projects = home.join(".claude/projects");
        let original = projects
            .join("-Users-example-中文 项目")
            .join(format!("{ID}.jsonl"));
        let bytes = fs::read(&original)?;
        assert_eq!(crate::claude::scan()?[0].title, "请核对季度工作简报");
        assert_eq!(crate::doubao::scan()?.len(), 2);
        assert!(crate::doubao::standalone("901"));
        assert!(!crate::doubao::standalone(ID));
        let root = home.join("另一个配置");
        fs::rename(home.join(".claude"), &root)?;
        assert!(crate::claude::scan()?.is_empty());
        app.reset_scan();
        let missing = scan();
        assert_eq!(
            missing["client_roots"]["folders"]["claude-code"]["missing"],
            true
        );
        assert!(missing["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["agent"] != "claude-code"));
        assert!(missing["client_roots"]["counts"]["claude-code"].is_null());
        app.command(
            "client-root",
            json!({"id":"claude-code","path":"~/另一个配置/projects"}),
        )?;
        let support = home.join("Library/Application Support/DoubaoWork");
        app.command("client-root", json!({"id":"doubao","path":support}))?;
        restore(&crate::local::open(&home, false)?)?;
        assert_eq!(claude_roots()?.projects_home.as_ref(), Some(&root));
        let custom = scan();
        assert_eq!(custom["client_roots"]["counts"]["claude-code"], 1);
        assert_eq!(custom["client_roots"]["counts"]["doubao"], 1);
        assert_eq!(custom["client_roots"]["folders"]["doubao"]["custom"], true);
        assert!(custom["client_roots"]["folders"]["claude-code"]["missing"].is_null());
        assert_eq!(crate::claude::scan()?.len(), 1);
        assert_eq!(crate::doubao::scan()?.len(), 1);
        assert!(app
            .command("client-root", json!({"id":"doubao","path":projects}))
            .is_err());
        assert_eq!(selected("doubao").as_ref(), Some(&support));
        let workspace = support.join("Default/.doubaowork/agent_mode/workspace");
        for path in [&workspace, &workspace.join(".sessions")] {
            app.command("client-root", json!({"id":"doubao","path":path}))?;
            assert_eq!(scan()["client_roots"]["counts"]["doubao"], 1);
        }
        assert_eq!(
            fs::read(root.join(original.strip_prefix(home.join(".claude"))?))?,
            bytes
        );
        #[cfg(unix)]
        {
            let link = home.join("别名");
            std::os::unix::fs::symlink(&root, &link)?;
            assert!(checked("claude-code", &link).is_err());
        }
        for id in ["claude-code", "doubao"] {
            app.command("client-root", json!({"id":id,"reset":true}))?;
            assert!(selected(id).is_none());
        }
        assert_eq!(crate::doubao::scan()?.len(), 2);
        // The actual desktop clients can have no projects store at all.
        let claude = home.join("Library/Application Support/Claude");
        let index = claude.join("claude-code-sessions");
        let org = index.join("account-1/org_2");
        fs::create_dir_all(&org)?;
        let local = format!("local_{}", uuid::Uuid::new_v4());
        let record = org.join(format!("{local}.json"));
        let metadata = json!({"sessionId":local,"cliSessionId":ID.to_uppercase(),"title":"核对月报",
            "createdAt":1726000000000i64,"lastActivityAt":1726100000000i64,
            "cwd":"/Users/private","originCwd":"/not/a/search/root","prompt":"raw","settings":{"a":"private"}});
        fs::write(&record, format!("\u{feff}{metadata}"))?;
        fs::write(org.join("local_bad-id.json"), metadata.to_string())?;
        for update in [
            json!({"isArchived":true}),
            json!({"cliSessionId":"../outside"}),
            json!({"sessionId":"local_wrong"}),
        ] {
            let id = format!("local_{}", uuid::Uuid::new_v4());
            let mut m = json!({"sessionId":id,"cliSessionId":uuid::Uuid::new_v4().to_string(),"title":"忽略此条"});
            m.as_object_mut()
                .unwrap()
                .extend(update.as_object().unwrap().clone());
            fs::write(org.join(format!("{id}.json")), m.to_string())?;
        }
        let headers = crate::claude::scan()?;
        assert_eq!(headers.len(), 1);
        assert_eq!(headers[0].id, ID);
        assert_eq!(headers[0].title, "核对月报");
        assert_eq!(headers[0].workspace, "");
        assert_eq!(crate::claude::desktop_id(ID), Some(local.clone()));
        assert!(!json!(headers).to_string().contains("private"));
        assert!(!json!(headers).to_string().contains("raw"));
        fs::rename(&root, home.join(".claude"))?;
        let merged = crate::claude::scan()?;
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].title, "请核对季度工作简报");
        // An SDK stream can land in the same project directory as a real
        // Desktop record. Adding/removing ownership must invalidate warm caches.
        let sdk_log = json!({"type":"user","sessionId":ID,"cwd":"/Users/example/中文 项目",
            "entrypoint":"sdk-ts","message":{"role":"user","content":"请整理季度采购记录"}});
        fs::write(&original, sdk_log.to_string())?;
        assert_eq!(crate::claude::scan()?[0].title, "请整理季度采购记录");
        let my = home.join(".myagents");
        fs::create_dir_all(&my)?;
        let idx = my.join("sessions.json");
        let owner = json!({"id":ID, "sdkSessionId":ID.to_ascii_uppercase(), "unifiedSession":true,
            "agentDir":"/Users/example/中文 项目/","lastActiveAt":"2026-01-01T00:00:00Z",
            "title":"核对月报","cronTaskId":"schedule"});
        fs::write(&idx, json!([owner]).to_string())?;
        let separated = crate::claude::scan()?;
        assert_eq!(separated.len(), 1);
        assert_eq!(separated[0].title, "核对月报");
        assert_eq!(separated[0].messages, None);
        assert!(crate::claude::review_lines(ID).is_empty());
        app.reset_scan();
        let data = scan();
        for client in ["myagents", "claude-code"] {
            let own: Vec<_> = data["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|s| s["agent"] == client && s["id"] == ID)
                .collect();
            assert_eq!(own.len(), 1);
        }
        assert!(data.get("extracted").is_none());
        // No entrypoint on an older SDK mirror. Require matching workspace,
        // not merely the title or UUID, before attributing the copy.
        fs::write(&original, &bytes)?;
        assert!(crate::claude::scan()?[0].messages.is_none());
        let mut other = owner.clone();
        other["agentDir"] = json!("/Users/example/另一个项目");
        fs::write(&idx, json!([other]).to_string())?;
        assert_eq!(crate::claude::scan()?[0].title, "请核对季度工作简报");
        fs::write(&idx, "[]")?;
        for location in [&claude, &index] {
            app.command("client-root", json!({"id":"claude-code","path":location}))?;
            assert_eq!(selected("claude-code").as_ref(), Some(&index));
            assert_eq!(crate::claude::scan()?[0].title, "核对月报");
            assert!(crate::claude::review_lines(ID).is_empty());
        }
        let doubao = home.join("Library/Application Support/Doubao");
        app.command("client-root", json!({"id":"doubao","path":doubao}))?;
        let only_desktop = scan();
        assert_eq!(only_desktop["client_roots"]["counts"]["claude-code"], 1);
        assert_eq!(only_desktop["client_roots"]["counts"]["doubao"], 1);
        assert!(!crate::doubao::standalone(ID));
        assert_eq!(crate::doubao::scan()?[0].id, ID);
        assert_eq!(fs::read_to_string(record)?, format!("\u{feff}{metadata}"));
        Ok(())
    }
}
