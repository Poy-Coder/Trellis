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
    let upgrading = root.try_exists()?;
    if upgrading {
        install::check_install(&root)?;
        if dialog(
            &format!(
                "退出此目录中的工作台和 Hub，备份数据并升级？\n{}\n\n请先保存工作。",
                root.display()
            ),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        ) != IDYES
        {
            return Ok(());
        }
        request_exit(&root)?;
        install::change(&root, "--upgrade", zip)?;
    } else {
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
    }
    let desk = root.join("Trellis.exe");
    if !upgrading && dialog("创建桌面和开始菜单快捷方式？", MB_YESNO | MB_ICONQUESTION) == IDYES
    {
        let _com = shell::Com::enter()?;
        for desktop in [true, false] {
            if let Err(e) =
                shell::known_folder(desktop).and_then(|folder| shell::create_link(&folder, &desk))
            {
                error(&format!("已安装，未创建快捷方式。{e}"));
            }
        }
    }
    if remember(&root).is_err() {
        error("已安装，未能保存安装目录。")
    }
    Command::new(desk)
        .current_dir(&root)
        .spawn()
        .context("已安装，请手动启动 Trellis.exe")?;
    Ok(())
}
