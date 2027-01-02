//! Interactive, current-user installation. Never terminate a process by name.
use super::*;
use std::{path::PathBuf, process::Command};
use trellis_windows_shell as shell;
use windows::{
    core::{w, HSTRING, PWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                TH32CS_SNAPPROCESS,
            },
            Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ},
            Threading::{
                OpenEventW, OpenProcess, QueryFullProcessImageNameW, SetEvent, WaitForSingleObject,
                EVENT_MODIFY_STATE, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                PROCESS_SYNCHRONIZE,
            },
        },
        UI::WindowsAndMessaging::{
            MessageBoxW, IDNO, IDYES, MB_DEFBUTTON2, MB_ICONERROR, MB_ICONQUESTION, MB_YESNO,
            MB_YESNOCANCEL, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE,
        },
    },
};

fn dialog(text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from(format!("Trellis · {}", xtask::VERSION)),
            style,
        )
    }
}
pub fn error(text: &str) {
    dialog(text, MB_ICONERROR);
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
fn request_exit(root: &Path) -> Result<()> {
    let targets = [
        root.join("Trellis.exe").canonicalize()?,
        root.join("hubd.exe").canonicalize()?,
    ];
    let mut running = vec![];
    unsafe {
        let snapshot = Handle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        let mut row = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as _,
            ..Default::default()
        };
        let mut next = Process32FirstW(snapshot.0, &mut row);
        while next.is_ok() {
            let name = shell::buffer_path(&row.szExeFile);
            let pid = row.th32ProcessID;
            next = Process32NextW(snapshot.0, &mut row);
            if !targets.iter().any(|p| {
                p.file_name()
                    .is_some_and(|f| f.eq_ignore_ascii_case(name.as_os_str()))
            }) {
                continue;
            }
            let Ok(process) = OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                pid,
            )
            .map(Handle) else {
                continue;
            };
            let mut path = vec![0u16; 32768];
            let mut size = path.len() as u32;
            if QueryFullProcessImageNameW(
                process.0,
                PROCESS_NAME_WIN32,
                PWSTR(path.as_mut_ptr()),
                &mut size,
            )
            .is_err()
            {
                continue;
            }
            let Ok(exe) = shell::buffer_path(&path).canonicalize() else {
                continue;
            };
            if let Some(i) = targets.iter().position(|p| *p == exe) {
                running.push((i, pid, process));
            }
        }
        running.sort_by_key(|r| r.0);
        for (_, pid, process) in running {
            if WaitForSingleObject(process.0, 0) == WAIT_OBJECT_0 {
                continue;
            }
            let name = trellis_diagnostics::upgrade_event_name(pid);
            let event = Handle(
                OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(name))
                    .context("请先退出所选目录的工作台和 Hub")?,
            );
            SetEvent(event.0)?;
            ensure!(
                WaitForSingleObject(process.0, 15000) == WAIT_OBJECT_0,
                "程序仍在运行，未替换文件"
            );
        }
    }
    Ok(())
}
fn remember(path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let value: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            w!("Software\\PoyCoder\\Trellis"),
            w!("InstallDir"),
            REG_SZ.0,
            Some(value.as_ptr().cast()),
            (value.len() * 2) as u32,
        )
        .ok()?;
    }
    Ok(())
}
fn location() -> Result<PathBuf> {
    if let Some(root) =
        shell::setup_location().filter(|p| p.is_absolute() && p.join("Trellis.exe").is_file())
    {
        return Ok(root);
    }
    let local = env::var_os("LOCALAPPDATA").context("没有本地应用目录")?;
    Ok(PathBuf::from(local).join("Programs/Trellis"))
}
pub fn run(zip: &[u8]) -> Result<()> {
    let default = location()?;
    let option = dialog(
        &format!(
            "安装到以下目录？\n{}\n\n选“否”可指定已有安装或其他文件夹。",
            default.display()
        ),
        MB_YESNOCANCEL | MB_ICONQUESTION,
    );
    let root = if option == IDYES {
        default
    } else if option == IDNO {
        let Some(dir) = shell::pick(None, "选择 Trellis 安装目录或父文件夹", true)?
        else {
            return Ok(());
        };
        if dir.join("Trellis.exe").is_file() {
            dir
        } else {
            dir.join("Trellis")
        }
    } else {
        return Ok(());
    };
    if root.try_exists()? {
        return upgrade(zip, &root, true);
    }
    if option == IDNO
        && dialog(
            &format!("安装到 {}？", root.display()),
            MB_YESNO | MB_ICONQUESTION,
        ) != IDYES
    {
        return Ok(());
    }
    fs::create_dir_all(root.parent().context("目录无效")?)?;
    install(zip, &root)?;
    let desk = root.join("Trellis.exe");
    if dialog("创建桌面和开始菜单快捷方式？", MB_YESNO | MB_ICONQUESTION) == IDYES {
        let _com = shell::Com::enter()?;
        for desktop in [true, false] {
            if let Err(e) =
                shell::known_folder(desktop).and_then(|folder| shell::create_link(&folder, &desk))
            {
                error(&format!("已安装，未创建快捷方式。{e}"));
            }
        }
    }
    launch(&root, true)
}

// A running portable copy must never update the remembered installation
// or change the default location for a future standalone installation.
pub fn update(zip: &[u8], root: &Path) -> Result<()> {
    ensure!(root.is_absolute(), "需要完整的安装路径");
    upgrade(zip, root, false)
}

fn upgrade(zip: &[u8], root: &Path, save_location: bool) -> Result<()> {
    install::check_install(root)?;
    if dialog(
        &format!(
            "退出此目录中的工作台和 Hub 并升级？校验成功后清除旧程序、升级备份及识别出的 v0.x 旧数据。\n{}\n\n如要保留历史，请先另存数据。",
            root.display()
        ),
        MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
    ) != IDYES
    {
        return Ok(());
    }
    request_exit(root)?;
    install::change(root, "--upgrade", zip)?;
    if let Err(e) = repair_desktop(root) {
        error(&format!("升级已完成，无法修复失效的桌面快捷方式。{e}"));
    }
    launch(root, save_location)
}

pub fn repair_desktop(root: &Path) -> Result<()> {
    let _com = shell::Com::enter()?;
    repair_link(&shell::known_folder(true)?, &root.join("Trellis.exe"))
}

fn repair_link(folder: &Path, exe: &Path) -> Result<()> {
    use std::os::windows::fs::MetadataExt;
    use windows::{
        core::Interface,
        Win32::{
            System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ},
            UI::Shell::{IShellLinkW, ShellLink},
        },
    };
    install::check_directory(folder)?;
    let path = folder.join("Trellis.lnk");
    let Ok(meta) = path.symlink_metadata() else {
        return Ok(());
    };
    if !meta.is_file() || meta.file_attributes() & 0x400 != 0 || meta.len() > 1024 * 1024 {
        return Ok(());
    }
    let original = fs::read(&path)?;
    // Raw path only. Never resolve, launch or follow network/custom shortcuts.
    let target = unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let file: IPersistFile = link.cast()?;
        file.Load(&HSTRING::from(path.as_os_str()), STGM_READ)?;
        let mut target = vec![0; 32768];
        let mut args = [0; 256];
        link.GetPath(&mut target, std::ptr::null_mut(), 4)?;
        link.GetArguments(&mut args)?;
        if args[0] != 0 {
            return Ok(());
        }
        shell::buffer_path(&target)
    };
    if !target.is_absolute()
        || !matches!(target.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
        || !target
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("Trellis.exe"))
    {
        return Ok(());
    }
    for p in target.ancestors().collect::<Vec<_>>().into_iter().rev() {
        match p.symlink_metadata() {
            Ok(m) if m.file_attributes() & 0x400 == 0 => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let scratch = tempfile::tempdir_in(folder)?;
                shell::create_link(scratch.path(), exe)?;
                let replacement = scratch.path().join("Trellis.lnk");
                ensure!(
                    shell::same_target(&replacement, exe)?
                        && path.symlink_metadata()?.file_attributes() & 0x400 == 0
                        && fs::read(&path)? == original,
                    "快捷方式已变化"
                );
                fs::rename(replacement, &path)?;
                break;
            }
            _ => break,
        }
    }
    Ok(())
}

fn launch(root: &Path, save_location: bool) -> Result<()> {
    if save_location && remember(root).is_err() {
        error("已安装，未能保存安装目录。")
    }
    Command::new(root.join("Trellis.exe"))
        .current_dir(root)
        .spawn()
        .context("已安装，请手动启动 Trellis.exe")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::windows::process::CommandExt,
        process::{Child, Stdio},
        thread,
        time::{Duration, Instant},
    };

    #[test]
    fn repairs_only_a_broken_trellis_link() -> Result<()> {
        let _com = shell::Com::enter()?;
        let temp = tempfile::tempdir()?;
        let folder = temp.path();
        let link = folder.join("Trellis.lnk");
        let old = folder.join("old").join("Trellis.exe");
        let new = folder.join("Trellis.exe");
        fs::create_dir(folder.join("old"))?;
        fs::write(&old, b"old")?;
        fs::write(&new, b"new")?;
        shell::create_link(folder, &old)?;
        repair_link(folder, &new)?;
        assert!(shell::same_target(&link, &old)?);
        fs::remove_file(&old)?;
        repair_link(folder, &new)?;
        assert!(shell::same_target(&link, &new)?);
        Ok(())
    }

    const CHILD: &str = "TRELLIS_SETUP_TEST_CHILD";

    #[test]
    fn simulated_program() {
        if env::var_os(CHILD).is_none() {
            return;
        }
        let signal = trellis_diagnostics::UpgradeExit::listen();
        let start = Instant::now();
        while !signal.requested() {
            assert!(start.elapsed() < Duration::from_secs(45));
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn start(path: &Path) -> Result<Child> {
        fs::copy(env::current_exe()?, path)?;
        let mut child = Command::new(path)
            .args(["--exact", "gui::tests::simulated_program"])
            .env(CHILD, "1")
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .stdout(Stdio::null())
            .spawn()?;
        let start = Instant::now();
        let name = HSTRING::from(trellis_diagnostics::upgrade_event_name(child.id()));
        loop {
            if let Ok(event) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &name) } {
                drop(Handle(event));
                return Ok(child);
            }
            ensure!(
                child.try_wait()?.is_none(),
                "test process stopped before listening"
            );
            ensure!(
                start.elapsed() < Duration::from_secs(15),
                "test process did not start"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn upgrade_only_exits_programs_in_selected_folder() -> Result<()> {
        let temp = env::temp_dir().join(format!("trellis-exit-{}", uuid::Uuid::new_v4()));
        let selected = temp.join("升级 测试");
        let other = temp.join("另一个目录");
        fs::create_dir_all(&selected)?;
        fs::create_dir(&other)?;
        let mut desk = start(&selected.join("Trellis.exe"))?;
        let mut hub = start(&selected.join("hubd.exe"))?;
        let mut unrelated = start(&other.join("hubd.exe"))?;
        fs::write(other.join("Trellis.exe"), [])?;
        request_exit(&selected)?;
        assert!(desk.try_wait()?.is_some_and(|s| s.success()));
        assert!(hub.try_wait()?.is_some_and(|s| s.success()));
        assert!(unrelated.try_wait()?.is_none());
        request_exit(&other)?;
        assert!(unrelated.try_wait()?.is_some_and(|s| s.success()));
        drop((desk, hub, unrelated));
        fs::remove_dir_all(temp)?;
        Ok(())
    }
}
