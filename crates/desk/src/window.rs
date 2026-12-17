#[cfg_attr(windows, path = "desktop_lifecycle.rs")]
#[cfg_attr(target_os = "macos", path = "desktop_lifecycle_macos.rs")]
mod lifecycle;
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

struct Shell {
    // Drop the tray subclass and WebView before their native parent.
    #[cfg(windows)]
    tray: Option<Tray>,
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
        let url = self.url.clone();
        let title_window = Arc::downgrade(&win);
        let signal = self.proxy.clone();
        let builder = WebViewBuilder::new();
        #[cfg(windows)]
        let builder = builder.with_additional_browser_args(
            "--disable-background-timer-throttling --disable-renderer-backgrounding \
             --disable-backgrounding-occluded-windows --disable-features=msWebOOUI,msPdfOOUI",
        );
        self.view = Some(
            builder
                .with_url(&self.url)
                .with_incognito(true)
                .with_devtools(false)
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
                .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
                .build(win.as_ref())?,
        );
        #[cfg(windows)]
        {
            self.tray = Tray::attach(&win, &self.proxy, self.demo);
        }
        self.window = Some(win);
        Ok(())
    }

    fn show(&mut self) {
        if let Some(win) = &self.window {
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
                error(&format!("{e:#}"));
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
                    tray.explain_once();
                    return;
                }
            }
            events.exit();
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, event: Action) {
        #[cfg(target_os = "macos")]
        let _ = events;
        match event {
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
            Action::Exit => events.exit(),
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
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
        #[cfg(windows)]
        {
            self.tray = None;
        }
        self.view = None;
        self.window = None;
    }
}

pub fn open(url: String, demo: bool, instance: Instance) -> Result<()> {
    let events = EventLoop::<Action>::with_user_event().build()?;
    let mut shell = Shell {
        #[cfg(windows)]
        tray: None,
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
    Ok(())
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
