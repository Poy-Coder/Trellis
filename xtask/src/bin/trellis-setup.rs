//! Double-click setup with a separate, noninteractive maintenance interface.
#![cfg_attr(windows, windows_subsystem = "windows")]
use anyhow::{bail, ensure, Context, Result};
use std::{env, fs, path::Path};
use xtask::{install, payload, verify_payload};
#[cfg(windows)]
#[path = "../setup_windows.rs"]
mod gui;

fn run(interactive: bool) -> Result<()> {
    let exe = env::current_exe()?;
    ensure!(fs::metadata(&exe)?.len() <= 270 * 1024 * 1024, "安装包过大");
    let bytes = fs::read(exe)?;
    let zip = payload(&bytes)?;
    verify_payload(zip)?;
    if interactive {
        #[cfg(windows)]
        return gui::run(zip);
        #[cfg(not(windows))]
        bail!("仅适用于 Windows");
    }
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        #[cfg(windows)]
        [mode, dir] if mode == "--update" => gui::update(zip, Path::new(dir)),
        [verify] if verify == "--verify" => Ok(()),
        [dir] if !dir.to_string_lossy().starts_with('-') => install(zip, Path::new(dir)),
        [mode, dir] => {
            let op = mode.to_str().context("操作无效")?;
            ensure!(
                matches!(op, "--upgrade" | "--rollback" | "--uninstall"),
                "操作无效"
            );
            let root = std::path::absolute(dir)?;
            install::change(&root, op, zip)?;
            // Silent upgrades of isolated portable copies must leave the desktop alone.
            #[cfg(windows)]
            if op == "--upgrade"
                && trellis_windows_shell::setup_location()
                    .is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(root.as_os_str()))
            {
                if let Err(e) = gui::repair_desktop(&root) {
                    eprintln!("升级已完成，无法修复快捷方式。{e}");
                }
            }
            Ok(())
        }
        _ => bail!("请提供新目录，或 --verify、--upgrade、--rollback、--uninstall"),
    }
}
fn main() {
    let interactive = env::args_os().len() == 1;
    if let Err(err) = run(interactive) {
        #[cfg(windows)]
        if interactive || env::args_os().nth(1).is_some_and(|arg| arg == "--update") {
            gui::error(&format!("{err:#}"))
        }
        eprintln!("{err:#}");
        std::process::exit(1);
    }
}
