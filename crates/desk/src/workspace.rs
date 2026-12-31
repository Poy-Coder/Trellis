use super::*;
use crate::records::{field, rows};
use anyhow::{ensure, Context};
use chrono::{Local, NaiveDate};
use hub_core::{ExperienceCard, ExperienceStatus as Status, SourceRef};
use messages::Messages;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use trellis_local::{
    cleanup::{self, Candidate, Checklist, Destination, Engine},
    git_sync::{self, Outcome, Sync},
    radar::{Radar, Report},
    review::{self, Input, Period},
    vault::{self, Batch, Notice, Vault},
};
#[path = "history.rs"]
mod history;
#[path = "housekeeping.rs"]
mod housekeeping;
#[path = "knowledge.rs"]
mod knowledge;
#[path = "settings.rs"]
mod settings;

#[derive(Clone, Default)]
struct Library {
    devices: Vec<(String, Batch)>,
    seen: BTreeMap<String, String>,
    cards: Vec<ExperienceCard>,
    notes: BTreeMap<String, String>,
    notices: Vec<(String, Notice)>,
    entries: Vec<cleanup::Entry>,
    agents: Value,
    models: Value,
    me: String,
}
impl Library {
    fn read(app: &App, v: &Vault) -> Result<Self> {
        let mut lib = Self {
            devices: v.merged()?,
            cards: v.cards()?,
            me: v.read_note("me.md")?,
            entries: Engine::new(v)?.entries()?,
            agents: app.hub_request("agents", None)?,
            ..Default::default()
        };
        if !app.demo {
            lib.models = app.hub_request("manager/profiles", None)?;
        }
        for (id, _) in &lib.devices {
            lib.seen.insert(id.clone(), v.last_seen(id)?);
            lib.notices
                .extend(v.notices(id)?.into_iter().map(|n| (id.clone(), n)));
        }
        for file in v
            .files()?
            .into_iter()
            .filter(|f| f.starts_with("reviews/") || f.starts_with("projects/"))
        {
            lib.notes.insert(file.clone(), v.read_note(&file)?);
        }
        lib.cards.sort_by_key(|c| {
            (
                c.status != Status::Draft,
                std::cmp::Reverse(c.updated_at.clone()),
            )
        });
        Ok(lib)
    }
}
#[derive(Default)]
struct Inventory {
    report: Report,
    roots: Vec<PathBuf>,
    items: Vec<(Candidate, Checklist)>,
    summary: String,
}
type Job = std::thread::JoinHandle<Result<Change>>;
#[derive(Default)]
struct Change {
    library: Option<Library>,
    saved_card: Option<String>,
    inventory: Option<Inventory>,
    message: String,
    copy: String,
    preview: Option<Value>,
    review: Option<String>,
    git: Option<Value>,
    sync: Option<String>,
    snippet: Option<(String, String)>,
}
impl Change {
    fn reload(app: &App, v: &Vault, msg: impl Into<String>) -> Result<Self> {
        Ok(Self {
            library: Some(Library::read(app, v)?),
            message: msg.into(),
            ..Default::default()
        })
    }
    fn say(msg: impl Into<String>) -> Self {
        Self {
            message: msg.into(),
            ..Default::default()
        }
    }
}
pub(super) struct Work {
    app: Arc<App>,
    vault: Vault,
    lib: Arc<Library>,
    inventory: Arc<Inventory>,
    job: Option<Job>,
    busy: String,
    history: history::History,
    knowledge: knowledge::Knowledge,
    clean: housekeeping::Clean,
    settings: settings::Settings,
    preview: Option<Value>,
    model: String,
    problem: String,
    #[cfg(windows)]
    shots: Option<(PathBuf, usize, u8)>,
}
impl Work {
    pub(super) fn new(app: Arc<App>) -> Result<Self> {
        let v = if app.demo {
            trellis_local::demo::open(&app.dir)?
        } else {
            Vault::open(&app.dir)?
        };
        let mut w = Self {
            app: app.clone(),
            vault: v,
            job: None,
            busy: String::new(),
            lib: Default::default(),
            inventory: Default::default(),
            history: Default::default(),
            knowledge: Default::default(),
            clean: Default::default(),
            settings: Default::default(),
            preview: None,
            model: String::new(),
            problem: String::new(),
            #[cfg(windows)]
            shots: if app.demo {
                std::env::var_os("TRELLIS_DEMO_SHOTS").map(|p| (p.into(), 0, 0))
            } else {
                None
            },
        };
        w.start("正在打开资料库", |app, v| {
            let mut change = Change::reload(app, v, "")?;
            if app.demo {
                change.inventory = Some(Inventory::scan(app, v, None)?);
            } else {
                change.git = Some(git_status(v));
            }
            Ok(change)
        });
        Ok(w)
    }
    fn start(
        &mut self,
        label: &str,
        f: impl FnOnce(&App, &Vault) -> Result<Change> + Send + 'static,
    ) {
        if self.job.is_some() {
            return;
        }
        let a = self.app.clone();
        let v = self.vault.clone();
        self.problem.clear();
        self.busy = label.into();
        self.job = Some(std::thread::spawn(move || f(&a, &v)));
    }
    pub(super) fn poll(&mut self, ctx: &egui::Context, m: &mut Messages) {
        if self.job.as_ref().is_none_or(|j| !j.is_finished()) {
            return;
        }
        let result = self
            .job
            .take()
            .unwrap()
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("后台操作意外停止")));
        let change = match result {
            Ok(c) => c,
            Err(e) => {
                self.problem = format!("{e:#}");
                m.error(&self.problem);
                return;
            }
        };
        m.sync("");
        if let Some(lib) = change.library {
            if !self.knowledge.modified {
                self.knowledge.original = lib.me.clone();
                self.knowledge.me = lib.me.clone();
            }
            if self
                .knowledge
                .editing
                .as_ref()
                .is_some_and(|c| Some(&c.id) == change.saved_card.as_ref())
            {
                self.knowledge.editing = None;
            }
            self.lib = Arc::new(lib);
        }
        if let Some(inv) = change.inventory {
            self.inventory = Arc::new(inv);
            self.clean.diff = None;
        }
        if let Some(p) = change.preview {
            self.preview = Some(p)
        }
        if let Some(key) = change.review {
            self.history.open(&self.lib, &key);
        }
        if let Some(git) = change.git {
            self.settings.url = field(&git, "url").into();
            self.settings.git = git;
        }
        if let Some(s) = change.sync {
            self.settings.sync = s;
        }
        if let Some(s) = change.snippet {
            self.settings.snippet = Some(s);
        }
        if !change.copy.is_empty() {
            ctx.copy_text(change.copy);
        }
        if !change.message.is_empty() {
            m.success(change.message)
        }
    }
    fn refresh(&mut self, scan: bool) {
        let root = self.clean.root.clone();
        self.start(
            if scan {
                "扫描本机记录与工具"
            } else {
                "读取 Vault"
            },
            move |app, v| {
                let inventory = if scan {
                    Some(Inventory::scan(app, v, root)?)
                } else {
                    None
                };
                let mut c = Change::reload(app, v, "已刷新")?;
                c.inventory = inventory;
                Ok(c)
            },
        );
    }
    fn label(&self, id: &str) -> String {
        if self.app.demo {
            if id == self.vault.device {
                return "家里电脑".into();
            }
            if id == "office" {
                return "单位工作机".into();
            }
        }
        if id == self.vault.device {
            format!("{id} · 本机")
        } else {
            id.into()
        }
    }
    fn jump(&mut self, ui: &mut Ui, m: &mut Messages, s: &SourceRef) {
        if self.app.demo || s.device != self.vault.device {
            m.copy(
                ui,
                format!("{} · {} · {}", self.label(&s.device), s.agent, s.session_id),
            );
            m.info("已复制定位信息，请在来源设备打开原会话");
            return;
        }
        let p = json!({"agent":s.agent,"session":s.session_id});
        self.start("定位原会话", move |app, _| {
            let r = app.command("navigate", p)?;
            let copy = field(&r, "command").to_string();
            Ok(Change {
                message: if copy.is_empty() {
                    "已请求打开原会话"
                } else {
                    "已复制 CLI 恢复命令"
                }
                .into(),
                copy,
                ..Default::default()
            })
        })
    }
    fn model_picker(&mut self, ui: &mut Ui) {
        let profiles = rows(&self.lib.models["profiles"])
            .iter()
            .filter(|p| p["trusted"] == true)
            .collect::<Vec<_>>();
        if self.app.demo {
            ui.weak("演示仅预览");
            return;
        }
        if profiles.is_empty() {
            ui.weak("请先在设置授权模型");
            return;
        }
        if !profiles.iter().any(|p| p["id"] == self.model) {
            self.model = field(profiles[0], "id").into()
        }
        let name = profiles
            .iter()
            .find(|p| p["id"] == self.model)
            .map(|p| field(p, "name"))
            .unwrap_or("");
        egui::ComboBox::from_id_salt("model")
            .selected_text(name)
            .show_ui(ui, |ui| {
                for p in profiles {
                    ui.selectable_value(&mut self.model, field(p, "id").into(), field(p, "name"));
                }
            });
    }
    fn prepare(&mut self, mut input: Input) {
        let profile = rows(&self.lib.models["profiles"])
            .iter()
            .find(|p| p["id"] == self.model && p["trusted"] == true)
            .cloned();
        self.start("本地筛选与压缩", move |app, v| {
            if let Input::Experience {
                source,
                turns,
                additional,
                ..
            } = &mut input
            {
                if !app.demo && source.device == v.device && additional.is_empty() {
                    let local = crate::public_text::review_turns(&source.agent, &source.session_id);
                    if !local.is_empty() {
                        *turns = local;
                    }
                }
                // Retain provenance only for excerpts included in the preview.
                let selected = review::selected_turns(turns);
                if !additional.is_empty() {
                    let mut sources = std::mem::take(additional);
                    sources.push(source.clone());
                    let used = selected.iter().map(|(i, _)| i / 2).collect::<BTreeSet<_>>();
                    let mut refs = used
                        .into_iter()
                        .filter_map(|i| sources.get(i).cloned())
                        .collect::<Vec<_>>();
                    *source = refs.pop().context("没有可发送的摘录")?;
                    *additional = refs;
                }
                *turns = selected.into_iter().map(|(_, t)| t).collect();
            }
            let preview = if app.demo {
                json!({"messages":review::preview(v,&input)?})
            } else {
                let profile = profile.context("请先在设置中授权模型")?;
                let req = json!({
                    "profile":profile["id"],
                    "revision":profile["revision"],
                    "input":input
                });
                app.hub_request("reviews/preview", Some(&req))?
            };
            Ok(Change {
                preview: Some(preview),
                ..Default::default()
            })
        });
    }
    fn preview(&mut self, ctx: &egui::Context) {
        let Some(p) = self.preview.as_ref() else {
            return;
        };
        let mut confirm = false;
        let r = modal(ctx, "outgoing").show(ctx, |ui| {
            ui.set_width(650.);
            let dest = &p["destination"];
            ui.heading("核对发送范围");
            if self.app.demo {
                ui.label("演示模式 · 只展示本地压缩结果，不发送资料");
            } else {
                ui.label(format!(
                    "{}   ·   {}",
                    field(dest, "model"),
                    field(dest, "base_url")
                ));
            }
            egui::ScrollArea::vertical()
                .max_height(ui.ctx().content_rect().height() * 0.52)
                .show(ui, |ui| {
                    for msg in rows(&p["messages"]) {
                        ui.separator();
                        ui.label(field(msg, "content"));
                    }
                });
            ui.horizontal(|ui| {
                if !self.app.demo && primary(ui, "确认发送", Some(Glyph::Send)) {
                    confirm = true;
                }
                if ui.button("关闭").clicked() {
                    ui.close();
                }
            });
        });
        if confirm {
            let body = json!({"preview_id":p["preview_id"],"confirmed":true});
            self.preview = None;
            self.start("等待模型返回结果", move |app, v| {
                let response = app.hub_request("reviews/generate", Some(&body))?;
                let mut c = Change::reload(app, v, "生成完成，已写入 Vault")?;
                c.review = response["review"].as_str().map(str::to_owned);
                Ok(c)
            });
        } else if r.should_close() {
            self.preview = None;
        }
    }

    pub(super) fn ui(
        &mut self,
        ui: &mut Ui,
        page: &mut Page,
        m: &mut Messages,
        updates: &mut Option<updates::Updates>,
    ) {
        let ctx = ui.ctx().clone();
        #[cfg(windows)]
        self.capture(&ctx, page);
        let c = colors(ui);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(c.canvas))
            .show(ui, |ui| {
                egui::Frame::new()
                    .fill(c.surface)
                    .inner_margin(egui::Margin::symmetric(30, 14))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let rect = ui.allocate_space(egui::vec2(31., 31.)).1;
                            ui.painter().rect_filled(rect, 9, c.primary);
                            icon(ui, rect.center(), Glyph::Blocks, 22., Color32::WHITE);
                            ui.label(strong(ui, "Trellis", 21.));
                            ui.add_space(22.);
                            for p in [Page::History, Page::Knowledge, Page::Cleanup] {
                                nav(ui, page, p);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    nav(ui, page, Page::Settings);
                                    if self.app.demo {
                                        ui.weak("演示模式");
                                    }
                                    if self.job.is_some() {
                                        ui.spinner();
                                        ui.label(&self.busy);
                                    }
                                },
                            );
                        });
                    });
                let top = ui.cursor().min.y;
                rule(
                    ui,
                    egui::pos2(0., top - 10.),
                    egui::pos2(ui.max_rect().right(), top - 10.),
                );
                let pad = ((ui.available_width() - 1150.) / 2.).max(26.) as i8;
                let area = egui::ScrollArea::vertical();
                #[cfg(windows)]
                let area = if self.shots.as_ref().is_some_and(|(_, i, _)| *i >= 10) {
                    area.animated(false)
                } else {
                    area
                };
                area.id_salt(("page", *page as u8))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(pad, 17))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(strong(ui, page.title(), 26.));
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.add_enabled_ui(self.job.is_none(), |ui| {
                                                if primary(
                                                    ui,
                                                    match page {
                                                        Page::Settings => "扫描本机",
                                                        Page::Cleanup => "刷新扫描",
                                                        _ => "汇聚本机记录",
                                                    },
                                                    Some(Glyph::Refresh),
                                                ) {
                                                    self.refresh(true);
                                                }
                                                if *page == Page::Cleanup {
                                                    ui.toggle_value(
                                                        &mut self.clean.archive,
                                                        "本机隔离箱",
                                                    );
                                                } else if *page == Page::Settings {
                                                    let mut dark = ui.visuals().dark_mode;
                                                    if ui.checkbox(&mut dark, "深色外观").changed()
                                                    {
                                                        match crate::local::set_dark_mode(
                                                            &self.app.local.lock().unwrap(),
                                                            dark,
                                                        ) {
                                                            Ok(()) => ctx.set_theme(if dark {
                                                                egui::Theme::Dark
                                                            } else {
                                                                egui::Theme::Light
                                                            }),
                                                            Err(e) => m.error(e.to_string()),
                                                        }
                                                    }
                                                    if let Some(u) = updates {
                                                        if dialog::update_button(ui) {
                                                            u.open = true;
                                                        }
                                                    }
                                                } else if ui.button("刷新 Vault").clicked() {
                                                    self.refresh(false)
                                                }
                                            });
                                        },
                                    );
                                });
                                if !self.problem.is_empty() {
                                    ui.colored_label(c.danger, &self.problem);
                                }
                                ui.add_space(6.);
                                ui.add_enabled_ui(self.job.is_none(), |ui| {
                                    ui.set_width(ui.available_width());
                                    match page {
                                        Page::History => self.history(ui, m),
                                        Page::Knowledge => self.knowledge(ui, m),
                                        Page::Cleanup => self.cleanup(ui, m),
                                        Page::Settings => self.settings(ui, m),
                                    }
                                });
                                ui.add_space(38.);
                                #[cfg(windows)]
                                if self.shots.as_ref().is_some_and(|(_, i, _)| *i >= 10) {
                                    ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                                }
                            });
                    });
            });
        self.preview(&ctx);
    }
    // Opt-in native framebuffer captures for repeatable Windows demo checks.
    #[cfg(windows)]
    fn capture(&mut self, ctx: &egui::Context, page: &mut Page) {
        let Some((out, i, frames)) = &mut self.shots else {
            return;
        };
        ctx.request_repaint();
        if self.job.is_some() {
            return;
        }
        let pages = [
            Page::History,
            Page::Knowledge,
            Page::Cleanup,
            Page::Settings,
        ];
        if *i >= 12 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        *page = match *i {
            8 | 9 => Page::Knowledge,
            10 => Page::Cleanup,
            11 => Page::Settings,
            _ => pages[*i % 4],
        };
        if *i == 8 {
            self.knowledge.tab = 1;
        }
        if *i == 9 {
            self.knowledge.tab = 2;
        }
        ctx.set_theme(if *i < 4 {
            egui::Theme::Light
        } else {
            egui::Theme::Dark
        });
        *frames += 1;
        if *frames == 8 {
            let path = out.join(if *i < 8 {
                format!(
                    "{}-{}.png",
                    if *i < 4 { "light" } else { "dark" },
                    ["history", "knowledge", "cleanup", "settings"][*i % 4]
                )
            } else {
                format!(
                    "detail-{}.png",
                    ["me", "memory", "cleanup", "settings"][*i - 8]
                )
            });
            ctx.request_screenshot(move |img| {
                let rgba: Vec<u8> = img.pixels().iter().flat_map(|px| px.to_array()).collect();
                if !path.exists() {
                    let _ = image::save_buffer(
                        path,
                        &rgba,
                        img.width() as _,
                        img.height() as _,
                        image::ColorType::Rgba8,
                    );
                }
            });
        }
        if *frames >= 12 {
            *i += 1;
            *frames = 0;
        }
    }
}
fn nav(ui: &mut Ui, page: &mut Page, p: Page) {
    let c = colors(ui);
    let active = *page == p;
    let (r, response) = ui.allocate_exact_size(
        egui::vec2(if p == Page::Settings { 86. } else { 121. }, 36.),
        egui::Sense::click(),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        *page = p
    }
    if active || response.hovered() {
        ui.painter()
            .rect_filled(r, 9, if active { c.tint } else { c.hover });
    }
    let color = if active { c.accent } else { c.body };
    let g = match p {
        Page::History => Glyph::History,
        Page::Knowledge => Glyph::Book,
        Page::Cleanup => Glyph::Tray,
        Page::Settings => Glyph::Settings,
    };
    let left = r.center().x - ((p.title().chars().count() as f32) * 15. + 26.) * 0.5;
    icon(ui, egui::pos2(left + 9., r.center().y), g, 18., color);
    at(
        ui,
        egui::pos2(left + 26., r.center().y),
        p.title(),
        if active { weight(15.) } else { regular(15.) },
        color,
    );
}
fn client(id: &str) -> &str {
    trellis_local::clients::builtin(id).map_or(id, |c| &c.name)
}
fn stamp(s: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|_| s.get(..16).unwrap_or(s).replace('T', " "))
}
fn column(ui: &mut Ui, s: &str, width: f32, font: egui::FontId, color: Color32) {
    let (rect, hover) = ui.allocate_exact_size(egui::vec2(width, 26.), egui::Sense::hover());
    line(ui, rect.left_center(), width, s, font, color);
    hover.on_hover_text(s);
}
fn choose(
    ui: &mut Ui,
    key: &str,
    value: &mut String,
    all: &str,
    options: impl IntoIterator<Item = (String, String)>,
) {
    let options = options.into_iter().collect::<Vec<_>>();
    let name = options
        .iter()
        .find(|(k, _)| k == value)
        .map_or(all, |p| p.1.as_str());
    egui::ComboBox::from_id_salt(key)
        .width(140.)
        .selected_text(name)
        .show_ui(ui, |ui| {
            ui.selectable_value(value, String::new(), all);
            for (k, label) in options {
                ui.selectable_value(value, k, label);
            }
        });
}
fn options<'a>(s: impl Iterator<Item = &'a str>) -> Vec<(String, String)> {
    s.filter(|x| !x.is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|x| (x.into(), x.into()))
        .collect()
}
fn text_box(ui: &mut Ui, text: &mut String, hint: &str, width: f32) {
    ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .desired_width(width),
    );
}
fn editor(ui: &mut Ui, text: &mut String, lines: usize) -> bool {
    ui.add(
        egui::TextEdit::multiline(text)
            .font(regular(16.))
            .desired_width(f32::INFINITY)
            .desired_rows(lines)
            .margin(12),
    )
    .changed()
}
fn markdown(ui: &mut Ui, text: &str) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 5.;
        for l in text.lines() {
            if l.starts_with('#') {
                ui.label(strong(
                    ui,
                    l.trim_start_matches('#').trim(),
                    if l.starts_with("# ") { 19. } else { 16. },
                ));
            } else if let Some(s) = l.strip_prefix("- ") {
                ui.label(format!("•  {s}"));
            } else if l.trim().is_empty() {
                ui.add_space(3.);
            } else if let Some(s) = l.strip_prefix("**").and_then(|s| s.strip_suffix("**")) {
                ui.label(strong(ui, s, 14.));
            } else {
                ui.label(l);
            }
        }
    });
}
fn pick(m: &mut Messages) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        match trellis_windows_shell::pick(None, "选择目录", true) {
            Ok(p) => p,
            Err(e) => {
                m.error(e.to_string());
                None
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = m;
        lifecycle::choose_folder().map(PathBuf::from)
    }
}
fn open_file(p: &Path, m: &mut Messages) {
    #[cfg(windows)]
    let result = {
        use windows::{
            core::{HSTRING, PCWSTR},
            Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOW},
        };
        unsafe {
            ShellExecuteW(
                None,
                PCWSTR::null(),
                &HSTRING::from(p.as_os_str()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOW,
            )
            .0 as usize
                > 32
        }
    };
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(p).spawn().is_ok();
    if !result {
        m.error("请检查文件路径和默认打开程序");
    }
}
fn git_status(v: &Vault) -> Value {
    let mut g = git_sync::availability();
    g["last"] = json!(trellis_local::storage::read_text(&v.data.join("last-sync.txt"), 128).ok());
    if g["git"] == true {
        match Sync::new(v).remote() {
            Ok(url) => g["url"] = json!(url),
            Err(e) => g["error"] = json!(e.to_string()),
        }
    }
    g
}

#[cfg(test)]
pub(crate) fn verify_demo(app: Arc<App>) -> Result<()> {
    let mut work = Work::new(app)?;
    let ctx = egui::Context::default();
    theme(&ctx);
    let mut m = Messages::default();
    let end = Instant::now() + Duration::from_secs(25);
    while work.job.is_some() {
        ensure!(Instant::now() < end, "示例数据加载超时");
        std::thread::sleep(Duration::from_millis(40));
        work.poll(&ctx, &mut m);
    }
    ensure!(work.problem.is_empty(), "{}", work.problem);
    ensure!(
        work.lib.devices.len() == 2 && work.lib.cards.len() >= 3,
        "示例资料不完整"
    );
    let items = &work.inventory.items;
    ensure!(
        items.iter().any(|(_, p)| p.owner.is_some())
            && items.iter().any(|(_, p)| p.owner.is_none()),
        "归属样本不完整"
    );
    for dark in [false, true] {
        ctx.set_theme(if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        for (mut page, tab) in [
            (Page::History, 0),
            (Page::Knowledge, 0),
            (Page::Knowledge, 1),
            (Page::Knowledge, 2),
            (Page::Cleanup, 0),
            (Page::Settings, 0),
        ] {
            work.knowledge.tab = tab;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(880., 560.),
                    )),
                    ..Default::default()
                },
                |ui| work.ui(ui, &mut page, &mut m, &mut None),
            );
            // This headless run has no renderer to consume font atlas updates.
            output.textures_delta.clear();
            ensure!(!output.shapes.is_empty(), "空白页面");
        }
    }
    Ok(())
}
