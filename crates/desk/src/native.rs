//! Native v2 navigation, lifecycle and desktop updates.
use crate::App;
#[cfg(windows)]
use std::sync::mpsc;
#[allow(dead_code)]
#[cfg_attr(windows, path = "desktop_lifecycle.rs")]
#[cfg_attr(target_os = "macos", path = "desktop_lifecycle_macos.rs")]
mod lifecycle;
#[cfg(target_os = "macos")]
pub use lifecycle::error;
#[path = "native_dialog.rs"]
mod dialog;
use anyhow::Result;
use eframe::egui::{self, Color32, RichText, Ui};
pub use lifecycle::claim;
#[allow(dead_code)]
#[path = "native_visual.rs"]
mod visual;
use visual::*;
#[path = "native_messages.rs"]
mod messages;
#[path = "native_updates.rs"]
mod updates;
use serde_json::{json, Value};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
#[cfg(windows)]
use windows::{
    core::HSTRING,
    Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR},
};
#[cfg(windows)]
pub fn error(message: &str) {
    unsafe {
        let _ = MessageBoxW(
            None,
            &HSTRING::from(message),
            &HSTRING::from("Trellis"),
            MB_ICONERROR,
        );
    }
}
pub fn open(app: Arc<App>, demo: bool, instance: lifecycle::Instance) -> Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(
            if demo && std::env::var_os("TRELLIS_DEMO_COMPACT").is_some() {
                [880., 560.]
            } else {
                [1300., 850.]
            },
        )
        .with_min_inner_size([880., 560.]);
    #[cfg(windows)]
    {
        viewport = viewport.with_decorations(false);
    }
    #[cfg(target_os = "macos")]
    {
        viewport = viewport
            .with_fullsize_content_view(true)
            .with_title_shown(false)
            .with_titlebar_shown(false);
    }
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../icon.png")) {
        viewport = viewport.with_icon(icon)
    }
    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        if demo { "Trellis · 演示" } else { "Trellis" },
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            #[cfg(windows)]
            lifecycle::install_frame(cc)?;
            #[cfg(windows)]
            let (proxy, events) = mpsc::channel();
            #[cfg(windows)]
            let tray = if demo {
                None
            } else {
                lifecycle::Tray::attach(cc, &lifecycle::Sink(proxy, ctx.clone()), demo)
            };
            #[cfg(target_os = "macos")]
            lifecycle::install_menus()?;
            theme(&ctx);
            if crate::local::dark_mode(&app.local.lock().unwrap()).unwrap_or(false) {
                ctx.set_theme(egui::Theme::Dark);
            }
            let updates = (!demo).then(|| updates::Updates::new(&app));
            Ok(Box::new(Desk {
                work: workspace::Work::new(app.clone())?,
                app,
                updates,
                instance,
                page: Page::History,
                hidden: false,
                messages: Default::default(),

                #[cfg(windows)]
                events,
                #[cfg(windows)]
                tray,
                #[cfg(windows)]
                exit: false,
                #[cfg(windows)]
                upgrade: trellis_diagnostics::UpgradeExit::listen(),
            }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
type Action = (&'static str, Value);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    History,
    Knowledge,
    Cleanup,
    Settings,
}
impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::History => "历程与总结",
            Self::Knowledge => "经验与记忆",
            Self::Cleanup => "大扫除",
            Self::Settings => "设置",
        }
    }
}
struct Desk {
    work: workspace::Work,
    app: Arc<App>,
    page: Page,
    messages: messages::Messages,
    updates: Option<updates::Updates>,
    #[cfg(windows)]
    events: mpsc::Receiver<lifecycle::Action>,
    #[cfg(windows)]
    tray: Option<lifecycle::Tray>,
    #[cfg(windows)]
    exit: bool,
    hidden: bool,
    #[cfg(windows)]
    upgrade: trellis_diagnostics::UpgradeExit,
    instance: lifecycle::Instance,
}
impl eframe::App for Desk {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        use egui::ViewportCommand as View;
        #[cfg(windows)]
        use lifecycle::Action as Event;
        #[cfg(windows)]
        if self.upgrade.requested() {
            trellis_diagnostics::event("upgrade_exit_requested");
            self.exit = true;
            ctx.send_viewport_cmd(View::Close);
            return;
        }
        let show = self.instance.restore_requested();
        #[cfg(windows)]
        let mut show = show;
        #[cfg(windows)]
        if let Some(tray) = self.tray.as_mut() {
            while let Ok(event) = self.events.try_recv() {
                let event = if event == Event::Menu {
                    tray.menu().ok().flatten()
                } else {
                    Some(event)
                };
                match event {
                    Some(Event::Show) => show = true,
                    Some(Event::Exit) => {
                        self.exit = true;
                        ctx.send_viewport_cmd(View::Close)
                    }
                    Some(Event::Reinstall) => {
                        tray.ensure_icon();
                    }
                    _ => (),
                }
            }
            if !self.exit && ctx.input(|i| i.viewport().close_requested()) && tray.ensure_icon() {
                ctx.send_viewport_cmd(View::CancelClose);
                ctx.send_viewport_cmd(View::Visible(false));
                self.hidden = true;
                tray.explain_once();
            }
        }
        if show {
            self.hidden = false;
            #[cfg(target_os = "macos")]
            lifecycle::unhide();
            ctx.send_viewport_cmd(View::Visible(true));
            ctx.send_viewport_cmd(View::Minimized(false));
            ctx.send_viewport_cmd(View::Focus);
        }
        self.work.poll(ctx, &mut self.messages);
        if !self.hidden {
            if let Some(updates) = &mut self.updates {
                updates.tick(&mut self.messages);
            }
        }
        ctx.request_repaint_after(Duration::from_millis(650));
    }
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.work
            .ui(ui, &mut self.page, &mut self.messages, &mut self.updates);
        if let Some(updates) = &mut self.updates {
            if updates.open {
                let mut action = None;
                updates.draw(&ctx, false, &mut action);
                if let Some(("automatic-updates", p)) = action {
                    let enabled = p["enabled"] == true;
                    match crate::local::set_automatic_updates(
                        &self.app.local.lock().unwrap(),
                        enabled,
                    ) {
                        Ok(()) => updates.automatic = enabled,
                        Err(e) => self.messages.error(e.to_string()),
                    }
                }
            }
        }
        self.messages.show(&ctx, 64.);
    }
}
#[path = "workspace.rs"]
mod workspace;
#[cfg(test)]
pub(crate) use workspace::verify_demo;
