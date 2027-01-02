#![cfg_attr(windows, windows_subsystem = "windows")]
mod artifacts;
mod bridge;
mod capabilities;
mod capture;
mod claude;
mod cli;
mod client_dirs;
mod client_discovery;
mod client_icons;
mod codex;
mod deep;
mod discovery;
mod doubao;
mod dsh;
mod dsh_evidence;
mod extract;
mod file_cache;
mod gemini;
mod identity;
mod local;
mod myagents;
mod native_memory;
mod navigate;
mod opencode;
mod project_continuity;
mod project_outline;
mod project_scope;
mod public_text;
mod records;
mod scan;
mod sdk_evidence;
#[cfg(windows)]
mod shortcuts;
mod source_db;
mod source_time;
mod sources;
mod timeline;
mod token_usage;
mod transcripts;
mod update;
#[cfg(any(windows, target_os = "macos"))]
#[path = "native.rs"]
mod window;
mod workbuddy;
#[cfg(not(any(windows, target_os = "macos")))]
compile_error!("Trellis desktop requires Windows or macOS.");
#[cfg(test)]
#[path = "../../local/src/wal_test.rs"]
mod wal_test;
use anyhow::{bail, Context, Result};
use serde_json::Value;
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

    cache: Mutex<cli::Cache>,
    demo: bool,
    capabilities: Mutex<()>,
}
impl App {
    fn reset_scan(&self) {
        file_cache::reset();
        *self.cache.lock().unwrap() = Default::default();
    }
    fn command(&self, op: &str, p: Value) -> Result<Value> {
        match op {
            "artifact-diff" | "artifact-compare" if !self.demo => {
                let state = sources::scan(&self.dir, false, &self.cache);
                artifacts::compare_selected(&self.dir, &state, op, &p)
            }
            "session-outline" if !self.demo => sources::outline(&p),
            #[cfg(windows)]
            "diagnostics" => shortcuts::state(&self.local.lock().unwrap()),
            "client-root" => client_dirs::update(self, records::field(&p, "id"), &p),
            "capability-scan" | "capability-project" | "capability-rule" => {
                capabilities::command(self, op, &p)
            }
            #[cfg(windows)]
            "shortcut" | "open-diagnostics" => shortcuts::command(self, op, &p),
            "navigate" if !self.demo => navigate::jump(&p),
            _ => bail!("未知本机操作"),
        }
    }
}
fn program_dir() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    Ok(exe.parent().context("缺少安装目录")?.to_owned())
}

fn root() -> Result<PathBuf> {
    let dir = program_dir()?;
    #[cfg(windows)]
    let dir = trellis_windows_shell::workspace_root(&dir).to_owned();
    Ok(dir)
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

fn start_hub(app: &App, port: u16, root: &Path) -> Result<Option<std::process::Child>> {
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
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        check().with_context(|| {
            format!("端口 {port} 上的 Hub 无法通过验证，请确认工作台和 Hub 已一起升级")
        })?;
        diagnostics::event("existing_hub");
        return Ok(None);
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
            if app.demo {
                return Ok(Some(child));
            } else {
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
            return Ok(None);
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
    let mut project = None;
    let mut once = false;
    let mut explicit = false;
    let (mut demo, mut port, mut dir) = (false, None, data_dir(&root)?);

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--demo" => demo = true,
            "--scan-once" => once = true,
            "--project-review" => project = Some(args.next().context("缺少项目名")?),
            "--port" => port = Some(args.next().context("缺少 Hub 端口")?.parse::<u16>()?),
            "--version" => {
                println!("Trellis {} · Rust", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--data-dir" => {
                explicit = true;
                dir = std::path::absolute(args.next().context("缺少数据目录")?)?
            }
            #[cfg(target_os = "macos")]
            _ if arg.starts_with("-psn_") => (),
            _ => bail!("未知参数 {arg}"),
        }
    }
    let port = port.unwrap_or(17873 + u16::from(demo));
    trellis_local::storage::check_runtime()?;
    anyhow::ensure!(
        project.is_none() || once,
        "--project-review 仅用于一次性扫描"
    );
    if once {
        anyhow::ensure!(
            explicit && !demo && !dir.try_exists()?,
            "一次性扫描须指定新的 --data-dir"
        );
        fs::create_dir(&dir)?;
        let app = App {
            runtime: tokio::runtime::Handle::current(),
            port,
            local: Mutex::new(local::open(&dir, false)?),
            cache: Default::default(),
            dir: dir.clone(),
            demo: false,
            capabilities: Default::default(),
        };
        let result = (|| -> Result<()> {
            let v = trellis_local::vault::Vault::open(&dir)?;
            if let Some(path) = trellis_local::client_paths::variable("CODEX_HOME") {
                client_dirs::update(
                    &app,
                    "codex",
                    &serde_json::json!({"path":path.to_string_lossy()}),
                )?;
            }
            let (summary, report, _) = app.inventory(&v, &Default::default())?;
            if let Some(project) = project {
                let until = chrono::Local::now().date_naive();
                trellis_local::review::project_review(
                    &v,
                    &trellis_local::review::Period {
                        since: until - chrono::Duration::days(29),
                        until,
                        device: None,
                        local: true,
                    },
                    &project,
                )?;
            }
            fs::write(
                dir.join("scan.json"),
                serde_json::to_vec_pretty(
                    &serde_json::json!({"summary":summary,"warnings":report.warnings,"gaps":report.gaps}),
                )?,
            )?;
            Ok(())
        })();
        if let Err(e) = &result {
            fs::write(dir.join("scan-error.txt"), format!("{e:#}"))?;
        }
        return result;
    }
    let Some(instance) = window::claim()? else {
        return Ok(());
    };
    if !demo {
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
        dir,
        demo,
        capabilities: Mutex::default(),
    });
    diagnostics::event("connecting_hub");
    let demo_hub = start_hub(&app, port, &root)?;
    diagnostics::event("opening_window");
    let result = window::open(app, demo, instance);
    if let Some(mut child) = demo_hub {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}
fn main() {
    let result = run();
    diagnostics::finish(result.is_ok());
    if let Err(e) = result {
        eprintln!("{e:#}");
        #[cfg(any(windows, target_os = "macos"))]
        if !std::env::args().any(|s| s == "--scan-once") {
            window::error(&format!("{e:#}"));
        }
        std::process::exit(1)
    }
}

#[cfg(test)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "xtask supplies the packaged Hub binary"]
async fn native_demo_smoke() -> Result<()> {
    let exe = std::env::var_os("TRELLIS_TEST_HUBD").context("缺少测试 Hub")?;
    let dir = std::env::temp_dir().join(format!("trellis-v2-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&dir)?;
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))?
        .local_addr()?
        .port();
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--data-dir")
        .arg(&dir)
        .arg("--demo")
        .arg("--port")
        .arg(port.to_string());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd.spawn()?;
    let result = (|| -> Result<()> {
        let app = App {
            runtime: tokio::runtime::Handle::current(),
            port,
            dir: dir.clone(),
            demo: true,
            local: Mutex::new(local::open(&dir, true)?),
            cache: Default::default(),
            capabilities: Default::default(),
        };
        for _ in 0..100 {
            if child.try_wait()?.is_some() {
                bail!("演示 Hub 意外退出")
            }
            if app.hub_request("health", None).is_ok() {
                let data = app.hub_request("agents", None)?;
                anyhow::ensure!(
                    records::rows(&data["agents"]).len() == 8,
                    "内置客户端清单不完整"
                );
                anyhow::ensure!(
                    app.inventory(
                        &trellis_local::vault::Vault::open(&dir.join("demo-v2"))?,
                        &Default::default()
                    )
                    .is_err(),
                    "演示模式必须隔离"
                );
                return std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    window::verify_demo(Arc::new(app))
                }))
                .map_err(|_| anyhow::anyhow!("原生界面渲染测试异常"))?;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        bail!("演示 Hub 未就绪")
    })();
    let _ = child.kill();
    child.wait()?;
    fs::remove_dir_all(dir)?;
    result
}
