//! The desktop, local inventory and Hub snapshot readers must agree on a
//! client's home. Resolution never probes an alternate account or reads files.
//! Callers use storage::directory/open_regular before accessing the result.
use anyhow::{Context, Result};
use std::{env, path::PathBuf};

fn home(key: &str, default: &str) -> Result<PathBuf> {
    if let Some(value) = env::var_os(key).filter(|v| !v.is_empty()) {
        return Ok(value.into());
    }
    Ok(env::home_dir().context("找不到本机用户目录")?.join(default))
}

pub fn codex() -> Result<PathBuf> {
    home("CODEX_HOME", ".codex")
}

pub fn myagents() -> Result<PathBuf> {
    home("MYAGENTS_HOME", ".myagents")
}

pub fn workbuddy() -> Result<PathBuf> {
    home("TRELLIS_WORKBUDDY_HOME", ".workbuddy")
}

pub fn claude() -> Result<PathBuf> {
    home("CLAUDE_CONFIG_DIR", ".claude")
}

pub fn dsh() -> Result<PathBuf> {
    home("TRELLIS_DSH_HOME", ".dsh")
}

pub fn gemini() -> Result<PathBuf> {
    // GEMINI_CLI_HOME normally names the parent. Accept an explicit
    // .gemini directory too, without scanning two locations.
    let base = home("GEMINI_CLI_HOME", "")?;
    Ok(if base.ends_with(".gemini") {
        base
    } else {
        base.join(".gemini")
    })
}

pub fn opencode_config() -> Result<PathBuf> {
    Ok(home("XDG_CONFIG_HOME", ".config")?.join("opencode"))
}

pub fn opencode_data() -> Result<PathBuf> {
    Ok(home("XDG_DATA_HOME", ".local/share")?.join("opencode"))
}
