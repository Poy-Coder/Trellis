mod api;
mod credentials;
mod db;
mod manager_change;
mod mcp;
mod memory;
mod model;
mod model_endpoint;
mod seed;

use anyhow::{bail, Context, Result};
use hub_core::ServerInfo;
use trellis_diagnostics as diagnostics;
use std::path::PathBuf;
use std::sync::Arc;

pub use db::now_iso;
use db::Store;

#[derive(Clone)]
pub struct AppCtx {
    pub store: Arc<Store>,
    pub server: ServerInfo,
}

struct Options {
    port: u16,
    data_dir: PathBuf,
    demo: bool,
    manager_once: bool,
}

fn print_help() {
    println!(
        "Trellis Hub {}\n\n\
         USAGE:\n    hubd [OPTIONS]\n\n\
         OPTIONS:\n    \
         --port <PORT>        Listen on 127.0.0.1:<PORT> (default: 17873 or $TRELLIS_PORT)\n    \
         --data-dir <DIR>     Directory for SQLite data (default: ./data or $TRELLIS_DATA_DIR)\n    \
         --demo               Use a separate demo database seeded with a sample workspace\n    \
         -h, --help           Show this help\n",
        env!("CARGO_PKG_VERSION")
    );
}

fn parse_options() -> Result<Options> {
    let mut port: u16 = std::env::var("TRELLIS_PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(17873);
    let mut data_dir = std::env::var("TRELLIS_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("data"));
    let mut demo = false;
    let mut manager_once = false;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--manager-once" => {
                manager_once = true;
                index += 1;
            }
            "--help" | "-h" => {
                print_help();
                std::process::exit(0);
            }
            "--demo" => {
                demo = true;
                index += 1;
            }
            "--port" => {
                index += 1;
                let Some(value) = args.get(index) else {
                    bail!("--port 需要一个端口号");
                };
                port = value
                    .parse()
                    .with_context(|| format!("无效端口号：{value}"))?;
                index += 1;
            }
            "--data-dir" => {
                index += 1;
                let Some(value) = args.get(index) else {
                    bail!("--data-dir 需要一个目录");
                };
                data_dir = PathBuf::from(value);
                index += 1;
            }
            other => bail!("未知参数：{other}。使用 --help 查看用法。"),
        }
    }
    Ok(Options {
        port,
        data_dir,
        demo,
        manager_once,
    })
}

#[tokio::main]
async fn main() {
    let result = run().await;
    diagnostics::finish(result.is_ok());
    if let Err(error) = result {
        eprintln!("hubd: {error:#}");
        std::process::exit(1);
    }
}

async fn run() -> Result<()> {
    let options = parse_options()?;
    let db_file = options.data_dir.join(if options.demo {
        "demo.db"
    } else {
        "trellis.db"
    });
    if options.manager_once {
        return manager_once(options, &db_file).await;
    }
    if !options.demo {
        diagnostics::start(&options.data_dir, "hub", options.port, env!("CARGO_PKG_VERSION"));
        diagnostics::event("opening_store");
    }
    let store = Arc::new(Store::open(&db_file, options.demo)?);
    if !options.demo {
        diagnostics::event("memory_scan");
        match store.scan_memory() {
            Ok(summary) if summary.new_docs > 0 => {
                println!("  memory   {}", summary.message);
            }
            Ok(_) => {}
            Err(error) => {
                diagnostics::event("memory_scan_skipped");
                eprintln!("memory scan skipped: {error}");
            }
        }
    }
    let endpoint = format!("http://127.0.0.1:{}/mcp", options.port);
    let server = ServerInfo {
        name: "Trellis Hub".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        port: options.port,
        endpoint: endpoint.clone(),
        demo: options.demo,
    };
    let ctx = AppCtx {
        store,
        server: server.clone(),
    };
    let app = api::router(ctx);
    diagnostics::event("binding_listener");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", options.port))
        .await
        .with_context(|| {
            format!(
                "无法监听 127.0.0.1:{}；端口可能已被占用，请用 --port 指定另一个端口",
                options.port
            )
        })?;

    println!("Trellis Hub {}", server.version);
    println!("  MCP      {endpoint}");
    println!("  API      http://127.0.0.1:{}/api/state", options.port);
    println!("  database {}", db_file.display());
    println!(
        "  mode     {}",
        if options.demo {
            "demo（示例工作区；使用独立 demo.db）"
        } else {
            "live"
        }
    );
    println!("  only listening on loopback 127.0.0.1\n");

    diagnostics::event("listening");
    let ctrl_c = async {
        if tokio::signal::ctrl_c().await.is_err() {
            // Failed registration is not a shutdown request (e.g. no console).
            diagnostics::event("shutdown_signal_unavailable");
            return std::future::pending::<()>().await;
        }
        diagnostics::event("shutdown_requested");
    };
    #[cfg(windows)]
    let shutdown = async move {
        let upgrade = diagnostics::UpgradeExit::listen();
        tokio::select! {
            _ = ctrl_c => {}
            _ = async {
                while !upgrade.requested() {
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
            } => diagnostics::event("upgrade_exit_requested"),
        }
    };
    #[cfg(not(windows))]
    let shutdown = ctrl_c;
    let server = axum::serve(listener, app).with_graceful_shutdown(shutdown);
    let mut pulse = tokio::time::interval(std::time::Duration::from_secs(15));
    pulse.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let serving = std::future::IntoFuture::into_future(server);
    tokio::pin!(serving);
    loop {
        tokio::select! {
            result = &mut serving => {
                result.context("hub server stopped unexpectedly")?;
                break;
            }
            _ = pulse.tick() => diagnostics::heartbeat(),
        }
    }
    Ok(())
}

/// A previous Hub can still own the port when the user upgrades Trellis.
/// Serve one request on inherited pipes, with no listener, migrations or scan.
async fn manager_once(options: Options, db: &std::path::Path) -> Result<()> {
    use axum::{extract::State, Json};
    use serde_json::{json, Value};
    use std::io::Read;
    let mut input: Value = serde_json::from_reader(std::io::stdin().lock().take(524288))?;
    let body = input.get_mut("body").map(Value::take).unwrap_or_default();
    let op = input["op"].as_str().unwrap_or("");
    let profile = matches!(
        op,
        "profiles" | "profile-save" | "profile-remove" | "profile-turn"
    );
    if !profile && !matches!(op, "probe" | "turn" | "change") {
        bail!("不支持的管理操作")
    }
    let write = matches!(op, "change" | "profile-save" | "profile-remove");
    let store = Arc::new(Store::manager_connection(db, options.demo, write)?);
    let ctx = AppCtx {
        store,
        server: ServerInfo {
            name: "Trellis Hub".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            port: options.port,
            endpoint: String::new(),
            demo: options.demo,
        },
    };
    let data = match op {
        "probe" => Ok(Json(json!({"version":1}))),
        "turn" => api::manager::turn(State(ctx), Ok(Json(serde_json::from_value(body)?))).await,
        "change" => manager_change::change(State(ctx), Json(body)).await,
        _ if profile => api::manager::profile_once(ctx, op.to_owned(), body).await,
        _ => unreachable!(),
    };
    let result = match data {
        Ok(Json(value)) => json!({"result":value}),
        Err((_, Json(error))) => json!({"error":error["error"]}),
    };
    serde_json::to_writer(std::io::stdout().lock(), &result)?;
    Ok(())
}
