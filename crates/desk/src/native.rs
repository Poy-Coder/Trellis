//! Native desktop. All commands use the same Rust dispatcher and Hub
//! authentication as the desktop. No localhost UI server, HTML or JS.
#[allow(dead_code)]
#[cfg_attr(windows, path = "desktop_lifecycle.rs")]
#[cfg_attr(target_os = "macos", path = "desktop_lifecycle_macos.rs")]
mod lifecycle;
#[cfg(target_os = "macos")]
pub use lifecycle::error;
#[path = "native_dialog.rs"]
mod dialog;
use crate::{
    follow::{self, items, stamp, text, Report, Watch},
    App,
};
use anyhow::{Context, Result};
pub(crate) use dialog::PromptSender;
use eframe::egui::{self, Color32, RichText, Ui};
pub use lifecycle::claim;
#[path = "native_visual.rs"]
mod visual;
use visual::*;
#[path = "native_assistant.rs"]
mod assistant;
#[path = "native_attention.rs"]
mod attention;
#[path = "native_centers.rs"]
mod centers;
#[path = "native_experience.rs"]
mod experience;
#[cfg(test)]
#[path = "native_interactions.rs"]
mod interactions;
#[path = "native_discovery.rs"]
mod lookup;
#[path = "native_messages.rs"]
mod messages;
#[path = "native_shell.rs"]
mod shell;
#[path = "native_sources.rs"]
mod sources;
#[path = "native_updates.rs"]
mod updates;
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
            let prompts = PromptSender::attach(&app, &ctx);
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
            let display_name =
                crate::local::display_name(&app.local.lock().unwrap()).unwrap_or_default();
            let updates = (!demo).then(|| updates::Updates::new(&app));
            let (send, requests) = mpsc::channel::<Action>();
            let (replies, receive) = mpsc::channel();
            std::thread::Builder::new()
                .name("native-desk".into())
                .spawn(move || {
                    let mut cache = crate::project_history::Cache::default();
                    for (op, p) in requests {
                        let result =
                            perform_cached(&app, op, p, &mut cache).map_err(|e| format!("{e:#}"));
                        if replies.send((op, result)).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    }
                })?;
            let mut desk = Desk {
                prompts,
                #[cfg(windows)]
                events,
                #[cfg(windows)]
                tray,
                #[cfg(windows)]
                exit: false,
                hidden: false,
                suspended: false,
                #[cfg(windows)]
                upgrade: trellis_diagnostics::UpgradeExit::listen(),
                instance,
                send,
                receive,
                screen: Screen {
                    updates,
                    display_name,
                    ..Default::default()
                },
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
    brief: attention::Brief,
}
impl Snapshot {
    fn from_state(mut data: Value, now: i64) -> Self {
        crate::history::project(&mut data);
        crate::care::annotate(&mut data, now);
        let report = follow::analyze(&data, now);
        data["idle_days"] = work::tasks::idle_days(&data, &report, now);
        Self::assemble(data, report)
    }
    fn assemble(mut data: Value, report: Report) -> Self {
        // Desktop-only grouping. The Hub, MCP and source readers never see view keys.
        crate::project_index::project(&mut data, &report);
        let brief = attention::Brief::collect(&data, &report);
        Self {
            data,
            report,
            brief,
        }
    }
}
enum Reply {
    AutomaticUpdates(bool),
    Appearance(egui::Theme),
    DisplayName(String),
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
#[cfg(test)]
fn perform(app: &App, op: &str, p: Value) -> Result<Reply> {
    perform_cached(app, op, p, &mut Default::default())
}
fn perform_cached(
    app: &App,
    op: &str,
    mut p: Value,
    cache: &mut crate::project_history::Cache,
) -> Result<Reply> {
    if op == "automatic-updates" {
        let enabled = p["enabled"].as_bool().context("请选择更新方式")?;
        crate::local::set_automatic_updates(&app.local.lock().unwrap(), enabled)?;
        return Ok(Reply::AutomaticUpdates(enabled));
    }
    if op == "display-name" {
        let name = p["name"].as_str().context("请填写名称")?;
        return Ok(Reply::DisplayName(crate::local::set_display_name(
            &app.local.lock().unwrap(),
            name,
        )?));
    }
    if op == "appearance" {
        let dark = p["dark"].as_bool().context("请选择外观")?;
        crate::local::set_dark_mode(&app.local.lock().unwrap(), dark)?;
        return Ok(Reply::Appearance(if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        }));
    }
    if op == "inventory" {
        if p["rescan"] == true {
            app.reset_scan();
        }
        let mut files = app.artifacts("artifacts", &json!({}))?;
        if p["compare"] == true && !app.demo {
            files["compared"] = crate::artifacts::similar_documents(&files);
        }
        let policy = if !app.demo {
            app.command("memory-policy", json!({"action":"query"})).ok()
        } else {
            None
        };
        return Ok(Reply::Data(p, json!({"files":files,"policy":policy})));
    }
    if op == "work-methods" {
        p["list_models"] = json!(p["overview"] != true);
        if let Some(args) = p.as_object_mut() {
            args.remove("overview");
        }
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
    if op == "state" && p["project_preview"].is_object() {
        p["rescan"] = json!(true);
    }
    let opened = if op == "state" {
        p.as_object_mut().and_then(|o| o.remove("read_project"))
    } else {
        None
    };
    let read_task = if op == "state" {
        p.as_object_mut().and_then(|o| o.remove("read_task"))
    } else {
        None
    };
    let passive = op == "state"
        && p.as_object_mut().and_then(|o| o.remove("keep_reading")) == Some(json!(true));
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
            let mut snapshot = Snapshot::from_state(result, chrono::Utc::now().timestamp_millis());
            // Only the in-process desktop action can request this single
            // batch. The Hub and the ordinary scan never open compressed logs.
            if !app.demo
                && app
                    .dsh_audit
                    .lock()
                    .unwrap()
                    .apply(&mut snapshot.data, &p["inspect_dsh"])
            {
                snapshot = Snapshot::assemble(snapshot.data, snapshot.report);
            }
            if !app.demo {
                if let Err(e) =
                    crate::project_review::sync(app, &mut snapshot.data, &p["project_preview"])
                {
                    if !p["project_preview"].is_null() {
                        return Err(e);
                    }
                    snapshot.data["view_model"] = json!({"offline":true});
                }
                if let Some(key) = opened.as_ref().and_then(Value::as_str) {
                    cache.project(&mut snapshot.data, key, !passive);
                } else if let Some(id) = read_task.as_ref().and_then(Value::as_str) {
                    cache.task(&mut snapshot.data, id, !passive);
                } else {
                    *cache = Default::default();
                }
            }
            Reply::Snapshot(Arc::new(snapshot))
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
        "experience" if result["prompt"].is_string() => {
            // The reminder belongs to this unread card, never a persistent global notice.
            Reply::Copy(text(&result["prompt"]).to_owned(), String::new())
        }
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
        "move" | "classify" if text(&result["message"]).is_empty() => {
            let state = text(&p[if op == "move" { "status" } else { "state" }]);
            Reply::Message(if state.is_empty() {
                "已恢复自动判断".into()
            } else {
                format!("任务状态已更新为「{}」", label(state))
            })
        }
        "project-model" => Reply::Message(text(&result["message"]).to_owned()),
        "project-book" => Reply::Message("已更新本机项目记录".into()),
        "project-sync" => Reply::Message("已更新本机项目归属".into()),
        "manager-cancel" => Reply::Message("已取消本轮请求".into()),
        "agent-register" => Reply::Message("已注册。请在该 Agent 下复制私密配置。".into()),
        "agent-setup" => setup_reply(result)?,
        "attention" => Reply::Message(
            match text(&p["action"]) {
                "restore" => "已恢复提醒",
                "later" => "已收起这条提醒，24 小时后恢复",
                _ => "",
            }
            .into(),
        ),
        "review-interval" => Reply::Message(if p["seconds"] == 0 {
            "定期复盘已暂停".into()
        } else {
            format!(
                "已设置为每 {} 分钟复盘一次",
                p["seconds"].as_u64().unwrap_or_default() / 60
            )
        }),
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
    prompts: mpsc::Receiver<dialog::Pending>,
    #[cfg(windows)]
    events: mpsc::Receiver<lifecycle::Action>,
    #[cfg(windows)]
    tray: Option<lifecycle::Tray>,
    #[cfg(windows)]
    exit: bool,
    hidden: bool,
    suspended: bool,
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
            self.screen.messages.error("后台已退出，请重新启动")
        }
    }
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
        }
        if self.screen.prompt.is_none() {
            self.screen.prompt = self.prompts.try_recv().ok();
        }
        if self.hidden || ctx.input(|i| i.viewport().close_requested()) {
            self.screen.prompt.take();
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
                Ok(Reply::AutomaticUpdates(enabled)) => {
                    if let Some(updates) = &mut self.screen.updates {
                        updates.automatic = enabled;
                    }
                }
                Ok(Reply::DisplayName(name)) => {
                    self.screen.display_name = name;
                    self.screen.messages.success("显示名称已更新");
                    self.screen.tools.form = None;
                }
                Ok(Reply::Appearance(theme)) => {
                    ctx.set_theme(theme);
                    ctx.request_repaint();
                }
                Ok(Reply::Data(p, v)) => {
                    self.screen.display(op, p, v);
                    if op == "mcp-access" {
                        if let Some(read) = self
                            .screen
                            .read_task_context(&self.screen.tools.current_task)
                        {
                            self.request(read);
                        }
                    }
                    if matches!(
                        op,
                        "manager-profile-save" | "manager-profile-remove" | "manager-trust"
                    ) || op == "work-methods"
                        && (self.screen.route.page == LEARN || self.screen.missing_method_tasks())
                    {
                        self.request(("state", json!({})));
                    }
                }
                Ok(Reply::Snapshot(snapshot)) => {
                    self.screen.snapshot = snapshot;
                    self.screen.check_project_focus();
                    self.screen.project_answer_ready();
                    self.screen.refreshed = chrono::Local::now().format("%H:%M:%S").to_string();
                    self.screen.messages.sync("");
                    if self.screen.route.page == 13 {
                        self.request(lookup::refresh());
                    }
                }
                Ok(Reply::Ticket(prompt, id)) => {
                    self.screen.tools.form = None;
                    ctx.copy_text(prompt);
                    self.screen.messages.success("工单已复制");
                    self.request(("capability-open", json!({"id":id})));
                }
                Ok(Reply::Copy(prompt, msg)) => {
                    ctx.copy_text(prompt);
                    self.screen.tools.form = None;
                    self.screen.messages.success(msg);
                    if op == "experience" {
                        self.request(("state", json!({})));
                    }
                }
                Ok(Reply::Message(msg)) => {
                    self.screen.messages.success(msg);
                    self.screen.tools.form = None;
                    if op == "mcp-access" {
                        self.screen.tools.current_task.clear();
                        self.screen.tools.results.remove(op);
                    }
                    if matches!(op, "artifact-keep" | "artifact-save-proof" | "artifact-confirm-location") {
                        self.screen.tools.results.remove("artifacts");
                        self.screen.tools.files.clear();
                    }
                    if op == "manager-cancel" {
                        self.screen.tools.results.remove("manager-ask");
                        self.screen.assistant.finish_model();
                    }
                    if op == "source-save" {
                        self.screen.tools.results.remove("source-preview");
                    }
                    if op == "agent-register" {
                        self.screen.agent_name.clear();
                        self.screen.route.query.clear();
                    }
                    if matches!(op, "artifact-keep" | "artifact-save-proof" | "artifact-confirm-location") && matches!(self.screen.route.page, 7 | CLEAN) {
                        self.request(self.screen.page_read().unwrap());
                    } else {
                        self.request(("state", json!({})));
                    }
                }
                Err(e) if op == "state" => self.screen.messages.sync(&e),
                Err(e) => self.screen.failed(op, e),
            }
        }
        let suspended = self.hidden || ctx.input(|i| i.viewport().minimized == Some(true));
        if (show || self.suspended) && !suspended {
            self.refresh = Instant::now();
        }
        self.suspended = suspended;
        if !suspended {
            if let Some(updates) = &mut self.screen.updates {
                updates.tick(&mut self.screen.messages);
            }
        }
        if !suspended && !self.busy && Instant::now() >= self.refresh {
            let mut poll = self.screen.refresh(false);
            if poll.0 == "state"
                && (poll.1["read_project"].is_string() || poll.1["read_task"].is_string())
            {
                poll.1["keep_reading"] = json!(true);
            }
            self.request(poll)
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
    if let Some(state) = hub_core::TaskStatus::canonical(s) {
        return state.label();
    }
    match s {
        "ready" => "已启用",
        "inactive" => "未启用",
        "active" => "执行中",
        "hidden" => "已隐藏",
        "paused" => "已暂存",
        "blocked" => "已阻塞",
        "waiting" => "等待输入",
        "idle" => "空闲",
        "failed" => "失败",
        "cancelled" => "已取消",
        "unknown" => "状态未知",
        "unsure" => "待确认",
        "quiet" => "30 天未更新",
        "backup" => "备份与恢复",
        "real" => "真实任务验证范围",
        "format" => "原有格式",
        "private" => "公开范围",
        "release" => "版本发布",
        "upgrade" => "本机升级",
        "review-records" => "复核工作记录",
        "default" => "界面默认行为",
        "text" => "文本",
        "office" => "办公文档",
        "same" => "内容相同",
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
fn project_label(p: &Value) -> String {
    let name = text(&p["name"]);
    match text(&p["qualifier"]) {
        "" => name.to_owned(),
        suffix => format!("{name} · {suffix}"),
    }
}
fn matching_projects<'a, 'q>(d: &'a Value, q: &'q str) -> impl Iterator<Item = &'a Value> + 'q
where
    'a: 'q,
{
    let views = items(&d["project_views"]);
    let hub = items(&d["hub"]["projects"]);
    let projects = if !hub.is_empty() && !views.iter().any(|v| v["kind"] == "hub") {
        hub
    } else {
        views
    };
    projects.iter().filter(move |p| {
        q.is_empty() || match_query(q, &[&project_label(p), text(&p["description"])])
    })
}

// Keep unassigned work searchable without counting it as another project
// or forcing users to page through all projects to reach it.
fn project_listing<'a>(d: &'a Value, q: &str) -> (Vec<&'a Value>, Option<&'a Value>) {
    let mut projects = Vec::new();
    let mut pending = None;
    for p in matching_projects(d, q) {
        if p["kind"] == "unassigned" {
            pending = Some(p);
        } else {
            projects.push(p);
        }
    }
    (projects, pending)
}

fn matching_clients<'a, 'q>(
    d: &'a Value,
    q: &'q str,
) -> impl Iterator<Item = (&'a Value, bool)> + 'q
where
    'a: 'q,
{
    let accounts = items(&d["hub"]["agents"]).iter().map(|a| (a, true));
    let feeds = items(&d["feeds"]).iter().map(|a| (a, false));
    accounts.chain(feeds).filter(move |(a, _)| {
        a["kind"] != "mapped" && match_query(q, &[text(&a["name"]), text(&a["id"])])
    })
}

fn match_query(q: &str, texts: &[&str]) -> bool {
    q.is_empty() || texts.iter().any(|v| v.to_lowercase().contains(q))
}

// Back and assistant history restore the same route. A route owns no
// snapshot, editor, credentials or action that can be replayed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
struct TaskFilter {
    project: String,
    status: String,
    task_agent: String,
    origin: String,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
struct Route {
    page: usize,
    query: String,
    board: TaskFilter,
    source_filter: String,
    task_focus: String,
    project_focus: String,
    project_tab: usize,
    project_oldest: bool,
    project_archived: bool,
    project_issue: &'static str,
    session_focus: Option<(String, String)>,
    home_tab: usize,
    session_tab: usize,
    docs_tab: usize,
    orders_tab: usize,
    show_children: bool,
    routine_group: Option<(String, String)>,
    forward_group: Option<(String, String)>,
    list_mode: bool,
    limit: usize,
}
#[derive(Default)]
struct Screen {
    updates: Option<updates::Updates>,
    trail: Vec<Route>,
    route: Route,
    deferred_read: Option<usize>,
    snapshot: Arc<Snapshot>,
    display_name: String,
    assistant: assistant::Assistant,
    refreshed: String,
    show_alerts: bool,
    choice: usize,
    messages: messages::Messages,
    tools: work::Tools,
    agent_name: String,
    confirm: Option<(String, Action)>,
    prompt: Option<dialog::Pending>,
}
const LEARN: usize = 14;
const CLEAN: usize = 15;
fn review_policy(d: &Value) -> &'static str {
    if d["hub"]["server"]["demo"] == true {
        return "示例数据";
    }
    let period = d["local"]["review_interval"]
        .as_u64()
        .unwrap_or(crate::review::DEFAULT_INTERVAL);
    crate::review::POLICIES
        .iter()
        .find(|(v, _)| *v == period)
        .map_or("已暂停", |p| p.1)
}
const PAGES: [&str; 16] = [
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
    "助手设置",
    "历史复盘",
    "查询足迹",
    "积累",
    "清理",
];
impl Screen {
    fn open_task(&mut self, id: &str, send: &mut Option<Action>) {
        self.enter_detail(1, send);
        self.route.task_focus = id.into();
    }
    fn show_source(&mut self, agent: &str, send: &mut Option<Action>) {
        self.visit(2, send);
        self.route.source_filter = agent.to_owned();
    }
    fn open_session(&mut self, agent: &str, id: &str, send: &mut Option<Action>) {
        self.enter_detail(2, send);
        self.route.session_focus = Some((agent.into(), id.into()));
    }
    fn enter_detail(&mut self, page: usize, send: &mut Option<Action>) {
        let mut trail = std::mem::take(&mut self.trail);
        if trail.len() >= 8 {
            trail.remove(0);
        }
        trail.push(self.route.clone());
        self.clear_details();
        if self.route.page != page {
            self.visit(page, send);
        }
        self.trail = trail;
    }
    fn leave_detail(&mut self, ui: &mut Ui) -> bool {
        let caption = match self.trail.last() {
            Some(origin) if origin.page == 0 && !origin.query.is_empty() => "返回搜索结果",
            Some(origin) if origin.page == 0 => "返回工作总览",
            Some(origin) if origin.session_focus.is_some() => "返回会话详情",
            Some(origin) if !origin.project_focus.is_empty() => "返回项目详情",
            Some(origin) if origin.page == 6 => "返回项目列表",
            Some(origin) if !origin.task_focus.is_empty() => "返回任务详情",
            Some(origin) if origin.page == 11 => "返回助手设置",
            Some(origin) if origin.forward_group.is_some() => "返回转发记录",
            Some(origin) if origin.page == 2 => "返回会话列表",
            Some(origin) if origin.page == 1 && origin.list_mode => "返回任务列表",
            Some(origin) if origin.page == 1 => "返回任务看板",
            Some(_) => "返回上一页",
            _ if self.route.page == 2 => "返回会话列表",
            _ if self.route.list_mode => "返回任务列表",
            _ => "返回任务看板",
        };
        if !back(ui, caption) {
            return false;
        }
        self.assistant.peek = false;
        if let Some(origin) = self.trail.pop() {
            self.route = origin;
        } else {
            self.clear_details();
        }
        true
    }
    fn filter_changed(&mut self) {
        self.route.limit = 0;
        self.assistant.peek = false;
    }
    fn clear_details(&mut self) {
        self.assistant.peek = false;
        self.trail.clear();
        self.route.task_focus.clear();
        self.route.project_focus.clear();
        self.route.project_issue = "";
        self.route.session_focus = None;
        self.route.forward_group = None;
    }
    fn visit(&mut self, page: usize, send: &mut Option<Action>) {
        self.route.page = page;
        self.route.session_tab = 0;
        self.route.routine_group = None;
        self.route.source_filter.clear();
        self.clear_details();
        self.route.query.clear();
        self.route.limit = 0;
        self.deferred_read = None;
        if let Some(action) = self.page_read() {
            *send = Some(action);
        }
    }
    fn page_read(&self) -> Option<Action> {
        match self.route.page {
            6 if self.project_readable() => Some(self.refresh(false)),
            8 | LEARN => Some(self.refresh(false)),
            7 | CLEAN => Some(("inventory", json!({"compare":self.route.page==CLEAN}))),
            11 if self.snapshot.data["hub"]["server"]["demo"] == false => {
                Some(("manager-info", json!({})))
            }
            13 => Some(lookup::refresh()),
            _ => None,
        }
    }
    fn refresh(&self, rescan: bool) -> Action {
        if rescan && matches!(self.route.page, 7 | CLEAN) {
            return (
                "inventory",
                json!({"compare":self.route.page==CLEAN,"rescan":true}),
            );
        }
        if matches!(self.route.page, 8 | LEARN) {
            if self.route.page == LEARN {
                ("work-methods", json!({"action":"view","overview":true}))
            } else {
                ("work-methods", json!({"action":"view"}))
            }
        } else if let Some(id) = self.active_handoff() {
            ("state", json!({"rescan":rescan,"read_task":id}))
        } else if self.project_readable() {
            (
                "state",
                json!({"rescan":rescan,"read_project":self.route.project_focus}),
            )
        } else {
            ("state", json!({"rescan":rescan}))
        }
    }
    fn draw(&mut self, ui: &mut Ui, busy: bool) -> Option<Action> {
        let snapshot = self.snapshot.clone();
        let d = &snapshot.data;
        let h = &d["hub"];
        let mut send = None;
        if !busy {
            self.expire_preview(Instant::now());
        }
        self.shell(ui, d, busy, &mut send);
        let mut message_top = 12.;
        let margin = shell::gutter(ui.available_width()).min(120.) as i8;
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(colors(ui).canvas)
                    .inner_margin(egui::Margin {
                        left: margin,
                        right: margin,
                        top: if ui.available_height() < 610. { 12 } else { 22 },
                        bottom: 0,
                    }),
            )
            .show(ui, |ui| {
                if busy && d.is_null() {
                    startup(ui);
                    return;
                }
                self.heading(ui, &mut send);
                message_top = ui.cursor().top() - ui.ctx().content_rect().top();
                self.assistant_peek(ui);
                self.toolbar(ui, d, &mut send);
                let q = self.route.query.trim().to_lowercase();
                let mut count = 0usize;
                let mut task_count = 0usize;
                let limit = self.route.limit.max(40);
                egui::ScrollArea::vertical()
                    .id_salt((
                        &self.route.page,
                        &q,
                        &self.route.source_filter,
                        (
                            self.route.session_tab,
                            &self.route.routine_group,
                            &self.route.forward_group,
                        ),
                        self.route.docs_tab,
                        self.route.orders_tab,
                        (
                            &self.route.task_focus,
                            &self.route.project_focus,
                            self.route.project_issue,
                        ),
                        &self.route.session_focus,
                        &self.route.board,
                        self.route.list_mode,
                    ))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut fits = || {
                            count += 1;
                            count <= limit
                        };
                        match self.route.page {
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
                            LEARN => self.accumulation(ui, &snapshot, &q, &mut send),
                            CLEAN => self.cleanup(ui, &snapshot, &q, &mut send),
                            1 => self.tasks(ui, d, &q, &mut fits, &mut send),
                            2 => self.sessions(ui, &snapshot, &q, &mut fits, &mut send),
                            3 if self.route.orders_tab == 3 => {
                                self.experience(ui, h, &q, &mut fits, &mut send);
                            }
                            3 => self.orders(ui, d, &q, &mut fits, &mut send),
                            4 => self.docs(ui, d, &q, &mut fits, &mut send),
                            5 => self.sources(ui, d, &q, &mut fits, &mut send),
                            _ => self.more(ui, d, &q, &mut send),
                        }
                        if ((1..=5).contains(&self.route.page)
                            || (self.route.page == 0 && !q.is_empty()))
                            && count == 0
                            && task_count == 0
                            && !busy
                        {
                            empty(
                                ui,
                                Glyph::Search,
                                if q.is_empty() {
                                    "暂无记录"
                                } else {
                                    "未找到匹配记录"
                                },
                            );
                        }
                        let remaining =
                            count.saturating_sub(limit) + task_count.saturating_sub(limit);
                        if remaining > 0
                            && ui.button(format!("继续查看剩余 {remaining} 条")).clicked()
                        {
                            self.route.limit = limit + 40;
                        }
                        ui.add_space(24.);
                    });
            });
        if let Some(prompt) = &self.prompt {
            if let Some(answer) = prompt.show(ui.ctx()) {
                self.prompt.take().unwrap().answer(answer);
            }
            return None;
        }
        if let Some(updates) = self.updates.as_mut().filter(|u| u.open) {
            updates.draw(ui.ctx(), busy, &mut send);
        } else if let Some((caption, mut a)) = self.confirm.clone() {
            send = None;
            let mut close = false;
            let response = modal(ui.ctx(), "confirm").show(ui.ctx(), |ui| {
                let sharing = a.0 == "work-methods" && a.1["action"] == "share";
                let details = a.0 == "mcp-access" && a.1["brief"].is_object();
                ui.set_width(if sharing || details { 530. } else { 388. });
                let (title, symbol, accept) = match a.0 {
                    "resolve" if a.1["accepted"] == false => ("不采纳建议", Glyph::Tray, "不采纳"),
                    "resolve" => ("采纳建议", Glyph::Tray, "确认采纳"),
                    "move" if a.1["status"] == "done" => ("任务验收", Glyph::Check, "验收完成"),
                    "move" | "classify" => ("更新任务", Glyph::Tasks, "确认更新"),
                    "mcp-access" | "release" => ("变更授权", Glyph::Link, "确认变更"),
                    "source-remove" => ("移除映射", Glyph::Map, "确认移除"),
                    "work-methods" if sharing => ("分享前核对", Glyph::Send, "确认分享"),
                    "experience" => experience::dialog(&a.1),
                    _ => ("确认操作", Glyph::Alert, "确认"),
                };
                close = dialog_header(ui, title, Mark::Symbol(symbol));
                let mut ready = !sharing;
                egui::ScrollArea::vertical()
                    .max_height(ui.ctx().content_rect().height() * 0.53)
                    .show(ui, |ui| {
                        ui.label(caption);
                        if details {
                            let current = work::tasks::task_rows(d)
                                .find(|t| t.id == text(&a.1["id"]) && t.state() != "hidden")
                                .map(|t| work::handoff::supplement(d, t.raw));
                            let mut share = a.1["include_brief"] == true;
                            if ui
                                .checkbox(&mut share, "随本次授权附上以下接续说明")
                                .changed()
                            {
                                a.1["include_brief"] = json!(share);
                                if let Some((_, pending)) = &mut self.confirm {
                                    pending.1["include_brief"] = json!(share);
                                }
                            }
                            if let Ok(brief) = serde_json::from_value::<
                                trellis_local::continuation::Brief,
                            >(a.1["brief"].clone())
                            {
                                ui.label(brief.preview());
                                if share && current.as_ref() != Some(&brief) {
                                    ui.colored_label(
                                        colors(ui).warn,
                                        "来源已变化，请重新核对，或取消附带说明。",
                                    );
                                    ready = false;
                                }
                            } else {
                                ready = false;
                            }
                            if let Some(fields) = a.1.as_object_mut() {
                                fields.remove("include_brief");
                                if !share {
                                    fields.remove("brief");
                                }
                            }
                        }
                        if sharing {
                            ready = self.share_review(ui, &a.1, h, busy, &mut send);
                        }
                    });
                let (cancel, confirmed) = dialog_footer(ui, "取消", ready.then_some(accept), busy);
                close |= cancel || confirmed;
                if confirmed {
                    send = Some(a);
                }
            });
            if close || response.should_close() {
                self.confirm = None;
            }
        } else if let Some(form) = self.tools.form.as_mut() {
            let (cancel, a) = form.draw(ui, busy, d);
            send = a;
            if cancel {
                self.tools.form = None;
            }
        } else if let Some((op, data)) = &self.tools.history {
            send = None;
            let mut close = false;
            let response = modal(ui.ctx(), "details").show(ui.ctx(), |ui| {
                ui.set_width(625.);
                close = dialog_header(
                    ui,
                    match *op {
                        "history" => "历史快照",
                        "handoff-context" => "请求与上下文",
                        "review-evidence" => "复盘依据",
                        "artifact-diff" => "版本差异",
                        _ => "交付物核对",
                    },
                    Mark::Symbol(Glyph::Files),
                );
                egui::ScrollArea::vertical()
                    .max_height(ui.ctx().content_rect().height() * 0.65)
                    .show(ui, |ui| {
                        if *op == "history" {
                            for doc in items(data) {
                                meta(
                                    ui,
                                    &[
                                        text(&doc["snapshot_label"]),
                                        &time(stamp(&doc["captured_at"])),
                                    ],
                                );
                                ui.label(crate::inbox::memory_body(doc).as_ref());
                                ui.separator();
                            }
                        } else if *op == "handoff-context" {
                            let messages = items(&data["messages"]);
                            if messages.is_empty() {
                                empty(ui, Glyph::Chat, "没有可用的上下文");
                            }
                            for message in messages {
                                inset(ui, |ui| {
                                    ui.add(egui::Label::new(text(message)).wrap().selectable(true));
                                });
                            }
                        } else if *op == "artifact-compare" {
                            let names = self
                                .tools
                                .results
                                .get("artifacts")
                                .map(|v| items(&v["items"]))
                                .unwrap_or_default();
                            let groups = items(&data["sets"]);
                            if groups.is_empty() {
                                empty(ui, Glyph::Files, "没有内容相同的文件");
                            }
                            for (i, group) in groups.iter().enumerate() {
                                title(ui, &format!("相同文件 · 第 {} 组", i + 1));
                                for id in items(group) {
                                    if let Some(entry) = names.iter().find(|f| f["id"] == *id) {
                                        ui.label(text(&entry["path"]));
                                    } else {
                                        ui.label("文件已不在当前清单");
                                    }
                                }
                            }
                        } else if *op == "artifact-diff" && data["kind"] == "same" {
                            empty(ui, Glyph::Check, "两份文件内容相同");
                        } else {
                            work::describe(ui, data);
                        }
                    });
                close |= dialog_footer(ui, "关闭", None, false).0;
            });
            if close || response.should_close() {
                self.tools.history = None
            }
        }
        if self.modal_free() && self.assistant.open {
            self.assistant_drawer(ui.ctx(), busy, &mut send);
        }
        self.messages.show(
            ui.ctx(),
            if self.modal_free() { message_top } else { 12. },
            self.assistant.open && self.modal_free(),
        );
        self.ready_action(send, busy)
    }
    // Page changes are immediate during a refresh. Only the current page's
    // read can be deferred. Never queue a launch, write or model submission.
    fn ready_action(&mut self, send: Option<Action>, busy: bool) -> Option<Action> {
        if busy {
            if send.is_some() && send == self.page_read() {
                self.deferred_read = Some(self.route.page);
            }
            return None;
        }
        if send.is_none() && self.modal_free() && self.deferred_read.take() == Some(self.route.page)
        {
            return self.page_read();
        }
        send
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
        let orders: Vec<_> = items(&h["work_orders"])
            .iter()
            .chain(items(&h["capability_orders"]))
            .filter(|o| {
                let status = text(&o["status"]);
                let closed = matches!(status, "done" | "cancelled");
                let agent = text(&o["target"]["agent"]);
                (self.route.orders_tab == 0 || closed == (self.route.orders_tab == 2))
                    && match_query(
                        q,
                        &[
                            text(&o["target"]["name"]),
                            agent,
                            client_name(h, agent),
                            text(&o["summary"]),
                            label(status),
                        ],
                    )
                    && fits()
            })
            .collect();
        for o in orders {
            let name = text(&o["target"]["name"]);
            let agent = text(&o["target"]["agent"]);
            let status = text(&o["status"]);
            ui.push_id(("order", text(&o["id"])), |ui| {
                card(ui, |ui| {
                    record_header(ui, agent, client_name(h, agent), status);
                    title(ui, name);
                    let summary = text(&o["summary"]).trim();
                    if !summary.is_empty() && summary != name {
                        ui.label(summary);
                    }
                    meta(ui, &[&time(stamp(&o["updated_at"]))]);
                    self.order_buttons(ui, o, send);
                });
            });
        }
    }
    fn documents<'a, 'b>(
        &self,
        d: &'a Value,
        q: &'b str,
    ) -> impl Iterator<Item = (&'a Value, usize, std::borrow::Cow<'a, str>)> + 'b
    where
        'a: 'b,
    {
        let h = &d["hub"];
        let tab = self.route.docs_tab;
        [
            (&d["local"]["notes"], 1),
            (&d["rule_docs"], 2),
            (&d["feed_docs"], 0),
            (&h["memory_docs"], 0),
        ]
        .into_iter()
        .filter(move |(_, kind)| tab == 0 || *kind == tab)
        .flat_map(|(v, kind)| items(v).iter().map(move |doc| (doc, kind)))
        .filter_map(move |(doc, kind)| {
            let name = text(&doc["title"]);
            let body = crate::inbox::memory_body(doc);
            let source = text(&doc["source_id"]);
            (match_query(
                q,
                &[
                    name,
                    &body,
                    source,
                    text(&doc["rel_path"]),
                    client_name(h, source),
                ],
            ))
            .then_some((doc, kind, body))
        })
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
        let docs: Vec<_> = self.documents(d, q).filter(|_| fits()).collect();
        if docs.is_empty() {
            return;
        }
        records(ui, |ui| {
            for (i, (doc, kind, body)) in docs.into_iter().enumerate() {
                if i > 0 {
                    divider(ui);
                }
                let title = text(&doc["title"]);
                let source = text(&doc["source_id"]);
                let name = client_name(h, source);
                let marker = if kind == 1 {
                    Mark::Symbol(Glyph::Book)
                } else if kind == 2 {
                    Mark::Symbol(Glyph::Files)
                } else {
                    Mark::Client(source)
                };
                let kind = match kind {
                    1 => "本机笔记",
                    2 => "规则文件",
                    _ => "记忆",
                };
                let detail = if name.is_empty() || name == "本机" {
                    kind.to_owned()
                } else {
                    format!("{name}  ·  {kind}")
                };
                let date = time(stamp(&doc["captured_at"]));
                let flags = items(&doc["flags"]);
                let flag = if flags.is_empty() {
                    String::new()
                } else {
                    format!("{} 项待核对", flags.len())
                };
                ui.push_id(
                    (text(&doc["id"]), source, text(&doc["rel_path"]), title),
                    |ui| {
                        record(ui, marker, title, &detail, &date, &flag, |ui| {
                            if doc["layer"] == "全局指令" {
                                meta(ui, &[text(&doc["rel_path"])]);
                            }
                            for alert in flags {
                                ui.colored_label(
                                    colors(ui).warn,
                                    format!("第 {} 行 · {}", alert["line"], text(&alert["reason"])),
                                );
                            }
                            ui.add(egui::Label::new(body.as_ref()).wrap().selectable(true));
                            ui.horizontal_wrapped(|ui| {
                                if link_button(ui, "复制正文") {
                                    self.messages.copy(ui, body.into_owned());
                                }
                                self.document_actions(ui, d, doc, send);
                            });
                        });
                    },
                );
            }
        });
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
                ("work-dispatch",json!({"id":id,"title":t["title"],"at":if t["reviewed_item"]==true{&t["day"]}else{t.get("updated_at").unwrap_or(&t["day"])},"hold":true,"conflict":t["conflict"]==true,"request_id":uuid::Uuid::new_v4().simple().to_string(),"expires":chrono::Utc::now().timestamp()+900}))));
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
        if !self.focus_tasks(ui, snapshot, send) && snapshot.data["hub"].is_object() {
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
        ui.add_space(8.);
        ui.collapsing("后台核对与近期活动", |ui| {
            self.activity(ui, snapshot, send);
            self.check_details(ui, snapshot, send, now);
        });
    }
    fn check_details(
        &mut self,
        ui: &mut Ui,
        snapshot: &Snapshot,
        send: &mut Option<Action>,
        now: i64,
    ) {
        let sessions = items(&snapshot.data["sessions"]);
        let report = &snapshot.report;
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
                    colors(ui).warn,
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
                        self.messages.copy(ui,format!("请只核对本会话 {} 开始的{}。{}。对照后续记录和实际交付，仅提出仍需取舍的事项。不重复执行、不扩大授权、不代为验收。",time(r.start),kind,gaps.join("，")));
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
                    if g.blocked > 0 {
                        colors(ui).warn
                    } else {
                        colors(ui).success
                    },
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
                    if ui.button("复制核对要求").clicked(){self.messages.copy(ui,format!("请对照 {} 更新的清单，只查未结的 {} 项，优先核对 {} 项阻塞。对照交付物和后续记录，仅列剩余差异及依据。不要代为执行或验收。",time(g.updated),g.open,g.blocked))}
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
                        self.messages.copy(ui, message)
                    }
                }
            });
        }
    }
}
