//! Local policies shared by the desktop and Hub. Wire types stay in hub-core.
pub mod bridge;
pub mod documents;
pub mod model_endpoint;
pub mod privacy;
pub mod storage;

/// A local handoff can target a read-only client. A Hub grant requires MCP.
pub const MCP_CLIENTS: &[&str] = &[
    "codex",
    "myagents",
    "claude-code",
    "workbuddy",
    "dsh",
    "gemini-cli",
    "opencode",
];

pub fn supports_mcp(id: &str) -> bool {
    MCP_CLIENTS.contains(&id)
}

pub fn supports_handoff(id: &str) -> bool {
    supports_mcp(id) || id == "doubao"
}

pub fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}
