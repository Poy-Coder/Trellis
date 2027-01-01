//! Windows desktop lifecycle. One kernel event per logon session both claims
//! the UI and queues a restore request even while the first process starts.
use anyhow::{ensure, Result};
use std::{cell::RefCell, mem::size_of};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{
            CloseHandle, GetLastError, SetLastError, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE,
            HWND, LPARAM, LRESULT, POINT, WAIT_OBJECT_0, WPARAM,
        },
        System::Threading::{CreateEventW, SetEvent, WaitForSingleObject},
        UI::{
            Shell::{
                DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass, Shell_NotifyIconW,
                NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE,
                NIM_MODIFY, NOTIFYICONDATAW,
            },
            WindowsAndMessaging::{
                AllowSetForegroundWindow, AppendMenuW, CreatePopupMenu, DestroyMenu, FindWindowW,
                GetCursorPos, GetWindowThreadProcessId, LoadIconW, PostMessageW,
                RegisterWindowMessageW, SendMessageW, SetForegroundWindow, TrackPopupMenu, HICON,
                HMENU, ICON_SMALL, IDI_APPLICATION, MF_SEPARATOR, MF_STRING, TPM_NONOTIFY,
                TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_ENDSESSION, WM_GETICON,
                WM_LBUTTONDBLCLK, WM_NCDESTROY, WM_NULL, WM_RBUTTONUP,
            },
        },
    },
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
#[derive(Clone)]
pub struct Sink(
    pub std::sync::mpsc::Sender<Action>,
    pub eframe::egui::Context,
);
impl Sink {
    fn send_event(&self, action: Action) {
        let _ = self.0.send(action);
        self.1.request_repaint();
    }
}

// Share the actual painted controls with Windows. Native non-client hit
// testing keeps snap, double-click, resize cursors and the modal sizing loop.
use eframe::egui::{pos2, Rect};
thread_local! {
    static FRAME: std::cell::Cell<(f32, [Rect; 5])> = const {std::cell::Cell::new((1.,[Rect::NOTHING;5]))};
}
pub fn set_controls(scale: f32, controls: [Rect; 5]) {
    FRAME.set((scale, controls));
}
pub fn install_frame(win: &impl HasWindowHandle) -> Result<()> {
    let RawWindowHandle::Win32(handle) = win.window_handle()?.as_raw() else {
        anyhow::bail!("无法获取窗口")
    };
    unsafe {
        ensure!(
            SetWindowSubclass(HWND(handle.hwnd.get() as _), Some(frame_proc), 1, 0).as_bool(),
            "无法启用窗口拖动"
        );
    }
    Ok(())
}
unsafe extern "system" fn frame_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::*;
    if msg == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(hwnd, Some(frame_proc), id);
    }
    if msg == WM_NCHITTEST {
        let mut r = Default::default();
        // A maximized winit window extends beyond its client area.
        let mut point = POINT {
            x: l.0 as i16 as i32,
            y: (l.0 >> 16) as i16 as i32,
        };
        if GetClientRect(hwnd, &mut r).is_ok()
            && windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut point).as_bool()
        {
            let (scale, controls) = FRAME.get();
            let x = point.x as f32 / scale;
            let y = point.y as f32 / scale;
            let right = (r.right - r.left) as f32 / scale - x;
            let bottom = (r.bottom - r.top) as f32 / scale - y;
            if !IsZoomed(hwnd).as_bool() {
                let edge = match (x < 6., right <= 6., y < 6., bottom <= 6.) {
                    (true, _, true, _) => HTTOPLEFT,
                    (_, true, true, _) => HTTOPRIGHT,
                    (true, _, _, true) => HTBOTTOMLEFT,
                    (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, _, _, _) => HTLEFT,
                    (_, true, _, _) => HTRIGHT,
                    (_, _, true, _) => HTTOP,
                    (_, _, _, true) => HTBOTTOM,
                    _ => HTCLIENT,
                };
                if edge != HTCLIENT {
                    return LRESULT(edge as isize);
                }
            }
            if y < 42. && !controls.iter().any(|r| r.contains(pos2(x, y))) {
                return LRESULT(HTCAPTION as isize);
            }
            return LRESULT(HTCLIENT as isize);
        }
    }
    DefSubclassProc(hwnd, msg, w, l)
}

pub const CLASS: &str = "Trellis.Workbench.9e9e9d69";
const EVENT: &str = r"Local\Trellis.Workbench.Restore.9e9e9d69";

pub struct Instance(HANDLE);

impl Instance {
    fn create(name: &str) -> Result<(Self, bool)> {
        let name = HSTRING::from(name);
        unsafe {
            SetLastError(ERROR_SUCCESS);
            let event = CreateEventW(None, false, false, &name)?;
            let existing = GetLastError() == ERROR_ALREADY_EXISTS;
            Ok((Self(event), existing))
        }
    }

    pub fn restore_requested(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub fn claim() -> Result<Option<Instance>> {
    let (instance, existing) = Instance::create(EVENT)?;
    if !existing {
        return Ok(Some(instance));
    }
    unsafe {
        // The launched process can grant foreground rights to the running UI.
        // No arguments, commands or data paths cross processes.
        let hwnd = FindWindowW(&HSTRING::from(CLASS), PCWSTR::null()).ok();
        if let Some(hwnd) = hwnd {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid != 0 {
                let _ = AllowSetForegroundWindow(pid);
            }
        }
        SetEvent(instance.0)?;
        if let Some(hwnd) = hwnd {
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }
    }
    Ok(None)
}

const TRAY_MSG: u32 = WM_APP + 0x597;
const ICON_ID: u32 = 1;
const SHOW: usize = 1;
const EXIT: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Show,
    Menu,
    Reinstall,
    Attention,
    Exit,
}

// The subclass is called on the window's own thread. Keep Rust state outside
// of the Win32 callback and never store pointers to a moving Shell in HWND.
thread_local! {
    static SENDER: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

fn notification(msg: u32, id: usize, detail: u32, taskbar: u32) -> Option<Action> {
    if taskbar != 0 && msg == taskbar {
        return Some(Action::Reinstall);
    }
    if msg != TRAY_MSG || id != ICON_ID as usize {
        return None;
    }
    match detail {
        WM_LBUTTONDBLCLK => Some(Action::Show),
        WM_RBUTTONUP => Some(Action::Menu),
        _ => None,
    }
}

unsafe extern "system" fn callback(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    subclass_id: usize,
    taskbar: usize,
) -> LRESULT {
    if msg == WM_ENDSESSION && w.0 != 0 {
        crate::diagnostics::event("windows_session_ending");
    }
    if let Some(action) = notification(msg, w.0, l.0 as u32, taskbar as u32) {
        let _ = SENDER.try_with(|cell| {
            if let Ok(proxy) = cell.try_borrow() {
                if let Some(proxy) = proxy.as_ref() {
                    let _ = proxy.send_event(action);
                }
            }
        });
        return LRESULT(0);
    }
    if msg == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(hwnd, Some(callback), subclass_id);
    }
    DefSubclassProc(hwnd, msg, w, l)
}

fn put(buf: &mut [u16], text: &str) {
    let limit = buf.len().saturating_sub(1);
    for (dst, src) in buf[..limit].iter_mut().zip(text.encode_utf16()) {
        *dst = src;
    }
}

pub struct Tray {
    data: NOTIFYICONDATAW,
    announced: bool,
}

impl Tray {
    pub fn attach(win: &impl HasWindowHandle, proxy: &Sink, demo: bool) -> Option<Self> {
        let RawWindowHandle::Win32(handle) = win.window_handle().ok()?.as_raw() else {
            return None;
        };
        let hwnd = HWND(handle.hwnd.get() as _);
        unsafe {
            // Both WM_GETICON and LoadIcon return borrowed handles.
            let icon = SendMessageW(hwnd, WM_GETICON, Some(WPARAM(ICON_SMALL as usize)), None);
            let mut data = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: ICON_ID,
                uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
                uCallbackMessage: TRAY_MSG,
                hIcon: if icon.0 == 0 {
                    LoadIconW(None, IDI_APPLICATION).ok()?
                } else {
                    HICON(icon.0 as _)
                },
                ..Default::default()
            };
            put(
                &mut data.szTip,
                if demo {
                    "Trellis · 演示工作台\n双击显示，右键退出"
                } else {
                    "Trellis · Agent 工作台\n双击显示，右键退出"
                },
            );
            let taskbar = RegisterWindowMessageW(w!("TaskbarCreated"));
            if taskbar == 0
                || !SetWindowSubclass(hwnd, Some(callback), TRAY_MSG as usize, taskbar as usize)
                    .as_bool()
            {
                return None;
            }
            SENDER.with(|cell| cell.replace(Some(proxy.clone())));
            let tray = Self {
                data,
                announced: false,
            };
            Shell_NotifyIconW(NIM_ADD, &tray.data)
                .as_bool()
                .then_some(tray)
        }
    }

    /// Verify on every close. If Explorer is unavailable, the caller exits
    /// instead of hiding the user's only window without a working tray.
    pub fn ensure_icon(&self) -> bool {
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &self.data).as_bool()
                || Shell_NotifyIconW(NIM_ADD, &self.data).as_bool()
        }
    }

    fn notify(&self, title: &str, message: &str) -> bool {
        let mut notice = self.data;
        notice.uFlags = NIF_INFO;
        notice.dwInfoFlags = NIIF_INFO;
        put(&mut notice.szInfoTitle, title);
        put(&mut notice.szInfo, message);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &notice).as_bool() }
    }

    pub fn explain_once(&mut self) {
        if !self.announced {
            self.announced = self.notify(
                "Trellis 正在后台运行",
                "双击托盘图标或再次启动 Trellis 可恢复工作台。右键单击图标可退出。",
            );
        }
    }

    pub fn attention(&self) {
        self.notify("Trellis · 新增待处理事项", "双击托盘图标返回工作台查看。");
    }

    pub fn menu(&self) -> Result<Option<Action>> {
        struct Menu(HMENU);
        impl Drop for Menu {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyMenu(self.0);
                }
            }
        }
        unsafe {
            let menu = Menu(CreatePopupMenu()?);
            AppendMenuW(menu.0, MF_STRING, SHOW, w!("显示工作台"))?;
            AppendMenuW(menu.0, MF_SEPARATOR, 0, PCWSTR::null())?;
            AppendMenuW(menu.0, MF_STRING, EXIT, w!("退出 Trellis"))?;
            let mut pos = POINT::default();
            GetCursorPos(&mut pos)?;
            let hwnd = self.data.hWnd;
            let _ = SetForegroundWindow(hwnd);
            SetLastError(ERROR_SUCCESS);
            let choice = TrackPopupMenu(
                menu.0,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                pos.x,
                pos.y,
                None,
                hwnd,
                None,
            )
            .0 as usize;
            let err = GetLastError();
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            ensure!(choice != 0 || err == ERROR_SUCCESS, "无法打开托盘菜单");
            Ok(match choice {
                SHOW => Some(Action::Show),
                EXIT => Some(Action::Exit),
                _ => None,
            })
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data);
            let _ = RemoveWindowSubclass(self.data.hWnd, Some(callback), TRAY_MSG as usize);
        }
        let _ = SENDER.try_with(|cell| cell.replace(None));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_owner_and_pending_wake_even_before_window_creation() {
        let name = format!(r"Local\Trellis.Test.{}", uuid::Uuid::new_v4());
        let (first, exists) = Instance::create(&name).unwrap();
        assert!(!exists && !first.restore_requested());
        let (second, exists) = Instance::create(&name).unwrap();
        assert!(exists);
        unsafe { SetEvent(second.0).unwrap() };
        drop(second);
        assert!(first.restore_requested());
        assert!(!first.restore_requested());
        drop(first);
        assert!(!Instance::create(&name).unwrap().1);
    }

    #[test]
    fn only_registered_notifications_can_show_or_open_menu() {
        assert_eq!(
            notification(TRAY_MSG, 1, WM_LBUTTONDBLCLK, 0),
            Some(Action::Show)
        );
        assert_eq!(
            notification(TRAY_MSG, 1, WM_RBUTTONUP, 0),
            Some(Action::Menu)
        );
        assert_eq!(notification(TRAY_MSG, 2, WM_RBUTTONUP, 0), None);
        assert_eq!(notification(TRAY_MSG, 1, EXIT as u32, 0), None);
        assert_eq!(notification(0xc101, 0, 0, 0xc101), Some(Action::Reinstall));
        assert_eq!(notification(0, 0, 0, 0), None);
    }
}
