use crate::mcp;
use crate::AppCtx;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use futures_core::Stream;
use hub_core::{
    AgentSetup, AppState, AssistantChatRequest, AssistantChatResponse, Branch, ChatMessage,
    CreateTaskRequest, Health, MemoryDoc, ModelConfig, ModelSettings, MoveTaskRequest, Profile,
    ProfileGenerateRequest, Project, ResolveInboxRequest, Task, TaskDependency, UpdateTaskRequest,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::convert::Infallible;
use std::pin::Pin;
use std::task::{Context as TaskContext, Poll};
use tokio::sync::mpsc;

#[path = "manager.rs"]
pub(crate) mod manager;

type ApiError = (StatusCode, Json<Value>);
type ApiResult<T> = Result<Json<T>, ApiError>;

fn api_error(error: impl ToString) -> ApiError {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": error.to_string() })),
    )
}

pub fn router(ctx: AppCtx) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/state", get(get_state))
        .route("/api/capability-orders", post(capability_order))
        .route("/api/tasks", post(create_task))
        .route("/api/tasks/{id}", post(update_task).delete(delete_task))
        .route("/api/branches", post(create_branch))
        .route("/api/projects", post(create_project))
        .route(
            "/api/projects/{id}",
            post(update_project).delete(delete_project),
        )
        .route(
            "/api/branches/{id}",
            post(update_branch).delete(delete_branch),
        )
        .route("/api/branches/{id}/move", post(move_branch))
        .route("/api/tasks/{id}/move", post(move_task))
        .route("/api/tasks/{id}/release", post(release_task_driver))
        .route("/api/tasks/{id}/dependencies", post(add_task_dependency))
        .route(
            "/api/tasks/{id}/dependencies/{depends_on}",
            delete(remove_task_dependency),
        )
        .route("/api/inbox/{id}/resolve", post(resolve_inbox))
        .route("/api/agents/{id}/setup", get(agent_setup))
        .route("/api/memory/scan", post(scan_memory))
        .route("/api/memory/export", post(export_memory))
        .route("/api/memory/import", post(import_memory))
        .route("/api/memory/docs/{id}/history", get(memory_doc_history))
        .route("/api/memory/restore", post(restore_memory_workspace))
        .route(
            "/api/manager/turn",
            get(manager::version)
                .post(manager::turn)
                .layer(axum::extract::DefaultBodyLimit::max(512 * 1024)),
        )
        .route("/api/manager/change", post(crate::manager_change::change))
        .route("/api/assistant/chat", post(assistant_chat))
        .route("/api/assistant/chat/stream", post(assistant_chat_stream))
        .route(
            "/api/assistant/history",
            get(assistant_history).delete(clear_assistant_history),
        )
        .route("/api/profile/generate", post(generate_profile))
        .route(
            "/api/model/settings",
            get(get_model_settings).post(save_model_settings),
        )
        .route("/api/model/settings/key", delete(clear_model_key))
        .route("/mcp", post(mcp::mcp_post).get(mcp::mcp_get))
        .with_state(ctx)
}

async fn health(State(ctx): State<AppCtx>) -> Json<Health> {
    Json(Health {
        ok: true,
        name: ctx.server.name.clone(),
        version: ctx.server.version.clone(),
        demo: ctx.server.demo,
    })
}

#[derive(Deserialize)]
struct StateOptions {
    #[serde(default)]
    capability_orders: bool,
}
#[derive(serde::Serialize)]
struct StateResponse {
    #[serde(flatten)]
    state: AppState,
    #[serde(skip_serializing_if = "Option::is_none")]
    capability_orders: Option<Vec<crate::db::capability_orders::Order>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    work_orders: Option<Vec<crate::db::capability_orders::Order>>,
}
async fn get_state(
    State(ctx): State<AppCtx>,
    axum::extract::Query(options): axum::extract::Query<StateOptions>,
) -> ApiResult<StateResponse> {
    let state = ctx.store.get_state(&ctx.server).map_err(api_error)?;
    let capability_orders = options
        .capability_orders
        .then(|| ctx.store.desk_orders())
        .transpose()
        .map_err(api_error)?;
    let (work_orders, capability_orders) = capability_orders
        .map(|orders| orders.into_iter().partition(|o| o.is_job()))
        .unzip();
    Ok(Json(StateResponse {
        state,
        capability_orders,
        work_orders,
    }))
}

async fn capability_order(
    State(ctx): State<AppCtx>,
    Json(request): Json<crate::db::capability_orders::Request>,
) -> ApiResult<Value> {
    ctx.store.desk_order(request).map(Json).map_err(api_error)
}

async fn create_task(
    State(ctx): State<AppCtx>,
    Json(request): Json<CreateTaskRequest>,
) -> ApiResult<Task> {
    let task = ctx.store.create_task(&request).map_err(api_error)?;
    Ok(Json(task))
}

#[derive(Deserialize)]
struct CreateBranchRequest {
    project_id: Option<String>,
    name: String,
    #[serde(default)]
    description: String,
}

async fn create_branch(
    State(ctx): State<AppCtx>,
    Json(request): Json<CreateBranchRequest>,
) -> ApiResult<Branch> {
    let branch = ctx
        .store
        .create_branch(
            request.project_id.as_deref(),
            &request.name,
            &request.description,
        )
        .map_err(api_error)?;
    Ok(Json(branch))
}

async fn update_task(
    State(ctx): State<AppCtx>,
    Path(task_id): Path<String>,
    Json(request): Json<UpdateTaskRequest>,
) -> ApiResult<Task> {
    let task = ctx
        .store
        .update_task(&task_id, &request)
        .map_err(api_error)?;
    Ok(Json(task))
}

#[derive(Deserialize)]
struct CreateProjectRequest {
    name: String,
    #[serde(default)]
    description: String,
}

async fn create_project(
    State(ctx): State<AppCtx>,
    Json(request): Json<CreateProjectRequest>,
) -> ApiResult<Project> {
    let project = ctx
        .store
        .create_project(&request.name, &request.description)
        .map_err(api_error)?;
    Ok(Json(project))
}

#[derive(Deserialize)]
struct UpdateProjectRequest {
    name: String,
    #[serde(default)]
    description: String,
}

async fn update_project(
    State(ctx): State<AppCtx>,
    Path(project_id): Path<String>,
    Json(request): Json<UpdateProjectRequest>,
) -> ApiResult<Project> {
    let project = ctx
        .store
        .update_project(&project_id, &request.name, &request.description)
        .map_err(api_error)?;
    Ok(Json(project))
}

async fn delete_project(
    State(ctx): State<AppCtx>,
    Path(project_id): Path<String>,
) -> ApiResult<Project> {
    let project = ctx.store.delete_project(&project_id).map_err(api_error)?;
    Ok(Json(project))
}

async fn delete_task(State(ctx): State<AppCtx>, Path(task_id): Path<String>) -> ApiResult<Task> {
    let task = ctx.store.delete_task(&task_id).map_err(api_error)?;
    Ok(Json(task))
}

#[derive(Deserialize)]
struct DependencyRequest {
    depends_on_task_id: String,
}

async fn add_task_dependency(
    State(ctx): State<AppCtx>,
    Path(task_id): Path<String>,
    Json(request): Json<DependencyRequest>,
) -> ApiResult<TaskDependency> {
    let dependency = ctx
        .store
        .add_task_dependency(&task_id, &request.depends_on_task_id)
        .map_err(api_error)?;
    Ok(Json(dependency))
}

async fn remove_task_dependency(
    State(ctx): State<AppCtx>,
    Path((task_id, depends_on_task_id)): Path<(String, String)>,
) -> ApiResult<Value> {
    let removed = ctx
        .store
        .remove_task_dependency(&task_id, &depends_on_task_id)
        .map_err(api_error)?;
    Ok(Json(json!({ "ok": true, "removed": removed })))
}

#[derive(Deserialize)]
struct UpdateBranchRequest {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    color: Option<String>,
}

async fn update_branch(
    State(ctx): State<AppCtx>,
    Path(branch_id): Path<String>,
    Json(request): Json<UpdateBranchRequest>,
) -> ApiResult<Branch> {
    let branch = ctx
        .store
        .update_branch(
            &branch_id,
            &request.name,
            &request.description,
            request.color.as_deref(),
        )
        .map_err(api_error)?;
    Ok(Json(branch))
}

async fn delete_branch(
    State(ctx): State<AppCtx>,
    Path(branch_id): Path<String>,
) -> ApiResult<Branch> {
    let branch = ctx.store.delete_branch(&branch_id).map_err(api_error)?;
    Ok(Json(branch))
}

#[derive(Deserialize)]
struct MoveBranchRequest {
    direction: String,
}

async fn move_branch(
    State(ctx): State<AppCtx>,
    Path(branch_id): Path<String>,
    Json(request): Json<MoveBranchRequest>,
) -> ApiResult<Branch> {
    let branch = ctx
        .store
        .move_branch(&branch_id, &request.direction)
        .map_err(api_error)?;
    Ok(Json(branch))
}

async fn move_task(
    State(ctx): State<AppCtx>,
    Path(task_id): Path<String>,
    Json(request): Json<MoveTaskRequest>,
) -> ApiResult<Task> {
    let task = ctx
        .store
        .move_task(&task_id, request.status)
        .map_err(api_error)?;
    Ok(Json(task))
}

async fn release_task_driver(
    State(ctx): State<AppCtx>,
    Path(task_id): Path<String>,
) -> ApiResult<Task> {
    let task = ctx.store.release_task_driver(&task_id).map_err(api_error)?;
    Ok(Json(task))
}

async fn resolve_inbox(
    State(ctx): State<AppCtx>,
    Path(inbox_id): Path<String>,
    Json(request): Json<ResolveInboxRequest>,
) -> ApiResult<hub_core::InboxItem> {
    let item = ctx
        .store
        .resolve_inbox(&inbox_id, request.accepted, request.project_id.as_deref())
        .map_err(api_error)?;
    Ok(Json(item))
}

async fn agent_setup(
    State(ctx): State<AppCtx>,
    Path(agent_id): Path<String>,
) -> ApiResult<AgentSetup> {
    let setup = ctx
        .store
        .agent_setup(&agent_id, &ctx.server.endpoint)
        .map_err(api_error)?;
    Ok(Json(setup))
}

async fn scan_memory(State(ctx): State<AppCtx>) -> ApiResult<Value> {
    if ctx.server.demo {
        return Err(api_error("演示模式不采集真实记忆；请使用正式模式启动 hubd"));
    }
    let summary = ctx.store.scan_memory().map_err(api_error)?;
    Ok(Json(json!({
        "ok": true,
        "new_docs": summary.new_docs,
        "workspaces": summary.workspaces,
        "message": summary.message,
    })))
}

async fn export_memory(State(ctx): State<AppCtx>) -> ApiResult<Value> {
    let state = ctx.store.get_state(&ctx.server).map_err(api_error)?;
    let pack = crate::memory::pack_from_docs(&state.memory_docs);
    let export_dir = ctx.store.data_dir().join("exports");
    std::fs::create_dir_all(&export_dir)
        .map_err(|error| api_error(format!("创建导出目录失败：{error}")))?;
    let filename = format!(
        "memory-pack-{}.json",
        chrono::Utc::now().format("%Y%m%d-%H%M%S")
    );
    let path = export_dir.join(filename);
    let body = serde_json::to_string_pretty(&pack).map_err(api_error)?;
    std::fs::write(&path, body).map_err(|error| api_error(format!("写入记忆包失败：{error}")))?;
    let count = pack.documents.len();
    Ok(Json(json!({
        "ok": true,
        "documents": count,
        "path": path.to_string_lossy(),
        "message": format!("已导出 {count} 条记忆到 {}", path.display()),
    })))
}

#[derive(Deserialize)]
struct ImportMemoryRequest {
    path: String,
}

async fn import_memory(
    State(ctx): State<AppCtx>,
    Json(request): Json<ImportMemoryRequest>,
) -> ApiResult<Value> {
    if request.path.trim().is_empty() {
        return Err(api_error("请提供记忆包文件路径"));
    }
    let summary = ctx
        .store
        .import_memory_pack(std::path::Path::new(&request.path))
        .map_err(api_error)?;
    Ok(Json(json!({
        "ok": true,
        "documents": summary.documents,
        "new_docs": summary.new_docs,
        "message": summary.message,
    })))
}

async fn memory_doc_history(
    State(ctx): State<AppCtx>,
    Path(doc_id): Path<String>,
) -> ApiResult<Vec<MemoryDoc>> {
    let history = ctx.store.memory_doc_history(&doc_id).map_err(api_error)?;
    Ok(Json(history))
}

#[derive(Deserialize)]
struct RestoreWorkspaceRequest {
    source_workspace: String,
    target_dir: String,
}

async fn restore_memory_workspace(
    State(ctx): State<AppCtx>,
    Json(request): Json<RestoreWorkspaceRequest>,
) -> ApiResult<Value> {
    if request.source_workspace.trim().is_empty() || request.target_dir.trim().is_empty() {
        return Err(api_error("请提供 source_workspace 与 target_dir"));
    }
    let memory_docs = ctx
        .store
        .get_state(&ctx.server)
        .map_err(api_error)?
        .memory_docs;
    let summary = crate::memory::restore_workspace(
        &memory_docs,
        request.source_workspace.trim(),
        std::path::Path::new(request.target_dir.trim()),
    )
    .map_err(api_error)?;
    Ok(Json(json!({
        "ok": true,
        "written": summary.written,
        "backed_up": summary.backed_up,
        "unchanged": summary.unchanged,
        "skipped": summary.skipped,
        "files": summary.files,
        "target_dir": summary.target,
        "message": format!(
            "已写入 {} 个文件，备份 {} 个冲突文件，{} 个文件保持不变",
            summary.written, summary.backed_up, summary.unchanged
        ),
    })))
}

async fn assistant_chat(
    State(ctx): State<AppCtx>,
    Json(request): Json<AssistantChatRequest>,
) -> ApiResult<AssistantChatResponse> {
    let last_user_message = request
        .messages
        .iter()
        .rev()
        .find(|message| message.role == "user")
        .map(|message| message.content.clone());
    let scope_project_id = request
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|project_id| !project_id.is_empty())
        .map(str::to_string);
    let config = resolve_model_config(&ctx, request.config);
    let request = AssistantChatRequest {
        config,
        messages: request.messages,
        enable_tools: request.enable_tools,
        allow_writes: request.allow_writes,
        project_id: scope_project_id.clone(),
    };
    // 传完整 state，不做 scope_to_project 裁剪；project_id 仅用于默认归属与系统提示。
    let state = ctx.store.get_state(&ctx.server).map_err(api_error)?;
    let store = ctx.store.clone();
    let response = tokio::task::spawn_blocking(move || {
        crate::model::chat(&request, &state, Some(store.as_ref()))
    })
    .await
    .map_err(|error| api_error(format!("模型调用任务异常：{error}")))?
    .map_err(api_error)?;
    if let Some(user_message) = last_user_message {
        if !user_message.trim().is_empty() {
            if let Err(error) = ctx
                .store
                .append_assistant_exchange(&user_message, &response.reply)
            {
                eprintln!("assistant history was not saved: {error}");
            }
        }
    }
    Ok(Json(response))
}

// -------------------------------------------------------------------------
// 助手流式对话：POST /api/assistant/chat/stream（SSE）
// -------------------------------------------------------------------------

/// 把 model 层的 [`crate::model::StreamEvent`] 映射为单行 JSON 的 SSE 事件。
fn stream_event_to_sse(event: crate::model::StreamEvent) -> Event {
    use crate::model::StreamEvent;
    match event {
        StreamEvent::Delta(content) => Event::default()
            .event("delta")
            .data(json!({ "content": content }).to_string()),
        StreamEvent::Reset => Event::default().event("reset").data("{}"),
        StreamEvent::Tool {
            name,
            status,
            ok,
            summary,
        } => {
            let mut payload = json!({ "name": name, "status": status, "summary": summary });
            if let Some(ok) = ok {
                payload["ok"] = json!(ok);
            }
            Event::default().event("tool").data(payload.to_string())
        }
        StreamEvent::Done { reply, model } => Event::default()
            .event("done")
            .data(json!({ "reply": reply, "model": model }).to_string()),
        StreamEvent::Error(error) => Event::default()
            .event("error")
            .data(json!({ "error": error }).to_string()),
    }
}

/// 把 tokio mpsc 接收端适配为 axum `Sse` 需要的 `Stream`。
struct AssistantSseStream {
    rx: mpsc::UnboundedReceiver<crate::model::StreamEvent>,
}

impl Stream for AssistantSseStream {
    type Item = Result<Event, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Option<Self::Item>> {
        match self.rx.poll_recv(cx) {
            Poll::Ready(Some(event)) => Poll::Ready(Some(Ok(stream_event_to_sse(event)))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

/// 准备阶段失败时仍以 SSE `error` 事件结束（HTTP 200）。
fn sse_error_response(error: String) -> Response {
    let (tx, rx) = mpsc::unbounded_channel::<crate::model::StreamEvent>();
    let _ = tx.send(crate::model::StreamEvent::Error(error));
    drop(tx);
    Sse::new(AssistantSseStream { rx })
        .keep_alive(KeepAlive::default())
        .into_response()
}

async fn assistant_chat_stream(
    State(ctx): State<AppCtx>,
    payload: Result<Json<AssistantChatRequest>, JsonRejection>,
) -> Response {
    // 请求体无法反序列化时返回 400 JSON（UI 能处理非 2xx 的 JSON error）；
    // 其余校验失败（缺 base_url/model、空消息等）在流内以 error 事件结束。
    let Json(request) = match payload {
        Ok(payload) => payload,
        Err(rejection) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error": format!("请求体格式错误：{}", rejection.body_text())
                })),
            )
                .into_response();
        }
    };
    let last_user_message = request
        .messages
        .iter()
        .rev()
        .find(|message| message.role == "user")
        .map(|message| message.content.clone());
    let scope_project_id = request
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|project_id| !project_id.is_empty())
        .map(str::to_string);
    let config = resolve_model_config(&ctx, request.config);
    let request = AssistantChatRequest {
        config,
        messages: request.messages,
        enable_tools: request.enable_tools,
        allow_writes: request.allow_writes,
        project_id: scope_project_id,
    };
    // 传完整 state（不裁剪工作区）；project_id 只作默认归属与提示。
    let state = match ctx.store.get_state(&ctx.server) {
        Ok(state) => state,
        Err(error) => return sse_error_response(format!("读取 Hub 状态失败：{error}")),
    };

    let (tx, rx) = mpsc::unbounded_channel::<crate::model::StreamEvent>();
    // `tx_after` 用于在 chat_stream 返回 Err 时补发 error 事件；两条 sender 都在任务结束时释放。
    let tx_after = tx.clone();
    let store = ctx.store.clone();
    let store_for_persist = ctx.store.clone();
    tokio::task::spawn_blocking(move || {
        let mut emit = |event: crate::model::StreamEvent| -> bool {
            // 仅在正常 done 时持久化本轮 user+assistant，且在事件发出前写入，保证 UI 刷新历史可见。
            if let crate::model::StreamEvent::Done { reply, .. } = &event {
                if let Some(user_message) = last_user_message.as_deref() {
                    if !user_message.trim().is_empty() {
                        if let Err(error) =
                            store_for_persist.append_assistant_exchange(user_message, reply)
                        {
                            eprintln!("assistant history was not saved: {error}");
                        }
                    }
                }
            }
            tx.send(event).is_ok()
        };
        if let Err(error) =
            crate::model::chat_stream_controlled(&request, &state, Some(store.as_ref()), &mut emit)
        {
            // 客户端断开时 channel 已关闭，这里 send 失败会被忽略；流随之结束。
            let _ = tx_after.send(crate::model::StreamEvent::Error(format!("{error:#}")));
        }
        // emit 与 tx_after 在此释放 → 通道关闭 → SSE 流结束。
    });

    Sse::new(AssistantSseStream { rx })
        .keep_alive(KeepAlive::default())
        .into_response()
}

async fn assistant_history(State(ctx): State<AppCtx>) -> ApiResult<Vec<ChatMessage>> {
    let messages = ctx.store.assistant_history(200).map_err(api_error)?;
    Ok(Json(messages))
}

async fn clear_assistant_history(State(ctx): State<AppCtx>) -> ApiResult<Value> {
    ctx.store.clear_assistant_history().map_err(api_error)?;
    Ok(Json(json!({ "ok": true })))
}

async fn generate_profile(
    State(ctx): State<AppCtx>,
    Json(request): Json<ProfileGenerateRequest>,
) -> ApiResult<Profile> {
    let memory_docs = ctx
        .store
        .get_state(&ctx.server)
        .map_err(api_error)?
        .memory_docs;
    let config = resolve_model_config(&ctx, request.config);
    let instructions = request.instructions;
    let draft = tokio::task::spawn_blocking(move || {
        crate::model::generate_profile(&config, &memory_docs, instructions.as_deref())
    })
    .await
    .map_err(|error| api_error(format!("画像生成任务异常：{error}")))?
    .map_err(api_error)?;
    let profile = ctx
        .store
        .save_profile(
            draft.summary,
            draft.sections,
            draft.model,
            draft.source_count,
            draft.tags,
        )
        .map_err(api_error)?;
    Ok(Json(profile))
}

fn resolve_model_config(ctx: &AppCtx, mut config: ModelConfig) -> ModelConfig {
    if config.base_url.trim().is_empty() || config.model.trim().is_empty() {
        if let Ok(saved) = ctx.store.model_settings() {
            if config.base_url.trim().is_empty() {
                config.base_url = saved.base_url;
            }
            if config.model.trim().is_empty() {
                config.model = saved.model;
            }
            if config.protocol.trim().is_empty() {
                config.protocol = saved.protocol;
            }
        }
    }
    if config.api_key.trim().is_empty() {
        match crate::credentials::load_api_key() {
            Ok(Some(key)) => config.api_key = key,
            Ok(None) => {}
            Err(error) => eprintln!("model credential lookup skipped: {error}"),
        }
    }
    config
}

async fn get_model_settings(State(ctx): State<AppCtx>) -> ApiResult<ModelSettings> {
    let mut settings = ctx.store.model_settings().map_err(api_error)?;
    settings.has_key = crate::credentials::has_api_key();
    Ok(Json(settings))
}

async fn save_model_settings(
    State(ctx): State<AppCtx>,
    Json(config): Json<ModelConfig>,
) -> ApiResult<ModelSettings> {
    if config.base_url.trim().is_empty() {
        return Err(api_error("请填写模型 Base URL"));
    }
    if config.model.trim().is_empty() {
        return Err(api_error("请填写模型名称"));
    }
    if !config.api_key.trim().is_empty() {
        crate::credentials::save_api_key(&config.api_key).map_err(api_error)?;
    }
    let protocol = if config.protocol.trim().is_empty() {
        "openai"
    } else {
        config.protocol.trim()
    };
    ctx.store
        .save_model_settings(protocol, config.base_url.trim(), config.model.trim())
        .map_err(api_error)?;
    let mut settings = ctx.store.model_settings().map_err(api_error)?;
    settings.has_key = crate::credentials::has_api_key();
    Ok(Json(settings))
}

async fn clear_model_key(State(ctx): State<AppCtx>) -> ApiResult<ModelSettings> {
    crate::credentials::delete_api_key().map_err(api_error)?;
    let mut settings = ctx.store.model_settings().map_err(api_error)?;
    settings.has_key = false;
    Ok(Json(settings))
}
