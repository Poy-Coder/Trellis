//! The desktop, local inventory and Hub snapshot readers must agree on a
//! client's home. Resolution never probes an alternate account or reads files.
//! Callers use storage::directory/open_regular before accessing the result.
use anyhow::{ensure, Context, Result};
use std::{
    env,
    path::{Path, PathBuf},
};

pub fn expand_home(path: &Path) -> Result<PathBuf> {
    if let Ok(rest) = path.strip_prefix("~") {
        anyhow::ensure!(
            rest.components()
                .all(|p| matches!(p, std::path::Component::Normal(_))),
            "请填写本机目录"
        );
        return Ok(env::home_dir().context("找不到用户目录")?.join(rest));
    }
    Ok(path.to_owned())
}

/// Never import arbitrary user environment settings into this process.
pub fn variable(key: &str) -> Option<std::ffi::OsString> {
    if !matches!(
        key,
        "CODEX_HOME"
            | "CLAUDE_CONFIG_DIR"
            | "MYAGENTS_HOME"
            | "GEMINI_CLI_HOME"
            | "HERMES_HOME"
            | "ANTIGRAVITY_HOME"
            | "AGY_HOME"
            | "DSH_HOME"
            | "WORKBUDDY_HOME"
            | "TRELLIS_DSH_HOME"
            | "TRELLIS_DOUBAO_HOME"
            | "TRELLIS_WORKBUDDY_HOME"
            | "XDG_CONFIG_HOME"
            | "XDG_DATA_HOME"
            | "OPENCODE_DB"
    ) {
        return None;
    }
    if let Some(v) = env::var_os(key).filter(|s| !s.is_empty()) {
        return Some(v);
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::System::Registry::*;
        let key: Vec<u16> = key.encode_utf16().chain([0]).collect();
        let mut buf = vec![0u16; 32768];
        let mut size = (buf.len() * 2) as u32;
        // RegGetValue expands REG_EXPAND_SZ, terminates the buffer and never writes to HKCU.
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                windows_sys::core::w!("Environment"),
                key.as_ptr(),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if result == 0 && buf[0] != 0 {
            return Some(std::ffi::OsString::from_wide(
                &buf[..buf.iter().position(|x| *x == 0)?],
            ));
        }
    }
    None
}

/// Lexical checks precede any filesystem access, including link inspection.
pub fn data_path(path: &Path) -> Result<()> {
    use std::path::Component;
    crate::storage::local_disk(path)?;
    ensure!(path.file_name().is_some(), "请选择客户端专用目录");
    let mut names = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(n) => {
                let name = n.to_str().context("路径编码无效")?.to_lowercase();
                ensure!(
                    !name.chars().any(char::is_control)
                        && !name.ends_with([' ', '.'])
                        && !name.contains([':', '\\'])
                        && !matches!(
                            name.as_str(),
                            ".ssh"
                                | ".aws"
                                | ".gnupg"
                                | ".azure"
                                | ".kube"
                                | ".docker"
                                | "keychains"
                                | "credentials"
                                | "secrets"
                                | ".git"
                                | "system volume information"
                                | "$recycle.bin"
                                | "windows"
                                | "system32"
                                | "syswow64"
                                | "program files"
                                | "program files (x86)"
                                | "programdata"
                        )
                        && !name.starts_with(".env")
                        && !name.starts_with("progra~"),
                    "禁止读取系统或敏感目录"
                );
                #[cfg(windows)]
                {
                    let device = name.split('.').next().unwrap_or("").trim_end();
                    ensure!(
                        !matches!(device, "con" | "conin$" | "conout$" | "aux" | "prn" | "nul")
                            && !((device.starts_with("com") || device.starts_with("lpt"))
                                && device.len() == 4
                                && device.as_bytes()[3].is_ascii_digit()),
                        "不读取设备路径"
                    );
                }
                names.push(name);
            }
            Component::ParentDir => anyhow::bail!("路径不能回退"),
            _ => (),
        }
    }
    let first = names.first().context("请指定数据目录")?.as_str();
    ensure!(
        !matches!(
            first,
            "system"
                | "etc"
                | "bin"
                | "usr"
                | "sbin"
                | "dev"
                | "proc"
                | "sys"
                | "boot"
                | "network"
                | "net"
                | "library"
                | "applications"
        ) && !(first == "private" && names.get(1).is_some_and(|s| s == "etc"))
            && !(names.len() == 1
                && matches!(
                    first,
                    "users" | "home" | "private" | "volumes" | "var" | "tmp"
                )),
        "禁止读取系统或敏感目录"
    );
    if let Some(home) = env::home_dir() {
        for dir in [
            "",
            ".config",
            ".local/share",
            "AppData",
            "AppData/Roaming",
            "AppData/Local",
            "Library",
            "Library/Application Support",
            "Desktop",
            "Documents",
            "Downloads",
        ] {
            let blocked = home.join(dir);
            #[cfg(windows)]
            {
                let normalized = |p: &Path| {
                    p.to_string_lossy()
                        .trim_start_matches(r"\\?\")
                        .replace('/', r"\")
                        .trim_end_matches('\\')
                        .to_lowercase()
                };
                ensure!(
                    normalized(path) != normalized(&blocked),
                    "请选择客户端专用目录"
                );
            }
            #[cfg(not(windows))]
            ensure!(path != blocked, "请选择客户端专用目录");
        }
    }
    Ok(())
}

fn home(key: &str, default: &str) -> Result<PathBuf> {
    if let Some(value) = variable(key) {
        return expand_home(Path::new(&value));
    }
    Ok(env::home_dir().context("找不到本机用户目录")?.join(default))
}

/// Read only the desktop's explicit history directory, never model credentials.
/// An unavailable selected root stays selected; callers report its read error.
pub fn configured_history_root(data_dir: &Path, id: &str) -> Result<Option<PathBuf>> {
    use rusqlite::OptionalExtension;
    // In-memory fixture Stores and standalone Hub installations have no desktop.
    let db_path = std::path::absolute(data_dir)?.join("desk.db");
    let Some(db) = crate::storage::open_local(&db_path)? else {
        return Ok(None);
    };
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='client_roots_v1')",
        [],
        |r| r.get(0),
    )?;
    if !exists {
        return Ok(None);
    }
    let root: Option<String> = db
        .query_row(
            "SELECT root FROM client_roots_v1 WHERE client=?1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(root.map(PathBuf::from))
}

pub fn codex_default() -> Result<PathBuf> {
    Ok(env::home_dir()
        .context("找不到本机用户目录")?
        .join(".codex"))
}

pub fn codex() -> Result<PathBuf> {
    home("CODEX_HOME", ".codex")
}

pub fn myagents() -> Result<PathBuf> {
    home("MYAGENTS_HOME", ".myagents")
}

pub fn workbuddy() -> Result<PathBuf> {
    if variable("TRELLIS_WORKBUDDY_HOME").is_none() {
        if let Some(p) = variable("WORKBUDDY_HOME") {
            return expand_home(Path::new(&p));
        }
    }
    home("TRELLIS_WORKBUDDY_HOME", ".workbuddy")
}

pub fn claude() -> Result<PathBuf> {
    home("CLAUDE_CONFIG_DIR", ".claude")
}

pub fn dsh() -> Result<PathBuf> {
    if variable("TRELLIS_DSH_HOME").is_none() {
        if let Some(p) = variable("DSH_HOME") {
            return expand_home(Path::new(&p));
        }
    }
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
