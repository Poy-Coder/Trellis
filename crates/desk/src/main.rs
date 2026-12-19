#![cfg_attr(windows, windows_subsystem = "windows")]
mod artifacts;
mod capabilities;
mod claude;
mod cli;
mod codex;
mod delegation;
mod discovery;
mod doubao;
mod dsh;
mod extract;
mod file_cache;
pub use extract::{request_title, Extracted};
mod bridge;
#[cfg(any(
    test,
    all(
        any(windows, target_os = "macos"),
        feature = "native",
        not(feature = "web")
    )
))]
mod follow;
mod gemini;
mod handoff;
mod history;
mod identity;
mod jobs;
mod local;
mod manager;
mod memory_checks;
mod myagents;
#[cfg(any(windows, target_os = "macos"))]
mod navigate;
mod opencode;
mod projects;
mod review;
#[cfg(windows)]
mod shortcuts;
mod sources;
#[cfg(any(windows, target_os = "macos"))]
mod wake;
#[cfg(all(feature = "web", any(windows, target_os = "macos")))]
mod window;
#[cfg(all(
    any(windows, target_os = "macos"),
    feature = "native",
    not(feature = "web")
))]
#[path = "native.rs"]
mod window;
#[cfg(all(
    not(feature = "web"),
    not(all(any(windows, target_os = "macos"), feature = "native"))
))]
compile_error!("The first native desktop target requires Windows or macOS and --features native.");
mod workbuddy;

use anyhow::{bail, ensure, Context, Result};
#[cfg(feature = "web")]
use axum::{
    extract::{Path as RoutePath, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
pub use sources::Session;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use trellis_diagnostics as diagnostics;
#[cfg(feature = "web")]
use uuid::Uuid;

struct App {
    runtime: tokio::runtime::Handle,
    port: u16,
    dir: PathBuf,
    local: Mutex<rusqlite::Connection>,
    cache: Mutex<extract::Cache>,
    turns: Mutex<std::collections::HashMap<String, manager::Turn>>,
    demo: bool,
    #[cfg(feature = "web")]
    host: String,
    #[cfg(feature = "web")]
    key: String,
    preview: bool,
    review: Mutex<review::View>,
    capabilities: Mutex<()>,
}

impl App {
    fn state(&self, p: &Value) -> Result<Value> {
        let route = if (!self.preview || self.demo) && p["capRev"] != "skip" {
            "state?capability_orders=true"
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
        // Latest memory snapshots are immutable. Keep unchanged bodies in the UI.
        let mut hash = std::hash::DefaultHasher::new();
        for item in hub["memory_docs"].as_array().into_iter().flatten() {
            std::hash::Hash::hash(&item["id"].as_str(), &mut hash);
            std::hash::Hash::hash(&item["sha256"].as_str(), &mut hash);
            std::hash::Hash::hash(&item["task_ids"].to_string(), &mut hash);
        }
        let rev = std::hash::Hasher::finish(&hash).to_string();
        // A client may append user messages before updating its session
        // index. Only explicit refresh bypasses the normal scan cache.
        if p["rescan"] == true {
            file_cache::reset();
            *self.cache.lock().unwrap() = extract::Cache::default();
        }
        let mut out = sources::scan(&self.dir, &hub, self.demo, &self.cache);
        discovery::extend(self, &mut out)?;
        out["hub"] = hub;
        out["rev"] = json!(rev);
        out["local"] = local::read(&self.local.lock().unwrap())?;
        #[cfg(windows)]
        if !self.demo && !self.preview {
            out["windows"] = shortcuts::state(&self.local.lock().unwrap())?;
        }
        if !self.preview || self.demo {
            out["capabilities"] =
                capabilities::read(&self.local.lock().unwrap(), self.demo, &p["capRev"])?;
        }
        if !self.demo {
            out["activity"] = self.review.lock().unwrap().summary.clone();
            match history::load(&self.dir) {
                Ok(review) => out["review"] = review,
                Err(e) => {
                    if let Some(errors) = out["errors"].as_array_mut() {
                        errors.push(json!({"id":"history-review","error":e.to_string()}));
                    }
                }
            }
        }
        delegation::annotate(&mut out);
        #[cfg(all(feature = "native", not(feature = "web")))]
        if !self.preview {
            out["discovery"] =
                window::search_scope(self, &out).unwrap_or_else(|_| json!({"unavailable":true}));
        }
        if !self.demo && !self.preview {
            out["rule_docs"]=json!(memory_checks::global_rules());
        }
        memory_checks::inspect(&mut out,chrono::Local::now().date_naive());
        // Invalidate cached badges at midnight and when another file changes.
        let mut hash=std::hash::DefaultHasher::new();
        std::hash::Hash::hash(&rev,&mut hash);
        for doc in out["hub"]["memory_docs"].as_array().into_iter().flatten(){
            std::hash::Hash::hash(&doc["flags"].to_string(),&mut hash);
        }
        let revision=std::hash::Hasher::finish(&hash).to_string();
        out["rev"]=json!(revision);
        if p["rev"]==revision{out["hub"]["memory_docs"]=Value::Null}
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
            "pause" => local::pause(&self.local.lock().unwrap(), &p),
            "attention" => local::attention(&mut self.local.lock().unwrap(), &p),
            "review-rescan" => review::rescan(self, &p),
            "review-evidence" if !self.demo && !self.preview => review::evidence(self),
            "project-sync" => projects::update(&mut self.local.lock().unwrap(), &p),
            "upkeep" => local::upkeep(&self.local.lock().unwrap(), &p),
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
                let state = self.state(&json!({}))?;
                let source = state["extracted"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|x| format!("auto:{}", json!([x["agent"], x["session"], x["key"]])) == id)
                    .context("任务已离开来源，请重新查询")?;
                local::change(&mut self.local.lock().unwrap(), source, &p)
            }
            "classify" => local::classify_checked(&mut self.local.lock().unwrap(), &p),
            #[cfg(any(windows, target_os = "macos"))]
            "navigate" if !self.demo && !self.preview => navigate::jump(&p),
            "state" => self.state(&p),
            "agent-register" if !self.demo && !self.preview => {
                self.hub_request("agents/register", Some(&json!({"name":p["name"]})))
            }
            // Setup includes the per-client MCP credential. Only a deliberate
            // copy action in the native UI may request it, never a state poll.
            "agent-setup" if !self.demo && !self.preview && trellis_local::supports_mcp(id) => self
                .hub_request(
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
            #[cfg(all(feature = "native", not(feature = "web")))]
            "discovery" if !self.preview => self.hub_request("discovery", Some(&p)),
            "work-methods" if !self.preview || self.demo => {
                self.hub_request("work-methods", Some(&p))
            }
            "edit-task" if valid_id => self.hub_request(&format!("tasks/{id}"), Some(&p)),
            "mcp-access" if valid_id && (!self.preview || self.demo) => {
                let route = format!("tasks/{id}/access");
                let access = self.hub_request(&route, Some(&p))?;
                #[cfg(any(windows, target_os = "macos"))]
                if !self.demo && !self.preview && p["action"] == "claim" {
                    // Access was committed. A cancelled launch never undoes it.
                    wake::after_grant(self, &route, &access);
                }
                Ok(access)
            }
            "move" | "release" if valid_id => {
                self.hub_request(&format!("tasks/{id}/{op}"), Some(&p))
            }
            "resolve" if valid_id => self.hub_request(&format!("inbox/{id}/resolve"), Some(&p)),
            "history" if valid_id => self.hub_request(&format!("memory/docs/{id}/history"), None),
            "scan" if !self.demo && !self.preview => {
                self.hub_request("memory/scan", Some(&json!({"automatic":false})))
            }
            "memory-policy" if !self.demo && !self.preview => {
                self.hub_request("memory/policy", Some(&p))
            }
            #[cfg(any(windows, target_os = "macos"))]
            "open-feeds" if !self.preview => {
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

#[cfg(feature = "web")]
async fn api(
    State(app): State<Arc<App>>,
    RoutePath(op): RoutePath<String>,
    h: HeaderMap,
    Json(p): Json<Value>,
) -> Response {
    if h.get(header::HOST).and_then(|s| s.to_str().ok()) != Some(&app.host)
        || h.get(header::ORIGIN)
            .is_some_and(|v| v.as_bytes() != format!("http://{}", app.host).as_bytes())
        || h.get("sec-fetch-site").is_some_and(|v| v != "same-origin")
        || h.get("x-trellis").and_then(|s| s.to_str().ok()) != Some(&app.key)
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let res = tokio::task::spawn_blocking(move || app.command(&op, p)).await;
    match res {
        Ok(Ok(data)) => ([(header::CACHE_CONTROL, "no-store")], Json(data)).into_response(),
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":e.to_string()})),
        )
            .into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[cfg(feature = "web")]
async fn page(State(app): State<Arc<App>>, uri: axum::http::Uri, h: HeaderMap) -> Response {
    if h.get(header::HOST).and_then(|s| s.to_str().ok()) != Some(&app.host) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let file = uri.path().trim_start_matches('/');
    let (mime,bytes):(&str,&[u8]) = match file{
        "app.js"=>("text/javascript; charset=utf-8",include_bytes!("../web/dist/app.js")),
        "index.css"=>("text/css; charset=utf-8",include_bytes!("../web/dist/index.css")),
        "trellis.png"=>("image/png",include_bytes!("../icon.png")),
        "agents/myagents.png"=>("image/png",include_bytes!("../agents/myagents.png")),
        "agents/dsh.png"=>("image/png",include_bytes!("../agents/dsh.png")),
        "agents/codex.png"=>("image/png",include_bytes!("../agents/codex.png")),
        "agents/claude-code.png"=>("image/png",include_bytes!("../agents/claude-code.png")),
        "agents/gemini-cli.svg"=>("image/svg+xml",include_bytes!("../agents/gemini-cli.svg")),
        "agents/opencode.svg"=>("image/svg+xml",include_bytes!("../agents/opencode.svg")),
        "agents/workbuddy.png"=>("image/png",include_bytes!("../agents/workbuddy.png")),
        "agents/doubao.png"=>("image/png",include_bytes!("../agents/doubao.png")),
        other if other==app.key || (app.preview && other.is_empty())=>{
            return ([
                (header::CONTENT_TYPE,"text/html; charset=utf-8"),
                (header::CACHE_CONTROL,"no-store"),
                (header::REFERRER_POLICY,"no-referrer"),
                (header::CONTENT_SECURITY_POLICY,"default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'")
            ],include_str!("../web/dist/index.html").replace("__DESK_KEY__",&app.key)).into_response()
        },
        _=>return StatusCode::NOT_FOUND.into_response()
    };
    ([(header::CONTENT_TYPE, mime)], bytes).into_response()
}

fn root() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    #[cfg(feature = "web")]
    if let Some(root) = exe
        .ancestors()
        .find(|a| a.join("crates/desk/Cargo.toml").is_file())
    {
        return Ok(root.to_owned());
    }
    Ok(exe.parent().context("缺少安装目录")?.to_owned())
}

fn data_dir(root: &Path) -> Result<PathBuf> {
    if cfg!(target_os = "macos") {
        // The signed app bundle can be read-only and may move on upgrades.
        return Ok(std::env::home_dir().context("无法定位用户主目录")?.join(
            if cfg!(feature = "web") {
                "Library/Application Support/Trellis/data"
            } else {
                "Library/Application Support/TrellisNative/data"
            },
        ));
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
            if !app.demo && !app.preview {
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
    let (mut demo, mut port, mut preview, mut dir) = (false, None, None, data_dir(&root)?);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--demo" => demo = true,
            "--review-once" => review_once = true,
            "--port" => port = Some(args.next().context("缺少 Hub 端口")?.parse::<u16>()?),
            "--preview" => preview = Some(args.next().context("缺少预览端口")?.parse::<u16>()?),
            "--data-dir" => dir = std::path::absolute(args.next().context("缺少数据目录")?)?,
            #[cfg(target_os = "macos")]
            _ if arg.starts_with("-psn_") => (),
            _ => bail!("未知参数 {arg}"),
        }
    }
    #[cfg(all(
        any(windows, target_os = "macos"),
        feature = "native",
        not(feature = "web")
    ))]
    ensure!(preview.is_none(), "原生版不提供网页预览");
    // The preview ships beside the installed desktop. Never attach its
    // private database to the user's configured Hub by accident.
    let base_port = if cfg!(feature = "web") { 17873 } else { 17875 };
    let port = port.unwrap_or(base_port + u16::from(demo));
    ensure!(
        !review_once || (!demo && preview.is_none()),
        "复盘不能在演示或预览中运行"
    );
    #[cfg(any(windows, target_os = "macos"))]
    let instance = if preview.is_none() && !review_once {
        let Some(instance) = window::claim()? else {
            return Ok(());
        };
        Some(instance)
    } else {
        None
    };
    if !demo && preview.is_none() && !review_once {
        diagnostics::start(&dir, "desktop", port, env!("CARGO_PKG_VERSION"));
        diagnostics::event("opening_workspace");
    }
    fs::create_dir_all(dir.join(if demo { "demo-feeds" } else { "feeds" }))?;
    #[cfg(feature = "web")]
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", preview.unwrap_or(0))).await?;
    let app = Arc::new(App {
        runtime: tokio::runtime::Handle::current(),
        port,
        local: Mutex::new(local::open(&dir, demo)?),
        cache: Mutex::default(),
        turns: Mutex::default(),
        dir,
        demo,
        #[cfg(feature = "web")]
        host: listener.local_addr()?.to_string(),
        #[cfg(feature = "web")]
        key: Uuid::new_v4().to_string(),
        preview: preview.is_some(),
        review: Mutex::new(review::View::default()),
        capabilities: Mutex::default(),
    });
    diagnostics::event("connecting_hub");
    start_hub(&app, port, &root)?;
    if review_once {
        return review::tick(&app);
    }
    if !app.demo && !app.preview {
        review::start(&app);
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
    #[cfg(all(
        any(windows, target_os = "macos"),
        feature = "native",
        not(feature = "web")
    ))]
    window::open(app, demo, instance.expect("desktop instance"))?;
    #[cfg(feature = "web")]
    {
        let router = Router::new()
            .route("/desk/{op}", post(api))
            .fallback(get(page))
            .with_state(app.clone());
        if preview.is_some() {
            axum::serve(listener, router).await?;
            return Ok(());
        }
        #[cfg(any(windows, target_os = "macos"))]
        {
            tokio::spawn(async move {
                if axum::serve(listener, router).await.is_err() {
                    diagnostics::event("desktop_server_failed");
                }
            });
            diagnostics::event("opening_window");
            window::open(
                format!("http://{}/{}", app.host, app.key),
                demo,
                instance.expect("desktop instance"),
            )?;
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        bail!("当前平台请指定 --preview 端口");
    }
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
