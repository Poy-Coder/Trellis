//! Windows integration, available only in a native live window. Callers can
//! choose a known folder, never a path, target, argument or icon.
use crate::{diagnostics, App};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    ffi::OsString,
    fs,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows::{
    core::{w, Interface, HSTRING},
    Win32::{
        Storage::FileSystem::MoveFileW,
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, STGM_READ,
        },
        System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ},
        UI::Shell::{
            FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, SHGetKnownFolderPath, ShellLink,
            KF_FLAG_DEFAULT,
        },
    },
};

struct Com;
impl Com {
    fn enter() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        Ok(Self)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn known_folder(desktop: bool) -> Result<PathBuf> {
    let id = if desktop {
        FOLDERID_Desktop
    } else {
        FOLDERID_Programs
    };
    unsafe {
        let raw = SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None)?;
        let path = PathBuf::from(OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.as_ptr().cast()));
        Ok(path)
    }
}

fn buffer_path(value: &[u16]) -> PathBuf {
    let len = value.iter().position(|&v| v == 0).unwrap_or(value.len());
    OsString::from_wide(&value[..len]).into()
}

fn same_target(path: &Path, exe: &Path) -> Result<bool> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let file: IPersistFile = link.cast()?;
        file.Load(&HSTRING::from(path.as_os_str()), STGM_READ)?;
        let mut target = vec![0; 32768];
        let mut args = [0; 256];
        link.GetPath(&mut target, std::ptr::null_mut(), 0)?;
        link.GetArguments(&mut args)?;
        // ShellLink normalizes the casing of directory components.
        Ok(buffer_path(&target)
            .as_os_str()
            .eq_ignore_ascii_case(exe.as_os_str())
            && args[0] == 0)
    }
}

fn create_link(folder: &Path, exe: &Path) -> Result<bool> {
    ensure!(
        folder.is_dir() && exe.is_file(),
        "未找到快捷方式目录或 Trellis 程序"
    );
    let path = folder.join("Trellis.lnk");
    if path.try_exists()? {
        ensure!(
            fs::symlink_metadata(&path)?.is_file() && same_target(&path, exe).unwrap_or(false),
            "已存在其他同名快捷方式。请先重命名原文件，再创建。"
        );
        return Ok(false);
    }
    let temp = folder.join(format!(".Trellis-{}.lnk", uuid::Uuid::new_v4()));
    let parent = exe.parent().context("找不到程序所在的文件夹")?;
    let target = HSTRING::from(exe.as_os_str());
    let temp_name = HSTRING::from(temp.as_os_str());
    let result = (|| -> Result<()> {
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&target)?;
            link.SetWorkingDirectory(&HSTRING::from(parent.as_os_str()))?;
            link.SetDescription(w!("Trellis · Agent 工作台"))?;
            link.SetIconLocation(&target, 0)?;
            let file: IPersistFile = link.cast()?;
            file.Save(&temp_name, true)?;
        }
        // MoveFileW fails if another application created the destination
        // between our check and Save. Never replace a user's existing link.
        unsafe { MoveFileW(&temp_name, &HSTRING::from(path.as_os_str()))? };
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result?;
    Ok(true)
}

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
fn setup_location() -> Option<PathBuf> {
    let mut buf = [0u16; 512];
    let mut len = (buf.len() * 2) as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\PoyCoder\\Trellis"),
            w!("InstallDir"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
        .ok()
        .ok()?;
    }
    Some(buffer_path(&buf))
}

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
    ensure!(!app.preview && !app.demo, "仅支持本机正式工作台");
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
