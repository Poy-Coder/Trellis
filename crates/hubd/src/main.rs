mod api;
mod credentials;
mod db;
mod gateway;
mod local_models;
mod mcp;
mod review;
use trellis_local::model_endpoint;

use anyhow::{bail, Context, Result};
use hub_core::ServerInfo;
use std::path::PathBuf;
use std::sync::{Arc, RwLock, RwLockReadGuard};
use trellis_diagnostics as diagnostics;
use trellis_local::vault::Vault;

use db::Store;

#[derive(Clone)]
pub struct AppCtx {
    previews: Arc<review::Previews>,
    vault: Arc<RwLock<Vault>>,
    pub store: Arc<Store>,
    pub server: ServerInfo,
}
impl AppCtx {
    fn active(&self) -> Result<RwLockReadGuard<'_, Vault>> {
        self.vault
            .read()
            .map_err(|_| anyhow::anyhow!("无法读取当前资料库，请重启 Hub"))
    }
}

struct Options {
    port: u16,
    data_dir: PathBuf,
    demo: bool,
}

fn print_help() {
    println!(
        "Trellis Hub {}\n\n\
         USAGE:\n    hubd [OPTIONS]\n\n\
         OPTIONS:\n    \
         --port <PORT>        Listen on 127.0.0.1:<PORT> (default: 17873 or $TRELLIS_PORT)\n    \
         --data-dir <DIR>     Directory for SQLite data (default: ./data or $TRELLIS_DATA_DIR)\n    \
         --demo               Use a separate demo database\n    \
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

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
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
    trellis_local::storage::check_runtime()?;
    let db_file = options.data_dir.join(if options.demo {
        "demo.db"
    } else {
        "trellis.db"
    });
    anyhow::ensure!(options.port != 0, "请指定有效 Hub 端口");
    diagnostics::event("binding_listener");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", options.port))
        .await
        .with_context(|| {
            format!(
                "无法监听 127.0.0.1:{}；端口可能已被占用，请用 --port 指定另一个端口",
                options.port
            )
        })?;

    if !options.demo {
        diagnostics::start(
            &options.data_dir,
            "hub",
            options.port,
            env!("CARGO_PKG_VERSION"),
        );
        diagnostics::event("opening_store");
    }
    let store = Arc::new(Store::open(&db_file, options.demo)?);
    let endpoint = format!("http://127.0.0.1:{}/mcp", options.port);
    let server = ServerInfo {
        name: "Trellis Hub".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        port: options.port,
        endpoint: endpoint.clone(),
        demo: options.demo,
    };
    let vault_data = if options.demo {
        options.data_dir.join("demo-v2")
    } else {
        options.data_dir.clone()
    };
    let vault = trellis_local::vault::Vault::open(&vault_data)?;
    let ctx = AppCtx {
        previews: Default::default(),
        vault: Arc::new(RwLock::new(vault)),
        store,
        server: server.clone(),
    };
    let gate = Arc::new(gateway::Gate {
        host: listener.local_addr()?.to_string(),
        key: trellis_local::bridge::BootKey::publish(
            &options.data_dir,
            options.port,
            options.demo,
        )?,
    });
    let app = api::router(ctx).layer(axum::middleware::from_fn_with_state(gate, gateway::guard));

    println!("Trellis Hub {}", server.version);
    println!("  MCP      {endpoint}");
    println!("  API      http://127.0.0.1:{}/api/health", options.port);
    println!("  database {}", db_file.display());
    println!(
        "  mode     {}",
        if options.demo {
            "demo（演示模式；使用独立 demo.db）"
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
    let server = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown);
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
