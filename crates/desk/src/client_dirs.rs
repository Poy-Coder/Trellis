//! A choice made in the desktop belongs to this workspace only. Never read
//! shell startup files, change the environment or follow client symlinks.
use crate::{doubao, App};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::RwLock,
};
use trellis_local::{client_paths, storage};

static SELECTED: RwLock<BTreeMap<String, PathBuf>> = RwLock::new(BTreeMap::new());

fn load(c: &Connection) -> Result<BTreeMap<String, PathBuf>> {
    let mut q = c.prepare(
        "SELECT client,root FROM client_roots_v1 WHERE client IN ('claude-code','doubao')",
    )?;
    let rows = q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            PathBuf::from(r.get::<_, String>(1)?),
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
pub fn restore(c: &Connection) -> Result<()> {
    *SELECTED.write().unwrap() = load(c)?;
    Ok(())
}

pub fn selected(id: &str) -> Option<PathBuf> {
    SELECTED.read().unwrap().get(id).cloned()
}
pub fn claude() -> Result<PathBuf> {
    let path = selected("claude-code").map_or_else(client_paths::claude, Ok)?;
    claude_config(&path)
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

fn checked(id: &str, path: &Path) -> Result<PathBuf> {
    ensure!(storage::directory(path)?, "目录不可用，请选择本机实际目录");
    let root = match id {
        "claude-code" => {
            let home = claude_config(path)?;
            let projects = home.join("projects");
            ensure!(
                storage::directory(&projects)?,
                "请选择 .claude 或含 projects 的配置目录"
            );
            std::fs::read_dir(projects).context("无法读取 Claude Code 项目目录")?;
            home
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
        _ => bail!("未知客户端"),
    };
    ensure!(
        root.parent().is_some() && std::env::home_dir().as_ref() != Some(&root),
        "请选择客户端专用目录"
    );
    Ok(root)
}
pub fn status(sessions: &[Value]) -> Value {
    let mut result = json!({});
    for id in ["claude-code", "doubao"] {
        let chosen = selected(id);
        let mut entry = json!({"custom":chosen.is_some()});
        if let Some(root) = chosen {
            entry["path"] = json!(root);
        }
        if !sessions.iter().any(|s| s["agent"] == id) {
            let found = match id {
                "claude-code" => {
                    claude().is_ok_and(|p| storage::directory(&p.join("projects")).unwrap_or(false))
                }
                _ => !doubao::roots().is_empty(),
            };
            entry["missing"] = json!(!found);
        }
        result[id] = entry;
    }
    result
}
pub fn update(app: &App, id: &str, p: &Value) -> Result<Value> {
    ensure!(
        !app.demo && matches!(id, "claude-code" | "doubao"),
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
        let c = app.local.lock().unwrap();
        if let Some(root) = path {
            c.execute(
                "INSERT OR REPLACE INTO client_roots_v1(client,root) VALUES(?1,?2)",
                [id, root.to_str().context("路径无法保存")?],
            )?;
        } else {
            c.execute("DELETE FROM client_roots_v1 WHERE client=?1", [id])?;
        }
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
            turns: Default::default(),
            review: Default::default(),
            capabilities: Default::default(),
        };
        let projects = home.join(".claude/projects");
        let original = projects
            .join("-Users-example-中文 项目")
            .join(format!("{ID}.jsonl"));
        let bytes = fs::read(&original)?;
        assert_eq!(crate::claude::scan()?.0[0].title, "请核对季度工作简报");
        assert_eq!(crate::doubao::scan()?.0.len(), 2);
        assert!(crate::doubao::standalone("901"));
        assert!(!crate::doubao::standalone(ID));
        let root = home.join("另一个配置");
        fs::rename(home.join(".claude"), &root)?;
        assert!(crate::claude::scan()?.0.is_empty());
        app.command(
            "client-root",
            json!({"id":"claude-code","path":"~/另一个配置/projects"}),
        )?;
        let support = home.join("Library/Application Support/DoubaoWork");
        app.command("client-root", json!({"id":"doubao","path":support}))?;
        restore(&crate::local::open(&home, false)?)?;
        assert_eq!(claude()?, root);
        assert_eq!(crate::claude::scan()?.0.len(), 1);
        assert_eq!(crate::doubao::scan()?.0.len(), 1);
        assert!(app
            .command("client-root", json!({"id":"doubao","path":projects}))
            .is_err());
        assert_eq!(selected("doubao"), Some(support));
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
        assert_eq!(crate::doubao::scan()?.0.len(), 2);
        Ok(())
    }
}
