//! Shared contracts for the desktop and the authenticated local Hub.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Agent {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExperienceStatus {
    Draft,
    Verified,
    Archived,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceRef {
    pub device: String,
    pub agent: String,
    pub session_id: String,
    pub date: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExperienceCard {
    pub id: String,
    pub title: String,
    pub status: ExperienceStatus,
    pub tags: Vec<String>,
    pub project: Option<String>,
    pub sources: Vec<SourceRef>,
    pub created_at: String,
    pub updated_at: String,
    pub markdown: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryRef {
    pub path: String,
    pub line: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CleanupNotice {
    pub id: String,
    pub kind: String,
    pub target: String,
    pub reason: String,
    pub replacement: Option<String>,
    pub restorable: bool,
    pub stale_memory_refs: Vec<MemoryRef>,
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

fn default_model_protocol() -> String {
    "openai".to_string()
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Health {
    pub ok: bool,
    pub name: String,
    pub version: String,
    pub demo: bool,
}
