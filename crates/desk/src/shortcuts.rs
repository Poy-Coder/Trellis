//! Windows integration, available only in a native live window. Callers can
//! choose a known folder, never a path, target, argument or icon.
use crate::{diagnostics, App};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{fs,path::Path};
use trellis_windows_shell::{Com,known_folder,create_link,setup_location};

fn offer(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM desktop_preferences WHERE name='shortcut_prompt')",
        [],
        |row| row.get(0),
    )?)
}

fn dismiss(conn: &Connection) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO desktop_preferences(name) VALUES('shortcut_prompt')",
        [],
    )?;
    Ok(())
}

// Setup already offered both shortcut choices, including declining both.
// Only suppress the prompt for its exact destination, never other ZIP copies.
fn setup_offered(exe: &Path, directory: Option<&Path>) -> bool {
    directory.is_some_and(|dir| {
        dir.is_absolute()
            && dir
                .join("Trellis.exe")
                .as_os_str()
                .eq_ignore_ascii_case(exe.as_os_str())
    })
}

pub fn state(conn: &Connection) -> Result<Value> {
    let (recording, previous) = diagnostics::status();
    let show = offer(conn)?
        && !std::env::current_exe()
            .is_ok_and(|exe| setup_offered(&exe, setup_location().as_deref()));
    Ok(json!({"offer":show, "recording":recording, "previous":previous}))
}

pub fn command(app: &App, op: &str, params: &Value) -> Result<Value> {
    ensure!(!app.demo, "仅支持本机正式工作台");
    if op == "open-diagnostics" {
        let folder = app.dir.join("diagnostics");
        ensure!(
            fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir()),
            "未找到运行记录目录"
        );
        std::process::Command::new("explorer.exe")
            .arg(
                folder
                    .canonicalize()?
                    .to_string_lossy()
                    .trim_start_matches(r"\\?\"),
            )
            .spawn()?;
        return Ok(json!({"message":"已打开本机运行记录目录"}));
    }
    let message = match params["target"].as_str() {
        Some("dismiss") => "以后可以在接入设置里创建快捷方式",
        Some(option @ ("desktop" | "start")) => {
            let _com = Com::enter()?;
            let desktop = option == "desktop";
            let folder = known_folder(desktop).context("无法打开当前用户的快捷方式目录")?;
            if !create_link(&folder, &std::env::current_exe()?)? {
                "已存在指向当前程序的快捷方式"
            } else if desktop {
                "已创建桌面快捷方式"
            } else {
                "已添加到开始菜单的应用列表"
            }
        }
        _ => bail!("请选择桌面或开始菜单"),
    };
    dismiss(&app.local.lock().unwrap())?;
    Ok(json!({"message":message}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use trellis_windows_shell::{same_target,buffer_path};
    use windows::{core::{Interface,HSTRING},Win32::{
        System::Com::{CoCreateInstance,IPersistFile,CLSCTX_INPROC_SERVER,STGM_READ},
        UI::Shell::{IShellLinkW,ShellLink},
    }};

    #[test]
    fn unicode_shortcut_roundtrip_preserves_other_files_and_records_choice() -> Result<()> {
        let _com = Com::enter()?;
        let dir = std::env::temp_dir().join(format!("Trellis 快捷方式 {}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        let exe = dir.join("Trellis.exe");
        assert!(setup_offered(&exe, Some(&dir)));
        assert!(!setup_offered(&exe, None));
        assert!(!setup_offered(&exe, Some(&dir.join("other"))));
        fs::write(&exe, b"test")?;
        let path = dir.join("Trellis.lnk");
        fs::write(&path, b"existing user file")?;
        assert!(create_link(&dir, &exe).is_err());
        assert_eq!(fs::read(&path)?, b"existing user file");
        fs::remove_file(&path)?;
        assert!(create_link(&dir, &exe)?);
        let original = fs::read(&path)?;
        assert!(same_target(&path, &exe)?);
        assert!(!create_link(&dir, &exe)?);
        assert!(create_link(&dir, &std::env::current_exe()?).is_err());
        assert_eq!(fs::read(&path)?, original);
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let file: IPersistFile = link.cast()?;
            file.Load(&HSTRING::from(path.as_os_str()), STGM_READ)?;
            let mut buffer = vec![0; 32768];
            let mut index = -1;
            link.GetIconLocation(&mut buffer, &mut index)?;
            assert_eq!(index, 0);
            assert!(buffer_path(&buffer)
                .as_os_str()
                .eq_ignore_ascii_case(exe.as_os_str()));
            link.GetWorkingDirectory(&mut buffer)?;
            assert!(buffer_path(&buffer)
                .as_os_str()
                .eq_ignore_ascii_case(dir.as_os_str()));
        }
        {
            let db = crate::local::open(&dir, false)?;
            assert!(offer(&db)?);
            dismiss(&db)?;
            dismiss(&db)?;
        }
        assert!(!offer(&crate::local::open(&dir, false)?)?);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
