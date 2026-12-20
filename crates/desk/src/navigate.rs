//! Only a click on an actual indexed session can enter here. No model-facing tool.
//! Never press keys, send messages, or type into an arbitrary focused control.
use anyhow::{anyhow, ensure, Context, Result};
use serde_json::{json, Value};
use std::sync::Mutex;
#[cfg(windows)]
use std::{
    path::{Path, PathBuf},
    thread::sleep,
    time::Duration,
};
#[cfg(windows)]
use windows::{
    core::{w, BSTR, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, HWND, RECT},
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
                COINIT_MULTITHREADED,
            },
            Registry::{RegGetValueW, HKEY_CLASSES_ROOT, RRF_RT_REG_SZ},
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
            Variant::VARIANT,
        },
        UI::{
            Accessibility::*,
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                GetForegroundWindow, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
                SW_RESTORE, SW_SHOWNORMAL,
            },
        },
    },
};

#[cfg(windows)]
struct Com;
#[cfg(windows)]
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

fn codex_url(id: &str) -> Result<String> {
    let id = uuid::Uuid::parse_str(id).context("Codex 会话 ID 无效")?;
    Ok(format!("codex://threads/{id}"))
}

fn workbuddy_url(id: &str) -> Result<String> {
    ensure!(crate::workbuddy::valid_id(id), "WorkBuddy 会话 ID 无效");
    Ok(format!("workbuddy://chat/{id}"))
}

/// Only the fixed template returned for an existing maintenance ticket can
/// reach this composer. Never accept a URL, a command, or a prompt from JS.
fn draft_url(prompt: &str) -> Result<String> {
    use std::fmt::Write;
    let mut url = String::from("codex://threads/new?prompt=");
    ensure!(
        prompt.starts_with("Trellis 工单 cap-")
            && prompt.len() <= 2048
            && !prompt.chars().any(char::is_control),
        "请手动复制工单"
    );
    for &byte in prompt.as_bytes() {
        if byte.is_ascii_alphanumeric() || b"._~-".contains(&byte) {
            url.push(byte as char)
        } else {
            write!(&mut url, "%{byte:02X}")?
        }
    }
    Ok(url)
}

pub(crate) fn open_codex_draft(prompt: &str) -> Result<()> {
    shell_open(&draft_url(prompt)?)
}

#[cfg(target_os = "macos")]
pub(crate) fn shell_open(url: &str) -> Result<()> {
    // Only codex_url() and the encoded maintenance draft can supply a URL.
    let status = std::process::Command::new("/usr/bin/open")
        .args(["-a", "Codex", url])
        .status()?;
    ensure!(status.success(), "未能启动 Codex，请在客户端搜索会话标题");
    Ok(())
}

#[cfg(target_os = "macos")]
fn activate_client(dsh: bool) -> &'static str {
    // DSH and MyAgents don't have a verified per-session link here. Only
    // activate a known application. The search string stays in Trellis.
    let name = if dsh { "DeepSeek Harness" } else { "MyAgents" };
    activate_mac(name)
}

#[cfg(target_os = "macos")]
pub(crate) fn activate_mac(name: &str) -> &'static str {
    if std::process::Command::new("/usr/bin/open")
        .args(["-a", name])
        .status()
        .is_ok_and(|s| s.success())
    {
        "activated"
    } else {
        "manual"
    }
}

#[cfg(windows)]
pub(crate) fn shell_open(url: &str) -> Result<()> {
    let target = HSTRING::from(url);
    let r = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &target,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    ensure!((r.0 as isize) > 32, "客户端未注册打开方式");
    Ok(())
}

#[cfg(windows)]
pub(crate) fn registered_app(key: PCWSTR, executable: &str) -> Result<PathBuf> {
    let mut buf = [0u16; 2048];
    let mut len = (buf.len() * 2) as u32;
    unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            key,
            PCWSTR::null(),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
        .ok()?
    }
    let raw =
        String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]);
    let path = PathBuf::from(
        raw.strip_prefix('"')
            .and_then(|s| s.split('"').next())
            .context("未找到客户端程序")?,
    );
    ensure!(
        path.is_absolute()
            && matches!(path.components().next(), Some(std::path::Component::Prefix(p))
                if matches!(p.kind(), std::path::Prefix::Disk(_)))
            && path.is_file()
            && path
                .file_name()
                .is_some_and(|f| f.eq_ignore_ascii_case(executable)),
        "未找到客户端程序"
    );
    Ok(path)
}

#[cfg(windows)]
type El = IUIAutomationElement;
#[cfg(windows)]
unsafe fn app_window(
    ui: &IUIAutomation,
    name: &str,
    registered: Option<&Path>,
) -> Result<Option<El>> {
    let list = ui
        .GetRootElement()?
        .FindAll(TreeScope_Children, &ui.CreateTrueCondition()?)?;
    let mut window = None;
    for i in 0..list.Length()? {
        let Ok(item) = list.GetElement(i) else {
            continue;
        };
        let Ok(pid) = item.CurrentProcessId() else {
            continue;
        };
        let Ok(hwnd) = item.CurrentNativeWindowHandle() else {
            continue;
        };
        if !IsWindowVisible(hwnd).as_bool() {
            continue;
        }
        let Ok(proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid as u32) else {
            continue;
        };
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let read = QueryFullProcessImageNameW(
            proc,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        );
        let _ = CloseHandle(proc);
        if read.is_err() {
            continue;
        }
        let path = PathBuf::from(String::from_utf16_lossy(&buf[..size as usize]));
        if path
            .file_name()
            .is_some_and(|f| f.eq_ignore_ascii_case(name))
        {
            if let Some(registered) = registered {
                ensure!(
                    path.canonicalize()?
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&registered.canonicalize()?.to_string_lossy()),
                    "客户端程序与注册位置不同"
                );
            }
            ensure!(window.is_none(), "客户端有多个窗口，请自行选择");
            window = Some(item);
        }
    }
    Ok(window)
}

#[cfg(windows)]
unsafe fn controls(
    ui: &IUIAutomation,
    root: &El,
    kind: UIA_CONTROLTYPE_ID,
) -> Result<Vec<(String, El)>> {
    let condition =
        ui.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind.0))?;
    let list = root.FindAll(TreeScope_Descendants, &condition)?;
    let mut items = vec![];
    let count = list.Length()?;
    ensure!((0..=650).contains(&count), "无法核实控件唯一性");
    for i in 0..count {
        let el = list.GetElement(i)?;
        if el.CurrentIsOffscreen()?.as_bool() || !el.CurrentIsEnabled()?.as_bool() {
            continue;
        }
        items.push((el.CurrentName()?.to_string(), el))
    }
    Ok(items)
}

#[cfg(windows)]
unsafe fn invoke(el: &El, hwnd: HWND, expected: &str) -> Result<()> {
    let pattern = el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?;
    ensure!(
        el.CurrentName()?.to_string() == expected
            && el.CurrentIsEnabled()?.as_bool()
            && !el.CurrentIsOffscreen()?.as_bool()
            && GetForegroundWindow() == hwnd,
        "客户端焦点或控件已变化"
    );
    pattern.Invoke()?;
    Ok(())
}

#[cfg(any(windows, test))]
fn compact(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
#[cfg(any(windows, test))]
fn candidate(name: &str, title: &str, dsh: bool) -> bool {
    let (n, t) = (compact(name), compact(title));
    if t.chars().count() < 2
        || matches!(
            t.as_str(),
            "置顶" | "取消置顶" | "重命名" | "删除" | "删除会话" | "搜索" | "搜索会话"
        )
    {
        return false;
    }
    if dsh {
        return n == t;
    }
    // A MyAgents result button exposes a title followed by its nested
    // actions. Do not accept a substring of another title or an action itself.
    let Some(suffix) = n.strip_prefix(&format!("{t} ")) else {
        return false;
    };
    let mut rename_or_pin = false;
    let mut delete = false;
    for word in suffix.split_whitespace() {
        match word {
            "置顶" | "取消置顶" | "重命名" => rename_or_pin = true,
            "删除" | "删除会话" => delete = true,
            _ => return false,
        }
    }
    rename_or_pin && delete
}

#[cfg(windows)]
fn contains(outer: RECT, inner: RECT) -> bool {
    inner.left < inner.right
        && inner.top < inner.bottom
        && outer.left <= inner.left
        && outer.top <= inner.top
        && outer.right >= inner.right
        && outer.bottom >= inner.bottom
}

#[cfg(windows)]
fn search_bounds(window: RECT, area: RECT, edit: RECT) -> bool {
    // The whole document is not a search area. Require a bounded popover,
    // history panel or search dialog containing both edit and result.
    contains(window, area)
        && contains(area, edit)
        && (area.right.saturating_sub(area.left)
            < window.right.saturating_sub(window.left).saturating_mul(9) / 10
            || area.bottom.saturating_sub(area.top)
                < window.bottom.saturating_sub(window.top).saturating_mul(9) / 10)
}

#[cfg(windows)]
unsafe fn result_row(
    ui: &IUIAutomation,
    root: &El,
    edit: &El,
    dsh: bool,
    title: &str,
) -> Result<Option<(String, El)>> {
    let walker = ui.RawViewWalker()?;
    let window = root.CurrentBoundingRectangle()?;
    let field = edit.CurrentBoundingRectangle()?;
    let mut scope = edit.clone();
    let kind = if dsh {
        UIA_TreeItemControlTypeId
    } else {
        UIA_ButtonControlTypeId
    };
    for _ in 0..6 {
        scope = walker.GetParentElement(&scope)?;
        let ty = scope.CurrentControlType()?;
        if ui.CompareElements(&scope, root)?.as_bool() || ty == UIA_DocumentControlTypeId {
            break;
        }
        if ![
            UIA_GroupControlTypeId,
            UIA_PaneControlTypeId,
            UIA_CustomControlTypeId,
            UIA_WindowControlTypeId,
        ]
        .contains(&ty)
        {
            continue;
        }
        let area = scope.CurrentBoundingRectangle()?;
        if !search_bounds(window, area, field) || scope.CurrentIsOffscreen()?.as_bool() {
            continue;
        }
        let mut rows = controls(ui, &scope, kind)?
            .into_iter()
            .filter(|(label, _)| candidate(label, title, dsh));
        let Some((label, row)) = rows.next() else {
            continue;
        };
        if rows.next().is_some() {
            return Ok(None);
        }
        let rect = row.CurrentBoundingRectangle()?;
        if !contains(area, rect) || rect.top < field.bottom {
            return Ok(None);
        }
        if !dsh {
            // Invoke the parent result only. A "delete"/"rename" child or a
            // result with a truncated or decorated title is never a target.
            let text = controls(ui, &row, UIA_TextControlTypeId)?;
            if text
                .iter()
                .filter(|(n, _)| compact(n) == compact(title))
                .count()
                != 1
            {
                return Ok(None);
            }
        }
        return Ok(Some((label, row)));
    }
    Ok(None)
}

#[cfg(windows)]
unsafe fn confirm_result(
    ui: &IUIAutomation,
    root: &El,
    edit: &El,
    dsh: bool,
    term: &str,
    title: &str,
) -> Result<()> {
    let hwnd = root.CurrentNativeWindowHandle()?;
    let input = edit.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)?;
    let (label, first) = result_row(ui, root, edit, dsh, title)?.context("未确认搜索结果")?;
    sleep(Duration::from_millis(220));
    let (new_label, row) = result_row(ui, root, edit, dsh, title)?.context("搜索结果已变化")?;
    ensure!(
        new_label == label
            && ui.CompareElements(&first, &row)?.as_bool()
            && edit.CurrentHasKeyboardFocus()?.as_bool()
            && input.CurrentValue()?.to_string() == term,
        "搜索条件已变化"
    );
    invoke(&row, hwnd, &label)
}

#[cfg(windows)]
unsafe fn locate(dsh: bool, term: &str, title: &str, unique: bool) -> Result<&'static str> {
    let ui: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
    let exe = if dsh {
        "DeepSeek Harness.exe"
    } else {
        "myagents.exe"
    };
    let registered = if dsh {
        None
    } else {
        Some(registered_app(w!("myagents\\shell\\open\\command"), exe)?)
    };
    let mut root = app_window(&ui, exe, registered.as_deref())?;
    if root.is_none() {
        if let Some(path) = &registered {
            std::process::Command::new(path).spawn()?;
        } else {
            shell_open("dsh://open")?
        }
        for _ in 0..20 {
            sleep(Duration::from_millis(225));
            root = app_window(&ui, exe, registered.as_deref())?;
            if root.is_some() {
                break;
            }
        }
    }
    let root = root.context("找不到唯一的客户端窗口")?;
    let hwnd = root.CurrentNativeWindowHandle()?;
    if IsIconic(hwnd).as_bool() {
        let _ = ShowWindow(hwnd, SW_RESTORE);
    }
    let _ = SetForegroundWindow(hwnd);
    sleep(Duration::from_millis(170));
    let field = if dsh {
        "搜索会话名称"
    } else {
        "搜索历史记录的内容或标题"
    };
    let mut opened = false;
    let mut entered = false;
    for _ in 0..12 {
        ensure!(GetForegroundWindow() == hwnd, "客户端不在前台");
        let mut edits = controls(&ui, &root, UIA_EditControlTypeId)?
            .into_iter()
            .filter(|(label, _)| label.trim_end_matches(['.', '…']) == field)
            .collect::<Vec<_>>();
        ensure!(edits.len() <= 1, "搜索框不唯一");
        if edits.len() == 1 {
            let (label, edit) = edits.remove(0);
            let input =
                edit.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)?;
            ensure!(
                !input.CurrentIsReadOnly()?.as_bool() && !edit.CurrentIsPassword()?.as_bool(),
                "不可用搜索框"
            );
            // Never overwrite a pre-existing user search.
            let old = input.CurrentValue()?.to_string();
            if !old.is_empty() && old != term {
                return Ok("existing");
            }
            ensure!(GetForegroundWindow() == hwnd, "客户端不在前台");
            edit.SetFocus()?;
            ensure!(
                edit.CurrentName()?.to_string() == label
                    && edit.CurrentHasKeyboardFocus()?.as_bool()
                    && !edit.CurrentIsOffscreen()?.as_bool()
                    && GetForegroundWindow() == hwnd,
                "搜索框焦点已变化"
            );
            if input.CurrentValue()?.to_string() != old {
                return Ok("existing");
            }
            if old != term {
                input.SetValue(&BSTR::from(term))?
            }
            sleep(Duration::from_millis(440));
            if input.CurrentValue()?.to_string() != term {
                return Ok("manual");
            }
            if unique
                && GetForegroundWindow() == hwnd
                && confirm_result(&ui, &root, &edit, dsh, term, title).is_ok()
            {
                return Ok("invoked");
            }
            return Ok("results");
        }
        let buttons = controls(&ui, &root, UIA_ButtonControlTypeId)?;
        let history = buttons
            .iter()
            .filter(|(n, _)| n.trim_end_matches(['.', '…']) == field)
            .collect::<Vec<_>>();
        if !dsh && !entered && !history.is_empty() {
            ensure!(history.len() == 1, "历史搜索入口不唯一");
            invoke(&history[0].1, hwnd, &history[0].0)?;
            entered = true;
        } else if !opened && !entered {
            let open = buttons
                .iter()
                .filter(|(n, _)| n == if dsh { "搜索会话" } else { "搜索" })
                .collect::<Vec<_>>();
            ensure!(open.len() <= 1, "搜索入口不唯一");
            if open.len() == 1 {
                invoke(&open[0].1, hwnd, &open[0].0)?;
                opened = true;
            }
        }
        sleep(Duration::from_millis(160))
    }
    Ok("manual")
}

#[cfg(any(windows, test))]
fn unique_title<'a>(titles: impl Iterator<Item = &'a str>, title: &str) -> bool {
    let normalized = compact(title).to_lowercase();
    !normalized.is_empty()
        && titles
            .filter(|n| compact(n).to_lowercase() == normalized)
            .take(2)
            .count()
            == 1
}

// Use a verified index entry only. Session titles are displayed in Trellis,
// never interpolated into a shell command or placed on the clipboard here.
fn office_client(agent: &str, id: &str, title: &str) -> Result<Value> {
    let workbuddy = agent == "workbuddy";
    let link = if workbuddy {
        Some(workbuddy_url(id)?)
    } else {
        None
    };
    let standalone = !workbuddy && crate::doubao::standalone(id);
    #[cfg(windows)]
    let opened = {
        let program = if workbuddy {
            registered_app(w!("workbuddy\\shell\\open\\command"), "WorkBuddy.exe")
        } else if standalone {
            registered_app(w!("doubaoworkapp\\shell\\open\\command"), "DoubaoWork.exe").or_else(
                |_| registered_app(w!("doubaowork\\shell\\open\\command"), "DoubaoWork.exe"),
            )
        } else {
            registered_app(w!("doubaoapp\\shell\\open\\command"), "Doubao.exe")
        };
        program.is_ok_and(|exe| {
            let mut cmd = std::process::Command::new(exe);
            if let Some(url) = &link {
                cmd.arg(url);
            }
            cmd.spawn().is_ok()
        })
    };
    #[cfg(target_os = "macos")]
    let opened = if let Some(url) = &link {
        std::process::Command::new("/usr/bin/open")
            .args(["-a", "WorkBuddy", url])
            .status()
            .is_ok_and(|s| s.success())
    } else if standalone {
        activate_mac("DoubaoWork") == "activated" || activate_mac("豆包工作") == "activated"
    } else {
        activate_mac("Doubao") == "activated" || activate_mac("豆包") == "activated"
    };
    if workbuddy && opened {
        return Ok(json!({"mode":"invoked","message":"已请求 WorkBuddy 打开原会话"}));
    }
    let term = if !title.is_empty()
        && crate::extract::safe_text(title)
        && !title.chars().any(char::is_control)
    {
        title
    } else {
        id
    };
    Ok(if opened {
        json!({"mode":"activated","term":term,"message":"已请求打开客户端，请按原标题查找工作任务"})
    } else {
        json!({"mode":"manual","term":term,"message":"未找到匹配的桌面客户端，请在原客户端查找"})
    })
}

fn resume_command(agent: &str, id: &str) -> Option<String> {
    let prefix = match agent {
        "claude-code" | "gemini-cli" if id.len() == 36 && uuid::Uuid::try_parse(id).is_ok() => {
            if agent == "claude-code" {
                "claude --resume"
            } else {
                "gemini --resume"
            }
        }
        "opencode"
            if id.starts_with("ses_")
                && id.len() <= 128
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)) =>
        {
            "opencode -s"
        }
        _ => return None,
    };
    Some(format!("{prefix} {id}"))
}

fn open_claude(local: &str) -> Result<Value> {
    let id = local
        .strip_prefix("local_")
        .context("Claude 桌面会话标识无效")?;
    ensure!(
        id.len() == 36 && uuid::Uuid::try_parse(id).is_ok(),
        "Claude 桌面会话标识无效"
    );
    let url = format!("claude://claude.ai/epitaxy/{local}");
    #[cfg(target_os = "macos")]
    let ok = std::process::Command::new("/usr/bin/open")
        .args(["-a", "Claude", &url])
        .status()
        .is_ok_and(|s| s.success());
    #[cfg(windows)]
    let ok = shell_open(&url).is_ok();
    Ok(
        json!({"mode":if ok{"invoked"}else{"manual"},"message":if ok{"已请求 Claude 桌面版打开会话"}else{"请在 Claude 桌面版按标题查找"}}),
    )
}

pub fn jump(p: &Value) -> Result<Value> {
    static NAVIGATION: Mutex<()> = Mutex::new(());
    let _guard = NAVIGATION
        .try_lock()
        .map_err(|_| anyhow!("正在定位另一会话，请稍后重试"))?;
    let agent = p["agent"].as_str().unwrap_or("");
    let sid = p["session"].as_str().unwrap_or("");
    let sessions = match agent {
        "codex" => crate::codex::scan()?,
        "dsh" => crate::dsh::scan()?,
        "myagents" => crate::myagents::scan()?,
        "workbuddy" => crate::workbuddy::scan()?.0,
        "doubao" => crate::doubao::scan()?.0,
        "claude-code" => crate::claude::scan()?.0,
        "gemini-cli" => crate::gemini::scan()?.0,
        "opencode" => crate::opencode::scan()?.0,
        _ => return Err(anyhow!("该来源未提供桌面跳转")),
    };
    let source = sessions
        .iter()
        .find(|s| s.id == sid)
        .context("客户端索引没有匹配此会话，请复制会话 ID 手动查找")?;
    if agent == "claude-code" {
        if let Some(local) = crate::claude::desktop_id(sid) {
            return open_claude(&local);
        }
    }
    if matches!(agent, "claude-code" | "gemini-cli" | "opencode") {
        let command = resume_command(agent, sid).context("请在原客户端按标题查找")?;
        return Ok(json!({"mode":"copy-resume","command":command}));
    }
    if matches!(agent, "workbuddy" | "doubao") {
        return office_client(agent, sid, &source.title);
    }
    #[cfg(windows)]
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?
    };
    #[cfg(windows)]
    let _com = Com;
    if agent == "codex" {
        shell_open(&codex_url(sid)?)?;
        return Ok(json!({"mode":"invoked","message":"已请求 Codex 打开原会话"}));
    }
    let dsh = agent == "dsh";
    let target = if dsh {
        crate::dsh::navigation_id(sid).context("会话没有可定位的主会话")?
    } else {
        sid.to_owned()
    };
    let s = sessions
        .iter()
        .find(|s| s.id == target)
        .context("请刷新会话索引")?;
    let term = if dsh { &target } else { &s.title };
    ensure!(
        !term.is_empty()
            && term.chars().count() < 256
            && !term.chars().any(|c| c.is_control())
            && crate::extract::safe_text(term),
        "请通过客户端历史记录定位"
    );
    #[cfg(windows)]
    let mode = {
        let unique = unique_title(sessions.iter().map(|a| a.title.as_str()), &s.title);
        unsafe { locate(dsh, term, &s.title, unique) }.unwrap_or("manual")
    };
    #[cfg(target_os = "macos")]
    let mode = activate_client(dsh);
    Ok(
        json!({"mode":mode,"term":term,"parent":target!=sid,"message":match mode{
            "invoked" if target!=sid=>"已请求打开子会话所属的 DSH 主会话",
            "invoked"=>"已请求打开匹配的会话",
            "activated"=>"已请求打开客户端，请复制下方搜索词查找会话",
            "results"=>"已填入搜索，请在客户端确认匹配结果",
            "existing"=>"保留了客户端原有搜索，请手动选择会话",
            _=>"未能自动定位，请使用下方搜索词"
        }}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_native_cli_ids_are_copied_as_commands() {
        let id = uuid::Uuid::new_v4().to_string();
        for client in ["claude-code", "gemini-cli"] {
            assert!(resume_command(client, &id).is_some());
            assert!(resume_command(client, "local_bad").is_none());
        }
        assert!(resume_command("opencode", "ses_ab12").is_some());
        assert!(resume_command("opencode", "ses_x && exit").is_none());
        assert!(open_claude("local_untrusted").is_err());
    }
    #[test]
    fn order_draft_is_a_single_encoded_query_parameter() {
        let url = draft_url("Trellis 工单 cap-000 · 字段 &path=C:/outside #?%").unwrap();
        assert!(url.starts_with("codex://threads/new?prompt=Trellis%20"));
        assert!(!url.contains('&') && !url.contains('#') && !url.contains("path="));
        assert!(draft_url("arbitrary prompt").is_err());
        assert!(draft_url("Trellis 工单 cap-000\nline").is_err());
    }
    #[test]
    fn allow_only_thread_ids() {
        let id = "00000000-0000-4000-9000-000000000000";
        assert_eq!(workbuddy_url(id).unwrap(), format!("workbuddy://chat/{id}"));
        assert!(workbuddy_url(&format!("{id}?prompt=run")).is_err());
        assert!(workbuddy_url("../automation").is_err());
        assert!(codex_url("thread?prompt=run").is_err());
        assert_eq!(
            codex_url("00000000-0000-4000-9000-000000000000").unwrap(),
            "codex://threads/00000000-0000-4000-9000-000000000000"
        );
    }
    #[test]
    fn reject_partial_and_action_names() {
        assert!(!candidate("整理项目二 置顶 删除", "整理项目", false));
        assert!(!candidate("整理项目 线上 置顶 删除", "整理项目", false));
        assert!(!candidate("删除 整理项目 置顶 删除", "整理项目", false));
        assert!(!candidate("整理项目 线上", "整理项目", true));
        assert!(!candidate("置顶 整理项目", "整理项目", true));
        assert!(!candidate("删除", "删除", true));
        assert!(!candidate("发送 整理项目", "整理项目", false));
        assert!(candidate("整理项目 置顶 重命名 删除", "整理项目", false));
        assert!(candidate("整理项目", "整理项目", true));
    }

    #[test]
    fn ambiguous_titles_are_manual_in_both_clients() {
        assert!(!unique_title(["整理 X", "整理   x"].into_iter(), "整理 X"));
        assert!(!unique_title(["整理项目二"].into_iter(), "整理项目"));
        assert!(unique_title(
            ["整理项目", "整理项目二"].into_iter(),
            "整理项目"
        ));
    }

    #[cfg(windows)]
    #[test]
    fn require_a_distinct_search_region_containing_the_edit() {
        let window = RECT {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 800,
        };
        let field = RECT {
            left: 200,
            top: 100,
            right: 600,
            bottom: 140,
        };
        let panel = RECT {
            left: 150,
            top: 80,
            right: 700,
            bottom: 700,
        };
        assert!(search_bounds(window, panel, field));
        assert!(!search_bounds(window, window, field));
        assert!(!search_bounds(window, RECT { left: 250, ..panel }, field));
        assert!(!search_bounds(
            window,
            panel,
            RECT {
                bottom: 80,
                ..field
            }
        ));
    }
}
