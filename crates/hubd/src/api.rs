use crate::{mcp, AppCtx};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use hub_core::Health;
use serde_json::{json, Value};

pub const REMOTE_SYNC: &str = "/api/remote/sync";
pub(crate) type ApiResult<T> = Result<Json<T>, (StatusCode, Json<Value>)>;
pub(crate) fn api_error(msg: impl std::fmt::Display) -> (StatusCode, Json<Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"error":msg.to_string()})),
    )
}
pub fn router(ctx: AppCtx) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/agents", get(agents))
        .route("/api/agents/register", post(register))
        .route("/api/agents/{id}/setup", post(agent_setup))
        .route("/api/manager/profiles", get(profiles).post(configure))
        .route("/api/models/local", get(local_models))
        .route("/api/vault/switch", post(switch_vault))
        .route("/api/reviews/preview", post(crate::review::preview))
        .route("/api/reviews/generate", post(crate::review::generate))
        .route(REMOTE_SYNC, post(remote_sync))
        .route(mcp::PATH, mcp::endpoint())
        .route(mcp::PATH_SLASH, mcp::endpoint())
        .with_state(ctx)
}
async fn switch_vault(
    State(ctx): State<AppCtx>,
    Json(plan): Json<trellis_local::vault::SwitchPlan>,
) -> ApiResult<Value> {
    if ctx.server.demo {
        return Err(api_error("演示模式不能切换资料库"));
    }
    tokio::task::spawn_blocking(move || -> anyhow::Result<Value> {
        // Requests already using a library finish on that library. A new
        // library must never receive an in-flight reply or an old preview.
        let mut active = ctx
            .vault
            .try_write()
            .map_err(|_| anyhow::anyhow!("资料库正在使用，请稍后重试"))?;
        let next = active.switch(&plan)?;
        ctx.previews.clear();
        *active = next;
        Ok(json!({"switched":true,"root":active.root}))
    })
    .await
    .map_err(api_error)?
    .map(Json)
    .map_err(api_error)
}
async fn remote_sync(
    State(ctx): State<AppCtx>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let Some(agent) =
        mcp::bearer_token(&headers).and_then(|token| ctx.store.authenticate(token).ok())
    else {
        return mcp::unauthorized();
    };
    let Ok(batch) = serde_json::from_slice::<trellis_local::vault::Batch>(&body) else {
        return api_error("上报字段不符合会话、记忆、产物和能力清单格式").into_response();
    };
    let device = format!("remote-{}", agent.id);
    match tokio::task::spawn_blocking(move || ctx.active()?.remote(&agent.id, batch)).await {
        Ok(Ok(())) => Json(json!({"device":device,"ok":true})).into_response(),
        Ok(Err(_)) => api_error("上报内容或设备目录无效，未确认写入").into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
async fn agents(State(ctx): State<AppCtx>) -> ApiResult<Value> {
    Ok(Json(
        json!({"agents":ctx.store.agents().map_err(api_error)?}),
    ))
}
async fn register(State(ctx): State<AppCtx>, Json(body): Json<Value>) -> ApiResult<Value> {
    ctx.store
        .register_agent(body["name"].as_str().unwrap_or_default())
        .map(Json)
        .map_err(api_error)
}
async fn local_models(State(ctx): State<AppCtx>) -> ApiResult<Value> {
    if ctx.server.demo {
        return Err(api_error("演示模式不读取本机模型"));
    }
    let views = tokio::task::spawn_blocking(|| {
        crate::local_models::list()
            .into_iter()
            .map(|c| c.view)
            .collect::<Vec<_>>()
    })
    .await
    .map_err(api_error)?;
    Ok(Json(json!({"models":views})))
}
async fn health(State(ctx): State<AppCtx>) -> Json<Health> {
    Json(Health {
        ok: true,
        name: ctx.server.name.clone(),
        version: ctx.server.version.clone(),
        demo: ctx.server.demo,
    })
}
async fn agent_setup(
    State(ctx): State<AppCtx>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> ApiResult<Value> {
    let action = body["action"].as_str().unwrap_or("");
    if action == "revoke" {
        return ctx.store.revoke_agent(&id).map(Json).map_err(api_error);
    }
    if !matches!(action, "issue" | "rotate") {
        return Err(api_error("请指定接入操作"));
    }
    let setup = ctx
        .store
        .issue_setup(&id, &ctx.server.endpoint, action == "rotate")
        .map_err(api_error)?;
    Ok(Json(match setup {
        Some(v) => json!(v),
        None => json!({"requires_rotation":true}),
    }))
}
async fn execute(ctx: AppCtx, op: &'static str, body: Value) -> ApiResult<Value> {
    if ctx.server.demo {
        return Err(api_error("演示模式不调用模型"));
    }
    tokio::task::spawn_blocking(move || ctx.store.profile_request(op, body))
        .await
        .map_err(|_| api_error("模型配置操作异常"))?
        .map(Json)
        .map_err(api_error)
}
async fn profiles(State(ctx): State<AppCtx>) -> ApiResult<Value> {
    execute(ctx, "profiles", Value::Null).await
}
async fn configure(State(ctx): State<AppCtx>, Json(mut input): Json<Value>) -> ApiResult<Value> {
    let op = match input["op"].as_str() {
        Some("profile-save") => "profile-save",
        Some("profile-trust") => "profile-trust",
        Some("profile-remove") => "profile-remove",
        _ => return Err(api_error("未知配置操作")),
    };
    execute(ctx, op, input["body"].take()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;
    use std::{path::Path, sync::Arc};

    #[tokio::test]
    async fn switching_uses_one_library_for_every_hub_request() -> anyhow::Result<()> {
        use trellis_local::vault::{Batch, Session, Vault};
        let tmp = tempfile::tempdir()?;
        let first = Vault::open(&tmp.path().join("first"))?;
        let second = Vault::open(&tmp.path().join("second"))?;
        let original = first.read_note("me.md")?;
        second.save_note("me.md", &second.read_note("me.md")?, "另一套工作偏好")?;
        first.record(Batch {
            sessions: vec![Session {
                agent: "codex".into(),
                session_id: "s".into(),
                title: "first".into(),
                ..Default::default()
            }],
            ..Default::default()
        })?;
        let mut ctx = AppCtx {
            previews: Default::default(),
            vault: Arc::new(std::sync::RwLock::new(first.clone())),
            store: Arc::new(Store::open(Path::new(":memory:"), false)?),
            server: hub_core::ServerInfo {
                name: "Trellis Hub".into(),
                version: "test".into(),
                port: 1,
                endpoint: "http://127.0.0.1:1/mcp".into(),
                demo: true,
            },
        };
        let plan = first.plan_switch(&second.root)?;
        assert!(switch_vault(State(ctx.clone()), Json(plan.clone()))
            .await
            .is_err());
        ctx.server.demo = false;
        let held = ctx.active()?;
        assert!(switch_vault(State(ctx.clone()), Json(plan.clone()))
            .await
            .is_err());
        drop(held);
        let other_client = ctx.clone();
        let reply = switch_vault(State(ctx), Json(plan)).await.unwrap();
        assert_eq!(reply.0["switched"], true);
        let current = other_client.active()?;
        assert_eq!(
            current.tool("codex", "get_briefing", &json!({}))?["me"],
            "另一套工作偏好"
        );
        assert!(current.search_history(&json!({}))?.is_empty());
        assert_eq!(current.device, first.device);
        assert_eq!(first.read_note("me.md")?, original);
        assert_eq!(Vault::open(&first.data)?.root, second.root);
        Ok(())
    }

    #[tokio::test]
    async fn sync_requires_current_per_client_token_and_isolates_device_slots() -> anyhow::Result<()>
    {
        let tmp = tempfile::tempdir()?;
        let ctx = AppCtx {
            previews: Default::default(),
            vault: Arc::new(std::sync::RwLock::new(trellis_local::vault::Vault::open(
                tmp.path(),
            )?)),
            store: Arc::new(Store::open(Path::new(":memory:"), false)?),
            server: hub_core::ServerInfo {
                name: "Trellis Hub".into(),
                version: "test".into(),
                port: 1,
                endpoint: "http://127.0.0.1:1/mcp".into(),
                demo: false,
            },
        };
        let issue = |id: &str, rotate: bool| -> anyhow::Result<HeaderMap> {
            let setup = ctx
                .store
                .issue_setup(id, &ctx.server.endpoint, rotate)?
                .unwrap();
            let value: Value = serde_json::from_str(&setup.snippet)?;
            let mut headers = HeaderMap::new();
            headers.insert(
                "authorization",
                value["mcpServers"]["trellis"]["headers"]["Authorization"]
                    .as_str()
                    .unwrap()
                    .parse()?,
            );
            Ok(headers)
        };
        let status = async |h| {
            remote_sync(State(ctx.clone()), h, axum::body::Bytes::from_static(b"{}"))
                .await
                .status()
        };
        assert_eq!(status(HeaderMap::new()).await, StatusCode::UNAUTHORIZED);
        let first = issue("claude-code", false)?;
        let second = issue("gemini-cli", false)?;
        assert!(ctx
            .store
            .issue_setup("claude-code", &ctx.server.endpoint, false)?
            .is_none());
        assert_eq!(status(first.clone()).await, StatusCode::OK);
        let rotated = issue("claude-code", true)?;
        assert_eq!(status(first).await, StatusCode::UNAUTHORIZED);
        assert_eq!(status(rotated.clone()).await, StatusCode::OK);
        ctx.store.revoke_agent("claude-code")?;
        assert_eq!(status(rotated).await, StatusCode::UNAUTHORIZED);
        assert_eq!(status(second).await, StatusCode::OK);
        assert!(ctx
            .store
            .issue_setup("doubao", &ctx.server.endpoint, false)
            .is_err());
        Ok(())
    }
}
