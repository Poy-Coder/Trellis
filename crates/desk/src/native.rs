//! Native shell for the three v2 workspaces.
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
        .with_inner_size([1300., 850.])
        .with_min_inner_size([880., 560.]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../icon.png")) {
        viewport = viewport.with_icon(icon)
    }
    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        if demo {
            "Trellis · 演示"
        } else {
            concat!("Trellis · v", env!("CARGO_PKG_VERSION"))
        },
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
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
                app,
                updates,
                instance,
                page: Page::History,
                hidden: false,
                messages: Default::default(),
                scan: None,
                summary: String::new(),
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
    fn sections(self) -> [(&'static str, &'static str); 3] {
        match self {
            Self::History => [
                ("项目时间线", "按设备和时间查看各端会话"),
                ("关键交付", "回看产物与来源"),
                ("阶段总结", "整理月度、季度和年度报告"),
            ],
            Self::Knowledge => [
                ("已验证经验", "按项目查找经验卡和出处"),
                ("待确认草稿", "查看、编辑和确认提炼结果"),
                ("原生记忆", "只读浏览各客户端的记忆"),
            ],
            Self::Cleanup => [
                ("废稿与重复文档", "对比版本与产物来源"),
                ("开发残留与客户端存储", "查看工作树、依赖和缓存占用"),
                ("Skill 与 MCP", "盘点安装项、使用情况和配置"),
            ],
            Self::Settings => [
                ("本机客户端", "管理数据目录"),
                ("跨设备 Vault", "同步与迁移"),
                ("模型与 MCP", "管理模型配置和客户端凭据"),
            ],
        }
    }
}
struct Desk {
    scan: Option<std::thread::JoinHandle<Result<String>>>,
    summary: String,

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
        if self.scan.as_ref().is_some_and(|j| j.is_finished()) {
            if let Some(job) = self.scan.take() {
                match job.join() {
                    Ok(Ok(summary)) => {
                        self.summary = summary;
                        self.messages.sync("");
                    }
                    Ok(Err(e)) => self.messages.sync(&e.to_string()),
                    Err(_) => self.messages.error("盘点线程意外退出"),
                }
            }
        }
        if !self.hidden {
            if let Some(updates) = &mut self.updates {
                updates.tick(&mut self.messages);
            }
        }
        ctx.request_repaint_after(Duration::from_millis(650));
    }
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        draw(ui, &mut self.page, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("本机 Hub   127.0.0.1:{}", self.app.port));
                if ui.button("复制 MCP 地址").clicked() {
                    self.messages
                        .copy(ui, format!("http://127.0.0.1:{}/mcp", self.app.port));
                }
                let mut dark = ctx.theme() == egui::Theme::Dark;
                if ui.checkbox(&mut dark, "深色外观").changed() {
                    match crate::local::set_dark_mode(&self.app.local.lock().unwrap(), dark) {
                        Ok(()) => ctx.set_theme(if dark {
                            egui::Theme::Dark
                        } else {
                            egui::Theme::Light
                        }),
                        Err(e) => self.messages.error(e.to_string()),
                    }
                }
                if let Some(updates) = &mut self.updates {
                    if dialog::update_button(ui) {
                        updates.open = true;
                    }
                }
            });
            ui.weak(format!("数据目录   {}", self.app.dir.display()));
            if !self.app.demo {
                ui.horizontal(|ui| {
                    if self.scan.is_some() {
                        ui.spinner();
                        ui.label("正在读取本机记录…");
                    } else if ui.button("刷新本机盘点").clicked() {
                        let app = self.app.clone();
                        self.summary.clear();
                        match std::thread::Builder::new()
                            .name("inventory".into())
                            .spawn(move || app.inventory())
                        {
                            Ok(job) => self.scan = Some(job),
                            Err(e) => self.messages.error(e.to_string()),
                        }
                    }
                    #[cfg(windows)]
                    if ui.button("打开诊断目录").clicked() {
                        if let Err(e) = self.app.command("open-diagnostics", Value::Null) {
                            self.messages.error(e.to_string());
                        }
                    }
                });
                if !self.summary.is_empty() {
                    ui.label(&self.summary);
                }
                if !self.messages.issue().is_empty() {
                    ui.label(self.messages.issue());
                }
            }
        });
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
fn draw(ui: &mut Ui, page: &mut Page, settings: impl FnOnce(&mut Ui)) {
    egui::CentralPanel::default()
        .frame(egui::Frame::new().inner_margin(24).fill(colors(ui).surface))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(strong(ui, "Trellis", 21.));
                ui.add_space(24.);
                for p in [Page::History, Page::Knowledge, Page::Cleanup] {
                    ui.selectable_value(page, p, p.title());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.selectable_value(page, Page::Settings, Page::Settings.title());
                });
            });
            ui.add_space(14.);
            ui.separator();
            ui.add_space(28.);
            ui.label(strong(ui, page.title(), 26.));
            egui::ScrollArea::vertical().show(ui, |ui| {
                if *page == Page::Settings {
                    settings(ui);
                    ui.add_space(20.);
                }
                ui.weak("v2 预览 · 以下功能尚未接入");
                ui.add_space(18.);
                for (name, detail) in page.sections() {
                    card(ui, |ui| {
                        ui.label(strong(ui, name, 16.));
                        ui.label(detail);
                    });
                    ui.add_space(10.);
                }
            });
        });
}

#[cfg(test)]
#[test]
fn native_navigation_renders_all_pages() {
    let ctx = egui::Context::default();
    theme(&ctx);
    for mut page in [
        Page::History,
        Page::Knowledge,
        Page::Cleanup,
        Page::Settings,
    ] {
        let settings = page == Page::Settings;
        let mut visible = false;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(880., 560.),
                )),
                ..Default::default()
            },
            |ui| draw(ui, &mut page, |_| visible = true),
        );
        // No renderer owns this headless frame.
        output.textures_delta.clear();
        assert_eq!(visible, settings);
        assert!(!output.shapes.is_empty());
    }
}
