#![cfg_attr(windows, windows_subsystem = "windows")]
mod artifacts;
mod capabilities;
mod care;
mod claude;
mod cli;
mod client_dirs;
mod codex;
mod delegation;
mod discovery;
mod doubao;
mod dsh;
mod dsh_evidence;
mod extract;
mod file_cache;
pub use extract::{request_title, Extracted};
mod bridge;
mod follow;
mod gemini;
mod handoff;
mod history;
mod identity;
mod inbox;
mod jobs;
mod lifecycle;
mod local;
mod manager;
mod memory_checks;
mod myagents;
#[cfg(any(windows, target_os = "macos"))]
mod navigate;
mod opencode;
mod project_continuity;
mod project_index;
mod project_outline;
mod project_review;
mod project_scope;
mod projects;
mod recognition;
mod records;
mod review;
mod routines;
mod sdk_evidence;
#[cfg(windows)]
mod shortcuts;
mod source_db;
mod source_time;
mod sources;
mod transcripts;
#[cfg(any(windows, target_os = "macos"))]
mod wake;
#[cfg(any(windows, target_os = "macos"))]
#[path = "native.rs"]
mod window;
#[cfg(not(any(windows, target_os = "macos")))]
compile_error!("Trellis desktop requires Windows or macOS.");
#[cfg(test)]
#[path = "../../local/src/wal_test.rs"]
mod wal_test;
mod workbuddy;

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
pub use sources::Session;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use trellis_diagnostics as diagnostics;

struct App {
    runtime: tokio::runtime::Handle,
    port: u16,
    dir: PathBuf,
    local: Mutex<rusqlite::Connection>,
    cache: Mutex<extract::Cache>,
    dsh_audit: Mutex<project_scope::Audit>,
    turns: Mutex<std::collections::HashMap<String, manager::Turn>>,
    demo: bool,
    review: Mutex<review::View>,
    capabilities: Mutex<()>,
    prompts: std::sync::OnceLock<window::PromptSender>,
}

impl App {
    fn reset_scan(&self) {
        file_cache::reset();
        *self.cache.lock().unwrap() = extract::Cache::default();
    }

    fn state(&self, p: &Value) -> Result<Value> {
        let route = if p["capRev"] != "skip" {
            "state?capability_orders=true&experience=true&project_roots=true"
        } else {
            "state"
        };
        let mut hub = self
            .hub_request(route, None)
            .context("无法获取任务，请检查本地 Hub 服务")?;
        ensure!(
            hub["server"]["demo"] == self.demo,
            "Hub 模式已变更，请重新启动"
        );
        if self.demo {
            if let Some(tasks) = hub["tasks"].as_array_mut() {
                for t in tasks {
                    if t["driver_agent"].is_string() && t["session_ref"].is_null() {
                        t["session_ref"] =
                            json!(format!("demo-{}", t["id"].as_str().unwrap_or("")));
                    }
                }
            }
        }
        // A client may append user messages before updating its session
        // index. Only explicit refresh bypasses the normal scan cache.
        if p["rescan"] == true {
            self.reset_scan();
        }
        let mut out = sources::scan(&self.dir, &hub, self.demo, &self.cache);
        discovery::extend(self, &mut out)?;
        out["hub"] = hub;
        out["local"] = local::reconcile_hub_pauses(&self.local.lock().unwrap(), &out["hub"])?;
        #[cfg(windows)]
        if !self.demo {
            out["windows"] = shortcuts::state(&self.local.lock().unwrap())?;
        }
        out["capabilities"] =
            capabilities::read(&self.local.lock().unwrap(), self.demo, &p["capRev"])?;
        if !self.demo {
            out["activity"] = self.review.lock().unwrap().desktop_snapshot(&out);
            match history::load(&self.dir) {
                Ok(review) => out["review"] = review,
                Err(e) => {
                    if let Some(errors) = out["errors"].as_array_mut() {
                        errors.push(json!({"id":"history-review","error":e.to_string()}));
                    }
                }
            }
        }
        lifecycle::apply(&mut out);
        delegation::annotate(&mut out);
        out["discovery"] =
            window::search_scope(self, &out).unwrap_or_else(|_| json!({"unavailable":true}));
        if !self.demo {
            out["rule_docs"] = json!(memory_checks::global_rules());
        }
        let rules = self
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .checks
            .inspect(&mut out, chrono::Local::now().date_naive());
        if !self.demo && out["hub"]["recognition"].is_object() {
            recognition::annotate(self, &mut out, rules);
        }
        Ok(out)
    }

    fn command(&self, op: &str, p: Value) -> Result<Value> {
        let id = p["id"].as_str().unwrap_or_default();
        let valid_id = !id.is_empty()
            && id.len() <= 256
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        match op {
            #[cfg(windows)]
            "shortcut" | "open-diagnostics" => shortcuts::command(self, op, &p),
            "capability-scan"
            | "capability-rule"
            | "capability-project"
            | "work-dispatch"
            | "artifact-dispatch"
            | "order-lookup"
            | "capability-dispatch"
            | "capability-resolve"
            | "capability-open"
            | "capability-copy"
            | "capability-restore" => capabilities::command(self, op, &p),
            "artifacts" | "artifact-reveal" | "artifact-keep" | "artifact-compare"
            | "artifact-diff" => self.artifacts(op, &p),
            "pause" => local::pause_with(&self.local.lock().unwrap(), &p, |from, to| {
                ensure!(valid_id, "任务编号无效");
                self.hub_request(
                    &format!("tasks/{id}/move"),
                    Some(&json!({"status":to,"expected":from})),
                )?;
                Ok(())
            }),
            "attention" => local::attention(&mut self.local.lock().unwrap(), &p),
            "review-interval" if !self.demo => review::set_interval(self, &p),
            "review-rescan" => review::rescan(self, &p),
            "review-evidence" if !self.demo => review::evidence(self),
            "project-model"
                if !self.demo && matches!(records::field(&p, "action"), "enable" | "disable") =>
            {
                self.hub_request("manager/project", Some(&p))
            }
            "project-sync" | "project-book" => {
                projects::update(&mut self.local.lock().unwrap(), &p)
            }
            "upkeep" => local::upkeep(&self.local.lock().unwrap(), &p),
            "client-root" if !self.demo => client_dirs::update(self, id, &p),
            "source-search" | "source-inspect" | "source-preview" | "source-save"
            | "source-remove" => self.discovery(op, &p),
            "handoff-context" => handoff::context(&p, self.demo),
            "manager-info"
            | "manager-ask"
            | "manager-cancel"
            | "manager-trust"
            | "manager-profile-save"
            | "manager-profile-remove" => self.manager(op, &p),
            "manager-change" if valid_id => self.hub_request("manager/change", Some(&p)),
            "manager-change" if id.starts_with("auto:") => {
                let mut state = self.state(&json!({}))?;
                history::project(&mut state);
                let source = state["extracted"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|x| crate::identity::auto_id(x) == id)
                    .context("任务已离开来源，请重新查询")?;
                local::change(&mut self.local.lock().unwrap(), source, &p)
            }
            "classify" => local::classify_checked(&mut self.local.lock().unwrap(), &p),
            "care-mute" => local::set_care_mute(&self.local.lock().unwrap(), &p),
            #[cfg(any(windows, target_os = "macos"))]
            "navigate" if !self.demo => navigate::jump(&p),
            "state" => self.state(&p),
            "agent-register" if !self.demo => {
                self.hub_request("agents/register", Some(&json!({"name":p["name"]})))
            }
            // Setup includes the per-client MCP credential. Only a deliberate
            // copy action in the native UI may request it, never a state poll.
            "agent-setup" if !self.demo && trellis_local::supports_mcp(id) => self.hub_request(
                &format!("agents/{id}/setup"),
                Some(&json!({"action":p["action"]})),
            ),
            "pin" | "seen" | "link" | "unlink" | "note" | "remove-note" => {
                local::update(&self.local.lock().unwrap(), op, &p)
            }
            "new-task" => {
                let mut t = self.hub_request("tasks", Some(&p))?;
                if let Some(s) = p["link"].as_object() {
                    let mut link = Value::Object(s.clone());
                    link["task"] = t["id"].clone();
                    if let Err(e) = local::update(&self.local.lock().unwrap(), "link", &link) {
                        t["message"] = json!(format!("已建任务，会话关联失败 · {e}"));
                    }
                }
                Ok(t)
            }
            "new-project" => self.hub_request("projects", Some(&p)),
            "discovery" => self.hub_request("discovery", Some(&p)),
            "experience" => self.hub_request("experience", Some(&p)),
            "work-methods" if p["action"] != "recognize" => {
                self.hub_request("work-methods", Some(&p))
            }
            "edit-task" if valid_id => self.hub_request(&format!("tasks/{id}"), Some(&p)),
            "mcp-access" if valid_id => {
                let route = format!("tasks/{id}/access");
                let mut access = self.hub_request(&route, Some(&p))?;
                #[cfg(any(windows, target_os = "macos"))]
                if !self.demo && p["action"] == "claim" {
                    // Access was committed. A cancelled launch never undoes it.
                    if let Some(message) = wake::after_grant(self, &route, &access) {
                        access["message"] = json!(message);
                    }
                }
                Ok(access)
            }
            "move" | "release" if valid_id => {
                self.hub_request(&format!("tasks/{id}/{op}"), Some(&p))
            }
            "resolve" if valid_id => self.hub_request(&format!("inbox/{id}/resolve"), Some(&p)),
            "history" if valid_id => self.hub_request(&format!("memory/docs/{id}/history"), None),
            "scan" if !self.demo => {
                self.hub_request("memory/scan", Some(&json!({"automatic":false})))
            }
            "memory-policy" if !self.demo => self.hub_request("memory/policy", Some(&p)),
            #[cfg(any(windows, target_os = "macos"))]
            "open-feeds" => {
                let path = self
                    .dir
                    .join(if self.demo { "demo-feeds" } else { "feeds" });
                #[cfg(windows)]
                std::process::Command::new("explorer.exe")
                    .arg(
                        path.canonicalize()?
                            .to_string_lossy()
                            .trim_start_matches(r"\\?\"),
                    )
                    .spawn()?;
                #[cfg(target_os = "macos")]
                ensure!(
                    std::process::Command::new("/usr/bin/open")
                        .arg(path.canonicalize()?)
                        .status()?
                        .success(),
                    "无法在访达中打开目录"
                );
                Ok(json!({"ok":true}))
            }
            _ => bail!("不支持的操作或标识无效"),
        }
    }
}

fn root() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().context("缺少安装目录")?;
    // A checkout keeps data beside the Trellis directory. Portable archives
    // and installer deployments keep it beside the executable.
    #[cfg(windows)]
    if dir
        .file_name()
        .is_some_and(|s| s.eq_ignore_ascii_case("Trellis"))
    {
        if let Some(parent) = dir
            .parent()
            .filter(|p| p.join("crates/desk/Cargo.toml").is_file())
        {
            return Ok(parent.to_owned());
        }
    }
    Ok(dir.to_owned())
}

fn data_dir(root: &Path) -> Result<PathBuf> {
    if cfg!(target_os = "macos") {
        return Ok(std::env::home_dir()
            .context("无法定位用户主目录")?
            .join("Library/Application Support/Trellis/data"));
    }
    Ok(root.join("data"))
}

fn hub_executable() -> Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name(format!("hubd{}", std::env::consts::EXE_SUFFIX)))
}

fn start_hub(app: &App, port: u16, root: &Path) -> Result<()> {
    let check = || app.hub_request("health", None);
    if std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(1),
    )
    .is_ok()
    {
        // The listener can be bound just before its boot proof is published.
        for _ in 0..3 {
            if check().is_ok() {
                diagnostics::event("existing_hub");
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        check().with_context(|| {
            format!("端口 {port} 上的 Hub 无法通过验证，请确认工作台和 Hub 已一起升级")
        })?;
        diagnostics::event("existing_hub");
        return Ok(());
    }
    diagnostics::event("launching_hub");
    let exe = hub_executable()?;
    let mut cmd = std::process::Command::new(&exe);
    cmd.current_dir(root)
        .arg("--port")
        .arg(port.to_string())
        .arg("--data-dir")
        .arg(&app.dir);
    if app.demo {
        cmd.arg("--demo");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .spawn()
        .with_context(|| format!("未能启动 {}", exe.display()))?;
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(150));
        if check().is_ok() {
            if !app.demo {
                diagnostics::event("hub_ready");
                // Observe only the child we launched. Do not kill a shared Hub
                // on tray exit or override an operator's intentional shutdown.
                let _ = std::thread::Builder::new()
                    .name("hub-exit".into())
                    .spawn(move || match child.wait() {
                        Ok(status) => diagnostics::code("hub_exited", status.code()),
                        Err(_) => diagnostics::event("hub_wait_failed"),
                    });
            }
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            diagnostics::code("hub_start_failed", status.code());
            break;
        }
    }
    bail!("本地 Hub 未就绪，请检查端口 {port} 及数据目录")
}

#[tokio::main(worker_threads = 3)]
async fn run() -> Result<()> {
    let root = root()?;
    let mut args = std::env::args().skip(1);
    let mut review_once = false;
    let (mut demo, mut port, mut dir) = (false, None, data_dir(&root)?);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--demo" => demo = true,
            "--review-once" => review_once = true,
            "--port" => port = Some(args.next().context("缺少 Hub 端口")?.parse::<u16>()?),
            "--version" => {
                println!("Trellis {} · Rust", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--data-dir" => dir = std::path::absolute(args.next().context("缺少数据目录")?)?,
            #[cfg(target_os = "macos")]
            _ if arg.starts_with("-psn_") => (),
            _ => bail!("未知参数 {arg}"),
        }
    }
    let port = port.unwrap_or(17873 + u16::from(demo));
    ensure!(!review_once || !demo, "演示模式不运行工作复核");
    trellis_local::storage::check_runtime()?;
    let instance = if !review_once {
        let Some(instance) = window::claim()? else {
            return Ok(());
        };
        Some(instance)
    } else {
        None
    };
    if !demo && !review_once {
        diagnostics::start(&dir, "desktop", port, env!("CARGO_PKG_VERSION"));
        diagnostics::event("opening_workspace");
    }
    fs::create_dir_all(dir.join(if demo { "demo-feeds" } else { "feeds" }))?;
    let local = local::open(&dir, demo)?;
    if !demo {
        client_dirs::restore(&local)?;
    }
    let app = Arc::new(App {
        runtime: tokio::runtime::Handle::current(),
        port,
        local: Mutex::new(local),
        cache: Mutex::default(),
        turns: Mutex::default(),
        dir,
        demo,
        review: Mutex::new(review::View::default()),
        capabilities: Mutex::default(),
        prompts: Default::default(),
        dsh_audit: Default::default(),
    });
    diagnostics::event("connecting_hub");
    start_hub(&app, port, &root)?;
    if review_once {
        return review::tick(&app);
    }
    if !app.demo {
        review::start(&app)?;
    }
    let transient = Arc::downgrade(&app);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            let Some(app) = transient.upgrade() else {
                break;
            };
            app.turns.lock().unwrap().retain(|_, v| v.active());
        }
    });
    diagnostics::event("opening_window");
    window::open(app, demo, instance.expect("desktop instance"))?;
    Ok(())
}

fn main() {
    let result = run();
    diagnostics::finish(result.is_ok());
    if let Err(e) = result {
        eprintln!("{e:#}");
        #[cfg(any(windows, target_os = "macos"))]
        if !std::env::args().any(|a| matches!(a.as_str(), "--review-once" | "--preview")) {
            window::error(&format!("{e:#}"));
        }
        std::process::exit(1)
    }
}
