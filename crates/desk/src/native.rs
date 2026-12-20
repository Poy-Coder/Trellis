//! Native desktop. All commands use the same Rust dispatcher and Hub
//! authentication as the desktop. No localhost UI server, HTML or JS.
#[allow(dead_code)]
#[cfg_attr(windows, path = "desktop_lifecycle.rs")]
#[cfg_attr(target_os = "macos", path = "desktop_lifecycle_macos.rs")]
mod lifecycle;
#[cfg(target_os = "macos")]
pub use lifecycle::error;
#[cfg(target_os = "macos")]
static DIALOG: std::sync::OnceLock<(mpsc::Sender<lifecycle::Action>, egui::Context)> =
    std::sync::OnceLock::new();
#[cfg(target_os = "macos")]
pub(crate) fn wake_dialog(message: &str, question: bool) -> bool {
    let Some((proxy, ctx)) = DIALOG.get() else {
        return false;
    };
    let (tx, rx) = mpsc::channel();
    if proxy
        .send(lifecycle::Action::Wake(message.into(), question, tx))
        .is_err()
    {
        return false;
    }
    ctx.request_repaint();
    rx.recv().unwrap_or(false)
}
use crate::{
    follow::{self, items, stamp, text, Report, Watch},
    App,
};
use anyhow::{Context, Result};
use eframe::egui::{self, Color32, RichText, Ui};
pub use lifecycle::claim;
#[path = "native_discovery.rs"]
mod lookup;
#[cfg(test)]
#[path = "native_tests.rs"]
pub(crate) mod tests;
#[path = "native_work.rs"]
mod work;
pub(crate) use lookup::search_scope;
use serde_json::{json, Value};
#[cfg(windows)]
use std::sync::atomic::{AtomicIsize, Ordering};
use std::{
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
#[cfg(windows)]
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR},
    },
};
#[cfg(windows)]
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[cfg(windows)]
static OWNER: AtomicIsize = AtomicIsize::new(0);
#[cfg(windows)]
pub(crate) fn owner() -> Option<HWND> {
    let h = OWNER.load(Ordering::Acquire);
    (h != 0).then_some(HWND(h as _))
}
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
        .with_inner_size([1180., 790.])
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
            #[cfg(windows)]
            if let RawWindowHandle::Win32(raw) = cc.window_handle()?.as_raw() {
                OWNER.store(raw.hwnd.get(), Ordering::Release);
            }
            let ctx = cc.egui_ctx.clone();
            let (proxy, events) = mpsc::channel();
            #[cfg(windows)]
            let tray = if demo {
                None
            } else {
                lifecycle::Tray::attach(cc, &lifecycle::Sink(proxy, ctx.clone()), demo)
            };
            #[cfg(target_os = "macos")]
            {
                let _ = DIALOG.set((proxy, ctx.clone()));
                lifecycle::install_menus()?;
            }
            theme(&ctx);
            let (send, requests) = mpsc::channel::<Action>();
            let (replies, receive) = mpsc::channel();
            std::thread::Builder::new()
                .name("native-desk".into())
                .spawn(move || {
                    for (op, p) in requests {
                        let result = perform(&app, op, p).map_err(|e| format!("{e:#}"));
                        if replies.send((op, result)).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    }
                })?;
            let mut desk = Desk {
                events,
                #[cfg(windows)]
                tray,
                #[cfg(windows)]
                exit: false,
                #[cfg(windows)]
                upgrade: trellis_diagnostics::UpgradeExit::listen(),
                instance,
                send,
                receive,
                screen: Screen::default(),
                busy: false,
                refresh: Instant::now(),
            };
            desk.request(("state", json!({})));
            Ok(Box::new(desk))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
fn theme(ctx: &egui::Context) {
    ctx.set_visuals(egui::Visuals::light());
    ctx.global_style_mut(|style| {
        for role in [egui::TextStyle::Body, egui::TextStyle::Button] {
            if let Some(font) = style.text_styles.get_mut(&role) {
                font.size = 14.;
            }
        }
        style.visuals.selection.bg_fill = Color32::from_rgb(207, 235, 229);
        style.visuals.hyperlink_color = GREEN;
        style.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(239, 244, 245);
    });
    let mut fonts = egui::FontDefinitions::default();
    #[cfg(windows)]
    let root = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| r"C:\Windows".into())
        .join("Fonts");
    #[cfg(target_os = "macos")]
    let root = std::path::Path::new("/System/Library/Fonts");
    if let Some(bytes) = [
        "msyh.ttc",
        "simhei.ttf",
        "simsun.ttc",
        "PingFang.ttc",
        "STHeiti Light.ttc",
        "Supplemental/Songti.ttc",
    ]
    .iter()
    .find_map(|name| std::fs::read(root.join(name)).ok())
    {
        fonts
            .font_data
            .insert("中文".into(), Arc::new(egui::FontData::from_owned(bytes)));
        for family in fonts.families.values_mut() {
            family.insert(0, "中文".into())
        }
        ctx.set_fonts(fonts);
    }
}
type Action = (&'static str, Value);
#[derive(Default)]
struct Snapshot {
    data: Value,
    report: Report,
}
enum Reply {
    Data(Value, Value),
    Snapshot(Arc<Snapshot>),
    Message(String),
    Copy(String, String),
    Ticket(String, String),
}
fn normalize_due(p: &mut Value) -> Result<()> {
    let previous = p.as_object_mut().and_then(|v| v.remove("original_due"));
    let Some(raw) = p["due"].as_str() else {
        return Ok(());
    };
    if previous.as_ref().and_then(Value::as_str) == Some(raw) {
        return Ok(());
    }
    let date = raw.trim().replace('/', "-");
    if date.is_empty() {
        p["due"] = json!("");
        return Ok(());
    }
    let parsed = chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d")
        .context("请填写有效的截止日期，例如 2028-02-29")?;
    p["due"] = json!(parsed.to_string());
    Ok(())
}
fn perform(app: &App, op: &str, mut p: Value) -> Result<Reply> {
    if op == "work-methods" {
        p["list_models"] = json!(true);
    }
    if matches!(op, "new-task" | "edit-task") {
        normalize_due(&mut p)?;
    }
    if op == "work-methods" && p["action"] == "review" {
        let raw = p["excerpt_lines"].take();
        p["excerpts"] = json!(text(&raw)
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>());
    }
    let dispatch = matches!(
        op,
        "work-dispatch" | "artifact-dispatch" | "capability-dispatch" | "capability-restore"
    );
    if (dispatch || op == "capability-resolve") && p["request_id"].is_null() {
        p["request_id"] = json!(uuid::Uuid::new_v4().simple().to_string());
        p["expires"] = json!(chrono::Utc::now().timestamp() + 900);
    }
    if op == "handoff-copy" {
        return Ok(Reply::Copy(
            text(&p["text"]).to_owned(),
            "已请求复制交接草稿，请确认后发送".into(),
        ));
    }
    let result = match app.command(op, p.clone()) {
        Ok(v) => v,
        Err(err) if dispatch => {
            // Look up the exact request after an uncertain response. Never submit twice.
            let original = app.command("order-lookup", json!({"request_id":p["request_id"]}))?;
            if original["missing"] == true {
                return Err(err);
            }
            return Ok(Reply::Message("已查到原工单，请在工单页核对".into()));
        }
        Err(err) => return Err(err),
    };
    if work::query(op, &p) {
        if op == "manager-profile-save" {
            p = Value::Null;
        }
        return Ok(Reply::Data(p, result));
    }
    Ok(match op {
        "state" => {
            let report = follow::analyze(&result, chrono::Utc::now().timestamp_millis());
            Reply::Snapshot(Arc::new(Snapshot {
                data: result,
                report,
            }))
        }
        _ if dispatch && app.demo => Reply::Message("演示工单已保存".into()),
        _ if dispatch
            && (result["order"]["status"] != "todo"
                || result["existing"] == true
                || result["replayed"] == true) =>
        {
            Reply::Message("已找到原工单，未重复派发".into())
        }
        _ if dispatch => Reply::Ticket(
            result["prompt"]
                .as_str()
                .context("工单缺少交接内容")?
                .into(),
            result["order"]["id"]
                .as_str()
                .context("工单缺少编号")?
                .into(),
        ),
        "capability-copy" => Reply::Copy(
            result["prompt"].as_str().context("暂无交接内容")?.into(),
            "已请求复制工单".into(),
        ),
        "navigate" if result["mode"] == "copy-resume" => Reply::Copy(
            result["command"].as_str().context("缺少恢复命令")?.into(),
            "已复制恢复命令，请在原项目目录运行".into(),
        ),
        "capability-open" | "navigate" => Reply::Message(
            result["message"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(match text(&result["mode"]) {
                    "draft" => "已打开草稿，发送前请确认",
                    "activated" => "已请求打开原端",
                    _ => "请在原端确认交接",
                })
                .to_owned(),
        ),
        "agent-register" => Reply::Message("已注册。请在该 Agent 下复制私密配置。".into()),
        "agent-setup" => setup_reply(result)?,
        "source-remove" => Reply::Message("已移除映射，原文件已保留".into()),
        _ => Reply::Message(result["message"].as_str().unwrap_or("已保存").into()),
    })
}
// Never store a connection credential in the screen model or the notice.
fn setup_reply(mut result: Value) -> Result<Reply> {
    if result["requires_rotation"] == true {
        return Ok(Reply::Message(
            "已有配置。若旧配置遗失，可选择重新生成。".into(),
        ));
    }
    if result["removed"] == true {
        return Ok(Reply::Message("已删除未使用的自定义注册".into()));
    }
    if result["revoked"] == true {
        return Ok(Reply::Message(
            "已撤销接入和待交接授权，工作记录已保留".into(),
        ));
    }
    if let Value::String(snippet) = result["snippet"].take() {
        if !snippet.is_empty() {
            return Ok(Reply::Copy(
                snippet,
                "配置已生效，已请求复制到剪贴板。请妥善保管。".into(),
            ));
        }
    }
    anyhow::bail!("未收到有效的接入配置")
}
struct Desk {
    events: mpsc::Receiver<lifecycle::Action>,
    #[cfg(windows)]
    tray: Option<lifecycle::Tray>,
    #[cfg(windows)]
    exit: bool,
    #[cfg(windows)]
    upgrade: trellis_diagnostics::UpgradeExit,
    instance: lifecycle::Instance,
    send: mpsc::Sender<Action>,
    receive: mpsc::Receiver<(&'static str, Result<Reply, String>)>,
    screen: Screen,
    busy: bool,
    refresh: Instant,
}
#[cfg(windows)]
impl Drop for Desk {
    fn drop(&mut self) {
        OWNER.store(0, Ordering::Release)
    }
}
impl Desk {
    fn request(&mut self, action: Action) {
        self.busy = self.send.send(action).is_ok();
        if !self.busy {
            self.screen.notice = "后台已退出，请重新启动".into()
        }
    }
}
impl eframe::App for Desk {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        use egui::ViewportCommand as View;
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
                tray.explain_once();
            }
        }
        #[cfg(target_os = "macos")]
        while let Ok(event) = self.events.try_recv() {
            if let Event::Wake(message, question, reply) = event {
                let _ = reply.send(lifecycle::wake_dialog(&message, question));
            }
        }
        if show {
            #[cfg(target_os = "macos")]
            lifecycle::unhide();
            ctx.send_viewport_cmd(View::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        while let Ok((op, result)) = self.receive.try_recv() {
            self.busy = false;
            self.refresh = Instant::now() + Duration::from_secs(20);
            match result {
                Ok(Reply::Data(p, v)) => {
                    self.screen.display(op, p, v);
                    if op == "work-methods" && self.screen.missing_method_tasks() {
                        self.request(("state", json!({})));
                    }
                }
                Ok(Reply::Snapshot(snapshot)) => {
                    self.screen.snapshot = snapshot;
                    self.screen.problem.clear();
                    if self.screen.page == 13 {
                        self.request(lookup::refresh());
                    }
                }
                Ok(Reply::Ticket(prompt, id)) => {
                    self.screen.tools.form = None;
                    ctx.copy_text(prompt);
                    self.screen.notice = "已保存工单，正在打开原端。请确认交接内容后发送。".into();
                    self.request(("capability-open", json!({"id":id})));
                }
                Ok(Reply::Copy(prompt, msg)) => {
                    ctx.copy_text(prompt);
                    self.screen.tools.form = None;
                    self.screen.notice = msg
                }
                Ok(Reply::Message(msg)) => {
                    self.screen.notice = msg;
                    self.screen.tools.form = None;
                    if op == "mcp-access" {
                        self.screen.tools.current_task.clear();
                        self.screen.tools.results.remove(op);
                    }
                    if op == "artifact-keep" {
                        self.screen.tools.results.remove("artifacts");
                        self.screen.tools.files.clear();
                    }
                    if op == "manager-cancel" {
                        self.screen.tools.results.remove("manager-ask");
                    }
                    if op == "source-save" {
                        self.screen.tools.results.remove("source-preview");
                    }
                    if op == "agent-register" {
                        self.screen.agent_name.clear();
                        self.screen.query.clear();
                    }
                    self.request(("state", json!({})));
                }
                Err(e) if op == "state" => self.screen.problem = e,
                Err(e) => self.screen.failed(op, e),
            }
        }
        if !self.busy && Instant::now() >= self.refresh {
            self.request(self.screen.refresh(false))
        }
        ctx.request_repaint_after(Duration::from_millis(650));
    }
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        if let Some(a) = self.screen.draw(ui, self.busy) {
            self.request(a)
        }
    }
}
const INK: Color32 = Color32::from_rgb(24, 48, 63);
const GREEN: Color32 = Color32::from_rgb(13, 111, 100);
const MUTED: Color32 = Color32::from_rgb(89, 109, 125);
const AMBER: Color32 = Color32::from_rgb(170, 77, 20);
fn label(s: &str) -> &str {
    match s {
        "todo" => "待办",
        "active" | "doing" => "执行中",
        "review" => "待验收",
        "done" => "已完成",
        "hidden" => "已隐藏",
        "paused" => "已暂存",
        "blocked" => "阻塞",
        "waiting" => "等待输入",
        "idle" => "空闲",
        "failed" => "失败",
        "cancelled" => "已取消",
        "unknown" => "状态未知",
        "unsure" => "待确认",
        "backup" => "备份与恢复",
        "real" => "真实任务验证范围",
        "format" => "原有格式",
        "private" => "公开范围",
        "release" => "版本发布",
        "upgrade" => "本机升级",
        "review-records" => "复核工作记录",
        "default" => "界面默认行为",
        _ => s,
    }
}
fn time(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .filter(|_| at > 0)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}
fn choose_folder() -> Result<Option<std::path::PathBuf>> {
    #[cfg(target_os = "macos")]
    return Ok(lifecycle::choose_folder().map(Into::into));
    #[cfg(windows)]
    return trellis_windows_shell::pick(owner(), "选择本地记录目录", true);
}

fn client_name<'a>(hub: &'a Value, id: &'a str) -> &'a str {
    items(&hub["agents"])
        .iter()
        .find(|a| a["id"] == id)
        .and_then(|a| a["name"].as_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(id)
}
fn title(ui: &mut Ui, s: &str) {
    ui.label(RichText::new(s).size(17.).strong().color(INK));
}
fn meta(ui: &mut Ui, parts: &[&str]) {
    let line = parts
        .iter()
        .copied()
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join("    ·    ");
    if !line.is_empty() {
        ui.label(RichText::new(line).color(MUTED).size(13.));
    }
}
fn card(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(Color32::WHITE)
        .corner_radius(10)
        .inner_margin(15)
        .stroke(egui::Stroke::new(1., Color32::from_rgb(222, 230, 233)))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 7.;
            content(ui)
        });
    ui.add_space(5.);
}
fn action(ui: &mut Ui, name: &str) -> bool {
    ui.add(
        egui::Button::new(RichText::new(name).color(Color32::WHITE))
            .fill(GREEN)
            .corner_radius(6)
            .min_size(egui::vec2(72., 30.)),
    )
    .clicked()
}
fn relation_hints(ui: &mut Ui, d: &Value, q: &str, key: &str) {
    let rows: Vec<_> = items(&d["relations"])
        .iter()
        .filter(|v| {
            v[key].is_object()
                && match_query(
                    q,
                    &[
                        text(&v["current"]),
                        text(&v[key]["text"]),
                        text(&v[key]["name"]),
                    ],
                )
        })
        .collect();
    if rows.is_empty() {
        return;
    }
    ui.collapsing(
        format!(
            "助手找到 {} 条{} · 仅供核对",
            rows.len(),
            if key == "project" {
                "项目归属线索"
            } else {
                "可能的任务补充"
            }
        ),
        |ui| {
            for v in rows {
                let prior = &v[key];
                if let Some(name) = prior["name"].as_str() {
                    ui.strong(format!("可能属于「{name}」"));
                }
                ui.label(text(&v["current"]));
                ui.weak(format!(
                    "{} · {}",
                    time(prior["at"].as_i64().unwrap_or_default()),
                    text(&prior["text"])
                ));
                ui.separator();
            }
        },
    );
}
fn match_query(q: &str, texts: &[&str]) -> bool {
    q.is_empty() || texts.iter().any(|v| v.to_lowercase().contains(q))
}

#[derive(Default)]
struct Screen {
    snapshot: Arc<Snapshot>,
    page: usize,
    query: String,
    show_children: bool,
    notice: String,
    problem: String,
    tools: work::Tools,
    agent_name: String,
    confirm: Option<(String, Action)>,
    limit: usize,
}
const PAGES: [&str; 14] = [
    "主动跟进",
    "工作任务",
    "会话记录",
    "派单记录",
    "记忆与规则",
    "接入来源",
    "项目与收件箱",
    "交付物",
    "工作方法",
    "能力管理",
    "文件映射",
    "管理助手",
    "历史复盘",
    "查询足迹",
];
impl Screen {
    fn visit(&mut self, page: usize, send: &mut Option<Action>) {
        self.page = page;
        self.query.clear();
        self.limit = 0;
        match page {
            8 => *send = Some(self.refresh(false)),
            13 => *send = Some(lookup::refresh()),
            _ => (),
        }
    }
    fn refresh(&self, rescan: bool) -> Action {
        if self.page == 8 {
            ("work-methods", json!({"action":"view"}))
        } else {
            ("state", json!({"rescan":rescan}))
        }
    }
    fn draw(&mut self, ui: &mut Ui, busy: bool) -> Option<Action> {
        let snapshot = self.snapshot.clone();
        let d = &snapshot.data;
        let h = &d["hub"];
        let sessions = items(&d["sessions"]);
        let tasks = items(&h["tasks"]);
        let mut send = None;
        ui.style_mut().visuals.override_text_color = Some(INK);
        ui.spacing_mut().item_spacing = egui::vec2(10., 9.);
        ui.spacing_mut().button_padding = egui::vec2(10., 6.);
        egui::Panel::left("sidebar")
            .exact_size(190.)
            .resizable(false)
            .frame(egui::Frame::new().fill(INK).inner_margin(18))
            .show(ui, |ui| {
                ui.add_space(13.);
                ui.label(
                    RichText::new("Trellis")
                        .size(29.)
                        .strong()
                        .color(Color32::WHITE),
                );
                ui.colored_label(
                    Color32::from_rgb(137, 217, 195),
                    if h["server"]["demo"] == true {
                        "演示工作区"
                    } else {
                        "本机工作区"
                    },
                );
                ui.add_space(16.);
                egui::ScrollArea::vertical()
                    .id_salt("navigation")
                    .max_height((ui.available_height() - 64.).max(100.))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.;
                        for (i, page) in PAGES.iter().enumerate() {
                            if matches!(i, 5 | 10) {
                                ui.add_space(7.);
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(*page).size(16.).color(Color32::WHITE),
                                    )
                                    .min_size(egui::vec2(152., 35.))
                                    .corner_radius(7)
                                    .fill(if i == self.page { GREEN } else { INK }),
                                )
                                .clicked()
                            {
                                self.visit(i, &mut send);
                            }
                        }
                    });
                ui.add_space(10.);
                ui.colored_label(
                    Color32::LIGHT_GRAY,
                    format!("{} 个会话   ·   {} 个任务", sessions.len(), tasks.len()),
                );
            });
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(244, 247, 248))
                    .inner_margin(24),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(PAGES[self.page]).size(24.).strong());
                    if busy {
                        ui.spinner();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(!busy, egui::Button::new("刷新")).clicked() {
                            send = Some(self.refresh(true))
                        }
                        if self.page > 0
                            && ui
                                .add(
                                    egui::TextEdit::singleline(&mut self.query)
                                        .desired_width(240.)
                                        .hint_text("搜索当前页"),
                                )
                                .changed()
                        {
                            self.limit = 0
                        }
                        if self.page == 1 && action(ui, "新建任务") {
                            self.create(h, Value::Null)
                        }
                    });
                });
                if !self.problem.is_empty() {
                    ui.colored_label(AMBER, &self.problem);
                }
                if !self.notice.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button("关闭提示").clicked() {
                            self.notice.clear()
                        }
                        ui.colored_label(GREEN, &self.notice);
                    });
                }
                ui.add_space(5.);
                self.toolbar(ui, d, &mut send);
                let q = self.query.trim().to_lowercase();
                let mut count = 0usize;
                let limit = self.limit.max(40);
                egui::ScrollArea::vertical()
                    .id_salt((self.page, &q))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut fits = || {
                            count += 1;
                            count <= limit
                        };
                        match self.page {
                            0 => self.pulse(ui, &snapshot, &mut send),
                            1 => self.tasks(ui, d, &q, &mut fits, &mut send),
                            2 => self.sessions(ui, &snapshot, &q, &mut fits, &mut send),
                            3 => self.orders(ui, d, &q, &mut fits, &mut send),
                            4 => self.docs(ui, d, &q, &mut fits, &mut send),
                            5 => self.sources(ui, d, &q, &mut fits, &mut send),
                            _ => self.more(ui, d, &q, &mut send),
                        }
                        if (1..=5).contains(&self.page) && count == 0 && !busy {
                            ui.label("暂无匹配记录");
                        }
                        if count > limit
                            && ui
                                .button(format!("继续查看剩余 {} 条", count - limit))
                                .clicked()
                        {
                            self.limit = limit + 40;
                        }
                    });
            });
        if let Some((caption, a)) = self.confirm.clone() {
            send = None;
            egui::Modal::new(egui::Id::unique("confirm")).show(ui.ctx(), |ui| {
                let sharing = a.0 == "work-methods" && a.1["action"] == "share";
                ui.set_width(if sharing { 530. } else { 380. });
                ui.heading("确认操作");
                ui.label(caption);
                let ready = !sharing || self.share_review(ui, &a.1, h, busy, &mut send);
                ui.horizontal(|ui| {
                    if ui.button("取消").clicked() {
                        self.confirm = None;
                    }
                    if ready && !busy && action(ui, "确认") {
                        send = Some(a);
                        self.confirm = None;
                    }
                });
            });
        } else if let Some(form) = self.tools.form.as_mut() {
            let (cancel, a) = form.draw(ui, busy, d);
            send = a;
            if cancel {
                self.tools.form = None;
            }
        } else if let Some((op, data)) = &self.tools.history {
            send = None;
            let mut close = false;
            egui::Modal::new(egui::Id::unique("details")).show(ui.ctx(), |ui| {
                ui.set_width(625.);
                ui.heading(match *op {
                    "history" => "历史快照",
                    "handoff-context" => "请求与上下文",
                    "review-evidence" => "复盘依据",
                    "artifact-diff" => "版本差异",
                    _ => "交付物核对",
                });
                egui::ScrollArea::vertical()
                    .max_height(ui.ctx().content_rect().height() * 0.65)
                    .show(ui, |ui| work::describe(ui, data));
                close = ui.button("关闭").clicked();
            });
            if close {
                self.tools.history = None
            }
        }
        send.filter(|_| !busy)
    }
    fn sessions(
        &mut self,
        ui: &mut Ui,
        snapshot: &Snapshot,
        q: &str,
        fits: &mut impl FnMut() -> bool,
        send: &mut Option<Action>,
    ) {
        let d = &snapshot.data;
        let h = &d["hub"];
        let sessions = items(&d["sessions"]);
        let list = &snapshot.report.sessions;
        let children = list.iter().filter(|r| r.background).count();
        let fold = q.is_empty() && children > 0 && children < list.len();
        if fold
            && ui
                .link(format!(
                    "{}子会话 {children}",
                    if self.show_children {
                        "收起"
                    } else {
                        "展开"
                    }
                ))
                .clicked()
        {
            self.show_children = !self.show_children;
            self.limit = 0;
        }
        for row in list {
            if fold && !self.show_children && row.background {
                continue;
            }
            let s = &sessions[row.index];
            let agent = text(&s["agent"]);
            if !match_query(
                q,
                &[
                    agent,
                    client_name(h, agent),
                    text(&s["workspace"]),
                    text(&s["title"]),
                ],
            ) || !fits()
            {
                continue;
            }
            card(ui, |ui| {
                let status = text(&s["state"]);
                let space = crate::delegation::workspace_label(text(&s["workspace"]));
                meta(
                    ui,
                    &[
                        client_name(h, agent),
                        if status == "unknown" {
                            ""
                        } else {
                            label(status)
                        },
                        &time(stamp(&s["updated_at"])),
                        &space,
                    ],
                );
                title(ui, text(&s["title"]));
                ui.horizontal_wrapped(|ui| {
                    if h["server"]["demo"] != true && ui.button("打开原端").clicked() {
                        *send = Some(("navigate", json!({"agent":agent,"session":s["id"]})))
                    }
                    if ui.button("请求与上下文").clicked() {
                        *send = Some(("handoff-context", json!({"agent":agent,"session":s["id"]})))
                    }
                    let pin = row.pinned;
                    if ui.button(if pin { "取消关注" } else { "关注" }).clicked() {
                        *send = Some(("pin", json!({"agent":agent,"session":s["id"],"value":!pin})))
                    }
                    ui.menu_button("更多", |ui| {
                        if ui.button("关联新任务").clicked() {
                            self.create(h, json!({"agent":agent,"session":s["id"]}));
                            ui.close();
                        }
                        self.session_actions(ui, d, s, send);
                        if send.is_some() || self.tools.form.is_some() {
                            ui.close();
                        }
                    });
                });
                for &index in &row.candidates {
                    let t = &d["extracted"][index];
                    ui.horizontal_wrapped(|ui| {
                        self.dispatch(ui, t, agent, h);
                        ui.label(text(&t["title"]));
                    });
                }
            });
        }
    }
    fn orders(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        q: &str,
        fits: &mut impl FnMut() -> bool,
        send: &mut Option<Action>,
    ) {
        let h = &d["hub"];
        for o in items(&h["work_orders"])
            .iter()
            .chain(items(&h["capability_orders"]))
        {
            let name = text(&o["target"]["name"]);
            let agent = text(&o["target"]["agent"]);
            let status = text(&o["status"]);
            if !match_query(q, &[name, agent, text(&o["summary"]), label(status)]) || !fits() {
                continue;
            }
            card(ui, |ui| {
                ui.colored_label(
                    GREEN,
                    format!(
                        "{}    {}    {}",
                        agent,
                        label(status),
                        time(stamp(&o["updated_at"]))
                    ),
                );
                ui.strong(name);
                if let Some(body) = o["summary"].as_str() {
                    ui.label(body);
                }
                self.order_buttons(ui, o, send);
            });
        }
    }
    fn docs(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        q: &str,
        fits: &mut impl FnMut() -> bool,
        send: &mut Option<Action>,
    ) {
        let h = &d["hub"];
        if d["checks_partial"] == true {
            ui.label("本轮已到检查上限，部分内容未核对。");
        }
        for doc in items(&d["local"]["notes"])
            .iter()
            .chain(items(&d["rule_docs"]))
            .chain(items(&d["feed_docs"]))
            .chain(items(&h["memory_docs"]))
        {
            let title = text(&doc["title"]);
            let body = text(&doc["content"]);
            if !match_query(q, &[title, body, text(&doc["source_id"])]) || !fits() {
                continue;
            }
            card(ui, |ui| {
                ui.colored_label(
                    MUTED,
                    format!(
                        "{}    {}",
                        text(&doc["source_id"]),
                        time(stamp(&doc["captured_at"]))
                    ),
                );
                ui.push_id((text(&doc["id"]), text(&doc["source_id"]), title), |ui| {
                    if doc["layer"] == "全局指令" {
                        ui.strong(format!("规则文件 · {}", text(&doc["rel_path"])));
                    }
                    for alert in items(&doc["flags"]) {
                        ui.label(format!(
                            "第 {} 行 · {}",
                            alert["line"],
                            text(&alert["reason"])
                        ));
                    }
                    ui.collapsing(title, |ui| {
                        ui.label(body);
                        self.document_actions(ui, d, doc, send);
                        if ui.button("复制正文").clicked() {
                            ui.ctx().copy_text(body.into())
                        }
                    });
                });
            });
        }
    }
    fn sources(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        q: &str,
        fits: &mut impl FnMut() -> bool,
        send: &mut Option<Action>,
    ) {
        let h = &d["hub"];
        let setup = h["server"]["demo"] == false;
        ui.horizontal_wrapped(|ui| {
            if setup {
                ui.menu_button("接入自定义 Agent", |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.agent_name)
                            .hint_text("Agent 名称")
                            .char_limit(64),
                    );
                    if !self.agent_name.trim().is_empty() && action(ui, "注册") {
                        *send = Some(("agent-register", json!({"name":self.agent_name.trim()})));
                        ui.close();
                    }
                });
            }
            if ui.link("查询足迹与检索范围").clicked() {
                self.open_audit(send);
            }
        });
        let accounts = items(&h["agents"]).iter().map(|a| (a, true));
        let feeds = items(&d["feeds"]).iter().map(|a| (a, false));
        for (a, registered) in accounts.chain(feeds) {
            let id = text(&a["id"]);
            let name = text(&a["name"]);
            if a["kind"] == "mapped" || !match_query(q, &[name, id]) || !fits() {
                continue;
            }
            let count = d["client_roots"]["counts"][id].as_u64().unwrap_or_default();
            let location = &d["client_roots"]["folders"][id];
            let local = setup && location.is_object();
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(145., 27.),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_width(145.);
                            title(ui, name);
                        },
                    );
                    ui.colored_label(
                        if count > 0 { GREEN } else { MUTED },
                        format!("{count} 个会话"),
                    );
                    if local {
                        if ui.button("选择本地目录").clicked() {
                            match choose_folder() {
                                Ok(Some(path)) => {
                                    *send = Some(("client-root", json!({"id":id,"path":path})))
                                }
                                Err(e) => self.notice = e.to_string(),
                                Ok(None) => (),
                            }
                        }
                        if location["custom"] == true && ui.button("恢复自动识别").clicked() {
                            *send = Some(("client-root", json!({"id":id,"reset":true})));
                        }
                    }
                    if setup && registered && trellis_local::supports_mcp(id) {
                        ui.menu_button("MCP", |ui| {
                            ui.weak(id);
                            for (op, caption, detail) in [
                                (
                                    "issue",
                                    "复制配置",
                                    "生成私密接入配置并复制到剪贴板，请勿分享",
                                ),
                                ("rotate", "重新生成", "原配置立即失效，新配置将复制到剪贴板"),
                                ("revoke", "撤销接入", "撤销凭据和待交接授权，保留历史工作"),
                                (
                                    "remove_registration",
                                    "删除注册",
                                    "仅删除未使用的自定义注册和相关凭据",
                                ),
                            ] {
                                if op == "remove_registration" && !trellis_local::custom_mcp(id) {
                                    continue;
                                }
                                if ui.button(caption).clicked() {
                                    self.confirm = Some((
                                        format!("{name} · {detail}"),
                                        ("agent-setup", json!({"id":id,"action":op})),
                                    ));
                                    ui.close();
                                }
                            }
                        });
                    }
                    if local && !items(&d["errors"]).iter().any(|e| e["id"] == id) {
                        if let Some(missing) = location["missing"].as_bool() {
                            ui.weak(if missing {
                                "未找到本地记录目录"
                            } else {
                                "暂无可显示的会话"
                            });
                        }
                    }
                });
                if local && location["custom"] == true {
                    ui.weak(text(&location["path"]));
                }
                if local {
                    for e in items(&d["errors"]).iter().filter(|e| e["id"] == id) {
                        ui.colored_label(AMBER, text(&e["error"]));
                    }
                }
            });
        }
        for m in items(&d["mappings"]) {
            let name = text(&m["profile"]["name"]);
            if !match_query(q, &[name, text(&m["agent"])]) || !fits() {
                continue;
            }
            card(ui, |ui| {
                ui.strong(name);
                if let Some(e) = m["error"].as_str() {
                    ui.colored_label(AMBER, e);
                } else {
                    ui.label(format!("已读取 {} 条记录", m["count"]));
                }
                if ui.button("移除映射").clicked() {
                    self.confirm = Some((
                        format!("移除 {name} 的映射，保留原始文件"),
                        ("source-remove", json!({"id":m["id"]})),
                    ))
                }
            });
        }
        for e in items(&d["errors"]) {
            if setup && d["client_roots"]["folders"][text(&e["id"])].is_object() {
                continue;
            }
            ui.colored_label(AMBER, format!("{}   {}", text(&e["id"]), text(&e["error"])));
        }
    }
    fn dispatch(&mut self, ui: &mut Ui, t: &Value, agent: &str, h: &Value) {
        let Some(id) = t["desk_ref"].as_str() else {
            return;
        };
        if items(&h["work_orders"]).iter().any(|o| {
            o["target"]["entry"] == id && !matches!(text(&o["status"]), "done" | "cancelled")
        }) {
            if ui.button("查看已派工单").clicked() {
                self.page = 3;
                self.query.clear()
            }
        } else if action(ui, "派单核对") {
            self.confirm=Some((format!("派回 {agent} 核对「{}」。只查已有交付和未结项，暂停发布。新工单将复制到剪贴板，唤醒前另行确认。",text(&t["title"])),
                ("work-dispatch",json!({"id":id,"title":t["title"],"at":t.get("updated_at").unwrap_or(&t["day"]),"hold":true,"conflict":t["conflict"]==true,"request_id":uuid::Uuid::new_v4().simple().to_string(),"expires":chrono::Utc::now().timestamp()+900}))));
        }
    }

    fn pulse(&mut self, ui: &mut Ui, snapshot: &Snapshot, send: &mut Option<Action>) {
        let now = chrono::Utc::now().timestamp_millis();
        let sessions = items(&snapshot.data["sessions"]);
        let report = &snapshot.report;
        let pending = items(&snapshot.data["discovery"]["pending"]).len();
        if pending > 0
            && ui
                .button(format!("有 {pending} 个 Agent 申请接手工作 · 查看申请"))
                .clicked()
        {
            self.open_audit(send);
        }
        let focus = self.focus_tasks(ui, &snapshot.data, send);
        let closed: usize = report.groups.iter().map(|g| g.closed).sum();
        let open: usize = report.groups.iter().map(|g| g.open).sum();
        if !report.groups.is_empty() {
            ui.add_space(6.);
            meta(
                ui,
                &[
                    &format!("{} 份清单", report.groups.len()),
                    &format!("{closed} 项已勾选"),
                    &format!("{open} 项未结"),
                ],
            );
        }
        let mut latest = std::collections::HashSet::new();
        let mut alerts = 0;
        for r in report.rounds.iter().rev() {
            let first = latest.insert(r.session);
            if r.muted || now.saturating_sub(r.last) > 86_400_000 {
                continue;
            }
            let s = &sessions[r.session];
            let mut gaps = r.gaps();
            if first {
                match r.watch(text(&s["state"]), stamp(&s["updated_at"]), now) {
                    Some(Watch::Attention) => gaps.push("已超过 15 分钟没有新记录，先核对最后动作"),
                    Some(Watch::Interrupted) => gaps.push("执行中断，先核对已经写入的部分"),
                    _ => (),
                }
            }
            if gaps.is_empty() {
                continue;
            }
            alerts += 1;
            let kind = match r.intent {
                "" => "本轮请求",
                "review" => label("review-records"),
                k => label(k),
            };
            card(ui, |ui| {
                ui.colored_label(
                    AMBER,
                    format!(
                        "{}    {}    {}",
                        kind,
                        time(r.start),
                        crate::delegation::workspace_label(text(&s["workspace"]))
                    ),
                );
                ui.strong(gaps.join(" · "));
                ui.horizontal(|ui|{
                    if ui.button("复制核对要求").clicked(){
                        ui.ctx().copy_text(format!("请只核对本会话 {} 开始的{}。{}。对照后续记录和实际交付，仅提出仍需取舍的事项。不重复执行、不扩大授权、不代为验收。",time(r.start),kind,gaps.join("，")));
                    }
                    if snapshot.data["hub"]["server"]["demo"]!=true && ui.button("打开原端").clicked(){*send=Some(("navigate",json!({"agent":s["agent"],"session":s["id"]})))}
                });
            });
        }
        for g in report.groups.iter().filter(|g| g.open > 0) {
            let s = &sessions[g.session];
            alerts += 1;
            card(ui, |ui| {
                ui.colored_label(
                    if g.blocked > 0 { AMBER } else { GREEN },
                    format!(
                        "{}    {}    {}",
                        text(&s["agent"]),
                        time(g.updated),
                        crate::delegation::workspace_label(text(&s["workspace"]))
                    ),
                );
                ui.strong(format!(
                    "{} 项未结   ·   {} 项阻塞   ·   {} 项已勾选",
                    g.open, g.blocked, g.closed
                ));
                ui.horizontal(|ui|{
                    if ui.button("复制核对要求").clicked(){ui.ctx().copy_text(format!("请对照 {} 更新的清单，只查未结的 {} 项，优先核对 {} 项阻塞。对照交付物和后续记录，仅列剩余差异及依据。不要代为执行或验收。",time(g.updated),g.open,g.blocked))}
                    if ui.button("查看会话").clicked(){self.page=2;self.query=text(&s["agent"]).to_owned()}
                });
            });
        }
        let mut recent = report
            .rounds
            .iter()
            .rev()
            .filter(|r| r.last >= now - 86_400_000 && (r.verified() || !r.carried.is_empty()))
            .take(24)
            .peekable();
        if recent.peek().is_some() {
            ui.add_space(12.);
            ui.heading("近期核验与可复用经验");
        } else if !focus && alerts == 0 && pending == 0 && snapshot.data["hub"].is_object() {
            card(ui, |ui| {
                title(ui, "暂无待跟进事项");
                ui.horizontal(|ui| {
                    if ui.button("查看会话").clicked() {
                        self.visit(2, send)
                    }
                    if ui.button("接入来源").clicked() {
                        self.visit(5, send)
                    }
                    if action(ui, "新建任务") {
                        self.create(&snapshot.data["hub"], Value::Null)
                    }
                });
            });
        }
        for r in recent {
            card(ui, |ui| {
                let topic = if r.intent == "review" {
                    "复核工作记录"
                } else {
                    label(r.intent)
                };
                ui.strong(format!(
                    "{}    {}    {}",
                    time(r.start),
                    topic,
                    if r.verified() {
                        "原端报告已核验"
                    } else {
                        "仍需核实"
                    }
                ));
                if !r.carried.is_empty() {
                    let message = format!(
                        "同目录曾核对{}。本次仅作参考，不扩大授权。",
                        r.carried
                            .iter()
                            .map(|k| label(k))
                            .collect::<Vec<_>>()
                            .join("、")
                    );
                    ui.label(&message);
                    if ui.button("复制核验要求").clicked() {
                        ui.ctx().copy_text(message)
                    }
                }
            });
        }
    }
}
