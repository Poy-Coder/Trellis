//! Local policies shared by the desktop and Hub. Wire types stay in hub-core.
pub mod association;
pub mod bridge;
pub mod budget;
pub mod client_paths;
pub mod clients;
pub mod documents;
pub mod evidence;
pub mod model_endpoint;
pub mod privacy;
pub mod project;
pub mod storage;
#[cfg(test)]
mod wal_test;

pub const ACTIVITY_WINDOW_MS: i64 = 15 * 60 * 1000;

pub fn recent_activity(now: i64, at: i64) -> bool {
    (0..=ACTIVITY_WINDOW_MS).contains(&now.saturating_sub(at))
}

// Only the Hub generates these IDs. A matching ID is never authentication.
pub fn custom_mcp(id: &str) -> bool {
    generated_id(id, "mcp-", 32)
}

pub fn reserved_source(id: &str) -> bool {
    supports_handoff(id)
        || generated_id(id, "mapped-", 16)
        || matches!(id, "all" | "local" | "__proto__" | "constructor")
}

fn generated_id(id: &str, prefix: &str, digits: usize) -> bool {
    id.strip_prefix(prefix).is_some_and(|s| {
        s.len() == digits
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

pub fn supports_mcp(id: &str) -> bool {
    clients::builtin(id).is_some_and(|c| c.mcp) || custom_mcp(id)
}

pub fn supports_handoff(id: &str) -> bool {
    clients::builtin(id).is_some() || custom_mcp(id)
}

pub fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}
pub mod cleanup;
pub mod demo;
mod files;
pub mod git_sync;
pub mod radar;
pub mod review;
pub mod vault;
