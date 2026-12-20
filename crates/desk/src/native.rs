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
#[path = "native_visual.rs"]
mod visual;
use visual::*;
#[cfg(test)]
#[path = "native_interactions.rs"]
mod interactions;
#[path = "native_discovery.rs"]
mod lookup;
#[path = "native_shell.rs"]
mod shell;
#[path = "native_sources.rs"]
mod sources;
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
                    self.screen.refreshed = chrono::Local::now().format("%H:%M:%S").to_string();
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
fn label(s: &str) -> &str {
    match s {
        "todo" => "待办",
        "active" => "执行中",
        "doing" => "进行中",
        "review" => "待验收",
        "done" => "已完成",
        "hidden" => "已隐藏",
        "paused" => "已暂存",
        "blocked" => "已阻塞",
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

struct Origin {
    page: usize,
    query: String,
    filter: String,
    limit: usize,
    task: String,
    session: Option<(String, String)>,
}
#[derive(Default)]
struct Screen {
    trail: Vec<Origin>,
    snapshot: Arc<Snapshot>,
    page: usize,
    query: String,
    show_children: bool,
    small_nav: bool,
    fold_nav: Option<bool>,
    list_mode: bool,
    refreshed: String,
    task_focus: String,
    session_focus: Option<(String, String)>,
    source_filter: String,
    home_tab: usize,
    show_queue: bool,
    show_alerts: bool,
    choice: usize,
    notice: String,
    problem: String,
    tools: work::Tools,
    agent_name: String,
    confirm: Option<(String, Action)>,
    limit: usize,
}
const PAGES: [&str; 14] = [
    "工作总览",
    "任务看板",
    "全部会话",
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
    fn open_task(&mut self, id: &str, send: &mut Option<Action>) {
        self.enter_detail(1, send);
        self.task_focus = id.into();
    }
    fn open_session(&mut self, agent: &str, id: &str, send: &mut Option<Action>) {
        self.enter_detail(2, send);
        self.session_focus = Some((agent.into(), id.into()));
    }
    fn enter_detail(&mut self, page: usize, send: &mut Option<Action>) {
        let mut trail = std::mem::take(&mut self.trail);
        if trail.len() >= 8 {
            trail.remove(0);
        }
        trail.push(Origin {
            page: self.page,
            query: self.query.clone(),
            filter: self.source_filter.clone(),
            limit: self.limit,
            task: std::mem::take(&mut self.task_focus),
            session: self.session_focus.take(),
        });
        if self.page != page {
            self.visit(page, send);
        }
        self.trail = trail;
    }
    fn leave_detail(&mut self, ui: &mut Ui) -> bool {
        let caption = match self.trail.last() {
            Some(origin) if origin.page == 0 && !origin.query.is_empty() => "返回搜索结果",
            Some(origin) if origin.page == 0 => "返回工作总览",
            Some(origin) if origin.session.is_some() => "返回会话详情",
            Some(origin) if !origin.task.is_empty() => "返回任务详情",
            _ if self.page == 2 => "返回会话列表",
            _ if self.list_mode => "返回任务列表",
            _ => "返回任务看板",
        };
        if !back(ui, caption) {
            return false;
        }
        if let Some(origin) = self.trail.pop() {
            self.page = origin.page;
            self.query = origin.query;
            self.source_filter = origin.filter;
            self.limit = origin.limit;
            self.task_focus = origin.task;
            self.session_focus = origin.session;
        } else {
            self.clear_details();
        }
        true
    }
    fn clear_details(&mut self) {
        self.trail.clear();
        self.task_focus.clear();
        self.session_focus = None;
    }
    fn visit(&mut self, page: usize, send: &mut Option<Action>) {
        self.page = page;
        self.source_filter.clear();
        self.clear_details();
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
        let mut send = None;
        self.shell(ui, d, busy, &mut send);
        let margin = if ui.available_width() < 860. {
            18
        } else if ui.available_width() < 1120. {
            28
        } else {
            36
        };
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG).inner_margin(egui::Margin {
                left: margin,
                right: margin,
                top: 28,
                bottom: 0,
            }))
            .show(ui, |ui| {
                self.heading(ui);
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
                self.toolbar(ui, d, &mut send);
                let q = self.query.trim().to_lowercase();
                let mut count = 0usize;
                let mut task_count = 0usize;
                let limit = self.limit.max(40);
                egui::ScrollArea::vertical()
                    .id_salt((
                        self.page,
                        &q,
                        &self.source_filter,
                        &self.task_focus,
                        &self.session_focus,
                        &self.tools.project,
                        &self.tools.status,
                        &self.tools.origin,
                        &self.tools.task_agent,
                        self.list_mode,
                    ))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut fits = || {
                            count += 1;
                            count <= limit
                        };
                        match self.page {
                            0 if !q.is_empty() => {
                                self.tasks(
                                    ui,
                                    d,
                                    &q,
                                    &mut || {
                                        task_count += 1;
                                        task_count <= limit
                                    },
                                    &mut send,
                                );
                                self.sessions(ui, &snapshot, &q, &mut fits, &mut send);
                            }
                            0 => self.pulse(ui, &snapshot, &mut send),
                            1 => self.tasks(ui, d, &q, &mut fits, &mut send),
                            2 => self.sessions(ui, &snapshot, &q, &mut fits, &mut send),
                            3 => self.orders(ui, d, &q, &mut fits, &mut send),
                            4 => self.docs(ui, d, &q, &mut fits, &mut send),
                            5 => self.sources(ui, d, &q, &mut fits, &mut send),
                            _ => self.more(ui, d, &q, &mut send),
                        }
                        if ((1..=5).contains(&self.page) || (self.page == 0 && !q.is_empty()))
                            && count == 0
                            && task_count == 0
                            && !busy
                        {
                            ui.label("暂无匹配记录");
                        }
                        let remaining =
                            count.saturating_sub(limit) + task_count.saturating_sub(limit);
                        if remaining > 0
                            && ui.button(format!("继续查看剩余 {remaining} 条")).clicked()
                        {
                            self.limit = limit + 40;
                        }
                        ui.add_space(24.);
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
    fn dispatched(h: &Value, id: &str) -> bool {
        items(&h["work_orders"]).iter().any(|o| {
            o["target"]["entry"] == id && !matches!(text(&o["status"]), "done" | "cancelled")
        })
    }
    fn prepare_dispatch(&mut self, t: &Value, agent: &str, h: &Value) {
        let Some(id) = t["desk_ref"].as_str() else {
            return;
        };
        if Self::dispatched(h, id) {
            self.visit(3, &mut None);
        } else {
            self.confirm=Some((format!("派回 {agent} 核对「{}」。只查已有交付和未结项，暂停发布。新工单将复制到剪贴板，唤醒前另行确认。",text(&t["title"])),
                ("work-dispatch",json!({"id":id,"title":t["title"],"at":t.get("updated_at").unwrap_or(&t["day"]),"hold":true,"conflict":t["conflict"]==true,"request_id":uuid::Uuid::new_v4().simple().to_string(),"expires":chrono::Utc::now().timestamp()+900}))));
        }
    }
    fn dispatch(&mut self, ui: &mut Ui, t: &Value, agent: &str, h: &Value) {
        let Some(id) = t["desk_ref"].as_str() else {
            return;
        };
        let clicked = if Self::dispatched(h, id) {
            ui.button("查看已派工单").clicked()
        } else {
            action(ui, "派单核对")
        };
        if clicked {
            self.prepare_dispatch(t, agent, h);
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
        let focus = self.focus_tasks(ui, snapshot, send);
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
            if alerts > 4 && !self.show_alerts {
                continue;
            }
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
            if alerts > 4 && !self.show_alerts {
                continue;
            }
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
                    if ui.button("查看会话").clicked(){self.open_session(text(&s["agent"]),text(&s["id"]),send)}
                });
            });
        }
        if alerts > 4
            && ui
                .link(if self.show_alerts {
                    "收起核对项".into()
                } else {
                    format!("查看其余 {} 个核对项", alerts - 4)
                })
                .clicked()
        {
            self.show_alerts = !self.show_alerts;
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
