use eframe::egui;
use hub_core::{
    AgentSetup, AppState, Branch, ChatMessage, InboxItem, InboxKind, MemoryDoc, ModelConfig,
    ModelSettings, Priority, Profile, Project, TaskStatus,
};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

#[derive(Clone, Debug)]
pub enum HubCommand {
    Refresh,
    MoveTask { task_id: String, status: TaskStatus },
    ResolveInbox {
        inbox_id: String,
        accepted: bool,
        project_id: Option<String>,
    },
    LoadSetup { agent_id: String },
    ScanMemory,
    ExportMemoryPack,
    ImportMemoryPack { path: String },
    AssistantChat {
        config: ModelConfig,
        messages: Vec<ChatMessage>,
        enable_tools: bool,
        allow_writes: bool,
        project_id: Option<String>,
    },
    LoadAssistantHistory,
    ClearAssistantHistory,
    GenerateProfile { config: ModelConfig, instructions: Option<String> },
    LoadModelSettings,
    SaveModelSettings { config: ModelConfig },
    ClearModelKey,
    LoadMemoryHistory { doc_id: String },
    RestoreMemoryWorkspace { source_workspace: String, target_dir: String },
    CreateTask { title: String, project_id: String, branch_id: String, priority: Priority },
    CreateBranch { project_id: String, name: String, description: String },
    CreateProject { name: String, description: String },
    UpdateProject { project_id: String, name: String, description: String },
    DeleteProject { project_id: String },
    UpdateBranch {
        branch_id: String,
        name: String,
        description: String,
        color: String,
    },
    DeleteBranch { branch_id: String },
    MoveBranch { branch_id: String, direction: String },
    UpdateTask {
        task_id: String,
        title: String,
        summary: String,
        next_action: String,
        priority: Priority,
        depends_on: Vec<String>,
    },
    DeleteTask { task_id: String },
    ReleaseTaskDriver { task_id: String },
}

#[derive(Debug)]
pub enum HubEvent {
    State(Box<AppState>),
    Error(String),
    ActionError(String),
    Setup(AgentSetup),
    SetupFailed(String),
    Toast(String),
    AssistantDelta(String),
    AssistantReset,
    AssistantTool {
        name: String,
        status: String,
        summary: String,
        ok: bool,
    },
    AssistantReply { reply: String, model: String },
    AssistantFailed(String),
    AssistantHistory(Vec<ChatMessage>),
    AssistantHistoryCleared,
    AssistantHistoryFailed(String),
    ProfileGenerated(Profile),
    ProfileFailed(String),
    ModelSettings(ModelSettings),
    MemoryHistory { doc_id: String, versions: Vec<MemoryDoc> },
    MemoryHistoryFailed { doc_id: String, message: String },
    RestoreFinished(String),
    RestoreFailed(String),
    TaskCreated(String),
    CreateTaskFailed(String),
    BranchCreated(Branch),
    CreateBranchFailed(String),
    TaskUpdated(String),
    TaskUpdateFailed(String),
    TaskDeleted(String),
    TaskDeleteFailed(String),
    TaskDriverReleased(String),
    TaskDriverReleaseFailed(String),
    BranchUpdated(Branch),
    BranchDeleted(String),
    BranchMoved(String),
    BranchOperationFailed(String),
    ProjectCreated(Project),
    ProjectCreateFailed(String),
    ProjectUpdated(Project),
    ProjectDeleted(Project),
    ProjectOperationFailed(String),
}

pub fn spawn_worker(
    base: String,
    egui_ctx: egui::Context,
) -> (Sender<HubCommand>, Receiver<HubEvent>) {
    let (command_tx, command_rx) = mpsc::channel::<HubCommand>();
    let (event_tx, event_rx) = mpsc::channel::<HubEvent>();
    std::thread::Builder::new()
        .name("trellis-hub-client".into())
        .spawn(move || {
            worker_loop(base, command_rx, event_tx, egui_ctx);
        })
        .expect("failed to spawn hub client thread");
    (command_tx, event_rx)
}

fn worker_loop(
    base: String,
    command_rx: Receiver<HubCommand>,
    event_tx: Sender<HubEvent>,
    egui_ctx: egui::Context,
) {
    refresh(&base, &event_tx, &egui_ctx);
    loop {
        match command_rx.recv_timeout(Duration::from_millis(900)) {
            Ok(command) => {
                match command {
                    HubCommand::Refresh => {}
                    HubCommand::LoadSetup { agent_id } => {
                        match http_get(&base, &format!("/api/agents/{agent_id}/setup")) {
                            Ok(value) => match serde_json::from_value::<AgentSetup>(value) {
                                Ok(setup) => {
                                    let _ = event_tx.send(HubEvent::Setup(setup));
                                }
                                Err(error) => {
                                    let _ = event_tx.send(HubEvent::SetupFailed(format!(
                                        "无法读取接入配置：{error}"
                                    )));
                                }
                            },
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::SetupFailed(error));
                            }
                        }
                    }
                    HubCommand::MoveTask { task_id, status } => {
                        let body = json!({ "status": status });
                        match http_post(&base, &format!("/api/tasks/{task_id}/move"), &body) {
                            Ok(_) => {}
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::ActionError(error));
                            }
                        }
                    }
                    HubCommand::ResolveInbox {
                        inbox_id,
                        accepted,
                        project_id,
                    } => {
                        let body = json!({ "accepted": accepted, "project_id": project_id });
                        match http_post(&base, &format!("/api/inbox/{inbox_id}/resolve"), &body) {
                            Ok(value) => {
                                let message = match serde_json::from_value::<InboxItem>(value) {
                                    Ok(item) if accepted => {
                                        if item.task_id.is_some() {
                                            "已采纳建议并创建任务".to_string()
                                        } else if item.kind == InboxKind::Proposal {
                                            "已采纳任务建议".to_string()
                                        } else if item.kind == InboxKind::Memory {
                                            "已保留记忆建议".to_string()
                                        } else {
                                            "已确认进度更新".to_string()
                                        }
                                    }
                                    Ok(_) => "已忽略收件箱条目".to_string(),
                                    Err(_) if accepted => "收件箱条目已采纳".to_string(),
                                    Err(_) => "收件箱条目已处理".to_string(),
                                };
                                let _ = event_tx.send(HubEvent::Toast(message));
                            }
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::ActionError(error));
                            }
                        }
                    }
                    HubCommand::ScanMemory => {
                        match http_post(&base, "/api/memory/scan", &json!({})) {
                            Ok(value) => {
                                let message = value
                                    .get("message")
                                    .and_then(Value::as_str)
                                    .unwrap_or("记忆扫描完成")
                                    .to_string();
                                let _ = event_tx.send(HubEvent::Toast(message));
                            }
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::ActionError(error));
                            }
                        }
                    }
                    HubCommand::ExportMemoryPack => {
                        match http_post(&base, "/api/memory/export", &json!({})) {
                            Ok(value) => {
                                let message = value
                                    .get("message")
                                    .and_then(Value::as_str)
                                    .unwrap_or("记忆包已导出")
                                    .to_string();
                                let _ = event_tx.send(HubEvent::Toast(message));
                            }
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::ActionError(error));
                            }
                        }
                    }
                    HubCommand::ImportMemoryPack { path } => {
                        match http_post(&base, "/api/memory/import", &json!({ "path": path })) {
                            Ok(value) => {
                                let message = value
                                    .get("message")
                                    .and_then(Value::as_str)
                                    .unwrap_or("记忆包已导入")
                                    .to_string();
                                let _ = event_tx.send(HubEvent::Toast(message));
                            }
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::ActionError(error));
                            }
                        }
                    }
                    HubCommand::AssistantChat {
                        config,
                        messages,
                        enable_tools,
                        allow_writes,
                        project_id,
                    } => {
                        let body = json!({
                            "config": config,
                            "messages": messages,
                            "enable_tools": enable_tools,
                            "allow_writes": allow_writes,
                            "project_id": project_id,
                        });
                        // Stream the reply on its own thread so the worker keeps
                        // serving the periodic Refresh loop while tokens arrive.
                        let thread_base = base.clone();
                        let thread_tx = event_tx.clone();
                        let thread_ctx = egui_ctx.clone();
                        let spawned = std::thread::Builder::new()
                            .name("trellis-assistant-stream".into())
                            .spawn(move || {
                                run_assistant_stream(&thread_base, &body, &thread_tx, &thread_ctx);
                            });
                        if spawned.is_err() {
                            let _ = event_tx.send(HubEvent::AssistantFailed(
                                "无法启动助手流式请求线程".to_string(),
                            ));
                        }
                    }
                    HubCommand::LoadAssistantHistory => {
                        match http_get(&base, "/api/assistant/history") {
                            Ok(value) => match serde_json::from_value::<Vec<ChatMessage>>(value) {
                                Ok(messages) => {
                                    let _ = event_tx.send(HubEvent::AssistantHistory(messages));
                                }
                                Err(error) => {
                                    let _ = event_tx.send(HubEvent::AssistantHistoryFailed(
                                        format!("无法解析对话历史：{error}"),
                                    ));
                                }
                            },
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::AssistantHistoryFailed(error));
                            }
                        }
                    }
                    HubCommand::ClearAssistantHistory => {
                        match http_delete(&base, "/api/assistant/history") {
                            Ok(_) => {
                                let _ = event_tx.send(HubEvent::AssistantHistoryCleared);
                            }
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::AssistantHistoryFailed(error));
                            }
                        }
                    }
                    HubCommand::GenerateProfile { config, instructions } => {
                        let mut body = json!({ "config": config });
                        if let Some(instructions) = instructions {
                            body["instructions"] = json!(instructions);
                        }
                        match http_post_long(&base, "/api/profile/generate", &body) {
                            Ok(value) => match serde_json::from_value::<Profile>(value) {
                                Ok(profile) => {
                                    let _ = event_tx.send(HubEvent::ProfileGenerated(profile));
                                }
                                Err(error) => {
                                    let _ = event_tx.send(HubEvent::ProfileFailed(format!(
                                        "无法解析画像结果：{error}"
                                    )));
                                }
                            },
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::ProfileFailed(error));
                            }
                        }
                    }
                    HubCommand::LoadModelSettings => {
                        if let Ok(value) = http_get(&base, "/api/model/settings") {
                            if let Ok(settings) = serde_json::from_value::<ModelSettings>(value) {
                                let _ = event_tx.send(HubEvent::ModelSettings(settings));
                            }
                        }
                    }
                    HubCommand::SaveModelSettings { config } => {
                        match http_post(&base, "/api/model/settings", &json!(config)) {
                            Ok(value) => match serde_json::from_value::<ModelSettings>(value) {
                                Ok(settings) => {
                                    let _ = event_tx.send(HubEvent::ModelSettings(settings));
                                    let _ = event_tx.send(HubEvent::Toast(
                                        "模型配置已保存；API Key 交由 Windows 凭据管理器保护".to_string(),
                                    ));
                                }
                                Err(error) => {
                                    let _ = event_tx.send(HubEvent::ActionError(format!(
                                        "无法解析模型配置：{error}"
                                    )));
                                }
                            },
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::ActionError(error));
                            }
                        }
                    }
                    HubCommand::ClearModelKey => match http_delete(&base, "/api/model/settings/key") {
                        Ok(value) => {
                            if let Ok(settings) = serde_json::from_value::<ModelSettings>(value) {
                                let _ = event_tx.send(HubEvent::ModelSettings(settings));
                            }
                            let _ = event_tx.send(HubEvent::Toast(
                                "已清除保存在 Windows 凭据管理器中的 API Key".to_string(),
                            ));
                        }
                        Err(error) => {
                            let _ = event_tx.send(HubEvent::ActionError(error));
                        }
                    },
                    HubCommand::LoadMemoryHistory { doc_id } => {
                        match http_get(&base, &format!("/api/memory/docs/{doc_id}/history")) {
                            Ok(value) => match serde_json::from_value::<Vec<MemoryDoc>>(value) {
                                Ok(versions) => {
                                    let _ = event_tx.send(HubEvent::MemoryHistory {
                                        doc_id,
                                        versions,
                                    });
                                }
                                Err(error) => {
                                    let _ = event_tx.send(HubEvent::MemoryHistoryFailed {
                                        doc_id,
                                        message: format!("无法解析版本历史：{error}"),
                                    });
                                }
                            },
                            Err(message) => {
                                let _ = event_tx.send(HubEvent::MemoryHistoryFailed {
                                    doc_id,
                                    message,
                                });
                            }
                        }
                    }
                    HubCommand::RestoreMemoryWorkspace { source_workspace, target_dir } => {
                        let body = json!({
                            "source_workspace": source_workspace,
                            "target_dir": target_dir,
                        });
                        match http_post_long(&base, "/api/memory/restore", &body) {
                            Ok(value) => {
                                let message = value
                                    .get("message")
                                    .and_then(Value::as_str)
                                    .unwrap_or("记忆已写回目标工作区")
                                    .to_string();
                                let _ = event_tx.send(HubEvent::RestoreFinished(message));
                            }
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::RestoreFailed(error));
                            }
                        }
                    }
                    HubCommand::CreateTask {
                        title,
                        project_id,
                        branch_id,
                        priority,
                    } => {
                        let body = json!({
                            "title": title,
                            "project_id": project_id,
                            "branch_id": branch_id,
                            "priority": priority.as_str(),
                        });
                        match http_post(&base, "/api/tasks", &body) {
                            Ok(value) => {
                                let title = value
                                    .get("title")
                                    .and_then(Value::as_str)
                                    .unwrap_or("任务")
                                    .to_string();
                                let _ = event_tx.send(HubEvent::TaskCreated(title));
                            }
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::CreateTaskFailed(error));
                            }
                        }
                    }
                    HubCommand::CreateProject { name, description } => {
                        let body = json!({ "name": name, "description": description });
                        match http_post(&base, "/api/projects", &body) {
                            Ok(value) => match serde_json::from_value::<Project>(value) {
                                Ok(project) => {
                                    refresh(&base, &event_tx, &egui_ctx);
                                    let _ = event_tx.send(HubEvent::ProjectCreated(project));
                                }
                                Err(error) => {
                                    let _ = event_tx.send(HubEvent::ProjectCreateFailed(format!(
                                        "无法解析工作区：{error}"
                                    )));
                                }
                            },
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::ProjectCreateFailed(error));
                            }
                        }
                    }
                    HubCommand::UpdateProject {
                        project_id,
                        name,
                        description,
                    } => {
                        let body = json!({ "name": name, "description": description });
                        match http_post(&base, &format!("/api/projects/{project_id}"), &body) {
                            Ok(value) => match serde_json::from_value::<Project>(value) {
                                Ok(project) => {
                                    let _ = event_tx.send(HubEvent::ProjectUpdated(project));
                                }
                                Err(error) => {
                                    let _ = event_tx.send(HubEvent::ProjectOperationFailed(format!(
                                        "无法解析工作区：{error}"
                                    )));
                                }
                            },
                            Err(error) => {
                                let _ =
                                    event_tx.send(HubEvent::ProjectOperationFailed(error));
                            }
                        }
                    }
                    HubCommand::DeleteProject { project_id } => {
                        match http_delete(&base, &format!("/api/projects/{project_id}")) {
                            Ok(value) => match serde_json::from_value::<Project>(value) {
                                Ok(project) => {
                                    let _ = event_tx.send(HubEvent::ProjectDeleted(project));
                                }
                                Err(error) => {
                                    let _ = event_tx.send(HubEvent::ProjectOperationFailed(format!(
                                        "无法解析工作区：{error}"
                                    )));
                                }
                            },
                            Err(error) => {
                                let _ =
                                    event_tx.send(HubEvent::ProjectOperationFailed(error));
                            }
                        }
                    }
                    HubCommand::CreateBranch {
                        project_id,
                        name,
                        description,
                    } => {
                        let body = json!({
                            "project_id": project_id,
                            "name": name,
                            "description": description,
                        });
                        match http_post(&base, "/api/branches", &body) {
                            Ok(value) => match serde_json::from_value::<Branch>(value) {
                                Ok(branch) => {
                                    refresh(&base, &event_tx, &egui_ctx);
                                    let _ = event_tx.send(HubEvent::BranchCreated(branch));
                                }
                                Err(error) => {
                                    let _ = event_tx.send(HubEvent::CreateBranchFailed(format!(
                                        "无法解析工作线：{error}"
                                    )));
                                }
                            },
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::CreateBranchFailed(error));
                            }
                        }
                    }
                    HubCommand::UpdateTask {
                        task_id,
                        title,
                        summary,
                        next_action,
                        priority,
                        depends_on,
                    } => {
                        let body = json!({
                            "title": title,
                            "summary": summary,
                            "next_action": next_action,
                            "priority": priority.as_str(),
                            "depends_on": depends_on,
                        });
                        match http_post(&base, &format!("/api/tasks/{task_id}"), &body) {
                            Ok(value) => {
                                let title = value
                                    .get("title")
                                    .and_then(Value::as_str)
                                    .unwrap_or("任务")
                                    .to_string();
                                let _ = event_tx.send(HubEvent::TaskUpdated(title));
                            }
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::TaskUpdateFailed(error));
                            }
                        }
                    }
                    HubCommand::DeleteTask { task_id } => {
                        match http_delete(&base, &format!("/api/tasks/{task_id}")) {
                            Ok(value) => {
                                let title = value
                                    .get("title")
                                    .and_then(Value::as_str)
                                    .unwrap_or("任务")
                                    .to_string();
                                let _ = event_tx.send(HubEvent::TaskDeleted(title));
                            }
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::TaskDeleteFailed(error));
                            }
                        }
                    }
                    HubCommand::ReleaseTaskDriver { task_id } => {
                        match http_post(
                            &base,
                            &format!("/api/tasks/{task_id}/release"),
                            &json!({}),
                        ) {
                            Ok(value) => {
                                let title = value
                                    .get("title")
                                    .and_then(Value::as_str)
                                    .unwrap_or("任务")
                                    .to_string();
                                let _ = event_tx.send(HubEvent::TaskDriverReleased(title));
                            }
                            Err(error) => {
                                let _ =
                                    event_tx.send(HubEvent::TaskDriverReleaseFailed(error));
                            }
                        }
                    }
                    HubCommand::UpdateBranch {
                        branch_id,
                        name,
                        description,
                        color,
                    } => {
                        let body =
                            json!({ "name": name, "description": description, "color": color });
                        match http_post(&base, &format!("/api/branches/{branch_id}"), &body) {
                            Ok(value) => match serde_json::from_value::<Branch>(value) {
                                Ok(branch) => {
                                    let _ = event_tx.send(HubEvent::BranchUpdated(branch));
                                }
                                Err(error) => {
                                    let _ = event_tx.send(HubEvent::BranchOperationFailed(format!(
                                        "无法解析工作线：{error}"
                                    )));
                                }
                            },
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::BranchOperationFailed(error));
                            }
                        }
                    }
                    HubCommand::DeleteBranch { branch_id } => {
                        match http_delete(&base, &format!("/api/branches/{branch_id}")) {
                            Ok(value) => match serde_json::from_value::<Branch>(value) {
                                Ok(branch) => {
                                    let _ = event_tx.send(HubEvent::BranchDeleted(branch.name));
                                }
                                Err(error) => {
                                    let _ = event_tx.send(HubEvent::BranchOperationFailed(format!(
                                        "无法解析删除结果：{error}"
                                    )));
                                }
                            },
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::BranchOperationFailed(error));
                            }
                        }
                    }
                    HubCommand::MoveBranch {
                        branch_id,
                        direction,
                    } => {
                        let body = json!({ "direction": direction });
                        match http_post(&base, &format!("/api/branches/{branch_id}/move"), &body) {
                            Ok(value) => match serde_json::from_value::<Branch>(value) {
                                Ok(branch) => {
                                    let _ = event_tx.send(HubEvent::BranchMoved(branch.name));
                                }
                                Err(error) => {
                                    let _ = event_tx.send(HubEvent::BranchOperationFailed(format!(
                                        "无法解析工作线顺序：{error}"
                                    )));
                                }
                            },
                            Err(error) => {
                                let _ = event_tx.send(HubEvent::BranchOperationFailed(error));
                            }
                        }
                    }
                }
                refresh(&base, &event_tx, &egui_ctx);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                refresh(&base, &event_tx, &egui_ctx);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn refresh(base: &str, event_tx: &Sender<HubEvent>, egui_ctx: &egui::Context) {
    match http_get(base, "/api/state") {
        Ok(value) => match serde_json::from_value::<AppState>(value) {
            Ok(state) => {
                let _ = event_tx.send(HubEvent::State(Box::new(state)));
            }
            Err(error) => {
                let _ = event_tx.send(HubEvent::Error(format!(
                    "Hub 返回了无法解析的数据：{error}"
                )));
            }
        },
        Err(error) => {
            let _ = event_tx.send(HubEvent::Error(error));
        }
    }
    egui_ctx.request_repaint();
}

fn http_get(base: &str, path: &str) -> Result<Value, String> {
    let response = http_request(base, "GET", path, None)?;
    decode_response(response, path)
}

fn http_post(base: &str, path: &str, body: &Value) -> Result<Value, String> {
    let payload = serde_json::to_string(body).map_err(|error| error.to_string())?;
    let response = http_request(base, "POST", path, Some(&payload))?;
    decode_response(response, path)
}

fn http_delete(base: &str, path: &str) -> Result<Value, String> {
    let response = http_request(base, "DELETE", path, None)?;
    decode_response(response, path)
}

fn http_post_long(base: &str, path: &str, body: &Value) -> Result<Value, String> {
    let payload = serde_json::to_string(body).map_err(|error| error.to_string())?;
    let response = http_request_with_timeout(
        base,
        "POST",
        path,
        Some(&payload),
        Duration::from_millis(120_000),
    )?;
    decode_response(response, path)
}

fn decode_response(response: HttpResult, path: &str) -> Result<Value, String> {
    if !(200..300).contains(&response.status) {
        let message = serde_json::from_str::<Value>(&response.body)
            .ok()
            .and_then(|value| value.get("error").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| format!("HTTP {}", response.status));
        return Err(format!("Hub 操作失败（{path}）：{message}"));
    }
    if response.body.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str::<Value>(&response.body)
        .map_err(|error| format!("Hub 返回了无法解析的 JSON：{error}"))
}

struct HttpResult {
    status: u16,
    body: String,
}

fn http_request(base: &str, method: &str, path: &str, body: Option<&str>) -> Result<HttpResult, String> {
    http_request_with_timeout(base, method, path, body, Duration::from_millis(3000))
}

fn http_request_with_timeout(
    base: &str,
    method: &str,
    path: &str,
    body: Option<&str>,
    timeout: Duration,
) -> Result<HttpResult, String> {
    let Some(authority) = base.trim().strip_prefix("http://") else {
        return Err("Hub 地址需要以 http:// 开头（当前仅支持本机 HTTP）".into());
    };
    let authority = authority.trim_end_matches('/');
    let authority = authority.split('/').next().unwrap_or(authority);
    let mut addresses = authority
        .to_socket_addrs()
        .map_err(|error| format!("无法解析 Hub 地址 {authority}：{error}"))?;
    let Some(address) = addresses.next() else {
        return Err(format!("无法解析 Hub 地址 {authority}"));
    };
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_millis(700))
        .map_err(|_| format!("无法连接本地 Hub（{authority}）。请确认 hubd 正在运行。"))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let body = body.unwrap_or("");
    let mut request = String::new();
    request.push_str(&format!("{method} {path} HTTP/1.1\r\n"));
    request.push_str(&format!("Host: {authority}\r\n"));
    request.push_str("Accept: application/json\r\n");
    request.push_str("Connection: close\r\n");
    if !body.is_empty() {
        request.push_str("Content-Type: application/json\r\n");
        request.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    request.push_str("\r\n");
    request.push_str(body);
    stream
        .write_all(request.as_bytes())
        .map_err(|error| format!("向 Hub 发送请求失败：{error}"))?;

    let mut raw = Vec::new();
    if let Err(error) = stream.read_to_end(&mut raw) {
        if raw.is_empty() {
            return Err(format!("读取 Hub 响应失败：{error}"));
        }
    }
    let Some(header_end) = find_bytes(&raw, b"\r\n\r\n") else {
        return Err("Hub 返回了不完整的 HTTP 响应".into());
    };
    let headers = String::from_utf8_lossy(&raw[..header_end]).to_string();
    let mut body_bytes = raw[header_end + 4..].to_vec();
    let status = headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse::<u16>().ok())
        .ok_or_else(|| "Hub 返回了无法识别的 HTTP 状态".to_string())?;
    if headers.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        body_bytes = decode_chunked(&body_bytes);
    }
    Ok(HttpResult {
        status,
        body: String::from_utf8_lossy(&body_bytes).to_string(),
    })
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn decode_chunked(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let Some(line_end) = data.windows(2).position(|window| window == b"\r\n") else {
            break;
        };
        let line = String::from_utf8_lossy(&data[..line_end]);
        let size = usize::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
        data = &data[line_end + 2..];
        if size == 0 {
            break;
        }
        if data.len() < size {
            break;
        }
        out.extend_from_slice(&data[..size]);
        data = &data[size..];
        if data.starts_with(b"\r\n") {
            data = &data[2..];
        }
    }
    out
}

// -------------------------------------------------------------------------
// Assistant streaming (SSE over a raw HTTP/1.1 connection)
// -------------------------------------------------------------------------

/// Run one streaming assistant request. Maps `delta` / `reset` / `tool` /
/// `done` / `error` SSE events onto `HubEvent`s; `http_post_sse` synthesizes a
/// terminal event when the connection ends without one.
fn run_assistant_stream(
    base: &str,
    body: &Value,
    event_tx: &Sender<HubEvent>,
    egui_ctx: &egui::Context,
) {
    let mut accumulated = String::new();
    let mut terminal = false;
    let result = http_post_sse(
        base,
        "/api/assistant/chat/stream",
        body,
        Duration::from_secs(180),
        egui_ctx,
        |event, data| {
            let value = serde_json::from_str::<Value>(data).unwrap_or(Value::Null);
            match event {
                "delta" => {
                    if let Some(content) = value.get("content").and_then(Value::as_str) {
                        accumulated.push_str(content);
                        if !content.is_empty() {
                            let _ = event_tx.send(HubEvent::AssistantDelta(content.to_string()));
                        }
                    }
                }
                "reset" => {
                    accumulated.clear();
                    let _ = event_tx.send(HubEvent::AssistantReset);
                }
                "tool" => {
                    let name = value
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let status = value
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let summary = value
                        .get("summary")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let ok = value.get("ok").and_then(Value::as_bool).unwrap_or(false);
                    let _ = event_tx.send(HubEvent::AssistantTool {
                        name,
                        status,
                        summary,
                        ok,
                    });
                }
                "done" => {
                    terminal = true;
                    let mut reply = value
                        .get("reply")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    if reply.is_empty() {
                        reply = accumulated.clone();
                    }
                    let model = value
                        .get("model")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let _ = event_tx.send(HubEvent::AssistantReply { reply, model });
                }
                "error" => {
                    terminal = true;
                    let message = value
                        .get("error")
                        .and_then(Value::as_str)
                        .filter(|message| !message.trim().is_empty())
                        .unwrap_or("助手请求失败，请稍后重试")
                        .to_string();
                    let _ = event_tx.send(HubEvent::AssistantFailed(message));
                }
                _ => {}
            }
        },
    );
    if let Err(error) = result {
        if !terminal {
            let _ = event_tx.send(HubEvent::AssistantFailed(error));
        }
    }
    egui_ctx.request_repaint();
}

fn is_timeout_error(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}

/// POST a JSON body to `path` and consume a `text/event-stream` response.
///
/// The HTTP layer is intentionally hand-rolled on a raw `TcpStream` so tokens
/// are handled as soon as they arrive (no buffering whole bodies). The callback
/// receives `(event_name, data)` for every dispatched SSE event; after each
/// event the UI is asked to repaint.
///
/// Non-2xx responses are read to EOF, decoded (chunked or content-length) and
/// returned as `Err(message)` using the JSON `{"error": ...}` payload when
/// present. When the stream ends without `done`/`error`, the accumulated
/// `delta` text is synthesized into a `done` event (or an `error` event when
/// nothing was received).
fn http_post_sse(
    base: &str,
    path: &str,
    body: &Value,
    timeout: Duration,
    egui_ctx: &egui::Context,
    mut on_event: impl FnMut(&str, &str),
) -> Result<(), String> {
    let Some(authority) = base.trim().strip_prefix("http://") else {
        return Err("Hub 地址需要以 http:// 开头（当前仅支持本机 HTTP）".into());
    };
    let authority = authority.trim_end_matches('/');
    let authority = authority.split('/').next().unwrap_or(authority);
    let mut addresses = authority
        .to_socket_addrs()
        .map_err(|error| format!("无法解析 Hub 地址 {authority}：{error}"))?;
    let Some(address) = addresses.next() else {
        return Err(format!("无法解析 Hub 地址 {authority}"));
    };
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_millis(700))
        .map_err(|_| format!("无法连接本地 Hub（{authority}）。请确认 hubd 正在运行。"))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let payload = serde_json::to_string(body).map_err(|error| error.to_string())?;
    let mut request = String::new();
    request.push_str(&format!("POST {path} HTTP/1.1\r\n"));
    request.push_str(&format!("Host: {authority}\r\n"));
    request.push_str("Accept: text/event-stream\r\n");
    request.push_str("Content-Type: application/json\r\n");
    request.push_str(&format!("Content-Length: {}\r\n", payload.len()));
    request.push_str("Connection: close\r\n\r\n");
    request.push_str(&payload);
    stream
        .write_all(request.as_bytes())
        .map_err(|error| format!("向 Hub 发送请求失败：{error}"))?;

    // ---- Response headers -------------------------------------------------
    let mut raw: Vec<u8> = Vec::new();
    let mut read_buf = [0u8; 8192];
    let header_end = loop {
        if let Some(position) = find_bytes(&raw, b"\r\n\r\n") {
            break position;
        }
        match stream.read(&mut read_buf) {
            Ok(0) => return Err("Hub 返回了不完整的 HTTP 响应".into()),
            Ok(count) => raw.extend_from_slice(&read_buf[..count]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) if is_timeout_error(&error) => {
                return Err("等待助手响应超时（180 秒）".into());
            }
            Err(error) => return Err(format!("读取 Hub 响应失败：{error}")),
        }
    };
    let headers = String::from_utf8_lossy(&raw[..header_end]).to_string();
    let mut status = 0u16;
    let mut chunked = false;
    let mut content_length: Option<usize> = None;
    for (index, line) in headers.lines().enumerate() {
        if index == 0 {
            status = line
                .split_whitespace()
                .nth(1)
                .and_then(|value| value.parse::<u16>().ok())
                .ok_or_else(|| "Hub 返回了无法识别的 HTTP 状态".to_string())?;
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim();
        if name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        } else if name == "content-length" {
            content_length = value.parse::<usize>().ok();
        }
    }
    let mut pending: Vec<u8> = raw[header_end + 4..].to_vec();

    // ---- Non-2xx: read the JSON error body and report it -------------------
    if !(200..300).contains(&status) {
        let mut body_raw = std::mem::take(&mut pending);
        loop {
            match stream.read(&mut read_buf) {
                Ok(0) => break,
                Ok(count) => body_raw.extend_from_slice(&read_buf[..count]),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let decoded = if chunked {
            decode_chunked(&body_raw)
        } else if let Some(length) = content_length {
            body_raw[..body_raw.len().min(length)].to_vec()
        } else {
            body_raw
        };
        let text = String::from_utf8_lossy(&decoded);
        let message = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|value| {
                value
                    .get("error")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .filter(|message| !message.trim().is_empty())
            .unwrap_or_else(|| format!("Hub 返回了 HTTP {status}"));
        return Err(message);
    }

    // ---- Incremental body read + SSE parse ---------------------------------
    let mut parser = SseParser::default();
    let mut events: Vec<(String, String)> = Vec::new();
    let mut accumulated = String::new();
    let mut terminal = false;
    let mut read_error: Option<String> = None;
    let mut received = 0usize;
    let mut decoder = SseChunkDecoder::default();
    let mut chunked_done = false;

    loop {
        if chunked_done {
            break;
        }
        if !chunked && content_length.is_some_and(|length| received >= length) {
            break;
        }
        let raw_chunk = if !pending.is_empty() {
            std::mem::take(&mut pending)
        } else {
            match stream.read(&mut read_buf) {
                Ok(0) => break,
                Ok(count) => read_buf[..count].to_vec(),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) if is_timeout_error(&error) => {
                    read_error = Some("等待模型回复超时（180 秒内没有新内容）".to_string());
                    break;
                }
                Err(error) => {
                    read_error = Some(format!("读取模型回复中断：{error}"));
                    break;
                }
            }
        };
        let mut decoded = if chunked {
            decoder.push(&raw_chunk)
        } else {
            raw_chunk
        };
        if !chunked {
            if let Some(length) = content_length {
                let remaining = length.saturating_sub(received);
                if decoded.len() > remaining {
                    decoded.truncate(remaining);
                }
                received += decoded.len();
            }
        } else if decoder.is_done() {
            chunked_done = true;
        }
        if decoded.is_empty() {
            continue;
        }
        parser.feed(&decoded, &mut events);
        dispatch_sse_events(
            &mut events,
            &mut accumulated,
            &mut terminal,
            &mut on_event,
            egui_ctx,
        );
    }

    // Flush a trailing line / event that was not terminated by a blank line.
    parser.finish(&mut events);
    dispatch_sse_events(
        &mut events,
        &mut accumulated,
        &mut terminal,
        &mut on_event,
        egui_ctx,
    );

    if !terminal {
        if !accumulated.trim().is_empty() {
            // Connection dropped mid-answer: keep what we streamed so far.
            let data = json!({ "reply": accumulated, "model": "" }).to_string();
            on_event("done", &data);
        } else {
            let message = read_error
                .clone()
                .unwrap_or_else(|| "模型连接已结束，但没有收到完整回复".to_string());
            let data = json!({ "error": message }).to_string();
            on_event("error", &data);
        }
        egui_ctx.request_repaint();
    }
    Ok(())
}

fn dispatch_sse_events(
    events: &mut Vec<(String, String)>,
    accumulated: &mut String,
    terminal: &mut bool,
    on_event: &mut impl FnMut(&str, &str),
    egui_ctx: &egui::Context,
) {
    for (event, data) in events.drain(..) {
        match event.as_str() {
            "delta" => {
                let Ok(value) = serde_json::from_str::<Value>(&data) else {
                    continue;
                };
                let Some(content) = value.get("content").and_then(Value::as_str) else {
                    continue;
                };
                accumulated.push_str(content);
                if !content.is_empty() {
                    on_event("delta", &data);
                    egui_ctx.request_repaint();
                }
            }
            "reset" => {
                accumulated.clear();
                on_event("reset", &data);
                egui_ctx.request_repaint();
            }
            "tool" => {
                on_event("tool", &data);
                egui_ctx.request_repaint();
            }
            "done" => {
                *terminal = true;
                let mut out = data;
                let empty_reply = serde_json::from_str::<Value>(&out)
                    .ok()
                    .and_then(|value| {
                        value
                            .get("reply")
                            .and_then(Value::as_str)
                            .map(|reply| reply.is_empty())
                    })
                    .unwrap_or(true);
                if empty_reply {
                    let mut value =
                        serde_json::from_str::<Value>(&out).unwrap_or_else(|_| json!({}));
                    value["reply"] = json!(accumulated.clone());
                    if value.get("model").and_then(Value::as_str).is_none() {
                        value["model"] = json!("");
                    }
                    out = value.to_string();
                }
                on_event("done", &out);
                egui_ctx.request_repaint();
            }
            "error" => {
                *terminal = true;
                on_event("error", &data);
                egui_ctx.request_repaint();
            }
            _ => {}
        }
    }
}

/// Minimal SSE line parser. Bytes are buffered and split on `\n` *before*
/// UTF-8 decoding, so multi-byte characters and `\r\n` pairs split across
/// network chunks are handled safely.
#[derive(Default)]
struct SseParser {
    line_buf: Vec<u8>,
    event: String,
    data: Vec<String>,
}

impl SseParser {
    fn feed(&mut self, bytes: &[u8], events: &mut Vec<(String, String)>) {
        self.line_buf.extend_from_slice(bytes);
        while let Some(position) = self.line_buf.iter().position(|byte| *byte == b'\n') {
            let mut line: Vec<u8> = self.line_buf.drain(..=position).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            self.process_line(&line, events);
        }
    }

    fn finish(&mut self, events: &mut Vec<(String, String)>) {
        if !self.line_buf.is_empty() {
            let mut line = std::mem::take(&mut self.line_buf);
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            self.process_line(&line, events);
        }
        self.dispatch(events);
    }

    fn process_line(&mut self, line: &[u8], events: &mut Vec<(String, String)>) {
        if line.is_empty() {
            self.dispatch(events);
            return;
        }
        if line[0] == b':' {
            // Comment / keep-alive.
            return;
        }
        let text = String::from_utf8_lossy(line);
        let (field, value) = match text.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (text.as_ref(), ""),
        };
        match field {
            "event" => self.event = value.to_string(),
            "data" => self.data.push(value.to_string()),
            _ => {}
        }
    }

    fn dispatch(&mut self, events: &mut Vec<(String, String)>) {
        if self.event.is_empty() && self.data.is_empty() {
            return;
        }
        let name = if self.event.is_empty() {
            "message".to_string()
        } else {
            std::mem::take(&mut self.event)
        };
        let data = self.data.join("\n");
        self.data.clear();
        self.event.clear();
        events.push((name, data));
    }
}

/// Incremental decoder for `Transfer-Encoding: chunked` bodies. Chunk sizes and
/// chunk data may be split across arbitrary read boundaries.
#[derive(Default)]
struct SseChunkDecoder {
    buf: Vec<u8>,
    out: Vec<u8>,
    remaining: usize,
    need_crlf: bool,
    done: bool,
}

impl SseChunkDecoder {
    fn is_done(&self) -> bool {
        self.done
    }

    fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.buf.extend_from_slice(bytes);
        loop {
            if self.done {
                break;
            }
            if self.remaining > 0 {
                if self.buf.is_empty() {
                    break;
                }
                let take = self.remaining.min(self.buf.len());
                self.out.extend_from_slice(&self.buf[..take]);
                self.buf.drain(..take);
                self.remaining -= take;
                if self.remaining == 0 {
                    self.need_crlf = true;
                }
                continue;
            }
            if self.need_crlf {
                if self.buf.is_empty() {
                    break;
                }
                if self.buf.starts_with(b"\r\n") {
                    self.buf.drain(..2);
                    self.need_crlf = false;
                } else if self.buf[0] == b'\r' {
                    if self.buf.len() < 2 {
                        break;
                    }
                    self.buf.drain(..1);
                } else if self.buf[0] == b'\n' {
                    self.buf.drain(..1);
                    self.need_crlf = false;
                } else {
                    // Tolerate a missing CRLF rather than stalling forever.
                    self.need_crlf = false;
                }
                continue;
            }
            let Some(position) = find_bytes(&self.buf, b"\r\n") else {
                break;
            };
            let line = String::from_utf8_lossy(&self.buf[..position]).to_string();
            self.buf.drain(..position + 2);
            let size_text = line.split(';').next().unwrap_or("").trim();
            let size = usize::from_str_radix(size_text, 16).unwrap_or(0);
            if size == 0 {
                self.done = true;
                break;
            }
            self.remaining = size;
        }
        std::mem::take(&mut self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn sse_parser_handles_crlf_multiline_data_and_split_utf8() {
        let mut parser = SseParser::default();
        let mut events = Vec::new();
        let bytes = concat!(
            "event: delta\r\ndata: {\"content\":\"你好\"}\r\n\r\n",
            ": keep-alive\r\n\r\n",
            "event: tool\ndata: {\"name\":\"x\",\ndata: \"status\":\"started\"}\n\n",
        )
        .as_bytes();
        // Feeding one byte at a time splits CRLF pairs and UTF-8 codepoints
        // across feed boundaries.
        for byte in bytes.chunks(1) {
            parser.feed(byte, &mut events);
        }
        parser.finish(&mut events);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].0, "delta");
        assert_eq!(events[0].1, "{\"content\":\"你好\"}");
        assert_eq!(events[1].0, "tool");
        assert_eq!(events[1].1, "{\"name\":\"x\",\n\"status\":\"started\"}");
    }

    #[test]
    fn chunked_decoder_handles_split_boundaries() {
        let mut decoder = SseChunkDecoder::default();
        let input = b"4\r\nWiki\r\n5;ext=1\r\npedia\r\nE\r\n in\r\n\r\nchunks.\r\n0\r\n\r\n";
        let mut out = Vec::new();
        for byte in input.chunks(1) {
            out.extend(decoder.push(byte));
        }
        assert!(decoder.is_done());
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "Wikipedia in\r\n\r\nchunks."
        );
    }

    fn spawn_sse_server(response: String) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            for piece in response.as_bytes().chunks(7) {
                let _ = stream.write_all(piece);
                let _ = stream.flush();
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        (format!("http://{addr}"), handle)
    }

    #[test]
    fn streamed_tool_and_delta_events_synthesize_done_on_eof() {
        let body = concat!(
            "event: tool\r\ndata: {\"name\":\"list_tasks\",\"status\":\"started\",\"summary\":\"正在查询任务…\"}\r\n\r\n",
            "event: delta\r\ndata: {\"content\":\"你好\"}\r\n\r\n",
            "event: delta\r\ndata: {\"content\":\"，世界\"}\r\n\r\n",
        );
        let chunked = format!("{:x}\r\n{}\r\n0\r\n\r\n", body.len(), body);
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n{chunked}"
        );
        let (base, server) = spawn_sse_server(response);
        let ctx = egui::Context::default();
        let mut seen: Vec<(String, String)> = Vec::new();
        let result = http_post_sse(
            &base,
            "/api/assistant/chat/stream",
            &json!({ "messages": [] }),
            Duration::from_secs(5),
            &ctx,
            |event, data| seen.push((event.to_string(), data.to_string())),
        );
        server.join().unwrap();
        assert!(result.is_ok(), "unexpected error: {result:?}");
        let names: Vec<&str> = seen.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, vec!["tool", "delta", "delta", "done"]);
        let done: Value = serde_json::from_str(&seen[3].1).unwrap();
        assert_eq!(done["reply"], "你好，世界");
        assert_eq!(done["model"], "");
    }

    #[test]
    fn done_event_uses_authoritative_reply_over_content_length_body() {
        let body = concat!(
            "event: delta\ndata: {\"content\":\"半截\"}\n\n",
            "event: reset\ndata: {}\n\n",
            "event: delta\ndata: {\"content\":\"最终\"}\n\n",
            "event: done\ndata: {\"reply\":\"最终答复\",\"model\":\"mock-model\"}\n\n",
        );
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let (base, server) = spawn_sse_server(response);
        let ctx = egui::Context::default();
        let mut seen: Vec<(String, String)> = Vec::new();
        let result = http_post_sse(
            &base,
            "/api/assistant/chat/stream",
            &json!({ "messages": [] }),
            Duration::from_secs(5),
            &ctx,
            |event, data| seen.push((event.to_string(), data.to_string())),
        );
        server.join().unwrap();
        assert!(result.is_ok(), "unexpected error: {result:?}");
        let names: Vec<&str> = seen.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, vec!["delta", "reset", "delta", "done"]);
        let done: Value = serde_json::from_str(&seen[3].1).unwrap();
        assert_eq!(done["reply"], "最终答复");
        assert_eq!(done["model"], "mock-model");
    }

    #[test]
    fn error_event_is_dispatched_and_eof_without_text_errors() {
        let body = "event: error\ndata: {\"error\":\"模型接口返回 HTTP 401：bad key\"}\n\n";
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let (base, server) = spawn_sse_server(response);
        let ctx = egui::Context::default();
        let mut seen: Vec<(String, String)> = Vec::new();
        let result = http_post_sse(
            &base,
            "/api/assistant/chat/stream",
            &json!({ "messages": [] }),
            Duration::from_secs(5),
            &ctx,
            |event, data| seen.push((event.to_string(), data.to_string())),
        );
        server.join().unwrap();
        assert!(result.is_ok(), "unexpected error: {result:?}");
        let names: Vec<&str> = seen.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, vec!["error"]);
        let error: Value = serde_json::from_str(&seen[0].1).unwrap();
        assert_eq!(error["error"], "模型接口返回 HTTP 401：bad key");

        // Clean EOF with no content synthesizes an error event.
        let response = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_string();
        let (base, server) = spawn_sse_server(response);
        let mut seen: Vec<(String, String)> = Vec::new();
        let result = http_post_sse(
            &base,
            "/api/assistant/chat/stream",
            &json!({ "messages": [] }),
            Duration::from_secs(5),
            &ctx,
            |event, data| seen.push((event.to_string(), data.to_string())),
        );
        server.join().unwrap();
        assert!(result.is_ok(), "unexpected error: {result:?}");
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, "error");
    }

    #[test]
    fn non_2xx_response_returns_json_error() {
        let body = "{\"error\":\"缺少 Base URL 与模型名\"}";
        let response = format!(
            "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let (base, server) = spawn_sse_server(response);
        let ctx = egui::Context::default();
        let result = http_post_sse(
            &base,
            "/api/assistant/chat/stream",
            &json!({ "messages": [] }),
            Duration::from_secs(5),
            &ctx,
            |_, _| {},
        );
        server.join().unwrap();
        assert_eq!(result.unwrap_err(), "缺少 Base URL 与模型名");
    }
}
