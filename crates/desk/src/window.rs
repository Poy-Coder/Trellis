#[cfg_attr(windows, path = "desktop_lifecycle.rs")]
#[cfg_attr(target_os = "macos", path = "desktop_lifecycle_macos.rs")]
mod lifecycle;
use crate::diagnostics;
use anyhow::Result;
#[cfg(target_os = "macos")]
pub use lifecycle::error;
use lifecycle::Action;
#[cfg(windows)]
use lifecycle::Tray;
pub use lifecycle::{claim, Instance};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
#[cfg(windows)]
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
};
#[cfg(target_os = "macos")]
use winit::platform::macos::ActiveEventLoopExtMacOS;
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    window::{UserAttentionType, Window, WindowId},
};
#[cfg(windows)]
use winit::{platform::windows::WindowAttributesExtWindows, window::Icon};
use wry::WebViewBuilder;
#[cfg(windows)]
use wry::WebViewBuilderExtWindows;

#[cfg(windows)]
static OWNER: std::sync::OnceLock<std::sync::Weak<Window>> = std::sync::OnceLock::new();

#[cfg(windows)]
pub(crate) fn owner() -> Option<windows::Win32::Foundation::HWND> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let win = OWNER.get()?.upgrade()?;
    let RawWindowHandle::Win32(raw) = win.window_handle().ok()?.as_raw() else {
        return None;
    };
    Some(windows::Win32::Foundation::HWND(raw.hwnd.get() as _))
}

#[cfg(target_os = "macos")]
static WAKE_UI: std::sync::OnceLock<EventLoopProxy<Action>> = std::sync::OnceLock::new();

#[cfg(target_os = "macos")]
pub(crate) fn wake_dialog(message: &str, question: bool) -> bool {
    let Some(ui) = WAKE_UI.get() else {
        return false;
    };
    let (answer, read) = std::sync::mpsc::channel();
    ui.send_event(Action::Wake(message.to_owned(), question, answer))
        .is_ok()
        && read.recv().unwrap_or(false)
}

struct Shell {
    // Drop the tray subclass and WebView before their native parent.
    #[cfg(windows)]
    tray: Option<Tray>,
    #[cfg(windows)]
    upgrade: diagnostics::UpgradeExit,
    #[cfg(windows)]
    recovered_at: Option<Instant>,
    failure: Option<anyhow::Error>,
    view: Option<wry::WebView>,
    window: Option<Arc<Window>>,
    instance: Instance,
    proxy: EventLoopProxy<Action>,
    hidden: bool,
    next_poll: Instant,
    url: String,
    demo: bool,
}

impl Shell {
    fn create(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let attrs = Window::default_attributes()
            .with_title(if self.demo {
                "Trellis · 演示工作台"
            } else {
                "Trellis · Agent 工作台"
            })
            .with_inner_size(LogicalSize::new(1420., 920.))
            .with_min_inner_size(LogicalSize::new(840., 590.));
        #[cfg(windows)]
        let attrs = {
            let img = image::load_from_memory(include_bytes!("../icon.png"))?.to_rgba8();
            let (w, h) = img.dimensions();
            attrs
                .with_class_name(lifecycle::CLASS)
                .with_window_icon(Some(Icon::from_rgba(img.into_raw(), w, h)?))
        };
        #[cfg(target_os = "macos")]
        lifecycle::install_menus()?;
        let win = Arc::new(events.create_window(attrs)?);
        #[cfg(windows)]
        let _ = OWNER.set(Arc::downgrade(&win));
        if let Some(mon) = win.current_monitor() {
            let bounds = mon.size().to_logical::<f64>(win.scale_factor());
            if bounds.width < 1480. || bounds.height < 1000. {
                win.set_maximized(true)
            } else {
                let origin = mon.position().to_logical::<f64>(win.scale_factor());
                win.set_outer_position(winit::dpi::LogicalPosition::new(
                    origin.x + (bounds.width - 1420.) / 2.,
                    origin.y + (bounds.height - 980.) / 2.,
                ));
            }
        }
        self.view = Some(self.create_view(&win)?);
        #[cfg(windows)]
        {
            self.tray = Tray::attach(&win, &self.proxy, self.demo);
            if self.tray.is_none() {
                diagnostics::event("tray_unavailable");
            }
        }
        #[cfg(target_os = "macos")]
        if self.demo && std::env::var_os("TRELLIS_MAC_VIEW_SMOKE").is_some() {
            // Exercise the same AppKit resign-key path as switching apps.
            // The existing package test subsequently restores this instance.
            let _ = win.request_inner_size(LogicalSize::new(960., 680.));
            win.set_visible(false);
            win.set_visible(true);
            win.focus_window();
        }
        self.window = Some(win);
        diagnostics::event("window_ready");
        Ok(())
    }

    fn create_view(&self, win: &Arc<Window>) -> Result<wry::WebView> {
        let url = self.url.clone();
        let title_window = Arc::downgrade(win);
        let signal = self.proxy.clone();
        let builder = WebViewBuilder::new();
        #[cfg(windows)]
        let builder = builder.with_additional_browser_args(
            "--disable-background-timer-throttling --disable-renderer-backgrounding \
             --disable-backgrounding-occluded-windows --disable-features=msWebOOUI,msPdfOOUI",
        );
        let builder = builder
            .with_url(&self.url)
            .with_incognito(true)
            .with_devtools(false)
            .with_on_page_load_handler(|phase, _| {
                if matches!(phase, wry::PageLoadEvent::Finished) {
                    diagnostics::event("webview_loaded");
                }
            })
            .with_document_title_changed_handler(move |title| {
                if title.starts_with("Trellis ·") {
                    if let Some(window) = title_window.upgrade() {
                        window.set_title(&title);
                    }
                }
            })
            .with_ipc_handler(move |request| {
                if request.body() == "attention" {
                    let _ = signal.send_event(Action::Attention);
                }
            })
            .with_navigation_handler(move |target| target == url)
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny);
        // winit 0.30's delegate casts NSWindow.contentView to WinitView
        // during resignKeyWindow. Wry's top-level build replaces that view.
        // A child keeps it alive, but must be sized by the host.
        #[cfg(target_os = "macos")]
        let view = builder
            .with_bounds(view_bounds(win.inner_size()))
            .build_as_child(win.as_ref())?;
        #[cfg(windows)]
        let view = builder.build(win.as_ref())?;
        #[cfg(windows)]
        {
            use wry::WebViewExtWindows;
            let proxy = self.proxy.clone();
            let handler =
                webview2_com::ProcessFailedEventHandler::create(Box::new(move |_, args| {
                    let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND(-1);
                    if let Some(args) = args {
                        let _ = unsafe { args.ProcessFailedKind(&mut kind) };
                    }
                    // Never destroy the controller within its own COM callback.
                    let _ = proxy.send_event(Action::WebViewFailed(kind.0));
                    Ok(())
                }));
            let mut token = 0;
            if unsafe { view.webview().add_ProcessFailed(&handler, &mut token) }.is_err() {
                diagnostics::event("webview_monitor_unavailable");
            }
        }
        Ok(view)
    }

    #[cfg(windows)]
    fn webview_failed(&mut self, kind: i32, events: &ActiveEventLoop) {
        diagnostics::code("webview_process_failed", Some(kind));
        let failure = COREWEBVIEW2_PROCESS_FAILED_KIND(kind);
        if !matches!(
            failure,
            COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
                | COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
        ) {
            // WebView2 handles subframes, GPU and utility processes itself.
            // An unresponsive renderer may recover with unsaved input intact.
            return;
        }
        if self
            .recovered_at
            .is_some_and(|last| last.elapsed() < Duration::from_secs(60))
        {
            diagnostics::event("webview_recovery_limit");
            self.failure = Some(anyhow::anyhow!(
                "WebView2 在一分钟内连续退出。请重新打开 Trellis，在接入设置中查看本机运行记录。"
            ));
            events.exit();
            return;
        }
        self.recovered_at = Some(Instant::now());
        if failure == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
            && self.view.as_ref().is_some_and(|v| v.reload().is_ok())
        {
            diagnostics::event("webview_reload_requested");
            return;
        }
        self.view = None;
        if let Some(win) = &self.window {
            match self.create_view(win) {
                Ok(view) => {
                    self.view = Some(view);
                    diagnostics::event("webview_recreated");
                }
                Err(e) => {
                    diagnostics::event("webview_recovery_failed");
                    self.failure = Some(e.context("WebView2 恢复失败，请重新打开 Trellis"));
                    events.exit();
                }
            }
        }
    }

    fn show(&mut self) {
        if let Some(win) = &self.window {
            if self.hidden {
                diagnostics::event("window_restored");
            }
            self.hidden = false;
            #[cfg(target_os = "macos")]
            lifecycle::unhide();
            win.set_visible(true);
            if win.is_minimized() == Some(true) {
                win.set_minimized(false)
            }
            win.focus_window();
            win.request_user_attention(None);
        }
    }
}

impl ApplicationHandler<Action> for Shell {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.window.is_none() {
            if let Err(e) = self.create(events) {
                diagnostics::event("window_start_failed");
                self.failure = Some(e);
                events.exit()
            }
        }
    }
    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        #[cfg(target_os = "macos")]
        match event {
            // Hide the application, not the NSWindow. macOS can then restore
            // the existing window on a Dock click or Command-Tab.
            WindowEvent::CloseRequested => {
                self.hidden = true;
                events.hide_application();
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                if let (Some(win), Some(view)) = (&self.window, &self.view) {
                    let size = win.inner_size();
                    if size.width > 0
                        && size.height > 0
                        && view.set_bounds(view_bounds(size)).is_err()
                    {
                        diagnostics::event("webview_resize_failed");
                    }
                }
            }
            WindowEvent::Occluded(hidden) => self.hidden = hidden,
            WindowEvent::Focused(true) => self.hidden = false,
            _ => {}
        }
        #[cfg(windows)]
        if matches!(event, WindowEvent::CloseRequested) {
            if let (Some(tray), Some(win)) = (&mut self.tray, &self.window) {
                if tray.ensure_icon() {
                    win.set_visible(false);
                    self.hidden = true;
                    diagnostics::event("hidden_to_tray");
                    tray.explain_once();
                    return;
                }
            }
            diagnostics::event("closed_without_tray");
            events.exit();
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, event: Action) {
        #[cfg(target_os = "macos")]
        let _ = events;
        match event {
            #[cfg(target_os = "macos")]
            Action::Wake(text, question, answer) => {
                let _ = answer.send(!self.demo && lifecycle::wake_dialog(&text, question));
            }
            #[cfg(windows)]
            Action::WebViewFailed(kind) => self.webview_failed(kind, events),
            #[cfg(windows)]
            Action::Show => self.show(),
            Action::Attention => {
                if let Some(win) = &self.window {
                    #[cfg(windows)]
                    if self.hidden || win.is_minimized() == Some(true) {
                        if let Some(tray) = &self.tray {
                            tray.attention();
                        }
                    }
                    if (!self.hidden || cfg!(target_os = "macos")) && !win.has_focus() {
                        win.request_user_attention(Some(UserAttentionType::Informational));
                    }
                }
            }
            #[cfg(windows)]
            Action::Menu => {
                if let Some(tray) = &self.tray {
                    match tray.menu() {
                        Ok(Some(choice)) => self.user_event(events, choice),
                        Ok(None) => {}
                        Err(_) => {
                            // Leave an ordinary closable window if the menu fails.
                            self.tray = None;
                            self.show();
                        }
                    }
                }
            }
            #[cfg(windows)]
            Action::Reinstall => {
                if !self.tray.as_ref().is_some_and(Tray::ensure_icon) && self.hidden {
                    self.show();
                }
            }
            #[cfg(windows)]
            Action::Exit => {
                diagnostics::event("tray_exit_requested");
                events.exit();
            }
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        #[cfg(windows)]
        if self.upgrade.requested() {
            diagnostics::event("upgrade_exit_requested");
            events.exit();
            return;
        }
        diagnostics::heartbeat();
        if self.window.is_some() && self.instance.restore_requested() {
            self.show();
        }
        let now = Instant::now();
        if now >= self.next_poll {
            self.next_poll = now + Duration::from_secs(15);
            if self.hidden
                || self
                    .window
                    .as_ref()
                    .is_some_and(|w| w.is_minimized() == Some(true))
            {
                if let Some(view) = &self.view {
                    let _ = view.evaluate_script(
                        "window.dispatchEvent(new Event('trellis:background-poll'))",
                    );
                }
            }
        }
        // Poll queued restore requests without a permanent worker thread.
        events.set_control_flow(ControlFlow::WaitUntil(
            self.next_poll.min(now + Duration::from_secs(2)),
        ));
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        diagnostics::event("event_loop_exiting");
        #[cfg(windows)]
        {
            self.tray = None;
        }
        self.view = None;
        self.window = None;
    }
}

#[cfg(target_os = "macos")]
fn view_bounds(size: winit::dpi::PhysicalSize<u32>) -> wry::Rect {
    wry::Rect {
        position: wry::dpi::PhysicalPosition::new(0, 0).into(),
        size: wry::dpi::PhysicalSize::new(size.width, size.height).into(),
    }
}

pub fn open(url: String, demo: bool, instance: Instance) -> Result<()> {
    let events = EventLoop::<Action>::with_user_event().build()?;
    #[cfg(target_os = "macos")]
    let _ = WAKE_UI.set(events.create_proxy());
    let mut shell = Shell {
        #[cfg(windows)]
        tray: None,
        #[cfg(windows)]
        upgrade: diagnostics::UpgradeExit::listen(),
        #[cfg(windows)]
        recovered_at: None,
        failure: None,
        view: None,
        window: None,
        instance,
        proxy: events.create_proxy(),
        hidden: false,
        next_poll: Instant::now() + Duration::from_secs(15),
        url,
        demo,
    };
    events.run_app(&mut shell)?;
    shell.failure.map_or(Ok(()), Err)
}

#[cfg(windows)]
pub fn error(text: &str) {
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(hwnd: isize, text: *const u16, title: *const u16, flags: u32) -> i32;
    }
    let value: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = "Trellis".encode_utf16().chain([0]).collect();
    unsafe {
        MessageBoxW(0, value.as_ptr(), title.as_ptr(), 0x10);
    }
}
