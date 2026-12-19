//! Local policies shared by the desktop and Hub. Wire types stay in hub-core.
pub mod bridge;
pub mod documents;
pub mod experience;
pub mod association;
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

pub const ACTIVITY_WINDOW_MS: i64 = 15 * 60 * 1000;

pub fn recent_activity(now: i64, at: i64) -> bool {
    (0..=ACTIVITY_WINDOW_MS).contains(&now.saturating_sub(at))
}

// Only the Hub generates these IDs. A matching ID is never authentication.
pub fn custom_mcp(id: &str) -> bool {
    id.strip_prefix("mcp-").is_some_and(|s| {
        s.len() == 32
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

pub fn supports_mcp(id: &str) -> bool {
    MCP_CLIENTS.contains(&id) || custom_mcp(id)
}

pub fn supports_handoff(id: &str) -> bool {
    supports_mcp(id) || id == "doubao"
}

pub fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}
