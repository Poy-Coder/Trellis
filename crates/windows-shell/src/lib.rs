//! Windows shell operations shared by the native desktop and setup.
#![cfg(windows)]
use anyhow::{ensure, Context, Result};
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

/// The desktop and the installer must agree on the directory containing data/.
/// A packaged copy inside a checkout still keeps the original workspace.
pub fn workspace_root(programs: &Path) -> &Path {
    if programs
        .file_name()
        .is_some_and(|s| s.eq_ignore_ascii_case("Trellis"))
    {
        if let Some(parent) = programs
            .parent()
            .filter(|p| p.join("crates/desk/Cargo.toml").is_file())
        {
            return parent;
        }
    }
    programs
}

pub struct Com;
impl Com {
    pub fn enter() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        Ok(Self)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub fn known_folder(desktop: bool) -> Result<PathBuf> {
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

pub fn buffer_path(value: &[u16]) -> PathBuf {
    let len = value.iter().position(|&v| v == 0).unwrap_or(value.len());
    OsString::from_wide(&value[..len]).into()
}

pub fn same_target(path: &Path, exe: &Path) -> Result<bool> {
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

pub fn create_link(folder: &Path, exe: &Path) -> Result<bool> {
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

pub fn setup_location() -> Option<PathBuf> {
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

pub fn pick(
    owner: Option<windows::Win32::Foundation::HWND>,
    title: &str,
    directory: bool,
) -> Result<Option<PathBuf>> {
    use windows::Win32::{
        System::Com::COINIT_APARTMENTTHREADED,
        UI::Shell::{
            FileOpenDialog, IFileOpenDialog, FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST,
            FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
        },
    };
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _guard = Com;
        let picker: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        picker.SetTitle(&HSTRING::from(title))?;
        let mode = if directory {
            FOS_PICKFOLDERS | FOS_PATHMUSTEXIST
        } else {
            FOS_FILEMUSTEXIST
        };
        picker.SetOptions(FOS_DONTADDTORECENT | FOS_FORCEFILESYSTEM | mode)?;
        if let Err(e) = picker.Show(owner) {
            if e.code() == windows::core::HRESULT::from_win32(1223) {
                return Ok(None);
            }
            return Err(e.into());
        }
        let raw = picker.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = PathBuf::from(OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.as_ptr().cast()));
        Ok(Some(path))
    }
}
