//! Native-only dispatch gate. No UI-supplied launch path, command, session
//! title or model-facing "launch" tool. Never infer task acceptance from a window.
use crate::{navigate, App};
use serde_json::{json, Value};
use std::sync::Mutex;

static DELIVERING: Mutex<()> = Mutex::new(());

/// Only display data crosses to the window. The worker retains the destination,
/// the selected program and the final authorization check.
pub(crate) struct Prompt {
    pub agent: String,
    pub title: String,
    pub note: &'static str,
    pub action: String,
    pub path: Option<String>,
}

impl Prompt {
    pub(crate) fn open(agent: &str, client: &str, grant: bool) -> Self {
        Self {
            agent: agent.into(),
            title: if grant {
                "已允许认领任务"
            } else {
                "工单已保存"
            }
            .into(),
            note: if grant {
                "打开后仍需在客户端认领任务。"
            } else {
                "打开后不会自动发送消息或认领任务。"
            },
            action: format!("打开 {client}"),
            path: None,
        }
    }
    fn ask(self, app: &App) -> bool {
        app.prompts.get().is_some_and(|ui| ui.ask(self))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Client {
    Codex,
    MyAgents,
    Dsh,
    WorkBuddy,
    Doubao,
    DoubaoWork,
}

impl Client {
    fn resolve(agent: &str, session: Option<&str>) -> Option<Self> {
        match agent {
            "codex" => Some(Self::Codex),
            "myagents" => Some(Self::MyAgents),
            "dsh" => Some(Self::Dsh),
            "workbuddy" => Some(Self::WorkBuddy),
            "doubao" => Some(if session.is_some_and(crate::doubao::standalone) {
                Self::DoubaoWork
            } else {
                Self::Doubao
            }),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::MyAgents => "MyAgents",
            Self::Dsh => "DeepSeek Harness",
            Self::WorkBuddy => "WorkBuddy",
            Self::Doubao => "豆包",
            Self::DoubaoWork => "豆包工作",
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::path::{Path, PathBuf};
    use windows::{
        core::{w, BOOL, PCWSTR, PWSTR},
        Win32::{
            Foundation::{CloseHandle, HWND, LPARAM},
            System::Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
            UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible},
        },
    };
    impl Client {
        fn exe(self) -> &'static str {
            match self {
                Self::Codex => "Codex.exe",
                Self::MyAgents => "myagents.exe",
                Self::Dsh => "DeepSeek Harness.exe",
                Self::WorkBuddy => "WorkBuddy.exe",
                Self::Doubao => "Doubao.exe",
                Self::DoubaoWork => "DoubaoWork.exe",
            }
        }
        fn program(self) -> Option<PathBuf> {
            let key: PCWSTR = match self {
                Self::Codex => return None,
                Self::MyAgents => w!(r"myagents\shell\open\command"),
                Self::Dsh => w!(r"dsh\shell\open\command"),
                Self::WorkBuddy => w!(r"workbuddy\shell\open\command"),
                Self::Doubao => w!(r"doubaoapp\shell\open\command"),
                Self::DoubaoWork => w!(r"doubaoworkapp\shell\open\command"),
            };
            navigate::registered_app(key, self.exe()).ok().or_else(|| {
                (self == Self::DoubaoWork)
                    .then(|| {
                        navigate::registered_app(w!(r"doubaowork\shell\open\command"), self.exe())
                            .ok()
                    })
                    .flatten()
            })
        }
        pub(super) fn matches(self, path: &Path, program: Option<&Path>) -> bool {
            if !path
                .file_name()
                .is_some_and(|f| f.eq_ignore_ascii_case(self.exe()))
            {
                return false;
            }
            if self == Self::Codex {
                // The bundled CLI and app have the same basename.
                return path.parent().and_then(Path::file_name).is_some_and(|p| {
                    p.eq_ignore_ascii_case("app") || p.eq_ignore_ascii_case("codex")
                });
            }
            program.is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
        }
        pub(super) fn running(self) -> bool {
            visible(Some(self), self.program())
        }
        pub(super) fn launch(self) -> bool {
            if self == Self::Codex {
                return navigate::shell_open("codex://threads/new").is_ok();
            }
            self.program()
                .is_some_and(|exe| std::process::Command::new(exe).spawn().is_ok())
        }
    }
    fn visible(client: Option<Client>, program: Option<PathBuf>) -> bool {
        struct Search {
            client: Option<Client>,
            program: Option<PathBuf>,
            found: bool,
        }
        unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
            if !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return BOOL(1);
            };
            let mut path = [0u16; 2048];
            let mut len = path.len() as u32;
            let ok = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(path.as_mut_ptr()),
                &mut len,
            );
            let _ = CloseHandle(handle);
            if ok.is_ok() {
                // EnumWindows invokes this callback synchronously.
                let search = &mut *(data.0 as *mut Search);
                let path = PathBuf::from(String::from_utf16_lossy(&path[..len as usize]));
                let matched = match search.client {
                    Some(c) => c.matches(&path, search.program.as_deref()),
                    None => search
                        .program
                        .as_ref()
                        .is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(path.as_os_str())),
                };
                if matched {
                    search.found = true;
                    return BOOL(0);
                }
            }
            BOOL(1)
        }
        let mut search = Search {
            client,
            program,
            found: false,
        };
        unsafe {
            let _ = EnumWindows(Some(visit), LPARAM((&mut search as *mut Search) as isize));
        }
        search.found
    }
    // Only the native picker can establish this binding. It is not restored
    // from imported workspaces, feeds, web requests or untrusted Hub data.
    fn choose() -> Option<PathBuf> {
        trellis_windows_shell::pick(
            Some(crate::window::owner()?),
            "选择已安装的 Agent 主程序 (.exe)",
            false,
        )
        .ok()
        .flatten()
    }
    pub(super) fn local_exe(path: &Path) -> bool {
        use std::path::{Component, Prefix};
        path.is_absolute()
            && matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            && path.to_str().is_some_and(|s| {
                !s.chars().any(|c| {
                    c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
            })
    }
    pub(super) fn other(app: &App, agent: &str, valid: impl FnOnce() -> bool) -> Value {
        use std::{collections::HashMap, sync::LazyLock};
        static PROGRAMS: LazyLock<Mutex<HashMap<String, PathBuf>>> =
            LazyLock::new(Default::default);
        let label = match agent {
            "claude-code" => "Claude Code",
            "gemini-cli" => "Gemini CLI",
            "opencode" => "OpenCode",
            id if trellis_local::custom_mcp(id) => "客户端",
            _ => return manual("请手动打开客户端"),
        };
        let existing = PROGRAMS
            .lock()
            .unwrap()
            .get(agent)
            .filter(|p| p.is_file())
            .cloned();
        let path = if let Some(program) = existing {
            if visible(None, Some(program.clone())) {
                return manual("客户端已打开");
            }
            program
        } else {
            let choose_program = Prompt {
                agent: agent.into(),
                title: format!("选择{label}的启动程序"),
                note: "仅在本次运行期间记住选择。",
                action: "选择程序".into(),
                path: None,
            };
            if !choose_program.ask(app) {
                return manual("未唤醒");
            }
            let Some(path) = choose() else {
                return manual("未选择启动程序");
            };
            path
        };
        if !local_exe(&path) || !path.is_file() {
            return manual("仅支持本机安装的 .exe 主程序");
        }
        let launch = Prompt {
            agent: agent.into(),
            title: format!("打开{label}？"),
            note: "只启动所选程序，不传入命令、目录或工单内容。",
            action: "打开程序".into(),
            path: Some(path.display().to_string()),
        };
        if !launch.ask(app) {
            return manual("未唤醒");
        }
        if !valid() {
            return json!({"mode":"changed","message":"授权或工单已变化，未启动"});
        }
        if visible(None, Some(path.clone())) {
            return manual("客户端已打开");
        }
        if std::process::Command::new(&path)
            .current_dir(path.parent().unwrap())
            .spawn()
            .is_err()
        {
            PROGRAMS.lock().unwrap().remove(agent);
            return manual("启动失败，请手动打开");
        }
        PROGRAMS.lock().unwrap().insert(agent.into(), path);
        json!({"mode":"activated"})
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    pub(super) fn other(_app: &App, _agent: &str, _valid: impl FnOnce() -> bool) -> Value {
        manual("请在目标客户端手动接手")
    }
    impl Client {
        fn apps(self) -> &'static [&'static str] {
            match self {
                Self::DoubaoWork => &["DoubaoWork", "豆包工作"],
                Self::Doubao => &["Doubao", "豆包"],
                Self::Codex => &["Codex"],
                Self::WorkBuddy => &["WorkBuddy"],
                Self::MyAgents => &["MyAgents"],
                Self::Dsh => &["DeepSeek Harness"],
            }
        }
        pub(super) fn running(self) -> bool {
            let Ok(out) = std::process::Command::new("/bin/ps")
                .args(["-x", "-o", "comm="])
                .output()
            else {
                return false;
            };
            out.status.success()
                && String::from_utf8_lossy(&out.stdout).lines().any(|line| {
                    self.apps().iter().any(|app| {
                        line.trim()
                            .ends_with(&format!("/{app}.app/Contents/MacOS/{app}"))
                    })
                })
        }
        pub(super) fn launch(self) -> bool {
            self.apps()
                .iter()
                .any(|name| navigate::activate_mac(name) == "activated")
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Choice {
    Running,
    Declined,
    Changed,
    Wake,
}

fn decide(
    running: bool,
    confirm: impl FnOnce() -> bool,
    unchanged: impl FnOnce() -> bool,
) -> Choice {
    if running {
        Choice::Running
    } else if !confirm() {
        Choice::Declined
    } else if !unchanged() {
        Choice::Changed
    } else {
        Choice::Wake
    }
}

fn same_pending(old: &Value, fresh: &Value) -> bool {
    old["id"].is_string()
        && fresh["status"] == "todo"
        && old["status"] == "todo"
        && old["id"] == fresh["id"]
        && old["target"] == fresh["target"]
        && old["revision"] == fresh["revision"]
}

fn manual(message: &str) -> Value {
    json!({"mode":"manual","message":message})
}

pub(crate) fn order(app: &App, ticket: &Value, sid: Option<&str>) -> Value {
    let order = &ticket["order"];
    if app.demo || order["status"] != "todo" {
        return manual("未打开客户端");
    }
    let agent = order["target"]["agent"].as_str().unwrap_or_default();
    let Ok(_guard) = DELIVERING.try_lock() else {
        return manual("另一张工单正在交接，本单请手动打开");
    };
    let valid = || {
        app.hub_request(
            "capability-orders",
            Some(&json!({"op":"get","id":order["id"]})),
        )
        .is_ok_and(|fresh| same_pending(order, &fresh["order"]))
    };
    let Some(client) = Client::resolve(agent, sid) else {
        return platform::other(app, agent, valid);
    };
    let choice = decide(
        client.running(),
        || Prompt::open(agent, client.name(), false).ask(app),
        valid,
    );
    match choice {
        Choice::Declined => return manual("工单已保存"),
        Choice::Changed => {
            return json!({"mode":"changed","message":"工单已变化或无法核实，请刷新后核对"})
        }
        _ => {}
    }
    if let Some(session) = sid {
        if let Ok(result) = navigate::jump(&json!({"agent":agent,"session":session})) {
            return json!({"mode":result["mode"],"message":result["message"]});
        }
    }
    if client == Client::Codex
        && navigate::open_codex_draft(ticket["prompt"].as_str().unwrap_or_default()).is_ok()
    {
        return json!({"mode":"draft"});
    }
    if choice == Choice::Running || client.running() {
        return manual("客户端已打开");
    }
    if client.launch() {
        json!({"mode":"activated"})
    } else {
        manual("未能启动客户端，请手动打开")
    }
}

pub(crate) fn after_grant(app: &App, route: &str, access: &Value) -> Option<String> {
    if app.demo || access["claim"] != true || access["done"] != false {
        return None;
    }
    let agent = access["agent"].as_str().unwrap_or_default();
    let _guard = DELIVERING.try_lock().ok()?;
    let valid = || {
        app.hub_request(route, Some(&json!({"action":"query"})))
            .is_ok_and(|v| v == *access)
    };
    let Some(client) = Client::resolve(agent, None) else {
        let result = platform::other(app, agent, valid);
        return result["message"]
            .as_str()
            .filter(|m| !matches!(*m, "未唤醒" | "客户端已打开" | "未选择启动程序"))
            .map(str::to_owned);
    };
    let choice = decide(
        client.running(),
        || Prompt::open(agent, client.name(), true).ask(app),
        valid,
    );
    match choice {
        Choice::Changed => Some("任务或授权已变化，请刷新后核对。".into()),
        Choice::Wake if !client.running() && !client.launch() => {
            Some("授权已保存，请手动打开客户端。".into())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn require_fresh_consent_for_each_launch() {
        assert_eq!(decide(true, || panic!(), || panic!()), Choice::Running);
        assert_eq!(decide(false, || false, || panic!()), Choice::Declined);
        assert_eq!(decide(false, || true, || false), Choice::Changed);
        assert_eq!(decide(false, || true, || true), Choice::Wake);
        assert_eq!(decide(false, || false, || panic!()), Choice::Declined);
    }
    #[test]
    fn require_same_revision_and_fixed_destination() {
        let old = json!({"id":"job-a","status":"todo","revision":1,"target":{"agent":"codex"}});
        assert!(same_pending(&old, &old));
        for (key, value) in [
            ("status", json!("doing")),
            ("revision", json!(2)),
            ("target", json!({"agent":"dsh"})),
            ("id", json!("job-b")),
        ] {
            let mut changed = old.clone();
            changed[key] = value;
            assert!(!same_pending(&old, &changed));
        }
        for id in [
            "",
            "codex.exe",
            "cmd",
            "claude-code",
            "mcp-01234567890123456789012345678901",
        ] {
            assert!(Client::resolve(id, None).is_none());
        }
    }
    #[cfg(windows)]
    #[test]
    fn only_native_programs_selected_on_a_local_drive() {
        use std::path::Path;
        for rejected in [
            r"\\server\share\Tool.exe",
            r"run.exe",
            r"C:\work\agent.bat",
            r"C:\x.exe --to",
            r"C:\Users\Agent.lnk",
        ] {
            assert!(!platform::local_exe(Path::new(rejected)));
        }
        assert!(platform::local_exe(Path::new(r"D:\工作目录\Agent.EXE")));
    }
    #[test]
    #[ignore = "read-only desktop visibility check"]
    fn desktop_presence() {
        for client in [
            Client::Codex,
            Client::MyAgents,
            Client::Dsh,
            Client::WorkBuddy,
            Client::Doubao,
            Client::DoubaoWork,
        ] {
            println!("{} visible={}", client.name(), client.running());
        }
    }
    #[cfg(windows)]
    #[test]
    fn distinguish_windows_apps_from_bundled_tools() {
        use std::path::Path;
        let p = Path::new(r"C:\Apps\WorkBuddy\WorkBuddy.exe");
        assert!(Client::WorkBuddy.matches(p, Some(p)));
        assert!(!Client::WorkBuddy.matches(p, Some(Path::new(r"D:\Test\WorkBuddy.exe"))));
        assert!(Client::Codex.matches(
            Path::new(r"C:\WindowsApps\OpenAI.Codex\app\Codex.exe"),
            None
        ));
        assert!(!Client::Codex.matches(
            Path::new(r"C:\WindowsApps\OpenAI.Codex\app\resources\codex.exe"),
            None
        ));
    }
}
