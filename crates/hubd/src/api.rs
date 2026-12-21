use crate::mcp;
use crate::AppCtx;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use hub_core::{
    AppState, Branch, ChatMessage, CreateTaskRequest, Health, MemoryDoc, MoveTaskRequest, Project,
    ResolveInboxRequest, Task, TaskDependency, UpdateTaskRequest,
};
use serde::Deserialize;
use serde_json::{json, Value};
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
        .route(
            "/api/experience",
            post(experience).layer(axum::extract::DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/discovery",
            post(discovery).layer(axum::extract::DefaultBodyLimit::max(128 * 1024)),
        )
        .route("/api/capability-orders", post(capability_order))
        .route(
            "/api/work-methods",
            post(work_methods).layer(axum::extract::DefaultBodyLimit::max(8 * 1024)),
        )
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
        .route("/api/agents/register", post(register_agent))
        .route("/api/agents/{id}/setup", post(agent_setup))
        .route("/api/tasks/{id}/access", post(task_access))
        .route("/api/memory/scan", post(scan_memory))
        .route("/api/memory/policy", post(memory_policy))
        .route("/api/memory/export", post(export_memory))
        .route("/api/memory/import", post(import_memory))
        .route("/api/memory/docs/{id}/history", get(memory_doc_history))
        .route("/api/memory/restore", post(restore_memory_workspace))
        .route(
            "/api/manager/turn",
            post(manager::turn).layer(axum::extract::DefaultBodyLimit::max(512 * 1024)),
        )
        .route(
            "/api/manager/profiles",
            get(manager::list)
                .post(manager::configure)
                .layer(axum::extract::DefaultBodyLimit::max(16 * 1024)),
        )
        .route(
            "/api/manager/project",
            post(project_model).layer(axum::extract::DefaultBodyLimit::max(16 * 1024)),
        )
        .route("/api/manager/change", post(crate::manager_change::change))
        .route(
            "/api/assistant/history",
            get(assistant_history).delete(clear_assistant_history),
        )
        .route(mcp::PATH, mcp::endpoint())
        .route(mcp::PATH_SLASH, mcp::endpoint())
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
    #[serde(default)]
    experience: bool,
    #[serde(default)]
    project_roots: bool,
}
#[derive(serde::Serialize)]
struct StateResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    recognition: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    experience: Option<Value>,
    #[serde(flatten)]
    state: AppState,
    session_activity: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    capability_orders: Option<Vec<crate::db::capability_orders::Order>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    work_orders: Option<Vec<crate::db::capability_orders::Order>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    myagents_workspaces: Option<Vec<Value>>,
}
async fn get_state(
    State(ctx): State<AppCtx>,
    axum::Extension(desktop): axum::Extension<crate::gateway::DesktopRequest>,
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
        recognition: ctx.store.recognition_scope().ok().flatten(),
        experience: options
            .experience
            .then(|| ctx.store.desk_experience())
            .transpose()
            .map_err(api_error)?,
        myagents_workspaces: options
            .project_roots
            .then(|| ctx.store.desk_project_roots(desktop, &state.memory_docs))
            .transpose()
            .map_err(api_error)?,
        state,
        session_activity: ctx.store.session_activity().map_err(api_error)?,
        capability_orders,
        work_orders,
    }))
}

async fn project_model(
    State(ctx): State<AppCtx>,
    axum::Extension(desktop): axum::Extension<crate::gateway::DesktopRequest>,
    Json(input): Json<Value>,
) -> ApiResult<Value> {
    ctx.store
        .project_model(desktop, &input)
        .map(Json)
        .map_err(api_error)
}

async fn experience(
    State(ctx): State<AppCtx>,
    axum::Extension(desktop): axum::Extension<crate::gateway::DesktopRequest>,
    Json(request): Json<Value>,
) -> ApiResult<Value> {
    ctx.store
        .manage_experience(desktop, &request)
        .map(Json)
        .map_err(api_error)
}

async fn discovery(
    State(ctx): State<AppCtx>,
    axum::Extension(desktop): axum::Extension<crate::gateway::DesktopRequest>,
    Json(request): Json<Value>,
) -> ApiResult<Value> {
    ctx.store
        .manage_discovery(desktop, &request)
        .map(Json)
        .map_err(api_error)
}

async fn work_methods(
    State(ctx): State<AppCtx>,
    axum::Extension(desktop): axum::Extension<crate::gateway::DesktopRequest>,
    Json(request): Json<Value>,
) -> ApiResult<Value> {
    if request["action"] == "recognize" {
        return ctx
            .store
            .recognize(desktop, &request)
            .map(Json)
            .map_err(api_error);
    }
    ctx.store
        .verified_methods(desktop, &request)
        .map(Json)
        .map_err(api_error)
}

async fn capability_order(
    State(ctx): State<AppCtx>,
    axum::Extension(desktop): axum::Extension<crate::gateway::DesktopRequest>,
    Json(request): Json<crate::db::capability_orders::Request>,
) -> ApiResult<Value> {
    ctx.store
        .verified_order(desktop, request)
        .map(Json)
        .map_err(api_error)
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
        .move_checked(&task_id, request.status, request.expected)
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

async fn register_agent(State(ctx): State<AppCtx>, Json(body): Json<Value>) -> ApiResult<Value> {
    ctx.store
        .register_agent(body["name"].as_str().unwrap_or_default())
        .map(Json)
        .map_err(api_error)
}

async fn agent_setup(
    State(ctx): State<AppCtx>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> ApiResult<Value> {
    let action = body["action"].as_str().unwrap_or("");
    if action == "remove_registration" {
        return ctx
            .store
            .remove_registration(&id)
            .map(Json)
            .map_err(api_error);
    }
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

async fn task_access(
    State(ctx): State<AppCtx>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> ApiResult<Value> {
    ctx.store
        .task_access(&id, &body)
        .map(Json)
        .map_err(api_error)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScanRequest {
    automatic: bool,
}
async fn scan_memory(State(ctx): State<AppCtx>, Json(body): Json<ScanRequest>) -> ApiResult<Value> {
    tokio::task::spawn_blocking(move || ctx.store.review_memory(body.automatic))
        .await
        .map_err(|_| api_error("记忆采集未完成"))?
        .map(Json)
        .map_err(api_error)
}

async fn memory_policy(State(ctx): State<AppCtx>, Json(body): Json<Value>) -> ApiResult<Value> {
    ctx.store.memory_policy(&body).map(Json).map_err(api_error)
}

async fn export_memory(State(ctx): State<AppCtx>) -> ApiResult<Value> {
    let state = ctx.store.get_state(&ctx.server).map_err(api_error)?;
    let path = crate::memory::transfer::export(ctx.store.data_dir(), &state.memory_docs)
        .map_err(api_error)?;
    let count = state.memory_docs.len();
    Ok(Json(json!({
        "ok": true,
        "documents": count,
        "path": path.to_string_lossy(),
        "message": format!("已导出 {count} 条记忆到 {}", path.display()),
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportMemoryRequest {
    path: String,
}

async fn import_memory(
    State(ctx): State<AppCtx>,
    Json(request): Json<ImportMemoryRequest>,
) -> ApiResult<Value> {
    if request.path.trim().is_empty() {
        return Err(api_error("请提供 imports 下的记忆包文件名"));
    }
    let summary = ctx
        .store
        .import_memory_pack(&request.path)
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
#[serde(deny_unknown_fields)]
struct RestoreWorkspaceRequest {
    source_workspace: String,
}

async fn restore_memory_workspace(
    State(ctx): State<AppCtx>,
    Json(request): Json<RestoreWorkspaceRequest>,
) -> ApiResult<Value> {
    if request.source_workspace.trim().is_empty() {
        return Err(api_error("请提供工作区名称"));
    }
    let memory_docs = ctx
        .store
        .get_state(&ctx.server)
        .map_err(api_error)?
        .memory_docs;
    let summary = crate::memory::transfer::restore_workspace(
        &memory_docs,
        request.source_workspace.trim(),
        ctx.store.data_dir(),
    )
    .map_err(api_error)?;
    Ok(Json(json!({
        "ok": true,
        "written": summary.written,
        "skipped": summary.skipped,
        "files": summary.files,
        "target_dir": summary.target,
        "message": format!(
            "已在独立目录生成 {} 个文件，原工作区保持不变",summary.written
        ),
    })))
}

async fn assistant_history(State(ctx): State<AppCtx>) -> ApiResult<Vec<ChatMessage>> {
    let messages = ctx.store.assistant_history(200).map_err(api_error)?;
    Ok(Json(messages))
}

async fn clear_assistant_history(State(ctx): State<AppCtx>) -> ApiResult<Value> {
    ctx.store.clear_assistant_history().map_err(api_error)?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
#[tokio::test]
async fn project_roots_are_opt_in_and_desktop_only() {
    use crate::gateway::DesktopRequest;
    let ctx = AppCtx {
        store: std::sync::Arc::new(
            crate::Store::open(std::path::Path::new(":memory:"), true).unwrap(),
        ),
        server: hub_core::ServerInfo {
            name: "test".into(),
            version: "test".into(),
            port: 0,
            endpoint: "http://127.0.0.1:0".into(),
            demo: true,
        },
    };
    for (query, enabled) in [
        ("", false),
        ("?project_roots=false", false),
        ("?project_roots=true", true),
    ] {
        let uri = format!("/api/state{query}").parse().unwrap();
        let options = axum::extract::Query::try_from_uri(&uri).unwrap();
        let Json(result) = get_state(
            State(ctx.clone()),
            axum::Extension(DesktopRequest::fixture()),
            options,
        )
        .await
        .unwrap();
        assert!(json!(&result.state).get("myagents_workspaces").is_none());
        assert_eq!(json!(result).get("myagents_workspaces").is_some(), enabled);
    }
}
