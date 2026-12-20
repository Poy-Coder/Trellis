//! Shared domain objects and wire types for the Trellis hub.
//!
//! This crate deliberately contains no I/O. The daemon and the desktop UI
//! both speak these types over localhost HTTP.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub description: String,
    pub accent: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Branch {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub description: String,
    pub color: String,
    pub ord: i64,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Todo,
    Doing,
    Review,
    Done,
    Shelved,
    Abandoned,
}

impl TaskStatus {
    pub const ALL: [TaskStatus; 6] = [
        TaskStatus::Todo,
        TaskStatus::Doing,
        TaskStatus::Review,
        TaskStatus::Done,
        TaskStatus::Shelved,
        TaskStatus::Abandoned,
    ];

    pub const fn is_open(self) -> bool {
        matches!(self, Self::Todo | Self::Doing | Self::Review)
    }

    pub const fn is_stopped(self) -> bool {
        matches!(self, Self::Shelved | Self::Abandoned)
    }

    pub fn choices() -> [(&'static str, &'static str); Self::ALL.len()] {
        Self::ALL.map(|s| (s.as_str(), s.label()))
    }

    pub fn canonical(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == value)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TaskStatus::Todo => "todo",
            TaskStatus::Doing => "doing",
            TaskStatus::Review => "review",
            TaskStatus::Done => "done",
            TaskStatus::Shelved => "shelved",
            TaskStatus::Abandoned => "abandoned",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "todo" | "backlog" | "queued" => Some(TaskStatus::Todo),
            "doing" | "in_progress" | "working" | "active" => Some(TaskStatus::Doing),
            "review" | "in_review" | "waiting_review" => Some(TaskStatus::Review),
            "done" | "completed" | "complete" => Some(TaskStatus::Done),
            "shelved" => Some(TaskStatus::Shelved),
            "abandoned" => Some(TaskStatus::Abandoned),
            other => other.parse::<i64>().ok().and_then(|n| Self::from_index(n)),
        }
    }

    pub fn from_index(index: i64) -> Option<Self> {
        match index {
            0 => Some(TaskStatus::Todo),
            1 => Some(TaskStatus::Doing),
            2 => Some(TaskStatus::Review),
            3 => Some(TaskStatus::Done),
            4 => Some(TaskStatus::Shelved),
            5 => Some(TaskStatus::Abandoned),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TaskStatus::Todo => "待办",
            TaskStatus::Doing => "进行中",
            TaskStatus::Review => "待验收",
            TaskStatus::Done => "已完成",
            TaskStatus::Shelved => "已搁置",
            TaskStatus::Abandoned => "已放弃",
        }
    }

    pub fn eyebrow(self) -> &'static str {
        match self {
            TaskStatus::Todo => "TO DO",
            TaskStatus::Doing => "IN MOTION",
            TaskStatus::Review => "IN REVIEW",
            TaskStatus::Done => "ARCHIVED",
            TaskStatus::Shelved => "SHELVED",
            TaskStatus::Abandoned => "ABANDONED",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Low,
    Medium,
    High,
    Urgent,
}

impl Priority {
    pub fn as_str(self) -> &'static str {
        match self {
            Priority::Low => "low",
            Priority::Medium => "medium",
            Priority::High => "high",
            Priority::Urgent => "urgent",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "low" => Some(Priority::Low),
            "medium" | "normal" => Some(Priority::Medium),
            "high" => Some(Priority::High),
            "urgent" | "critical" => Some(Priority::Urgent),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Priority::Low => "低",
            Priority::Medium => "中",
            Priority::High => "高",
            Priority::Urgent => "紧急",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub project_id: String,
    pub branch_id: String,
    pub title: String,
    pub summary: String,
    pub status: TaskStatus,
    pub progress: u8,
    pub priority: Priority,
    pub next_action: Option<String>,
    pub blocked: bool,
    pub blocked_reason: Option<String>,
    pub waiting_on: Option<String>,
    pub driver_agent: Option<String>,
    pub session_ref: Option<String>,
    pub labels: Vec<String>,
    pub due: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub lane_order: i64,
    pub provenance: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    Online,
    Idle,
    Offline,
    Pending,
}

impl AgentStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            AgentStatus::Online => "online",
            AgentStatus::Idle => "idle",
            AgentStatus::Offline => "offline",
            AgentStatus::Pending => "pending",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "online" | "active" => Some(AgentStatus::Online),
            "idle" => Some(AgentStatus::Idle),
            "offline" | "disconnected" => Some(AgentStatus::Offline),
            "pending" | "not_connected" => Some(AgentStatus::Pending),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub tagline: String,
    pub description: String,
    pub accent: String,
    pub status: AgentStatus,
    pub last_seen: Option<String>,
    pub capabilities: Vec<String>,
    pub model_hint: Option<String>,
    pub transport: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InboxKind {
    Memory,
    Proposal,
    Progress,
}

impl InboxKind {
    pub fn as_str(self) -> &'static str {
        match self {
            InboxKind::Memory => "memory",
            InboxKind::Proposal => "proposal",
            InboxKind::Progress => "progress",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "memory" => Some(InboxKind::Memory),
            "proposal" => Some(InboxKind::Proposal),
            "progress" => Some(InboxKind::Progress),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            InboxKind::Memory => "记忆",
            InboxKind::Proposal => "建议",
            InboxKind::Progress => "进展",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InboxStatus {
    Pending,
    Accepted,
    Dismissed,
}

impl InboxStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            InboxStatus::Pending => "pending",
            InboxStatus::Accepted => "accepted",
            InboxStatus::Dismissed => "dismissed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(InboxStatus::Pending),
            "accepted" => Some(InboxStatus::Accepted),
            "dismissed" => Some(InboxStatus::Dismissed),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InboxItem {
    pub id: String,
    pub agent_id: String,
    pub kind: InboxKind,
    pub title: String,
    pub summary: String,
    pub detail: Option<String>,
    pub evidence: Vec<String>,
    pub task_id: Option<String>,
    pub status: InboxStatus,
    pub created_at: String,
    pub confidence: Option<f32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemorySource {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub workspace: String,
    pub accent: String,
    pub snapshot_count: u32,
    pub note: String,
    pub ord: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryDoc {
    pub id: String,
    /// Derived from accepted inbox records, never written into a source snapshot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub task_ids: Vec<String>,
    pub source_id: String,
    pub workspace: String,
    pub rel_path: String,
    pub title: String,
    pub layer: String,
    pub topic: String,
    pub excerpt: String,
    pub content: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub snapshot_id: String,
    pub snapshot_label: String,
    pub captured_at: String,
    pub immutable: bool,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProfileSection {
    pub title: String,
    pub body: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub version: String,
    pub summary: String,
    pub sections: Vec<ProfileSection>,
    pub generated_at: String,
    pub model: Option<String>,
    pub source_count: u32,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub port: u16,
    pub endpoint: String,
    pub demo: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TaskEvent {
    pub at: String,
    pub actor: String,
    pub kind: String,
    pub subject: String,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TaskDependency {
    pub task_id: String,
    pub depends_on_task_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppState {
    pub server: ServerInfo,
    pub projects: Vec<Project>,
    pub branches: Vec<Branch>,
    pub tasks: Vec<Task>,
    pub agents: Vec<Agent>,
    pub inbox: Vec<InboxItem>,
    pub memory_sources: Vec<MemorySource>,
    pub memory_docs: Vec<MemoryDoc>,
    pub profile: Option<Profile>,
    #[serde(default)]
    pub task_events: Vec<TaskEvent>,
    #[serde(default)]
    pub task_dependencies: Vec<TaskDependency>,
}

impl AppState {
    /// Restrict task-facing data to one workspace while keeping memory, inbox,
    /// agents and the profile global.
    pub fn scope_to_project(&mut self, project_id: &str) {
        self.projects.retain(|project| project.id == project_id);
        self.branches
            .retain(|branch| branch.project_id == project_id);
        let task_ids: std::collections::HashSet<String> = self
            .tasks
            .iter()
            .filter(|task| task.project_id == project_id)
            .map(|task| task.id.clone())
            .collect();
        self.tasks.retain(|task| task_ids.contains(&task.id));
        self.task_events
            .retain(|event| task_ids.contains(&event.subject));
        self.task_dependencies.retain(|dependency| {
            task_ids.contains(&dependency.task_id)
                && task_ids.contains(&dependency.depends_on_task_id)
        });
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct CreateTaskRequest {
    pub project_id: Option<String>,
    pub branch_id: Option<String>,
    pub title: String,
    pub summary: Option<String>,
    pub next_action: Option<String>,
    pub status: Option<TaskStatus>,
    pub priority: Option<Priority>,
    pub labels: Option<Vec<String>>,
    pub due: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct UpdateTaskRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub next_action: Option<String>,
    #[serde(default)]
    pub priority: Option<Priority>,
    #[serde(default)]
    pub due: Option<String>,
    #[serde(default)]
    pub depends_on: Option<Vec<String>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MoveTaskRequest {
    pub status: TaskStatus,
    #[serde(default)]
    pub expected: Option<TaskStatus>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResolveInboxRequest {
    pub accepted: bool,
    /// Workspace to use when accepting a task proposal without a valid project hint.
    #[serde(default)]
    pub project_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentSetup {
    pub agent_id: String,
    pub display_name: String,
    pub format: String,
    pub snippet: String,
    pub instructions: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelConfig {
    #[serde(default = "default_model_protocol")]
    pub protocol: String,
    pub base_url: String,
    pub model: String,
    #[serde(default)]
    pub api_key: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelSettings {
    pub protocol: String,
    pub base_url: String,
    pub model: String,
    pub has_key: bool,
}

fn default_model_protocol() -> String {
    "openai".to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AssistantChatRequest {
    pub config: ModelConfig,
    pub messages: Vec<ChatMessage>,
    #[serde(default)]
    pub enable_tools: bool,
    /// 旧版请求的兼容字段。Hub 不再接受模型直接写入。
    #[serde(default)]
    pub allow_writes: bool,
    /// 当前选中的工作区；仅用于新任务默认归属与系统提示中的「当前工作区」标记，不裁剪可见数据。
    #[serde(default)]
    pub project_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AssistantChatResponse {
    pub reply: String,
    pub model: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProfileGenerateRequest {
    pub config: ModelConfig,
    #[serde(default)]
    pub instructions: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Health {
    pub ok: bool,
    pub name: String,
    pub version: String,
    pub demo: bool,
}
