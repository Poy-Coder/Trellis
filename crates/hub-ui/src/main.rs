#![windows_subsystem = "windows"]

mod api;
mod icons;
mod theme;
mod views;
mod widgets;

use crate::api::{HubCommand, HubEvent};
use crate::icons::Icon;
use crate::theme::*;
use crate::widgets::ButtonKind;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Label, Layout, Margin,
    Order, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, Vec2,
};
use hub_core::{
    Agent, AgentSetup, AppState, ChatMessage, MemoryDoc, ModelConfig, Priority, Project, Task,
};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Dashboard,
    Tasks,
    Handoff,
    Memory,
    Agents,
    Settings,
}

impl Page {
    fn icon(self) -> Icon {
        match self {
            Page::Dashboard => Icon::Dashboard,
            Page::Tasks => Icon::Tasks,
            Page::Handoff => Icon::Branch,
            Page::Memory => Icon::Memory,
            Page::Agents => Icon::Agents,
            Page::Settings => Icon::Settings,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Page::Dashboard => "总览",
            Page::Tasks => "任务",
            Page::Handoff => "交接",
            Page::Memory => "记忆",
            Page::Agents => "Agent",
            Page::Settings => "设置",
        }
    }

    fn from_arg(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "dashboard" | "home" | "overview" => Some(Page::Dashboard),
            "tasks" | "board" => Some(Page::Tasks),
            "handoff" | "packet" | "handoff-packet" => Some(Page::Handoff),
            "memory" | "memories" | "vault" => Some(Page::Memory),
            "agents" | "agent" => Some(Page::Agents),
            "settings" | "set" | "assistant" | "chat" => Some(Page::Settings),
            _ => None,
        }
    }
}

struct SetupModal {
    agent_id: String,
    agent_name: String,
    setup: Option<AgentSetup>,
    error: Option<String>,
}

struct HistoryModal {
    doc_id: String,
    title: String,
    versions: Option<Vec<MemoryDoc>>,
    selected: usize,
    error: Option<String>,
}

struct RestoreModal {
    workspaces: Vec<String>,
    selected: usize,
    target_dir: String,
    busy: bool,
    error: Option<String>,
    result: Option<String>,
}

struct NewTaskModal {
    title: String,
    branches: Vec<(String, String, String)>,
    selected: usize,
    priority: Priority,
    busy: bool,
    error: Option<String>,
}

struct NewBranchModal {
    project_id: String,
    name: String,
    description: String,
    busy: bool,
    error: Option<String>,
}

struct TaskEditModal {
    task_id: String,
    title: String,
    summary: String,
    next_action: String,
    priority: Priority,
    busy: bool,
    error: Option<String>,
    confirm_delete: bool,
    driver_name: Option<String>,
    dependency_options: Vec<(String, String, String)>,
    depends_on: Vec<String>,
}

struct BranchEditModal {
    branch_id: String,
    name: String,
    description: String,
    color: String,
    task_count: usize,
    busy: bool,
    error: Option<String>,
    confirm_delete: bool,
}

struct ProjectPickerModal {
    projects: Vec<Project>,
    name: String,
    description: String,
    busy: bool,
    error: Option<String>,
}

struct ProjectEditModal {
    project_id: String,
    name: String,
    description: String,
    task_count: usize,
    can_delete: bool,
    busy: bool,
    error: Option<String>,
    confirm_delete: bool,
}

#[derive(Clone)]
enum PaletteSelection {
    Task(String),
    Memory(String),
    Agent(String),
}

/// One finished tool call from the current assistant turn, shown under the
/// streaming reply as `✓ 摘要` / `! 摘要`.
#[derive(Clone, Debug)]
pub struct ToolTrace {
    pub name: String,
    pub ok: bool,
    pub summary: String,
}

pub struct TrellisApp {
    state: Option<AppState>,
    hub_error: Option<String>,
    pub(crate) page: Page,
    selected_project: Option<String>,
    pub(crate) search: String,
    palette_open: bool,
    palette_query: String,
    palette_selected: usize,
    pub(crate) selected_branch: Option<String>,
    pub(crate) selected_memory_source: Option<String>,
    pub(crate) selected_memory_doc: Option<String>,
    pub(crate) drag_task: Option<String>,
    pub(crate) selected_handoff_task: Option<String>,
    pub(crate) model_base_url: String,
    pub(crate) model_name: String,
    pub(crate) model_api_key: String,
    pub(crate) model_has_key: bool,
    pub(crate) model_settings_loaded: bool,
    pub(crate) assistant_input: String,
    pub(crate) assistant_messages: Vec<ChatMessage>,
    pub(crate) assistant_busy: bool,
    pub(crate) assistant_error: Option<String>,
    /// Whether the assistant may create/update/move tasks directly.
    pub(crate) assistant_allow_writes: bool,
    /// Current running tool action, e.g. `正在查询任务…`.
    pub(crate) assistant_activity: Option<String>,
    /// Tool calls finished during the current turn.
    pub(crate) assistant_trace: Vec<ToolTrace>,
    pub(crate) assistant_input_focus: bool,
    pub(crate) assistant_dock_open: bool,
    /// Enlarge the dock from 336px to ~560px.
    pub(crate) assistant_dock_big: bool,
    assistant_history_loaded: bool,
    pub(crate) profile_busy: bool,
    setup_modal: Option<SetupModal>,
    history_modal: Option<HistoryModal>,
    restore_modal: Option<RestoreModal>,
    new_task_modal: Option<NewTaskModal>,
    new_branch_modal: Option<NewBranchModal>,
    task_edit_modal: Option<TaskEditModal>,
    branch_edit_modal: Option<BranchEditModal>,
    project_picker_modal: Option<ProjectPickerModal>,
    project_edit_modal: Option<ProjectEditModal>,
    pub(crate) toast: Option<(String, Instant)>,
    worker_tx: Sender<HubCommand>,
    worker_rx: Receiver<HubEvent>,
}

const SIDEBAR_W: f32 = 242.0;
const TOPBAR_H: f32 = 68.0;

impl TrellisApp {
    fn new(cc: &eframe::CreationContext<'_>, hub_base: String, initial_page: Page) -> Self {
        theme::setup(&cc.egui_ctx);
        let (worker_tx, worker_rx) = api::spawn_worker(hub_base, cc.egui_ctx.clone());
        Self {
            state: None,
            hub_error: None,
            page: initial_page,
            selected_project: None,
            search: String::new(),
            palette_open: false,
            palette_query: String::new(),
            palette_selected: 0,
            selected_branch: None,
            selected_memory_source: None,
            selected_memory_doc: None,
            drag_task: None,
            selected_handoff_task: None,
            model_base_url: String::new(),
            model_name: String::new(),
            model_api_key: String::new(),
            model_has_key: false,
            model_settings_loaded: false,
            assistant_input: String::new(),
            assistant_messages: Vec::new(),
            assistant_busy: false,
            assistant_error: None,
            assistant_allow_writes: true,
            assistant_activity: None,
            assistant_trace: Vec::new(),
            assistant_input_focus: false,
            assistant_dock_open: false,
            assistant_dock_big: false,
            assistant_history_loaded: false,
            profile_busy: false,
            setup_modal: None,
            history_modal: None,
            restore_modal: None,
            new_task_modal: None,
            new_branch_modal: None,
            task_edit_modal: None,
            branch_edit_modal: None,
            project_picker_modal: None,
            project_edit_modal: None,
            toast: None,
            worker_tx,
            worker_rx,
        }
    }

    pub(crate) fn send(&mut self, command: HubCommand) {
        let _ = self.worker_tx.send(command);
    }

    fn open_palette(&mut self) {
        self.palette_open = true;
        self.palette_query.clear();
        self.palette_selected = 0;
    }

    fn open_project_picker(&mut self) {
        let projects = self
            .state
            .as_ref()
            .map(|state| state.projects.clone())
            .unwrap_or_default();
        self.project_picker_modal = Some(ProjectPickerModal {
            projects,
            name: String::new(),
            description: String::new(),
            busy: false,
            error: None,
        });
    }

    fn open_project_edit(&mut self, project: Project) {
        let (task_count, can_delete) = self
            .state
            .as_ref()
            .map(|state| {
                (
                    state
                        .tasks
                        .iter()
                        .filter(|task| task.project_id == project.id)
                        .count(),
                    state.projects.len() > 1,
                )
            })
            .unwrap_or((0, false));
        self.project_picker_modal = None;
        self.project_edit_modal = Some(ProjectEditModal {
            project_id: project.id,
            name: project.name,
            description: project.description,
            task_count,
            can_delete,
            busy: false,
            error: None,
            confirm_delete: false,
        });
    }

    fn apply_palette_selection(&mut self, selection: PaletteSelection) {
        match selection {
            PaletteSelection::Task(title) => {
                self.page = Page::Tasks;
                self.selected_branch = None;
                self.search = title;
            }
            PaletteSelection::Memory(title) => {
                self.page = Page::Memory;
                self.search = title;
            }
            PaletteSelection::Agent(name) => {
                self.page = Page::Agents;
                self.search = name;
            }
        }
        self.palette_open = false;
        self.palette_query.clear();
    }

    pub(crate) fn model_config(&self) -> ModelConfig {
        ModelConfig {
            protocol: "openai".to_string(),
            base_url: self.model_base_url.clone(),
            model: self.model_name.clone(),
            api_key: self.model_api_key.clone(),
        }
    }

    pub(crate) fn open_setup(&mut self, agent: &Agent) {
        self.setup_modal = Some(SetupModal {
            agent_id: agent.id.clone(),
            agent_name: agent.name.clone(),
            setup: None,
            error: None,
        });
        self.send(HubCommand::LoadSetup {
            agent_id: agent.id.clone(),
        });
    }

    pub(crate) fn open_memory_history(&mut self, doc_id: &str, title: &str) {
        self.history_modal = Some(HistoryModal {
            doc_id: doc_id.to_string(),
            title: title.to_string(),
            versions: None,
            selected: 0,
            error: None,
        });
        self.send(HubCommand::LoadMemoryHistory {
            doc_id: doc_id.to_string(),
        });
    }

    pub(crate) fn open_restore_modal(&mut self, state: &AppState) {
        let mut workspaces: Vec<String> = state
            .memory_docs
            .iter()
            .filter(|doc| doc.source_id == "myagents")
            .map(|doc| doc.workspace.clone())
            .collect();
        workspaces.sort();
        workspaces.dedup();
        if workspaces.is_empty() {
            self.toast = Some((
                "还没有可写回的 MyAgents 记忆；请先采集或导入记忆".to_string(),
                Instant::now(),
            ));
            return;
        }
        self.restore_modal = Some(RestoreModal {
            workspaces,
            selected: 0,
            target_dir: String::new(),
            busy: false,
            error: None,
            result: None,
        });
    }

    pub(crate) fn open_new_task(&mut self, state: &AppState) {
        if state.branches.is_empty() {
            self.toast = Some((
                "还没有工作线，无法创建任务；请先让 Hub 初始化工作区".to_string(),
                Instant::now(),
            ));
            return;
        }
        let branches: Vec<(String, String, String)> = state
            .branches
            .iter()
            .map(|branch| {
                (
                    branch.id.clone(),
                    branch.name.clone(),
                    branch.project_id.clone(),
                )
            })
            .collect();
        let selected = self
            .selected_branch
            .as_ref()
            .and_then(|id| branches.iter().position(|branch| &branch.0 == id))
            .unwrap_or(0);
        self.new_task_modal = Some(NewTaskModal {
            title: String::new(),
            branches,
            selected,
            priority: Priority::Medium,
            busy: false,
            error: None,
        });
    }

    pub(crate) fn open_new_branch(&mut self, state: &AppState) {
        let Some(project) = state.projects.first() else {
            self.toast = Some((
                "还没有工作区，无法创建工作线".to_string(),
                Instant::now(),
            ));
            return;
        };
        self.new_branch_modal = Some(NewBranchModal {
            project_id: project.id.clone(),
            name: String::new(),
            description: String::new(),
            busy: false,
            error: None,
        });
    }

    pub(crate) fn open_task_edit(&mut self, state: &AppState, task: &Task) {
        let driver_name = task.driver_agent.as_deref().map(|id| {
            state
                .agents
                .iter()
                .find(|agent| agent.id == id)
                .map(|agent| agent.name.clone())
                .unwrap_or_else(|| id.to_string())
        });
        let depends_on: Vec<String> = state
            .task_dependencies
            .iter()
            .filter(|dependency| dependency.task_id == task.id)
            .map(|dependency| dependency.depends_on_task_id.clone())
            .collect();
        let mut dependency_options: Vec<(String, String, String)> = state
            .tasks
            .iter()
            .filter(|candidate| candidate.id != task.id)
            .map(|candidate| {
                (
                    candidate.id.clone(),
                    candidate.title.clone(),
                    candidate.status.label().to_string(),
                )
            })
            .collect();
        dependency_options.sort_by_key(|(_, _, status)| if status == "已完成" { 1 } else { 0 });
        self.task_edit_modal = Some(TaskEditModal {
            task_id: task.id.clone(),
            title: task.title.clone(),
            summary: task.summary.clone(),
            next_action: task.next_action.clone().unwrap_or_default(),
            priority: task.priority,
            busy: false,
            error: None,
            confirm_delete: false,
            driver_name,
            dependency_options,
            depends_on,
        });
    }

    pub(crate) fn open_edit_branch(&mut self, state: &AppState) {
        let Some(branch) = self
            .selected_branch
            .as_deref()
            .and_then(|id| state.branches.iter().find(|branch| branch.id == id))
        else {
            self.toast = Some((
                "请先选择一条工作线".to_string(),
                Instant::now(),
            ));
            return;
        };
        let task_count = state
            .tasks
            .iter()
            .filter(|task| task.branch_id == branch.id)
            .count();
        self.branch_edit_modal = Some(BranchEditModal {
            branch_id: branch.id.clone(),
            name: branch.name.clone(),
            description: branch.description.clone(),
            color: branch.color.clone(),
            task_count,
            busy: false,
            error: None,
            confirm_delete: false,
        });
    }

    fn drain_events(&mut self) {
        while let Ok(event) = self.worker_rx.try_recv() {
            match event {
                HubEvent::State(state) => {
                    if !self.model_settings_loaded {
                        self.model_settings_loaded = true;
                        self.send(HubCommand::LoadModelSettings);
                    }
                    if self.selected_memory_doc.is_none() {
                        self.selected_memory_doc =
                            state.memory_docs.first().map(|doc| doc.id.clone());
                    }
                    self.state = Some(*state);
                    self.hub_error = None;
                    if let Some(modal) = &mut self.project_picker_modal {
                        if let Some(state) = &self.state {
                            modal.projects = state.projects.clone();
                        }
                    }
                    if let Some(modal) = &mut self.project_edit_modal {
                        if let Some(state) = &self.state {
                            modal.task_count = state
                                .tasks
                                .iter()
                                .filter(|task| task.project_id == modal.project_id)
                                .count();
                            modal.can_delete = state.projects.len() > 1;
                        }
                    }
                }
                HubEvent::Error(message) => {
                    self.hub_error = Some(message);
                }
                HubEvent::ActionError(message) => {
                    self.toast = Some((message, Instant::now()));
                }
                HubEvent::Toast(message) => {
                    self.toast = Some((message, Instant::now()));
                }
                HubEvent::Setup(setup) => {
                    if let Some(modal) = &mut self.setup_modal {
                        modal.setup = Some(setup);
                        modal.error = None;
                    }
                }
                HubEvent::SetupFailed(message) => {
                    if let Some(modal) = &mut self.setup_modal {
                        modal.error = Some(message);
                    }
                }
                HubEvent::AssistantDelta(content) => {
                    self.assistant_busy = true;
                    let append = matches!(
                        self.assistant_messages.last(),
                        Some(last) if last.role == "assistant"
                    );
                    if append {
                        if let Some(last) = self.assistant_messages.last_mut() {
                            last.content.push_str(&content);
                        }
                    } else {
                        self.assistant_messages.push(ChatMessage {
                            role: "assistant".to_string(),
                            content,
                        });
                    }
                }
                HubEvent::AssistantReset => {
                    if let Some(last) = self.assistant_messages.last_mut() {
                        if last.role == "assistant" {
                            last.content.clear();
                        }
                    }
                }
                HubEvent::AssistantTool {
                    name,
                    status,
                    summary,
                    ok,
                } => match status.as_str() {
                    "started" => {
                        self.assistant_activity = Some(summary);
                    }
                    "finished" => {
                        self.assistant_activity = None;
                        self.assistant_trace.push(ToolTrace { name, ok, summary });
                    }
                    _ => {}
                },
                HubEvent::AssistantReply { reply, model } => {
                    let _ = model;
                    self.assistant_busy = false;
                    self.assistant_activity = None;
                    self.assistant_error = None;
                    let draft = match self.assistant_messages.last() {
                        Some(last) if last.role == "assistant" => Some(last.content.clone()),
                        _ => None,
                    };
                    // `reply` is authoritative; fall back to the streamed draft
                    // when the terminal event carried no text.
                    let final_reply = if reply.trim().is_empty() {
                        draft.unwrap_or_default()
                    } else {
                        reply
                    };
                    if let Some(last) = self.assistant_messages.last_mut() {
                        if last.role == "assistant" {
                            last.content = final_reply;
                        } else {
                            self.assistant_messages.push(ChatMessage {
                                role: "assistant".to_string(),
                                content: final_reply,
                            });
                        }
                    } else {
                        self.assistant_messages.push(ChatMessage {
                            role: "assistant".to_string(),
                            content: final_reply,
                        });
                    }
                    // Never leave an empty assistant bubble behind.
                    if self.assistant_messages.last().is_some_and(|message| {
                        message.role == "assistant" && message.content.trim().is_empty()
                    }) {
                        self.assistant_messages.pop();
                        self.assistant_error =
                            Some("模型没有返回任何内容，请稍后重试。".to_string());
                    }
                    // A turn may have created/updated tasks: refresh board data.
                    self.send(HubCommand::Refresh);
                }
                HubEvent::AssistantFailed(message) => {
                    self.assistant_busy = false;
                    self.assistant_activity = None;
                    self.assistant_error = Some(message);
                    if self.assistant_messages.last().is_some_and(|message| {
                        message.role == "assistant" && message.content.trim().is_empty()
                    }) {
                        self.assistant_messages.pop();
                    }
                }
                HubEvent::AssistantHistory(messages) => {
                    self.assistant_messages = messages;
                    self.assistant_busy = false;
                    self.assistant_trace.clear();
                    self.assistant_activity = None;
                    self.assistant_error = None;
                }
                HubEvent::AssistantHistoryCleared => {
                    self.assistant_messages.clear();
                    self.assistant_busy = false;
                    self.assistant_error = None;
                    self.assistant_trace.clear();
                    self.assistant_activity = None;
                    self.toast = Some(("对话历史已清空".to_string(), Instant::now()));
                }
                HubEvent::AssistantHistoryFailed(message) => {
                    self.assistant_error = Some(message);
                }
                HubEvent::ProfileGenerated(profile) => {
                    self.profile_busy = false;
                    self.toast = Some((
                        format!("用户画像已更新到 {}", profile.version),
                        Instant::now(),
                    ));
                }
                HubEvent::ProfileFailed(message) => {
                    self.profile_busy = false;
                    self.toast = Some((
                        format!("画像生成失败：{message}"),
                        Instant::now(),
                    ));
                }
                HubEvent::ModelSettings(settings) => {
                    self.model_base_url = settings.base_url;
                    self.model_name = settings.model;
                    self.model_has_key = settings.has_key;
                }
                HubEvent::MemoryHistory { doc_id, versions } => {
                    if let Some(modal) = &mut self.history_modal {
                        if modal.doc_id == doc_id {
                            modal.versions = Some(versions);
                            modal.selected = 0;
                            modal.error = None;
                        }
                    }
                }
                HubEvent::MemoryHistoryFailed { doc_id, message } => {
                    if let Some(modal) = &mut self.history_modal {
                        if modal.doc_id == doc_id {
                            modal.error = Some(message);
                        }
                    }
                }
                HubEvent::RestoreFinished(message) => {
                    if let Some(modal) = &mut self.restore_modal {
                        modal.busy = false;
                        modal.error = None;
                        modal.result = Some(message);
                    }
                }
                HubEvent::RestoreFailed(message) => {
                    if let Some(modal) = &mut self.restore_modal {
                        modal.busy = false;
                        modal.error = Some(message);
                    }
                }
                HubEvent::TaskCreated(title) => {
                    self.new_task_modal = None;
                    self.toast = Some((format!("任务已创建：{title}"), Instant::now()));
                }
                HubEvent::CreateTaskFailed(message) => {
                    if let Some(modal) = &mut self.new_task_modal {
                        modal.busy = false;
                        modal.error = Some(message);
                    }
                }
                HubEvent::BranchCreated(branch) => {
                    self.new_branch_modal = None;
                    self.selected_branch = Some(branch.id.clone());
                    self.toast = Some((
                        format!("工作线已创建：{}", branch.name),
                        Instant::now(),
                    ));
                }
                HubEvent::CreateBranchFailed(message) => {
                    if let Some(modal) = &mut self.new_branch_modal {
                        modal.busy = false;
                        modal.error = Some(message);
                    }
                }
                HubEvent::ProjectCreated(project) => {
                    self.project_picker_modal = None;
                    self.selected_project = Some(project.id.clone());
                    self.selected_branch = None;
                    self.search.clear();
                    self.toast = Some((
                        format!("工作区已创建：{}", project.name),
                        Instant::now(),
                    ));
                }
                HubEvent::ProjectCreateFailed(message) => {
                    if let Some(modal) = &mut self.project_picker_modal {
                        modal.busy = false;
                        modal.error = Some(message);
                    }
                }
                HubEvent::ProjectUpdated(project) => {
                    self.project_edit_modal = None;
                    self.toast = Some((
                        format!("工作区已更新：{}", project.name),
                        Instant::now(),
                    ));
                }
                HubEvent::ProjectDeleted(project) => {
                    self.project_edit_modal = None;
                    if self.selected_project.as_deref() == Some(project.id.as_str()) {
                        self.selected_project = self.state.as_ref().and_then(|state| {
                            state
                                .projects
                                .iter()
                                .find(|candidate| candidate.id != project.id)
                                .map(|candidate| candidate.id.clone())
                        });
                        self.selected_branch = None;
                        self.search.clear();
                    }
                    self.toast = Some((
                        format!("已删除工作区：{}", project.name),
                        Instant::now(),
                    ));
                }
                HubEvent::ProjectOperationFailed(message) => {
                    if let Some(modal) = &mut self.project_edit_modal {
                        modal.busy = false;
                        modal.error = Some(message);
                    }
                }
                HubEvent::BranchUpdated(branch) => {
                    self.branch_edit_modal = None;
                    self.selected_branch = Some(branch.id.clone());
                    self.toast = Some((
                        format!("工作线已更新：{}", branch.name),
                        Instant::now(),
                    ));
                }
                HubEvent::BranchDeleted(name) => {
                    self.branch_edit_modal = None;
                    self.selected_branch = None;
                    self.toast = Some((format!("已删除工作线：{name}"), Instant::now()));
                }
                HubEvent::BranchMoved(name) => {
                    self.branch_edit_modal = None;
                    self.toast = Some((
                        format!("工作线顺序已更新：{name}"),
                        Instant::now(),
                    ));
                }
                HubEvent::BranchOperationFailed(message) => {
                    if let Some(modal) = &mut self.branch_edit_modal {
                        modal.busy = false;
                        modal.error = Some(message);
                    }
                }
                HubEvent::TaskUpdated(title) => {
                    self.task_edit_modal = None;
                    self.toast = Some((format!("任务已更新：{title}"), Instant::now()));
                }
                HubEvent::TaskUpdateFailed(message) => {
                    if let Some(modal) = &mut self.task_edit_modal {
                        modal.busy = false;
                        modal.error = Some(message);
                    }
                }
                HubEvent::TaskDeleted(title) => {
                    self.task_edit_modal = None;
                    self.toast = Some((format!("任务已删除：{title}"), Instant::now()));
                }
                HubEvent::TaskDeleteFailed(message) => {
                    if let Some(modal) = &mut self.task_edit_modal {
                        modal.busy = false;
                        modal.error = Some(message);
                    }
                }
                HubEvent::TaskDriverReleased(title) => {
                    self.task_edit_modal = None;
                    self.toast = Some((
                        format!("已释放任务执行者：{title}"),
                        Instant::now(),
                    ));
                }
                HubEvent::TaskDriverReleaseFailed(message) => {
                    if let Some(modal) = &mut self.task_edit_modal {
                        modal.busy = false;
                        modal.error = Some(message);
                    }
                }
            }
        }
        if let Some((_, at)) = &self.toast {
            if at.elapsed() > Duration::from_secs(4) {
                self.toast = None;
            }
        }
    }

    fn sidebar(&mut self, ui: &mut Ui, state: &AppState) {
        let full_rect = ui.max_rect();
        paint_sidebar_texture(ui.painter(), full_rect);
        let content_rect = full_rect.shrink2(Vec2::new(18.0, 16.0));
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(content_rect)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_width(content_rect.width());

        // Brand
        child.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
            icons::paint_brand_mark(ui.painter(), rect);
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.add_space(2.0);
                ui.label(
                    RichText::new("Trellis")
                        .font(display(23.0))
                        .color(SIDEBAR_TEXT),
                );
                ui.label(
                    RichText::new("AGENT CONTINUITY HUB")
                        .font(font(8.0))
                        .color(alpha(SIDEBAR_MUTED, 190)),
                );
            });
        });

        child.add_space(16.0);
        // Workspace chip
        let project = state.projects.first();
        let project_name = project
            .map(|project| project.name.clone())
            .unwrap_or_else(|| "尚未创建工作区".into());
        let project_meta = if state.projects.is_empty() {
            "接入 Agent 后开始".to_string()
        } else {
            format!(
                "{} 条工作线 · {} 个任务",
                state.branches.len(),
                state.tasks.len()
            )
        };
        let project_accent = project
            .map(|project| color(&project.accent))
            .unwrap_or(MINT_DARK);
        let (chip_rect, _) =
            child.allocate_exact_size(Vec2::new(child.available_width(), 56.0), Sense::hover());
        child.painter().rect_filled(
            chip_rect,
            CornerRadius::same(15),
            SIDEBAR_2,
        );
        child.painter().rect_stroke(
            chip_rect,
            CornerRadius::same(15),
            Stroke::new(1.0, alpha(CREAM, 12)),
            StrokeKind::Inside,
        );
        let mut chip = child.new_child(
            UiBuilder::new()
                .max_rect(chip_rect.shrink2(Vec2::new(12.0, 9.0)))
                .layout(Layout::left_to_right(Align::Center)),
        );
        let (glyph_rect, _) = chip.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
        chip.painter()
            .circle_filled(glyph_rect.center(), 14.0, alpha(project_accent, 55));
        icons::paint(
            chip.painter(),
            Rect::from_center_size(glyph_rect.center(), Vec2::splat(16.0)),
            Icon::Folder,
            SIDEBAR_TEXT,
        );
        chip.add_space(9.0);
        chip.vertical(|ui| {
            ui.add_space(1.0);
            ui.add(
                Label::new(
                    RichText::new(truncate(&project_name, 17))
                        .font(font(12.2))
                        .color(SIDEBAR_TEXT),
                )
                .selectable(false),
            );
            ui.label(
                RichText::new(project_meta)
                    .font(font(9.8))
                    .color(SIDEBAR_MUTED),
            );
        });

        child.add_space(18.0);

        let active_count = state
            .tasks
            .iter()
            .filter(|task| task.status != hub_core::TaskStatus::Done)
            .count();
        let pending_memory = state
            .inbox
            .iter()
            .filter(|item| item.kind == hub_core::InboxKind::Memory)
            .count();
        let items: [(Page, Option<String>); 6] = [
            (Page::Dashboard, None),
            (
                Page::Tasks,
                if active_count > 0 {
                    Some(active_count.to_string())
                } else {
                    None
                },
            ),
            (
                Page::Handoff,
                None,
            ),
            (
                Page::Memory,
                if pending_memory > 0 {
                    Some(pending_memory.to_string())
                } else {
                    None
                },
            ),
            (
                Page::Agents,
                if state.agents.is_empty() {
                    None
                } else {
                    Some(state.agents.len().to_string())
                },
            ),
            (Page::Settings, None),
        ];
        for (page, badge) in items {
            let selected = self.page == page;
            let response = nav_item(
                &mut child,
                page.icon(),
                page.label(),
                badge.as_deref(),
                selected,
            );
            if response.clicked() {
                self.page = page;
                self.drag_task = None;
            }
            child.add_space(3.0);
        }

        // Footer
        let online = self.hub_error.is_none();
        let endpoint = state.server.endpoint.clone();
        let mut copied = false;
        let footer_height = 74.0 + 12.0 + 34.0;
        let footer_rect = Rect::from_min_size(
            Pos2::new(content_rect.left(), content_rect.bottom() - footer_height),
            Vec2::new(content_rect.width(), footer_height),
        );
        let mut footer = ui.new_child(
            UiBuilder::new()
                .max_rect(footer_rect)
                .layout(Layout::top_down(Align::Min)),
        );
        footer.set_width(content_rect.width());
        if hub_status_card(&mut footer, state, online).clicked() {
            copied = true;
        }
        footer.add_space(12.0);
        sidebar_footer(&mut footer);
        if copied {
            ui.ctx().copy_text(endpoint);
            self.toast = Some(("已复制本地 MCP 端点".into(), Instant::now()));
        }
    }

    fn topbar(&mut self, ui: &mut Ui, state: &AppState) {
        let online = self.hub_error.is_none();
        ui.horizontal_centered(|ui| {
            // Left: workspace marker
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
            icons::paint(ui.painter(), rect, Icon::Folder, MUTED);
            ui.add_space(5.0);
            let name = state
                .projects
                .first()
                .map(|project| project.name.clone())
                .unwrap_or_else(|| "Trellis".into());
            ui.label(
                RichText::new(truncate(&name, 34))
                    .font(font(12.6))
                    .color(MUTED),
            );
            ui.add_space(10.0);
            if widgets::small_button(ui, "切换项目", widgets::ButtonKind::Ghost)
                .on_hover_text("切换或新建工作区")
                .clicked()
            {
                self.open_project_picker();
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                widgets::user_avatar(ui, 30.0);
                ui.add_space(10.0);
                if widgets::icon_button(
                    ui,
                    Icon::Assistant,
                    34.0,
                    SURFACE,
                    INK,
                    "打开助手",
                )
                .clicked()
                {
                    self.page = Page::Dashboard;
                    self.assistant_dock_open = true;
                    self.assistant_input_focus = true;
                }
                ui.add_space(8.0);
                if state.server.demo {
                    widgets::badge_with_dot(
                        ui,
                        "示例数据",
                        mix(GOLD, INK, 0.25),
                        GOLD_SOFT,
                        Some(GOLD),
                    );
                    ui.add_space(8.0);
                }
                if !online {
                    widgets::badge_with_dot(
                        ui,
                        "Hub 重连中",
                        mix(TERRA, INK, 0.2),
                        TERRA_SOFT,
                        Some(TERRA),
                    );
                    ui.add_space(8.0);
                }
                search_box(ui, &mut self.search);
                ui.add_space(6.0);
                if widgets::small_button(ui, "全局搜索", ButtonKind::Ghost)
                    .on_hover_text("搜索全部任务、记忆与 Agent（Ctrl+K）")
                    .clicked()
                {
                    self.open_palette();
                }
            });
        });
    }

    fn connection_screen(&mut self, ui: &mut Ui) {
        let error = self.hub_error.clone();
        let mut retry = false;
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.14).max(36.0));
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(78.0), Sense::hover());
            ui.painter().add(
                soft_shadow().as_shape(
                    Rect::from_center_size(rect.center(), Vec2::splat(70.0)),
                    CornerRadius::same(22),
                ),
            );
            icons::paint_brand_mark(
                ui.painter(),
                Rect::from_center_size(rect.center(), Vec2::splat(70.0)),
            );
            ui.add_space(16.0);
            ui.label(
                RichText::new("Trellis")
                    .font(display(44.0))
                    .color(INK),
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new("AGENT TASK & MEMORY HUB")
                    .font(font(9.6))
                    .color(FAINT)
                    .strong(),
            );
            ui.add_space(10.0);
            ui.label(
                RichText::new("把散落的进展，接成一条线。")
                    .font(font(14.0))
                    .color(MUTED),
            );
            ui.add_space(28.0);

            if let Some(error) = error {
                widgets::badge_with_dot(
                    ui,
                    "等待本地 Hub",
                    mix(GOLD, INK, 0.25),
                    GOLD_SOFT,
                    Some(GOLD),
                );
                ui.add_space(10.0);
                widgets::label_wrapped(
                    ui,
                    "Trellis 需要一个本机常驻的 hubd 服务。它只监听 loopback，任务、记忆和令牌都留在这台机器上。",
                    12.4,
                    MUTED,
                );
                ui.add_space(10.0);
                command_chip(ui, "cargo run -p hubd -- --demo");
                ui.add_space(5.0);
                ui.label(
                    RichText::new("演示用上面的命令；正式使用去掉 --demo。")
                        .font(font(10.4))
                        .color(FAINT),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new(error)
                        .font(font(10.2))
                        .color(FAINT),
                );
                ui.add_space(16.0);
                if widgets::pill_button(ui, "重新连接", ButtonKind::Primary, Some(Icon::ArrowRight))
                    .clicked()
                {
                    retry = true;
                }
            } else {
                loading_dots(ui, 100.0);
                ui.add_space(10.0);
                ui.label(
                    RichText::new("正在连接本地 Hub…")
                        .font(font(12.2))
                        .color(MUTED),
                );
            }
        });
        if retry {
            self.send(HubCommand::Refresh);
        }
    }

    fn draw_setup_modal(&mut self, ctx: &egui::Context) {
        let Some(mut modal) = self.setup_modal.take() else {
            return;
        };
        let mut close = false;
        let mut copy = false;
        let mut retry = false;
        let screen = ctx.content_rect();
        egui::Area::new(Id::unique("trellis-setup-backdrop"))
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, response) =
                    ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(104));
                if response.clicked() {
                    close = true;
                }
            });
        egui::Area::new(Id::unique("trellis-setup-modal"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(22))
                    .inner_margin(Margin::same(24))
                    .shadow(soft_shadow())
                    .show(ui, |ui| {
                        ui.set_width(660.0);
                        ui.horizontal_top(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(format!("{} · 接入配置", modal.agent_name))
                                        .font(display(25.0))
                                        .color(INK),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                if widgets::icon_button(
                                    ui,
                                    Icon::Close,
                                    30.0,
                                    alpha(INK, 6),
                                    MUTED,
                                    "关闭",
                                )
                                .clicked()
                                {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(8.0);
                        widgets::label_wrapped(
                            ui,
                            "把这个 MCP 服务加入 Agent，之后它就能读写同一份任务与记忆。令牌已包含在配置片段里，请只保存在本机。",
                            12.3,
                            MUTED,
                        );
                        ui.add_space(14.0);
                        if let Some(setup) = &modal.setup {
                            Frame::new()
                                .fill(Color32::from_rgb(22, 36, 30))
                                .corner_radius(CornerRadius::same(14))
                                .inner_margin(Margin::same(14))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    egui::ScrollArea::vertical()
                                        .max_height(250.0)
                                        .auto_shrink([false, true])
                                        .show(ui, |ui| {
                                            ui.add(
                                                Label::new(
                                                    RichText::new(&setup.snippet)
                                                        .font(mono(11.0))
                                                        .color(Color32::from_rgb(233, 228, 214)),
                                                )
                                                .wrap()
                                                .selectable(true),
                                            );
                                        });
                                });
                            ui.add_space(12.0);
                            for (index, instruction) in setup.instructions.iter().enumerate() {
                                ui.horizontal_top(|ui| {
                                    ui.label(
                                        RichText::new(format!("{:02}", index + 1))
                                            .font(font(10.2))
                                            .color(TERRA),
                                    );
                                    ui.add_space(6.0);
                                    ui.add(
                                        Label::new(
                                            RichText::new(instruction)
                                                .font(font(12.0))
                                                .color(TEXT),
                                        )
                                        .wrap()
                                        .selectable(false),
                                    );
                                });
                                ui.add_space(6.0);
                            }
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                if widgets::pill_button(
                                    ui,
                                    "复制配置",
                                    ButtonKind::Primary,
                                    Some(Icon::Copy),
                                )
                                .clicked()
                                {
                                    copy = true;
                                }
                                if widgets::pill_button(ui, "完成", ButtonKind::Secondary, None)
                                    .clicked()
                                {
                                    close = true;
                                }
                            });
                        } else if let Some(error) = &modal.error {
                            ui.add_space(10.0);
                            widgets::label_wrapped(ui, error, 12.4, DANGER);
                            ui.add_space(16.0);
                            ui.horizontal(|ui| {
                                if widgets::pill_button(
                                    ui,
                                    "重试",
                                    ButtonKind::Primary,
                                    Some(Icon::ArrowRight),
                                )
                                .clicked()
                                {
                                    retry = true;
                                }
                                if widgets::pill_button(ui, "关闭", ButtonKind::Secondary, None)
                                    .clicked()
                                {
                                    close = true;
                                }
                            });
                        } else {
                            ui.add_space(16.0);
                            loading_dots(ui, 110.0);
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new("正在生成接入配置…")
                                    .font(font(12.2))
                                    .color(MUTED),
                            );
                        }
                    });
            });

        if retry {
            modal.setup = None;
            modal.error = None;
            let _ = self.worker_tx.send(HubCommand::LoadSetup {
                agent_id: modal.agent_id.clone(),
            });
        }
        if copy {
            if let Some(setup) = &modal.setup {
                ctx.copy_text(setup.snippet.clone());
                self.toast = Some(("已复制接入配置（包含令牌）".into(), Instant::now()));
            }
        }
        if !close {
            self.setup_modal = Some(modal);
        }
    }

    fn draw_memory_history_modal(&mut self, ctx: &egui::Context) {
        let Some(mut modal) = self.history_modal.take() else {
            return;
        };
        let mut close = false;
        let screen = ctx.content_rect();
        egui::Area::new(Id::unique("trellis-history-backdrop"))
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(104));
                if response.clicked() {
                    close = true;
                }
            });
        egui::Area::new(Id::unique("trellis-history-modal"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(22))
                    .inner_margin(Margin::same(24))
                    .shadow(soft_shadow())
                    .show(ui, |ui| {
                        ui.set_width(820.0);
                        ui.horizontal_top(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(format!("版本历史 · {}", modal.title))
                                        .font(display(23.0))
                                        .color(INK),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                if widgets::icon_button(
                                    ui,
                                    Icon::Close,
                                    30.0,
                                    alpha(INK, 6),
                                    MUTED,
                                    "关闭",
                                )
                                .clicked()
                                {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(8.0);
                        widgets::label_wrapped(
                            ui,
                            "同一来源路径的全部不可变副本，最新在前。正文是当时保存的原文，不会被派生整理改写。",
                            12.0,
                            MUTED,
                        );
                        ui.add_space(12.0);
                        if let Some(versions) = modal.versions.clone() {
                            if versions.is_empty() {
                                ui.label(
                                    RichText::new("还没有历史版本")
                                        .font(font(12.4))
                                        .color(MUTED),
                                );
                            } else {
                                let selected = modal.selected.min(versions.len() - 1);
                                let left_w = 240.0;
                                ui.horizontal_top(|ui| {
                                    ui.vertical(|ui| {
                                        ui.set_width(left_w);
                                        for (index, version) in versions.iter().enumerate() {
                                            let label = format!(
                                                "{} · {}",
                                                version.snapshot_label,
                                                relative_time(&version.captured_at)
                                            );
                                            if ui
                                                .selectable_label(
                                                    selected == index,
                                                    RichText::new(label)
                                                        .font(font(11.2))
                                                        .color(TEXT),
                                                )
                                                .clicked()
                                            {
                                                modal.selected = index;
                                            }
                                            ui.add_space(2.0);
                                        }
                                    });
                                    ui.add_space(16.0);
                                    ui.vertical(|ui| {
                                        ui.set_width(ui.available_width());
                                        let version = &versions[selected];
                                        ui.horizontal_wrapped(|ui| {
                                            widgets::badge(
                                                ui,
                                                &version.snapshot_label,
                                                mix(MINT_DARK, INK, 0.25),
                                                MINT_SOFT,
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "{} · {} 字",
                                                    relative_time(&version.captured_at),
                                                    version.content.chars().count()
                                                ))
                                                .font(font(10.4))
                                                .color(FAINT),
                                            );
                                        });
                                        ui.add_space(4.0);
                                        ui.add(
                                            Label::new(
                                                RichText::new(format!(
                                                    "{} · SHA-256 {}",
                                                    version.rel_path,
                                                    &version.sha256.chars().take(12).collect::<String>()
                                                ))
                                                .font(mono(10.0))
                                                .color(FAINT),
                                            )
                                            .wrap()
                                            .selectable(false),
                                        );
                                        ui.add_space(8.0);
                                        Frame::new()
                                            .fill(SURFACE_2)
                                            .corner_radius(CornerRadius::same(14))
                                            .inner_margin(Margin::same(14))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                egui::ScrollArea::vertical()
                                                    .id_salt("history-version-content")
                                                    .max_height(360.0)
                                                    .auto_shrink([false, false])
                                                    .show(ui, |ui| {
                                                        ui.set_width(ui.available_width());
                                                        crate::views::memory::markdown_light(
                                                            ui,
                                                            &version.content,
                                                        );
                                                    });
                                            });
                                    });
                                });
                            }
                        } else if let Some(error) = &modal.error {
                            ui.add_space(6.0);
                            widgets::label_wrapped(ui, error, 12.2, DANGER);
                        } else {
                            ui.add_space(16.0);
                            loading_dots(ui, 110.0);
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new("正在读取版本历史…")
                                    .font(font(12.2))
                                    .color(MUTED),
                            );
                        }
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if widgets::pill_button(ui, "关闭", ButtonKind::Secondary, None).clicked()
                            {
                                close = true;
                            }
                        });
                    });
            });
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            close = true;
        }
        if !close {
            self.history_modal = Some(modal);
        }
    }

    fn draw_branch_edit_modal(&mut self, ctx: &egui::Context) {
        let Some(mut modal) = self.branch_edit_modal.take() else {
            return;
        };
        let mut close = false;
        let mut save = false;
        let mut delete = false;
        let mut move_direction: Option<&'static str> = None;
        let screen = ctx.content_rect();
        egui::Area::new(Id::unique("trellis-branch-edit-backdrop"))
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(104));
                if response.clicked() && !modal.busy {
                    close = true;
                }
            });
        egui::Area::new(Id::unique("trellis-branch-edit-modal"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(22))
                    .inner_margin(Margin::same(24))
                    .shadow(soft_shadow())
                    .show(ui, |ui| {
                        ui.set_width(540.0);
                        ui.horizontal_top(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("编辑工作线")
                                        .font(display(25.0))
                                        .color(INK),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                if widgets::icon_button(
                                    ui,
                                    Icon::Close,
                                    30.0,
                                    alpha(INK, 6),
                                    MUTED,
                                    "关闭",
                                )
                                .clicked()
                                    && !modal.busy
                                {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(8.0);
                        widgets::label_wrapped(
                            ui,
                            "修改名称与描述，或删除一条已经清空的工作线。删除不会影响其他工作线。",
                            12.0,
                            MUTED,
                        );
                        ui.add_space(14.0);
                        ui.label(
                            RichText::new("名称")
                                .font(font(10.8))
                                .color(FAINT)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            TextEdit::singleline(&mut modal.name)
                                .font(font(12.4))
                                .text_color(TEXT)
                                .frame(
                                    Frame::new()
                                        .fill(SURFACE_2)
                                        .stroke(Stroke::new(1.0, BORDER))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(12, 8)),
                                ),
                        );
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new("描述（可选）")
                                .font(font(10.8))
                                .color(FAINT)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            TextEdit::singleline(&mut modal.description)
                                .font(font(12.0))
                                .text_color(TEXT)
                                .frame(
                                    Frame::new()
                                        .fill(SURFACE_2)
                                        .stroke(Stroke::new(1.0, BORDER))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(12, 8)),
                                ),
                        );
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new("颜色")
                                .font(font(10.8))
                                .color(FAINT)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            for hex in ["#D86A46", "#C49135", "#5B7CD3", "#6F8F77", "#A37B5B"] {
                                let selected = modal.color.eq_ignore_ascii_case(hex);
                                let (rect, response) = ui.allocate_exact_size(
                                    Vec2::splat(28.0),
                                    Sense::click(),
                                );
                                let swatch = color(hex);
                                if response.hovered() {
                                    ui.painter().circle_filled(
                                        rect.center(),
                                        13.0,
                                        alpha(swatch, 80),
                                    );
                                }
                                ui.painter().circle_filled(
                                    rect.center(),
                                    if selected { 11.0 } else { 9.0 },
                                    swatch,
                                );
                                if selected {
                                    ui.painter().circle_stroke(
                                        rect.center(),
                                        13.0,
                                        Stroke::new(1.6, swatch),
                                    );
                                }
                                if response.on_hover_text(hex).clicked() {
                                    modal.color = hex.to_string();
                                }
                            }
                        });
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("顺序")
                                    .font(font(10.8))
                                    .color(FAINT)
                                    .strong(),
                            );
                            ui.add_space(4.0);
                            if widgets::small_button(
                                ui,
                                "↑ 上移",
                                widgets::ButtonKind::Secondary,
                            )
                            .clicked()
                                && !modal.busy
                            {
                                modal.busy = true;
                                move_direction = Some("up");
                            }
                            ui.add_space(4.0);
                            if widgets::small_button(
                                ui,
                                "↓ 下移",
                                widgets::ButtonKind::Secondary,
                            )
                            .clicked()
                                && !modal.busy
                            {
                                modal.busy = true;
                                move_direction = Some("down");
                            }
                        });
                        if let Some(error) = &modal.error {
                            ui.add_space(8.0);
                            widgets::label_wrapped(ui, error, 11.6, DANGER);
                        }
                        ui.add_space(16.0);
                        ui.horizontal(|ui| {
                            if widgets::pill_button(
                                ui,
                                if modal.busy { "正在保存…" } else { "保存修改" },
                                ButtonKind::Primary,
                                None,
                            )
                            .clicked()
                            {
                                if !modal.busy {
                                    if modal.name.trim().is_empty() {
                                        modal.error = Some("工作线名称不能为空".to_string());
                                    } else {
                                        modal.busy = true;
                                        modal.error = None;
                                        save = true;
                                    }
                                }
                            }
                            ui.add_space(6.0);
                            if widgets::pill_button(ui, "取消", ButtonKind::Secondary, None).clicked()
                                && !modal.busy
                            {
                                close = true;
                            }
                        });
                        ui.add_space(12.0);
                        widgets::hairline(ui);
                        ui.add_space(10.0);
                        if modal.task_count > 0 {
                            widgets::label_wrapped(
                                ui,
                                &format!(
                                    "这条工作线里还有 {} 个任务；移动或删除任务后才能删除工作线。",
                                    modal.task_count
                                ),
                                11.2,
                                FAINT,
                            );
                        } else if modal.confirm_delete {
                            widgets::label_wrapped(
                                ui,
                                "删除后不可恢复。再次确认要删除这条空工作线吗？",
                                11.2,
                                DANGER,
                            );
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                if widgets::pill_button(
                                    ui,
                                    "确认删除",
                                    ButtonKind::Accent,
                                    None,
                                )
                                .clicked()
                                {
                                    if !modal.busy {
                                        modal.busy = true;
                                        modal.error = None;
                                        delete = true;
                                    }
                                }
                                ui.add_space(6.0);
                                if widgets::pill_button(
                                    ui,
                                    "取消删除",
                                    ButtonKind::Secondary,
                                    None,
                                )
                                .clicked()
                                    && !modal.busy
                                {
                                    modal.confirm_delete = false;
                                }
                            });
                        } else {
                            if widgets::small_button(
                                ui,
                                "删除空工作线",
                                widgets::ButtonKind::Ghost,
                            )
                            .clicked()
                                && !modal.busy
                            {
                                modal.confirm_delete = true;
                            }
                        }
                    });
            });
        if save {
            let _ = self.worker_tx.send(HubCommand::UpdateBranch {
                branch_id: modal.branch_id.clone(),
                name: modal.name.trim().to_string(),
                description: modal.description.trim().to_string(),
                color: modal.color.clone(),
            });
        }
        if delete {
            let _ = self.worker_tx.send(HubCommand::DeleteBranch {
                branch_id: modal.branch_id.clone(),
            });
        }
        if let Some(direction) = move_direction {
            let _ = self.worker_tx.send(HubCommand::MoveBranch {
                branch_id: modal.branch_id.clone(),
                direction: direction.to_string(),
            });
        }
        if close && !modal.busy {
            // closing drops the modal
        } else {
            self.branch_edit_modal = Some(modal);
        }
    }

    fn draw_task_edit_modal(&mut self, ctx: &egui::Context) {
        let Some(mut modal) = self.task_edit_modal.take() else {
            return;
        };
        let mut close = false;
        let mut submit = false;
        let mut delete = false;
        let mut release = false;
        let screen = ctx.content_rect();
        egui::Area::new(Id::unique("trellis-task-edit-backdrop"))
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(104));
                if response.clicked() && !modal.busy {
                    close = true;
                }
            });
        egui::Area::new(Id::unique("trellis-task-edit-modal"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(22))
                    .inner_margin(Margin::same(24))
                    .shadow(soft_shadow())
                    .show(ui, |ui| {
                        ui.set_width(620.0);
                        ui.horizontal_top(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("编辑任务")
                                        .font(display(25.0))
                                        .color(INK),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                if widgets::icon_button(
                                    ui,
                                    Icon::Close,
                                    30.0,
                                    alpha(INK, 6),
                                    MUTED,
                                    "关闭",
                                )
                                .clicked()
                                    && !modal.busy
                                {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(8.0);
                        widgets::label_wrapped(
                            ui,
                            "标题、摘要与下一步会出现在交接包和 Agent 看到的上下文里；任务状态仍通过看板拖动修改。",
                            12.0,
                            MUTED,
                        );
                        ui.add_space(14.0);
                        ui.label(
                            RichText::new("标题")
                                .font(font(10.8))
                                .color(FAINT)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            TextEdit::singleline(&mut modal.title)
                                .font(font(12.6))
                                .text_color(TEXT)
                                .frame(
                                    Frame::new()
                                        .fill(SURFACE_2)
                                        .stroke(Stroke::new(1.0, BORDER))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(12, 8)),
                                ),
                        );
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new("摘要")
                                .font(font(10.8))
                                .color(FAINT)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            TextEdit::multiline(&mut modal.summary)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY)
                                .font(font(12.2))
                                .text_color(TEXT)
                                .frame(
                                    Frame::new()
                                        .fill(SURFACE_2)
                                        .stroke(Stroke::new(1.0, BORDER))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(12, 8)),
                                ),
                        );
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new("下一步")
                                .font(font(10.8))
                                .color(FAINT)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            TextEdit::multiline(&mut modal.next_action)
                                .desired_rows(2)
                                .desired_width(f32::INFINITY)
                                .hint_text("留给下一位执行者的具体下一步")
                                .font(font(12.2))
                                .text_color(TEXT)
                                .frame(
                                    Frame::new()
                                        .fill(SURFACE_2)
                                        .stroke(Stroke::new(1.0, BORDER))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(12, 8)),
                                ),
                        );
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new("前置依赖")
                                .font(font(10.8))
                                .color(FAINT)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        let dependency_options = modal.dependency_options.clone();
                        let selected_text = if modal.depends_on.is_empty() {
                            "不依赖其他任务".to_string()
                        } else {
                            format!("已选择 {} 个前置任务", modal.depends_on.len())
                        };
                        egui::ComboBox::from_id_salt("trellis-edit-dependencies")
                            .width(ui.available_width())
                            .selected_text(
                                RichText::new(selected_text).font(font(12.0)).color(TEXT),
                            )
                            .show_ui(ui, |ui| {
                                egui::ScrollArea::vertical()
                                    .max_height(220.0)
                                    .show(ui, |ui| {
                                        for (id, title, status) in &dependency_options {
                                            let mut selected = modal
                                                .depends_on
                                                .iter()
                                                .any(|value| value == id);
                                            if ui
                                                .checkbox(
                                                    &mut selected,
                                                    RichText::new(format!("{title} · {status}"))
                                                        .font(font(11.2))
                                                        .color(TEXT),
                                                )
                                                .changed()
                                            {
                                                if selected {
                                                    modal.depends_on.push(id.clone());
                                                } else {
                                                    modal
                                                        .depends_on
                                                        .retain(|value| value != id);
                                                }
                                            }
                                        }
                                    });
                            });
                        widgets::label_wrapped(
                            ui,
                            "只有当前置任务全部完成后，Agent 才能认领本任务；通过保存修改生效。",
                            10.6,
                            FAINT,
                        );
                        if let Some(driver) = &modal.driver_name {
                            ui.add_space(12.0);
                            egui::Frame::new()
                                .fill(SURFACE_2)
                                .stroke(Stroke::new(1.0, BORDER))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(format!("当前执行者：{driver}"))
                                                .font(font(11.4))
                                                .color(MUTED),
                                        );
                                        ui.add_space(8.0);
                                        if widgets::small_button(
                                            ui,
                                            if modal.busy { "正在释放…" } else { "释放执行者" },
                                            widgets::ButtonKind::Secondary,
                                        )
                                        .clicked()
                                            && !modal.busy
                                        {
                                            modal.busy = true;
                                            modal.error = None;
                                            release = true;
                                        }
                                    });
                                    ui.add_space(4.0);
                                    widgets::label_wrapped(
                                        ui,
                                        "释放后任务保留当前状态与进度，其他 Agent 可以重新认领。",
                                        10.8,
                                        FAINT,
                                    );
                                });
                        }
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new("优先级")
                                .font(font(10.8))
                                .color(FAINT)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            for priority in [
                                Priority::Urgent,
                                Priority::High,
                                Priority::Medium,
                                Priority::Low,
                            ] {
                                if ui
                                    .selectable_label(
                                        modal.priority == priority,
                                        RichText::new(priority.label())
                                            .font(font(11.8))
                                            .color(TEXT),
                                    )
                                    .clicked()
                                    && !modal.busy
                                {
                                    modal.priority = priority;
                                }
                            }
                        });
                        if let Some(error) = &modal.error {
                            ui.add_space(8.0);
                            widgets::label_wrapped(ui, error, 11.6, DANGER);
                        }
                        ui.add_space(16.0);
                        ui.horizontal(|ui| {
                            if widgets::pill_button(
                                ui,
                                if modal.busy { "正在保存…" } else { "保存修改" },
                                ButtonKind::Primary,
                                None,
                            )
                            .clicked()
                            {
                                if !modal.busy {
                                    if modal.title.trim().is_empty() {
                                        modal.error = Some("任务标题不能为空".to_string());
                                    } else {
                                        modal.busy = true;
                                        modal.error = None;
                                        submit = true;
                                    }
                                }
                            }
                            ui.add_space(6.0);
                            if widgets::pill_button(ui, "取消", ButtonKind::Secondary, None).clicked()
                                && !modal.busy
                            {
                                close = true;
                            }
                        });
                        ui.add_space(12.0);
                        widgets::hairline(ui);
                        ui.add_space(10.0);
                        if modal.confirm_delete {
                            widgets::label_wrapped(
                                ui,
                                "删除后不可恢复；相关收件箱条目会解除任务关联。再次确认要删除这个任务吗？",
                                11.2,
                                DANGER,
                            );
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                if widgets::pill_button(
                                    ui,
                                    "确认删除",
                                    ButtonKind::Accent,
                                    None,
                                )
                                .clicked()
                                {
                                    if !modal.busy {
                                        modal.busy = true;
                                        modal.error = None;
                                        delete = true;
                                    }
                                }
                                ui.add_space(6.0);
                                if widgets::pill_button(
                                    ui,
                                    "取消删除",
                                    ButtonKind::Secondary,
                                    None,
                                )
                                .clicked()
                                    && !modal.busy
                                {
                                    modal.confirm_delete = false;
                                }
                            });
                        } else if widgets::small_button(
                            ui,
                            "删除任务",
                            widgets::ButtonKind::Ghost,
                        )
                        .clicked()
                            && !modal.busy
                        {
                            modal.confirm_delete = true;
                        }
                    });
            });
        if submit {
            let _ = self.worker_tx.send(HubCommand::UpdateTask {
                task_id: modal.task_id.clone(),
                title: modal.title.trim().to_string(),
                summary: modal.summary.trim().to_string(),
                next_action: modal.next_action.trim().to_string(),
                priority: modal.priority,
                depends_on: modal.depends_on.clone(),
            });
        }
        if delete {
            let _ = self.worker_tx.send(HubCommand::DeleteTask {
                task_id: modal.task_id.clone(),
            });
        }
        if release {
            let _ = self.worker_tx.send(HubCommand::ReleaseTaskDriver {
                task_id: modal.task_id.clone(),
            });
        }
        if close && !modal.busy {
            // closing drops the modal
        } else {
            self.task_edit_modal = Some(modal);
        }
    }

    fn draw_new_branch_modal(&mut self, ctx: &egui::Context) {
        let Some(mut modal) = self.new_branch_modal.take() else {
            return;
        };
        let mut close = false;
        let mut submit = false;
        let screen = ctx.content_rect();
        egui::Area::new(Id::unique("trellis-new-branch-backdrop"))
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(104));
                if response.clicked() && !modal.busy {
                    close = true;
                }
            });
        egui::Area::new(Id::unique("trellis-new-branch-modal"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(22))
                    .inner_margin(Margin::same(24))
                    .shadow(soft_shadow())
                    .show(ui, |ui| {
                        ui.set_width(520.0);
                        ui.horizontal_top(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("新建工作线")
                                        .font(display(25.0))
                                        .color(INK),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                if widgets::icon_button(
                                    ui,
                                    Icon::Close,
                                    30.0,
                                    alpha(INK, 6),
                                    MUTED,
                                    "关闭",
                                )
                                .clicked()
                                    && !modal.busy
                                {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(8.0);
                        widgets::label_wrapped(
                            ui,
                            "工作线把任务分成可独立推进的轨道，进度和交接都会跟随工作线汇总。",
                            12.0,
                            MUTED,
                        );
                        ui.add_space(14.0);
                        ui.label(
                            RichText::new("名称")
                                .font(font(10.8))
                                .color(FAINT)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            TextEdit::singleline(&mut modal.name)
                                .hint_text("例如：知识库")
                                .font(font(12.4))
                                .text_color(TEXT)
                                .frame(
                                    Frame::new()
                                        .fill(SURFACE_2)
                                        .stroke(Stroke::new(1.0, BORDER))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(12, 8)),
                                ),
                        );
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new("描述（可选）")
                                .font(font(10.8))
                                .color(FAINT)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            TextEdit::singleline(&mut modal.description)
                                .hint_text("这条工作线负责什么？")
                                .font(font(12.0))
                                .text_color(TEXT)
                                .frame(
                                    Frame::new()
                                        .fill(SURFACE_2)
                                        .stroke(Stroke::new(1.0, BORDER))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(12, 8)),
                                ),
                        );
                        if let Some(error) = &modal.error {
                            ui.add_space(8.0);
                            widgets::label_wrapped(ui, error, 11.6, DANGER);
                        }
                        ui.add_space(16.0);
                        ui.horizontal(|ui| {
                            if widgets::pill_button(
                                ui,
                                if modal.busy { "正在创建…" } else { "创建工作线" },
                                ButtonKind::Primary,
                                None,
                            )
                            .clicked()
                            {
                                if !modal.busy {
                                    if modal.name.trim().is_empty() {
                                        modal.error = Some("请先填写工作线名称".to_string());
                                    } else {
                                        modal.busy = true;
                                        modal.error = None;
                                        submit = true;
                                    }
                                }
                            }
                            ui.add_space(6.0);
                            if widgets::pill_button(ui, "取消", ButtonKind::Secondary, None).clicked()
                                && !modal.busy
                            {
                                close = true;
                            }
                        });
                    });
            });
        if submit {
            let _ = self.worker_tx.send(HubCommand::CreateBranch {
                project_id: modal.project_id.clone(),
                name: modal.name.trim().to_string(),
                description: modal.description.trim().to_string(),
            });
        }
        if close && !modal.busy {
            // closing drops the modal
        } else {
            self.new_branch_modal = Some(modal);
        }
    }

    fn draw_new_task_modal(&mut self, ctx: &egui::Context) {
        let Some(mut modal) = self.new_task_modal.take() else {
            return;
        };
        let mut close = false;
        let mut submit = false;
        let screen = ctx.content_rect();
        egui::Area::new(Id::unique("trellis-new-task-backdrop"))
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(104));
                if response.clicked() && !modal.busy {
                    close = true;
                }
            });
        egui::Area::new(Id::unique("trellis-new-task-modal"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(22))
                    .inner_margin(Margin::same(24))
                    .shadow(soft_shadow())
                    .show(ui, |ui| {
                        ui.set_width(560.0);
                        ui.horizontal_top(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("新建任务")
                                        .font(display(25.0))
                                        .color(INK),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                if widgets::icon_button(
                                    ui,
                                    Icon::Close,
                                    30.0,
                                    alpha(INK, 6),
                                    MUTED,
                                    "关闭",
                                )
                                .clicked()
                                    && !modal.busy
                                {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(8.0);
                        widgets::label_wrapped(
                            ui,
                            "创建后会立刻出现在任务看板，也可被 Agent 认领、回报进度和生成交接包。",
                            12.0,
                            MUTED,
                        );
                        ui.add_space(14.0);
                        ui.label(
                            RichText::new("标题")
                                .font(font(10.8))
                                .color(FAINT)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            TextEdit::singleline(&mut modal.title)
                                .hint_text("例如：设计任务交接包的数据结构")
                                .font(font(12.4))
                                .text_color(TEXT)
                                .frame(
                                    Frame::new()
                                        .fill(SURFACE_2)
                                        .stroke(Stroke::new(1.0, BORDER))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(12, 8)),
                                ),
                        );
                        ui.add_space(14.0);
                        ui.label(
                            RichText::new("工作线")
                                .font(font(10.8))
                                .color(FAINT)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            for (index, branch) in modal.branches.iter().enumerate() {
                                if ui
                                    .selectable_label(
                                        modal.selected == index,
                                        RichText::new(&branch.1).font(font(11.8)).color(TEXT),
                                    )
                                    .clicked()
                                    && !modal.busy
                                {
                                    modal.selected = index;
                                }
                            }
                        });
                        ui.add_space(14.0);
                        ui.label(
                            RichText::new("优先级")
                                .font(font(10.8))
                                .color(FAINT)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            for priority in [
                                Priority::Urgent,
                                Priority::High,
                                Priority::Medium,
                                Priority::Low,
                            ] {
                                if ui
                                    .selectable_label(
                                        modal.priority == priority,
                                        RichText::new(priority.label())
                                            .font(font(11.8))
                                            .color(TEXT),
                                    )
                                    .clicked()
                                    && !modal.busy
                                {
                                    modal.priority = priority;
                                }
                            }
                        });
                        if let Some(error) = &modal.error {
                            ui.add_space(8.0);
                            widgets::label_wrapped(ui, error, 11.6, DANGER);
                        }
                        ui.add_space(16.0);
                        ui.horizontal(|ui| {
                            if widgets::pill_button(
                                ui,
                                if modal.busy { "正在创建…" } else { "创建任务" },
                                ButtonKind::Primary,
                                None,
                            )
                            .clicked()
                            {
                                if !modal.busy {
                                    if modal.title.trim().is_empty() {
                                        modal.error = Some("请先填写任务标题".to_string());
                                    } else {
                                        modal.busy = true;
                                        modal.error = None;
                                        submit = true;
                                    }
                                }
                            }
                            ui.add_space(6.0);
                            if widgets::pill_button(ui, "取消", ButtonKind::Secondary, None).clicked()
                                && !modal.busy
                            {
                                close = true;
                            }
                        });
                    });
            });
        if submit {
            if let Some(branch) = modal.branches.get(modal.selected) {
                let _ = self.worker_tx.send(HubCommand::CreateTask {
                    title: modal.title.trim().to_string(),
                    project_id: branch.2.clone(),
                    branch_id: branch.0.clone(),
                    priority: modal.priority,
                });
            }
        }
        if close && !modal.busy {
            // closing drops the modal
        } else {
            self.new_task_modal = Some(modal);
        }
    }

    fn draw_restore_modal(&mut self, ctx: &egui::Context) {
        let Some(mut modal) = self.restore_modal.take() else {
            return;
        };
        let mut close = false;
        let mut submit = false;
        let screen = ctx.content_rect();
        egui::Area::new(Id::unique("trellis-restore-backdrop"))
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(104));
                if response.clicked() && !modal.busy {
                    close = true;
                }
            });
        egui::Area::new(Id::unique("trellis-restore-modal"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(22))
                    .inner_margin(Margin::same(24))
                    .shadow(soft_shadow())
                    .show(ui, |ui| {
                        ui.set_width(580.0);
                        ui.horizontal_top(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("写回工作区")
                                        .font(display(25.0))
                                        .color(INK),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                if widgets::icon_button(
                                    ui,
                                    Icon::Close,
                                    30.0,
                                    alpha(INK, 6),
                                    MUTED,
                                    "关闭",
                                )
                                .clicked()
                                    && !modal.busy
                                {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(8.0);
                        widgets::label_wrapped(
                            ui,
                            "把当前记忆仓库里某个 MyAgents 工作区的最新快照写回一个已存在的目标目录。同名冲突会先创建备份，目标中白名单之外的文件不会被触碰。",
                            12.0,
                            MUTED,
                        );
                        ui.add_space(14.0);
                        ui.horizontal_wrapped(|ui| {
                            for (index, workspace) in modal.workspaces.iter().enumerate() {
                                if ui
                                    .selectable_label(
                                        modal.selected == index,
                                        RichText::new(workspace).font(font(11.6)).color(TEXT),
                                    )
                                    .clicked()
                                    && !modal.busy
                                {
                                    modal.selected = index;
                                }
                            }
                        });
                        ui.add_space(14.0);
                        ui.label(
                            RichText::new("目标目录（必须已存在）")
                                .font(font(10.8))
                                .color(FAINT)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            TextEdit::singleline(&mut modal.target_dir)
                                .hint_text("例如 C:\\Users\\you\\.myagents\\projects\\my-workspace")
                                .font(font(12.0))
                                .text_color(TEXT)
                                .frame(
                                    Frame::new()
                                        .fill(SURFACE_2)
                                        .stroke(Stroke::new(1.0, BORDER))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(12, 8)),
                                ),
                        );
                        ui.add_space(10.0);
                        widgets::label_wrapped(
                            ui,
                            "只会写入 MyAgents 记忆白名单路径；其他文件不受影响。写入前建议确认目标目录。",
                            11.0,
                            FAINT,
                        );
                        if let Some(error) = &modal.error {
                            ui.add_space(8.0);
                            widgets::label_wrapped(ui, error, 11.6, DANGER);
                        }
                        if let Some(result) = &modal.result {
                            ui.add_space(10.0);
                            Frame::new()
                                .fill(MINT_SOFT)
                                .corner_radius(CornerRadius::same(12))
                                .inner_margin(Margin::same(11))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    widgets::label_wrapped(ui, result, 11.8, INK);
                                });
                        }
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if modal.result.is_some() {
                                if widgets::pill_button(
                                    ui,
                                    "完成",
                                    ButtonKind::Primary,
                                    None,
                                )
                                .clicked()
                                {
                                    close = true;
                                }
                            } else {
                                if widgets::pill_button(
                                    ui,
                                    if modal.busy { "正在写回…" } else { "写回工作区" },
                                    ButtonKind::Primary,
                                    None,
                                )
                                .clicked()
                                {
                                    if modal.busy {
                                    } else if modal.target_dir.trim().is_empty() {
                                        modal.error = Some("请填写已存在的目标目录".to_string());
                                    } else {
                                        modal.busy = true;
                                        modal.error = None;
                                        submit = true;
                                    }
                                }
                                ui.add_space(6.0);
                                if widgets::pill_button(ui, "取消", ButtonKind::Secondary, None)
                                    .clicked()
                                    && !modal.busy
                                {
                                    close = true;
                                }
                            }
                        });
                    });
            });
        if submit {
            if let Some(workspace) = modal.workspaces.get(modal.selected) {
                let _ = self.worker_tx.send(HubCommand::RestoreMemoryWorkspace {
                    source_workspace: workspace.clone(),
                    target_dir: modal.target_dir.trim().to_string(),
                });
            }
        }
        if close && !modal.busy {
            // closing drops the modal
        } else {
            self.restore_modal = Some(modal);
        }
    }

    fn draw_project_picker_modal(&mut self, ctx: &egui::Context) {
        let Some(mut modal) = self.project_picker_modal.take() else {
            return;
        };
        let mut close = false;
        let mut choose: Option<String> = None;
        let mut edit_project: Option<Project> = None;
        let mut create = false;
        let current_project = self.selected_project.clone();
        let screen = ctx.content_rect();
        egui::Area::new(Id::unique("trellis-project-backdrop"))
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(104));
                if response.clicked() && !modal.busy {
                    close = true;
                }
            });
        egui::Area::new(Id::unique("trellis-project-modal"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(22))
                    .inner_margin(Margin::same(24))
                    .shadow(soft_shadow())
                    .show(ui, |ui| {
                        ui.set_width(560.0);
                        ui.horizontal_top(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("切换工作区")
                                        .font(display(25.0))
                                        .color(INK),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                if widgets::icon_button(
                                    ui,
                                    Icon::Close,
                                    30.0,
                                    alpha(INK, 6),
                                    MUTED,
                                    "关闭",
                                )
                                .clicked()
                                    && !modal.busy
                                {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(6.0);
                        widgets::label_wrapped(
                            ui,
                            "每个工作区有独立的工作线和任务；记忆仓库与 Agent 接入在所有工作区共享。",
                            11.8,
                            MUTED,
                        );
                        ui.add_space(12.0);
                        if modal.projects.is_empty() {
                            widgets::label_wrapped(
                                ui,
                                "还没有工作区，先在下面创建一个。",
                                11.6,
                                FAINT,
                            );
                        } else {
                            for project in &modal.projects {
                                let selected =
                                    current_project.as_deref() == Some(project.id.as_str());
                                egui::Frame::new()
                                    .fill(if selected { alpha(MINT_DARK, 8) } else { SURFACE_2 })
                                    .stroke(Stroke::new(
                                        1.0,
                                        if selected { alpha(MINT_DARK, 70) } else { BORDER },
                                    ))
                                    .corner_radius(CornerRadius::same(12))
                                    .inner_margin(Margin::symmetric(12, 9))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            let mut label = project.name.clone();
                                            if selected {
                                                label.push_str(" · 当前");
                                            }
                                            if ui
                                                .selectable_label(
                                                    selected,
                                                    RichText::new(label)
                                                        .font(font(12.4))
                                                        .color(INK),
                                                )
                                                .clicked()
                                                && !modal.busy
                                            {
                                                choose = Some(project.id.clone());
                                            }
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if widgets::small_button(
                                                        ui,
                                                        "编辑",
                                                        widgets::ButtonKind::Ghost,
                                                    )
                                                    .on_hover_text("重命名或删除工作区")
                                                    .clicked()
                                                        && !modal.busy
                                                    {
                                                        edit_project = Some(project.clone());
                                                    }
                                                    ui.add_space(4.0);
                                                    if !project.description.trim().is_empty() {
                                                        ui.label(
                                                            RichText::new(truncate(
                                                                &project.description,
                                                                26,
                                                            ))
                                                            .font(font(10.4))
                                                            .color(FAINT),
                                                        );
                                                    }
                                                },
                                            );
                                        });
                                    });
                                ui.add_space(6.0);
                            }
                        }
                        ui.add_space(8.0);
                        widgets::hairline(ui);
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new("新建工作区")
                                .font(font(11.0))
                                .color(FAINT)
                                .strong(),
                        );
                        ui.add_space(6.0);
                        ui.add(
                            TextEdit::singleline(&mut modal.name)
                                .hint_text("工作区名称，例如「长期规划」")
                                .font(font(12.2))
                                .text_color(TEXT)
                                .frame(
                                    Frame::new()
                                        .fill(SURFACE_2)
                                        .stroke(Stroke::new(1.0, BORDER))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(12, 8)),
                                ),
                        );
                        ui.add_space(8.0);
                        ui.add(
                            TextEdit::singleline(&mut modal.description)
                                .hint_text("描述（可选）")
                                .font(font(12.0))
                                .text_color(TEXT)
                                .frame(
                                    Frame::new()
                                        .fill(SURFACE_2)
                                        .stroke(Stroke::new(1.0, BORDER))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(12, 8)),
                                ),
                        );
                        ui.add_space(6.0);
                        widgets::label_wrapped(
                            ui,
                            "新工作区会自动创建一条名为「主线」的工作线。",
                            10.6,
                            FAINT,
                        );
                        if let Some(error) = &modal.error {
                            ui.add_space(8.0);
                            widgets::label_wrapped(ui, error, 11.4, DANGER);
                        }
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if widgets::pill_button(
                                ui,
                                if modal.busy { "正在创建…" } else { "新建并切换" },
                                ButtonKind::Primary,
                                None,
                            )
                            .clicked()
                                && !modal.busy
                            {
                                if modal.name.trim().is_empty() {
                                    modal.error = Some("工作区名称不能为空".to_string());
                                } else {
                                    modal.busy = true;
                                    modal.error = None;
                                    create = true;
                                }
                            }
                            ui.add_space(6.0);
                            if widgets::pill_button(ui, "取消", ButtonKind::Secondary, None).clicked()
                                && !modal.busy
                            {
                                close = true;
                            }
                        });
                    });
            });
        if let Some(project) = edit_project {
            self.open_project_edit(project);
            return;
        }
        if let Some(project_id) = choose {
            let name = modal
                .projects
                .iter()
                .find(|project| project.id == project_id)
                .map(|project| project.name.clone())
                .unwrap_or_else(|| "工作区".to_string());
            self.selected_project = Some(project_id);
            self.selected_branch = None;
            self.search.clear();
            self.toast = Some((format!("已切换工作区：{name}"), Instant::now()));
            self.project_picker_modal = None;
            return;
        }
        if create {
            let _ = self.worker_tx.send(HubCommand::CreateProject {
                name: modal.name.trim().to_string(),
                description: modal.description.trim().to_string(),
            });
        }
        if close && !modal.busy {
            // closing drops the modal
        } else {
            self.project_picker_modal = Some(modal);
        }
    }

    fn draw_project_edit_modal(&mut self, ctx: &egui::Context) {
        let Some(mut modal) = self.project_edit_modal.take() else {
            return;
        };
        let mut close = false;
        let mut save = false;
        let mut delete = false;
        let screen = ctx.content_rect();
        egui::Area::new(Id::unique("trellis-project-edit-backdrop"))
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(104));
                if response.clicked() && !modal.busy {
                    close = true;
                }
            });
        egui::Area::new(Id::unique("trellis-project-edit-modal"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(22))
                    .inner_margin(Margin::same(24))
                    .shadow(soft_shadow())
                    .show(ui, |ui| {
                        ui.set_width(540.0);
                        ui.horizontal_top(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("编辑工作区")
                                        .font(display(25.0))
                                        .color(INK),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                if widgets::icon_button(
                                    ui,
                                    Icon::Close,
                                    30.0,
                                    alpha(INK, 6),
                                    MUTED,
                                    "关闭",
                                )
                                .clicked()
                                    && !modal.busy
                                {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(6.0);
                        widgets::label_wrapped(
                            ui,
                            "修改名称与描述；工作区里的任务会影响它能否被删除。",
                            11.8,
                            MUTED,
                        );
                        ui.add_space(14.0);
                        ui.label(
                            RichText::new("名称")
                                .font(font(10.8))
                                .color(FAINT)
                                .strong(),
                        );
                        ui.add_space(5.0);
                        ui.add(
                            TextEdit::singleline(&mut modal.name)
                                .hint_text("工作区名称")
                                .font(font(12.2))
                                .text_color(TEXT)
                                .frame(
                                    Frame::new()
                                        .fill(SURFACE_2)
                                        .stroke(Stroke::new(1.0, BORDER))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(12, 8)),
                                ),
                        );
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new("描述（可选）")
                                .font(font(10.8))
                                .color(FAINT)
                                .strong(),
                        );
                        ui.add_space(5.0);
                        ui.add(
                            TextEdit::singleline(&mut modal.description)
                                .hint_text("工作区描述")
                                .font(font(12.0))
                                .text_color(TEXT)
                                .frame(
                                    Frame::new()
                                        .fill(SURFACE_2)
                                        .stroke(Stroke::new(1.0, BORDER))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(12, 8)),
                                ),
                        );
                        if let Some(error) = &modal.error {
                            ui.add_space(8.0);
                            widgets::label_wrapped(ui, error, 11.4, DANGER);
                        }
                        ui.add_space(16.0);
                        ui.horizontal(|ui| {
                            if widgets::pill_button(
                                ui,
                                if modal.busy { "请稍候…" } else { "保存修改" },
                                ButtonKind::Primary,
                                None,
                            )
                            .clicked()
                                && !modal.busy
                            {
                                if modal.name.trim().is_empty() {
                                    modal.error = Some("工作区名称不能为空".to_string());
                                } else {
                                    modal.busy = true;
                                    modal.error = None;
                                    save = true;
                                }
                            }
                            ui.add_space(6.0);
                            if widgets::pill_button(ui, "取消", ButtonKind::Secondary, None).clicked()
                                && !modal.busy
                            {
                                close = true;
                            }
                        });
                        ui.add_space(12.0);
                        widgets::hairline(ui);
                        ui.add_space(10.0);
                        if modal.task_count > 0 {
                            widgets::label_wrapped(
                                ui,
                                &format!(
                                    "这个工作区里还有 {} 个任务；迁移或删除任务后才能删除工作区。",
                                    modal.task_count
                                ),
                                11.2,
                                FAINT,
                            );
                        } else if !modal.can_delete {
                            widgets::label_wrapped(
                                ui,
                                "至少保留一个工作区，唯一的工作区不能删除。",
                                11.2,
                                FAINT,
                            );
                        } else if modal.confirm_delete {
                            widgets::label_wrapped(
                                ui,
                                "删除后不可恢复，工作区的空工作线和默认主线会一并删除。再次确认？",
                                11.2,
                                DANGER,
                            );
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                if widgets::pill_button(
                                    ui,
                                    "确认删除",
                                    ButtonKind::Accent,
                                    None,
                                )
                                .clicked()
                                    && !modal.busy
                                {
                                    modal.busy = true;
                                    modal.error = None;
                                    delete = true;
                                }
                                ui.add_space(6.0);
                                if widgets::pill_button(
                                    ui,
                                    "取消删除",
                                    ButtonKind::Secondary,
                                    None,
                                )
                                .clicked()
                                    && !modal.busy
                                {
                                    modal.confirm_delete = false;
                                }
                            });
                        } else if widgets::small_button(
                            ui,
                            "删除工作区",
                            widgets::ButtonKind::Ghost,
                        )
                        .clicked()
                            && !modal.busy
                        {
                            modal.confirm_delete = true;
                        }
                    });
            });
        if save {
            let _ = self.worker_tx.send(HubCommand::UpdateProject {
                project_id: modal.project_id.clone(),
                name: modal.name.trim().to_string(),
                description: modal.description.trim().to_string(),
            });
        }
        if delete {
            let _ = self.worker_tx.send(HubCommand::DeleteProject {
                project_id: modal.project_id.clone(),
            });
        }
        if close && !modal.busy {
            // closing drops the modal
        } else {
            self.project_edit_modal = Some(modal);
        }
    }

    fn draw_palette(&mut self, ctx: &egui::Context, state: &AppState) {
        if !self.palette_open {
            return;
        }
        let lower = self.palette_query.trim().to_lowercase();
        let tasks: Vec<&Task> = if lower.is_empty() {
            Vec::new()
        } else {
            state
                .tasks
                .iter()
                .filter(|task| {
                    let haystack = format!(
                        "{} {} {}",
                        task.title,
                        task.summary,
                        task.next_action.as_deref().unwrap_or_default()
                    )
                    .to_lowercase();
                    haystack.contains(&lower)
                })
                .take(5)
                .collect()
        };
        let docs: Vec<&MemoryDoc> = if lower.is_empty() {
            Vec::new()
        } else {
            state
                .memory_docs
                .iter()
                .filter(|doc| {
                    let haystack = format!(
                        "{} {} {} {}",
                        doc.title,
                        doc.excerpt,
                        doc.content,
                        doc.tags.join(" ")
                    )
                    .to_lowercase();
                    haystack.contains(&lower)
                })
                .take(4)
                .collect()
        };
        let agents: Vec<&Agent> = if lower.is_empty() {
            Vec::new()
        } else {
            state
                .agents
                .iter()
                .filter(|agent| {
                    let haystack = format!(
                        "{} {} {} {} {}",
                        agent.name,
                        agent.kind,
                        agent.tagline,
                        agent.description,
                        agent.capabilities.join(" ")
                    )
                    .to_lowercase();
                    haystack.contains(&lower)
                })
                .take(3)
                .collect()
        };
        let flat: Vec<PaletteSelection> = tasks
            .iter()
            .map(|task| PaletteSelection::Task(task.title.clone()))
            .chain(
                docs.iter()
                    .map(|doc| PaletteSelection::Memory(doc.title.clone())),
            )
            .chain(
                agents
                    .iter()
                    .map(|agent| PaletteSelection::Agent(agent.name.clone())),
            )
            .collect();
        let count = flat.len();
        if count == 0 {
            self.palette_selected = 0;
        } else {
            self.palette_selected = self.palette_selected.min(count - 1);
        }
        let (up, down, enter, esc) = ctx.input(|input| {
            (
                input.key_pressed(egui::Key::ArrowUp),
                input.key_pressed(egui::Key::ArrowDown),
                input.key_pressed(egui::Key::Enter),
                input.key_pressed(egui::Key::Escape),
            )
        });
        if count > 0 {
            let mut selected = self.palette_selected;
            if up {
                selected = if selected == 0 { count - 1 } else { selected - 1 };
            }
            if down {
                selected = (selected + 1) % count;
            }
            self.palette_selected = selected;
        }
        let selected_index = self.palette_selected;
        let mut selection: Option<PaletteSelection> = if enter && count > 0 {
            flat.get(selected_index).cloned()
        } else {
            None
        };
        let mut query_changed = false;
        let mut close = false;
        let screen = ctx.content_rect();
        {
            let query = &mut self.palette_query;
            egui::Area::new(Id::unique("trellis-palette-backdrop"))
                .order(Order::Middle)
                .fixed_pos(screen.min)
                .show(ctx, |ui| {
                    let (rect, response) = ui.allocate_exact_size(screen.size(), Sense::click());
                    ui.painter()
                        .rect_filled(rect, 0.0, Color32::from_black_alpha(72));
                    if response.clicked() {
                        close = true;
                    }
                });
            egui::Area::new(Id::unique("trellis-palette"))
                .order(Order::Foreground)
                .anchor(Align2::CENTER_TOP, [0.0, 86.0])
                .show(ctx, |ui| {
                    Frame::new()
                        .fill(SURFACE)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(CornerRadius::same(20))
                        .inner_margin(Margin::same(16))
                        .shadow(soft_shadow())
                        .show(ui, |ui| {
                            ui.set_width(600.0);
                            ui.horizontal(|ui| {
                                let (rect, _) =
                                    ui.allocate_exact_size(Vec2::splat(17.0), Sense::hover());
                                icons::paint(ui.painter(), rect, Icon::Search, FAINT);
                                ui.add_space(6.0);
                                let response = ui.add(
                                    TextEdit::singleline(query)
                                        .id(Id::unique("trellis-palette-input"))
                                        .frame(Frame::NONE)
                                        .hint_text("搜索全部任务、记忆与 Agent…")
                                        .font(font(14.5))
                                        .text_color(TEXT)
                                        .desired_width(520.0)
                                        .margin(Margin::symmetric(0, 4)),
                                );
                                if response.changed() {
                                    query_changed = true;
                                }
                                response.request_focus();
                            });
                            ui.add_space(8.0);
                            widgets::hairline(ui);
                            ui.add_space(8.0);
                            let lower = query.trim().to_lowercase();
                            if lower.is_empty() {
                                widgets::label_wrapped(
                                    ui,
                                    "输入关键词搜索任务、记忆与 Agent；点击结果会跳转到对应页面并筛选。",
                                    11.4,
                                    MUTED,
                                );
                                ui.add_space(6.0);
                                widgets::label_wrapped(
                                    ui,
                                    "顶栏搜索用于筛选当前页；Ctrl+K 可随时打开这个全局面板。",
                                    10.8,
                                    FAINT,
                                );
                            } else {
                                let mut found = 0usize;
                                let tasks: Vec<&Task> = state
                                    .tasks
                                    .iter()
                                    .filter(|task| {
                                        let haystack = format!(
                                            "{} {} {}",
                                            task.title,
                                            task.summary,
                                            task.next_action.as_deref().unwrap_or_default()
                                        )
                                        .to_lowercase();
                                        haystack.contains(&lower)
                                    })
                                    .take(5)
                                    .collect();
                                let tasks_len = tasks.len();
                                if !tasks.is_empty() {
                                    found += tasks.len();
                                    palette_group_label(ui, "任务");
                                    for (index, task) in tasks.into_iter().enumerate() {
                                        let branch = state
                                            .branches
                                            .iter()
                                            .find(|branch| branch.id == task.branch_id)
                                            .map(|branch| branch.name.as_str())
                                            .unwrap_or("");
                                        let meta = format!("{branch} · {}", task.status.label());
                                        if palette_row(
                                            ui,
                                            &task.title,
                                            &meta,
                                            selected_index == index,
                                        ) {
                                            selection =
                                                Some(PaletteSelection::Task(task.title.clone()));
                                        }
                                    }
                                }
                                let docs: Vec<&MemoryDoc> = state
                                    .memory_docs
                                    .iter()
                                    .filter(|doc| {
                                        let haystack = format!(
                                            "{} {} {} {}",
                                            doc.title,
                                            doc.excerpt,
                                            doc.content,
                                            doc.tags.join(" ")
                                        )
                                        .to_lowercase();
                                        haystack.contains(&lower)
                                    })
                                    .take(4)
                                    .collect();
                                let docs_len = docs.len();
                                if !docs.is_empty() {
                                    found += docs.len();
                                    palette_group_label(ui, "记忆");
                                    for (index, doc) in docs.into_iter().enumerate() {
                                        let source = state
                                            .memory_sources
                                            .iter()
                                            .find(|source| source.id == doc.source_id)
                                            .map(|source| source.name.as_str())
                                            .unwrap_or(&doc.source_id);
                                        let meta = format!("{source} · {}", doc.layer);
                                        if palette_row(
                                            ui,
                                            &doc.title,
                                            &meta,
                                            selected_index == tasks_len + index,
                                        ) {
                                            selection =
                                                Some(PaletteSelection::Memory(doc.title.clone()));
                                        }
                                    }
                                }
                                let agents: Vec<&Agent> = state
                                    .agents
                                    .iter()
                                    .filter(|agent| {
                                        let haystack = format!(
                                            "{} {} {} {} {}",
                                            agent.name,
                                            agent.kind,
                                            agent.tagline,
                                            agent.description,
                                            agent.capabilities.join(" ")
                                        )
                                        .to_lowercase();
                                        haystack.contains(&lower)
                                    })
                                    .take(3)
                                    .collect();
                                if !agents.is_empty() {
                                    found += agents.len();
                                    palette_group_label(ui, "Agent");
                                    for (index, agent) in agents.into_iter().enumerate() {
                                        if palette_row(
                                            ui,
                                            &agent.name,
                                            &agent.kind,
                                            selected_index == tasks_len + docs_len + index,
                                        ) {
                                            selection =
                                                Some(PaletteSelection::Agent(agent.name.clone()));
                                        }
                                    }
                                }
                                if found == 0 {
                                    ui.add_space(4.0);
                                    widgets::label_wrapped(
                                        ui,
                                        "没有匹配的结果。试试任务标题、记忆主题或 Agent 名称。",
                                        11.4,
                                        MUTED,
                                    );
                                }
                            }
                            ui.add_space(8.0);
                            widgets::hairline(ui);
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new("↑↓ 选择 · Enter 打开 · Esc 关闭 · 点击结果跳转")
                                    .font(font(10.0))
                                    .color(FAINT),
                            );
                        });
                });
        }
        if query_changed {
            self.palette_selected = 0;
        }
        if close || esc {
            self.palette_open = false;
            self.palette_query.clear();
        } else if let Some(selection) = selection {
            self.apply_palette_selection(selection);
        }
    }

    fn draw_toast(&mut self, ctx: &egui::Context) {
        let Some((message, at)) = self.toast.clone() else {
            return;
        };
        if at.elapsed() > Duration::from_secs(4) {
            self.toast = None;
            return;
        }
        egui::Area::new(Id::unique("trellis-toast"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_BOTTOM, [0.0, -26.0])
            .show(ctx, |ui| {
                Frame::new()
                    .fill(INK)
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::symmetric(16, 10))
                    .shadow(soft_shadow())
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(&message)
                                .font(font(12.4))
                                .color(CREAM),
                        );
                    });
            });
    }
}

impl eframe::App for TrellisApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        BG.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.drain_events();
        ctx.request_repaint_after(Duration::from_millis(70));
        if ctx.input(|input| input.modifiers.command && input.key_pressed(egui::Key::K)) {
            self.open_palette();
        }
        for file in ctx.input(|input| input.raw.dropped_files.clone()) {
            let path = file.path().to_path_buf();
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if name.starts_with("memory-pack") && name.ends_with(".json") {
                self.send(crate::api::HubCommand::ImportMemoryPack {
                    path: path.to_string_lossy().to_string(),
                });
                self.toast = Some(("正在导入记忆包…".to_string(), Instant::now()));
            } else {
                self.toast = Some((
                    "拖入 Trellis 导出的记忆包（memory-pack-*.json）即可导入".to_string(),
                    Instant::now(),
                ));
            }
        }

        let Some(mut state) = self.state.clone() else {
            egui::CentralPanel::default()
                .frame(Frame::new().fill(BG))
                .show(ui, |ui| {
                    self.connection_screen(ui);
                });
            self.draw_toast(&ctx);
            return;
        };
        if self
            .selected_project
            .as_ref()
            .is_none_or(|id| !state.projects.iter().any(|project| &project.id == id))
        {
            self.selected_project = state.projects.first().map(|project| project.id.clone());
        }
        if let Some(project_id) = self.selected_project.clone() {
            let active_task_ids: Vec<String> = state
                .tasks
                .iter()
                .filter(|task| task.project_id == project_id)
                .map(|task| task.id.clone())
                .collect();
            state.projects.retain(|project| project.id == project_id);
            state
                .branches
                .retain(|branch| branch.project_id == project_id);
            state.tasks.retain(|task| task.project_id == project_id);
            state
                .task_events
                .retain(|event| active_task_ids.contains(&event.subject));
            state
                .task_dependencies
                .retain(|dependency| {
                    active_task_ids.contains(&dependency.task_id)
                        && active_task_ids.contains(&dependency.depends_on_task_id)
                });
        }
        if let Some(selected_branch) = &self.selected_branch {
            if !state
                .branches
                .iter()
                .any(|branch| &branch.id == selected_branch)
            {
                self.selected_branch = None;
            }
        }
        if !self.assistant_history_loaded {
            self.assistant_history_loaded = true;
            self.send(HubCommand::LoadAssistantHistory);
        }

        egui::Panel::left("trellis-sidebar")
            .exact_size(SIDEBAR_W)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(SIDEBAR))
            .show(ui, |ui| {
                self.sidebar(ui, &state);
            });

        egui::Panel::top("trellis-topbar")
            .exact_size(TOPBAR_H)
            .show_separator_line(false)
            .frame(
                Frame::new().fill(BG).inner_margin(Margin {
                    left: 30,
                    right: 30,
                    top: 13,
                    bottom: 9,
                }),
            )
            .show(ui, |ui| {
                self.topbar(ui, &state);
            });

        egui::CentralPanel::default()
            .frame(
                Frame::new().fill(BG).inner_margin(Margin {
                    left: 30,
                    right: 30,
                    top: 2,
                    bottom: 0,
                }),
            )
            .show(ui, |ui| {
                match self.page {
                    Page::Dashboard => views::dashboard::show(self, ui, &state),
                    Page::Tasks => views::tasks::show(self, ui, &state),
                    Page::Handoff => views::handoff::show(self, ui, &state),
                    Page::Memory => views::memory::show(self, ui, &state),
                    Page::Agents => views::agents::show(self, ui, &state),
                    Page::Settings => views::settings::show(self, ui, &state),
                }
            });

        self.draw_setup_modal(&ctx);
        self.draw_memory_history_modal(&ctx);
        self.draw_restore_modal(&ctx);
        self.draw_new_task_modal(&ctx);
        self.draw_new_branch_modal(&ctx);
        self.draw_branch_edit_modal(&ctx);
        self.draw_task_edit_modal(&ctx);
        self.draw_project_picker_modal(&ctx);
        self.draw_project_edit_modal(&ctx);
        self.draw_palette(&ctx, &state);
        self.draw_toast(&ctx);
    }
}

fn paint_sidebar_texture(painter: &egui::Painter, rect: Rect) {
    painter.circle_filled(
        Pos2::new(rect.right() + 40.0, rect.top() + 60.0),
        170.0,
        Color32::from_rgba_unmultiplied(160, 227, 198, 9),
    );
    painter.circle_filled(
        Pos2::new(rect.left() - 80.0, rect.bottom() - 80.0),
        190.0,
        Color32::from_rgba_unmultiplied(216, 106, 70, 11),
    );
    let line = Color32::from_rgba_unmultiplied(160, 227, 198, 20);
    for index in 0..3 {
        let offset = index as f32 * 22.0;
        let points = bezier_points(
            Pos2::new(rect.left() + 20.0, rect.bottom() + 10.0 - offset),
            Pos2::new(rect.left() + 40.0, rect.bottom() - 190.0 - offset),
            Pos2::new(rect.right() - 70.0, rect.bottom() - 40.0 - offset),
            Pos2::new(rect.right() - 18.0, rect.bottom() - 230.0 - offset),
            36,
        );
        painter.add(egui::Shape::line(points, Stroke::new(1.0, line)));
    }
    painter.circle_filled(
        Pos2::new(rect.right() - 56.0, rect.bottom() - 258.0),
        2.2,
        alpha(GOLD, 110),
    );
    painter.circle_filled(
        Pos2::new(rect.right() - 104.0, rect.bottom() - 292.0),
        1.6,
        alpha(GOLD, 80),
    );
}

fn nav_item(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    badge: Option<&str>,
    selected: bool,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 41.0), Sense::click());
    let hovered = ui.ctx().animate_bool_with_time(
        response.id.with("hover"),
        response.hovered(),
        0.12,
    );
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, CornerRadius::same(13), SIDEBAR_2);
        painter.rect_stroke(
            rect,
            CornerRadius::same(13),
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(160, 227, 198, 24)),
            StrokeKind::Inside,
        );
        painter.rect_filled(
            Rect::from_min_size(
                Pos2::new(rect.left(), rect.center().y - 9.0),
                Vec2::new(3.0, 18.0),
            ),
            CornerRadius::same(2),
            MINT,
        );
    } else if response.hovered() {
        painter.rect_filled(
            rect,
            CornerRadius::same(13),
            Color32::from_rgba_unmultiplied(255, 250, 240, (hovered * 12.0) as u8),
        );
    }
    let icon_color = if selected {
        MINT
    } else {
        mix(SIDEBAR_MUTED, SIDEBAR_TEXT, hovered)
    };
    let text_color = if selected {
        SIDEBAR_TEXT
    } else {
        mix(SIDEBAR_MUTED, SIDEBAR_TEXT, hovered)
    };
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + 29.0, rect.center().y),
        Vec2::splat(18.0),
    );
    icons::paint(painter, icon_rect, icon, icon_color);
    painter.text(
        Pos2::new(rect.left() + 48.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font(13.6),
        text_color,
    );
    if let Some(badge) = badge {
        let galley = painter.layout_no_wrap(
            badge.to_string(),
            font(10.2),
            if selected { SIDEBAR_TEXT } else { SIDEBAR_MUTED },
        );
        let badge_w = (galley.size().x + 14.0).max(23.0);
        let badge_rect = Rect::from_center_size(
            Pos2::new(rect.right() - 12.0 - badge_w / 2.0, rect.center().y),
            Vec2::new(badge_w, 20.0),
        );
        painter.rect_filled(
            badge_rect,
            CornerRadius::same(10),
            if selected {
                Color32::from_rgba_unmultiplied(160, 227, 198, 28)
            } else {
                Color32::from_rgba_unmultiplied(255, 250, 240, 12)
            },
        );
        painter.text(
            badge_rect.center(),
            Align2::CENTER_CENTER,
            badge,
            font(10.2),
            if selected { SIDEBAR_TEXT } else { SIDEBAR_MUTED },
        );
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

fn sidebar_footer(ui: &mut Ui) {
    ui.horizontal(|ui| {
        widgets::user_avatar(ui, 32.0);
        ui.add_space(9.0);
        ui.vertical(|ui| {
            ui.add_space(1.0);
            ui.label(
                RichText::new("本地模式")
                    .font(font(12.2))
                    .color(SIDEBAR_TEXT),
            );
            ui.label(
                RichText::new("单机 · 数据自持")
                    .font(font(9.8))
                    .color(SIDEBAR_MUTED),
            );
        });
    });
}

fn hub_status_card(ui: &mut Ui, state: &AppState, online: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 74.0), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(15), SIDEBAR_2);
    painter.rect_stroke(
        rect,
        CornerRadius::same(15),
        Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(255, 250, 240, if response.hovered() { 30 } else { 13 }),
        ),
        StrokeKind::Inside,
    );
    let status_color = if online { MINT } else { Color32::from_rgb(236, 142, 112) };
    let time = ui.input(|input| input.time) as f32;
    let pulse = ((time * 2.0).sin() * 0.5 + 0.5).clamp(0.0, 1.0);
    let dot_center = Pos2::new(rect.left() + 16.0, rect.top() + 23.0);
    if online {
        painter.circle_filled(
            dot_center,
            4.2 + 2.4 * pulse,
            alpha(status_color, (46.0 * (1.0 - pulse)) as u8),
        );
    }
    painter.circle_filled(dot_center, 3.4, status_color);
    painter.text(
        Pos2::new(rect.left() + 27.0, rect.top() + 23.0),
        Align2::LEFT_CENTER,
        if online { "Hub 在线" } else { "Hub 重连中" },
        font(12.0),
        SIDEBAR_TEXT,
    );
    painter.text(
        Pos2::new(rect.right() - 12.0, rect.top() + 23.0),
        Align2::RIGHT_CENTER,
        "MCP",
        font(9.0),
        SIDEBAR_MUTED,
    );
    let endpoint = state
        .server
        .endpoint
        .trim_start_matches("http://")
        .to_string();
    painter.text(
        Pos2::new(rect.left() + 14.0, rect.top() + 51.0),
        Align2::LEFT_CENTER,
        truncate(&endpoint, 32),
        font(9.8),
        SIDEBAR_MUTED,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response.on_hover_text("点击复制本地 MCP 端点")
}

fn palette_group_label(ui: &mut Ui, label: &str) {
    ui.add_space(2.0);
    ui.label(
        RichText::new(label)
            .font(font(10.2))
            .color(FAINT)
            .strong(),
    );
    ui.add_space(2.0);
}

fn palette_row(ui: &mut Ui, title: &str, meta: &str, selected: bool) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 33.0), Sense::click());
    if selected {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), alpha(TERRA, 12));
    }
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), alpha(INK, 6));
    }
    let title_color = if selected || response.hovered() {
        INK
    } else {
        TEXT
    };
    ui.painter().text(
        Pos2::new(rect.left() + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        truncate(title, 44),
        font(12.4),
        title_color,
    );
    if !meta.is_empty() {
        ui.painter().text(
            Pos2::new(rect.right() - 10.0, rect.center().y),
            Align2::RIGHT_CENTER,
            truncate(meta, 26),
            font(10.1),
            FAINT,
        );
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response.clicked()
}

fn search_box(ui: &mut Ui, search: &mut String) -> egui::Response {
    let response = ui
        .allocate_ui_with_layout(
            Vec2::new(262.0, 36.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(18))
                    .inner_margin(Margin::symmetric(12, 5))
                    .show(ui, |ui| {
                        ui.set_width(236.0);
                        ui.horizontal_centered(|ui| {
                            let (rect, _) =
                                ui.allocate_exact_size(Vec2::splat(15.0), Sense::hover());
                            icons::paint(ui.painter(), rect, Icon::Search, FAINT);
                            ui.add_space(5.0);
                            ui.add(
                                egui::TextEdit::singleline(search)
                                    .frame(Frame::NONE)
                                    .hint_text("筛选当前页：任务 / 记忆 / Agent")
                                    .font(font(12.4))
                                    .desired_width(190.0)
                                    .margin(Margin::symmetric(0, 3))
                                    .text_color(TEXT),
                            );
                        });
                    });
            },
        )
        .response;
    response
}

fn loading_dots(ui: &mut Ui, width: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 20.0), Sense::hover());
    let time = ui.input(|input| input.time) as f32;
    for index in 0..3 {
        let phase = (time * 2.6 - index as f32 * 0.55).sin() * 0.5 + 0.5;
        let x = rect.center().x + (index as f32 - 1.0) * 18.0;
        ui.painter().circle_filled(
            Pos2::new(x, rect.center().y),
            3.2,
            alpha(TERRA, (70.0 + phase * 160.0) as u8),
        );
    }
}

fn command_chip(ui: &mut Ui, command: &str) {
    Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(11))
        .inner_margin(Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.label(
                RichText::new(command)
                    .font(mono(11.2))
                    .color(TEXT),
            );
        });
}

fn parse_cli() -> (String, Page) {
    let mut hub = std::env::var("TRELLIS_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:17873".to_string());
    let mut page = std::env::var("TRELLIS_PAGE")
        .ok()
        .and_then(|value| Page::from_arg(&value))
        .unwrap_or(Page::Dashboard);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--hub" => {
                index += 1;
                if let Some(value) = args.get(index) {
                    hub = value.trim_end_matches('/').to_string();
                }
                index += 1;
            }
            "--page" => {
                index += 1;
                if let Some(value) = args.get(index).and_then(|value| Page::from_arg(value)) {
                    page = value;
                }
                index += 1;
            }
            "--help" | "-h" => {
                println!(
                    "Trellis UI {}\n\nUSAGE:\n    hub-ui [--hub http://127.0.0.1:17873] [--page dashboard|tasks|handoff|memory|agents|assistant]\n",
                    env!("CARGO_PKG_VERSION")
                );
                std::process::exit(0);
            }
            _ => {
                index += 1;
            }
        }
    }
    (hub, page)
}

fn main() -> eframe::Result {
    let (hub, page) = parse_cli();
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([1296.0, 793.0])
                .with_min_inner_size([1240.0, 760.0])
            .with_title("Trellis — Agent 任务与记忆中枢"),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Trellis",
        options,
        Box::new(move |cc| Ok(Box::new(TrellisApp::new(cc, hub.clone(), page)))),
    )
}
