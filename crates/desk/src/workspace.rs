use super::*;
use crate::records::{field, rows};
use crate::scan::Control;
use anyhow::{ensure, Context};
use chrono::{Local, NaiveDate};
use egui::{pos2, vec2, Rect, Stroke, StrokeKind};
use hub_core::{ExperienceCard, ExperienceStatus as Status, SourceRef};
use messages::Messages;
use std::sync::atomic::Ordering;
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
#[path = "notices.rs"]
mod notices;
#[path = "settings.rs"]
mod settings;

#[derive(Clone, Default)]
struct Library {
    devices: Vec<(String, Batch)>,
    timeline: Vec<history::Row>,
    labels: BTreeMap<String, String>,
    seen: BTreeMap<String, String>,
    cards: Vec<ExperienceCard>,
    notes: BTreeMap<String, String>,
    notices: Vec<(String, Notice)>,
    assigned: Vec<cleanup::Assigned>,
    entries: Vec<cleanup::Entry>,
    scopes: Vec<cleanup::RuleScope>,
    pins: Vec<cleanup::Pin>,
    agents: Value,
    models: Value,
    me: String,
    issues: Vec<String>,
    linked_codex: bool,
}
impl Library {
    fn totals(&self) -> String {
        let mut counts = [0usize; 5];
        for (_, b) in &self.devices {
            counts[0] += b.sessions.iter().filter(|s| !s.derived()).count();
            counts[1] += b.sessions.len();
            counts[2] += b.memories.len();
            counts[3] += b.artifacts.len();
            counts[4] += b
                .capabilities
                .iter()
                .filter(|t| matches!(t.kind.as_str(), "mcp" | "skill"))
                .count();
        }
        let [main, all, memories, files, tools] = counts;
        format!("全部设备 · {all} 个会话（主会话 {main}） · {memories} 条原生记忆 · {files} 个产物引用 · {tools} 项 Skill / MCP")
    }

    fn read(app: &App, v: &Vault) -> Result<Self> {
        let engine = Engine::new(v)?;
        let view = v.browse()?;
        let mut lib = Self {
            devices: view.devices,
            linked_codex: !app.demo
                && crate::codex::codex_home().is_ok_and(|p| crate::client_dirs::linked_root(&p)),
            cards: view.cards,
            notes: view.notes,
            issues: view.issues,
            me: v.read_note("me.md")?,
            agents: app.hub_request("agents", None)?,
            ..Default::default()
        };
        lib.entries = engine.entries().unwrap_or_else(|_| {
            lib.issues
                .push("隔离箱清单不可用，请检查 manifest.json".into());
            vec![]
        });
        lib.assigned = engine.assigned().unwrap_or_else(|_| {
            lib.issues
                .push("待核对清单不可用，请检查 pending.json".into());
            vec![]
        });
        lib.scopes = engine.rule_scopes().unwrap_or_else(|_| {
            lib.issues
                .push("本机项目规则同步范围不可用，请检查 notice-rules.json".into());
            vec![]
        });
        lib.pins = engine.pins().unwrap_or_else(|_| {
            lib.issues
                .push("本机保留清单不可用，请检查 pinned.json。清理已暂停。".into());
            vec![]
        });
        if !app.demo {
            lib.models = app.hub_request("manager/profiles", None)?;
        }
        for (id, _) in &lib.devices {
            lib.labels.insert(id.clone(), v.device_label(id));
            lib.seen
                .insert(id.clone(), v.last_seen(id).unwrap_or_default());
            lib.notices.extend(
                v.notices(id)
                    .unwrap_or_else(|_| {
                        lib.issues.push(format!("{id} · 无法读取清理账本"));
                        vec![]
                    })
                    .into_iter()
                    .map(|n| (id.clone(), n)),
            );
        }
        lib.index_sessions();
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
    selection: Option<vault::SwitchPlan>,
    migration: Option<vault::MigrationPlan>,
    pins: Option<Vec<cleanup::Pin>>,
    switched: Option<Vault>,
    rule: Option<trellis_local::radar::Rule>,
    rules_preview: Option<cleanup::RulePlan>,
    saved_card: Option<String>,
    inventory: Option<Inventory>,
    message: String,
    warning: String,
    copy: String,
    preview: Option<Value>,
    advice: Option<Value>,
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
    control: Option<Control>,
    history: history::History,
    knowledge: knowledge::Knowledge,
    clean: housekeeping::Clean,
    tracker: notices::Tracker,
    settings: settings::Settings,
    switching: bool,
    preview: Option<Value>,
    advice: Option<Value>,
    model: String,
    page: Page,
    job_page: Page,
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
            control: None,
            lib: Default::default(),
            inventory: Default::default(),
            history: Default::default(),
            knowledge: Default::default(),
            clean: Default::default(),
            tracker: Default::default(),
            settings: Default::default(),
            switching: false,
            preview: None,
            advice: None,
            model: String::new(),
            page: Page::History,
            job_page: Page::History,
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
                change.inventory = Some(Inventory::scan(app, v, None, &Default::default())?);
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
            self.problem = format!("「{}」进行中，完成后可{}", self.busy, label);
            return;
        }
        let a = self.app.clone();
        let v = self.vault.clone();
        self.problem.clear();
        self.job_page = self.page;
        self.busy = label.into();
        self.job = Some(std::thread::spawn(move || f(&a, &v)));
    }
    pub(super) fn poll(&mut self, ctx: &egui::Context, m: &mut Messages) {
        if self.control.is_some() {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
        if self.job.as_ref().is_none_or(|j| !j.is_finished()) {
            return;
        }
        self.switching = false;
        let control = self.control.take();
        let cancelled = control
            .as_ref()
            .is_some_and(|ctl| ctl.cancel.load(Ordering::Relaxed));
        let scanning = control
            .as_ref()
            .is_some_and(|ctl| ctl.state.lock().unwrap().scanning);
        let result = self
            .job
            .take()
            .unwrap()
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("后台操作意外停止")));
        // Progress never mutates Library. A cancellation can race with a completed
        // record_with, so re-read the committed Vault even after a late stop.
        if scanning && (cancelled || result.is_err()) {
            self.inventory = Default::default();
            self.clean.reset();
            let failure = result.err();
            self.start("重新载入已提交的 Vault", move |app, v| {
                let mut c = Change::reload(app, v, "")?;
                if cancelled {
                    c.message = "扫描已取消，已重新载入 Vault 已提交的记录".into();
                } else if let Some(e) = failure {
                    c.warning = format!("扫描未完成 · {e}");
                }
                Ok(c)
            });
            return;
        }
        let change = match result {
            Ok(c) => c,
            Err(_) if cancelled => {
                m.info("已停止后续处理，保留已完成的结果");
                return;
            }
            Err(e) => {
                self.problem = format!("{e:#}");
                if self.page == self.job_page {
                    if matches!(
                        self.busy.as_str(),
                        "导出迁移包" | "导入迁移包" | "检查迁移内容"
                    ) {
                        m.migration_error(self.problem.clone());
                    } else {
                        m.error(&self.problem);
                    }
                }
                return;
            }
        };
        self.problem.clear();
        m.clear_errors();
        m.sync("");
        if let Some(plan) = change.selection {
            self.settings.selection = Some(plan);
        }
        if let Some(plan) = change.migration {
            self.settings.migration = Some(plan);
        }
        if let Some(v) = change.switched {
            self.vault = v;
            self.history = Default::default();
            self.knowledge = Default::default();
            self.clean = Default::default();
            self.tracker = Default::default();
            self.settings = Default::default();
            self.inventory = Default::default();
            self.lib = Default::default();
            self.preview = None;
            self.advice = None;
            self.model.clear();
        }
        if let Some(lib) = change.library {
            self.history.clear_preview();
            if !self.knowledge.modified {
                self.knowledge.original = lib.me.clone();
                self.knowledge.me = lib.me.clone();
            }
            if let Some(id) = change.saved_card {
                self.knowledge.saved(id);
            }
            self.lib = Arc::new(lib);
        }
        if let Some(rule) = change.rule {
            self.settings.rule = Some(rule);
        }
        if let Some(plan) = change.rules_preview {
            self.clean.rules_preview = Some(plan);
        }
        if let Some(inv) = change.inventory {
            self.inventory = Arc::new(inv);
            self.clean.reset();
        }
        if let Some(pins) = change.pins {
            if let Some(inv) = Arc::get_mut(&mut self.inventory) {
                inv.items
                    .retain(|(c, _)| !pins.iter().any(|p| p.protects(c)));
            } else {
                self.inventory = Default::default();
            }
            Arc::make_mut(&mut self.lib).pins = pins;
            self.clean.reset();
        }
        if let Some(p) = change.preview {
            self.preview = Some(p)
        }
        if let Some(a) = change.advice {
            self.advice = Some(a);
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
        if !change.warning.is_empty() {
            m.error(change.warning);
        }
        if !change.message.is_empty() {
            m.success(change.message)
        }
    }
    fn controlled(
        &mut self,
        label: &str,
        f: impl FnOnce(&App, &Vault, &Control) -> Result<Change> + Send + 'static,
    ) {
        if self.job.is_some() {
            return;
        }
        let ctl = Control::default();
        ctl.step(0, label);
        self.control = Some(ctl.clone());
        self.start(label, move |a, v| f(a, v, &ctl));
    }
    fn refresh(&mut self, scan: bool) {
        if !scan {
            self.start("读取 Vault", |a, v| Change::reload(a, v, "已刷新"));
            return;
        }
        let root = self.clean.root.clone();
        self.controlled("扫描本机记录", move |app, v, ctl| {
            let began = Instant::now();
            crate::diagnostics::event("scan_started");
            let inventory = Inventory::scan(app, v, root, ctl)?;
            ctl.check()?;
            ctl.step(98, "B · 合并设备记录");
            let mut c = Change::reload(
                app,
                v,
                format!("扫描完成 · {} 条告警", inventory.report.warnings.len()),
            )?;
            c.message = format!("{} · {}", c.message, c.library.as_ref().unwrap().totals());
            c.inventory = Some(inventory);
            crate::diagnostics::code("scan_complete_ms", Some(began.elapsed().as_millis() as i32));
            ctl.step(100, "扫描完成");
            Ok(c)
        });
    }
    fn label(&self, id: &str) -> String {
        self.lib.labels.get(id).cloned().unwrap_or_else(|| {
            if id == self.vault.device {
                "本机".into()
            } else {
                id.into()
            }
        })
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
    fn prepare(&mut self, input: Input) {
        self.prepare_with(move || Ok(input));
    }
    fn prepare_with(&mut self, input: impl FnOnce() -> Result<Input> + Send + 'static) {
        let profile = rows(&self.lib.models["profiles"])
            .iter()
            .find(|p| p["id"] == self.model && p["trusted"] == true)
            .cloned();
        self.start("本地筛选与压缩", move |app, v| {
            let mut input = input()?;
            if let Input::Digest { source, turns } = &mut input {
                if !app.demo && source.device == v.device {
                    *turns = review::digest_turns(&crate::public_text::review_turns(
                        &source.agent,
                        &source.session_id,
                    ));
                }
            }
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
            let mut preview = preview;
            preview["purpose"] = json!(match &input {
                Input::Digest { source, .. } if source.device != v.device =>
                    "生成异地会话摘要 · 仅供阅读，不写入来源设备",
                Input::Digest { .. } => "更新本机会话的摘要 · 仅写入 Vault",
                Input::Experience { .. } => "提炼经验草稿 · 确认收录后才生效",
                Input::Annual { .. } => "生成所选期间的总结 · 保存为新文档",
                Input::Documents { .. } => "判断稿件版本 · 只给建议，不执行清理",
                Input::Stale { .. } => "核查过时引用 · 仅更新清理账本",
            });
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
            ui.strong(field(p, "purpose"));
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
                        if field(msg, "role") == "system" {
                            ui.collapsing("模型系统指令", |ui| {
                                ui.label(field(msg, "content"));
                            });
                        } else {
                            ui.strong("待发送的数据");
                            ui.label(field(msg, "content"));
                        }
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
        if confirm || r.should_close() {
            let body = json!({"preview_id":p["preview_id"],"confirmed":confirm});
            self.preview = None;
            if self.app.demo {
                return;
            }
            self.start(
                if confirm {
                    "等待模型返回结果"
                } else {
                    "关闭预览"
                },
                move |app, v| {
                    let response = app.hub_request("reviews/generate", Some(&body))?;
                    if !confirm {
                        return Ok(Change::default());
                    }
                    if response["suggestions"].is_array() || response["saved"] == false {
                        return Ok(Change {
                            advice: Some(response),
                            ..Default::default()
                        });
                    }
                    let msg = if let Some(n) = response["checked"].as_u64() {
                        format!("已核查 {n} 处引用，结果保存在清理账本")
                    } else if response["saved"] == true {
                        "已更新本机会话摘要".into()
                    } else if let Some(drafts) = response["drafts"].as_array() {
                        format!("已生成 {} 张草稿，请到「经验与记忆」核对", drafts.len())
                    } else {
                        "总结已保存".into()
                    };
                    let mut c = Change::reload(app, v, msg)?;
                    c.review = response["review"].as_str().map(str::to_owned);
                    Ok(c)
                },
            );
        }
    }
    fn show_advice(&mut self, ctx: &egui::Context, m: &mut Messages) {
        let Some(reply) = self.advice.as_ref() else {
            return;
        };
        let r = modal(ctx, "model_advice").show(ctx, |ui| {
            ui.set_width(570.);
            let digest = field(reply, "digest");
            ui.heading(if digest.is_empty() {
                "稿件判断"
            } else {
                "异地会话摘要"
            });
            ui.weak(if digest.is_empty() {
                "依据预览中的摘录生成，未改变勾选或文件。"
            } else {
                "只读结果，来源设备的记录保持原样。"
            });
            egui::ScrollArea::vertical()
                .max_height(ui.ctx().content_rect().height() * 0.55)
                .show(ui, |ui| {
                    if !digest.is_empty() {
                        markdown(ui, &digest.replace("结论 · ", "\n\n结论 · "));
                        if ui.button("复制摘要").clicked() {
                            m.copy(ui, digest.to_owned());
                        }
                    }
                    for row in rows(&reply["suggestions"]) {
                        let kind = match field(row, "kind") {
                            "draft" => "疑似过程稿",
                            "final" => "疑似终稿",
                            _ => "无法判断",
                        };
                        ui.separator();
                        ui.strong(format!("{}  ·  {kind}", field(row, "name")));
                        ui.label(field(row, "reason"));
                        if let Some(replacement) = row["replacement"].as_str() {
                            ui.label(format!("建议对照  {replacement}"));
                        }
                    }
                });
            if ui.button("关闭").clicked() {
                ui.close();
            }
        });
        if r.should_close() {
            self.advice = None;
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
        if *page == Page::Cleanup || !self.lib.scopes.is_empty() {
            self.watch_notices(m);
            ctx.request_repaint_after(Duration::from_secs(2));
        }
        let c = colors(ui);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(c.canvas))
            .show(ui, |ui| {
                if self.switching {
                    ui.disable();
                }
                let rect = ui.max_rect();
                let header = Rect::from_min_size(rect.min, vec2(rect.width(), 56.));
                ui.painter().rect_filled(header, 0, c.surface);
                rule(ui, header.left_bottom(), header.right_bottom());
                let mut top = pane(ui, header.shrink2(vec2(20., 8.)), "nav");
                top.horizontal_centered(|ui| {
                    let mark = ui.allocate_space(vec2(26., 26.)).1;
                    for i in [-5., 0., 5.] {
                        for sign in [-1., 1.] {
                            ui.painter().line_segment(
                                [
                                    mark.center() + vec2(-8. + i, -8. * sign),
                                    mark.center() + vec2(8. + i, 8. * sign),
                                ],
                                Stroke::new(1.6, c.primary),
                            );
                        }
                    }
                    ui.label(strong(ui, "Trellis", 20.));
                    ui.add_space(12.);
                    for p in [Page::History, Page::Knowledge, Page::Cleanup] {
                        nav(ui, page, p);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        nav(ui, page, Page::Settings);
                        if matches!(page, Page::History | Page::Knowledge) {
                            ui.add_enabled_ui(self.job.is_none(), |ui| {
                                if ui
                                    .button("扫描本机")
                                    .on_hover_text("汇聚本机记录、工具与缓存")
                                    .clicked()
                                {
                                    self.refresh(true)
                                }
                                if ui
                                    .button("刷新 Vault")
                                    .on_hover_text("重新读取已保存的资料")
                                    .clicked()
                                {
                                    self.refresh(false)
                                }
                            });
                        }
                        if self.app.demo && rect.width() > 980. {
                            ui.weak("演示模式");
                        }
                    });
                });
                let mut y = header.bottom() + 14.;
                if let Some(ctl) = &self.control {
                    let s = ctl.state.lock().unwrap();
                    let bar = Rect::from_min_size(pos2(18., y), vec2(rect.width() - 36., 46.));
                    ui.painter()
                        .rect(bar, 7, c.tint, Stroke::new(1., c.focus), StrokeKind::Inside);
                    let mut inner = pane(ui, bar.shrink2(vec2(12., 4.)), "progress");
                    inner.horizontal_centered(|ui| {
                        let stopped = ctl.cancel.load(Ordering::Relaxed);
                        let text = if stopped {
                            "正在安全停止…"
                        } else {
                            &s.label
                        };
                        column(
                            ui,
                            text,
                            (bar.width() * 0.52).min(465.),
                            regular(14.),
                            c.ink,
                        );
                        let width = ui.available_width() - 133.;
                        ui.add(
                            egui::ProgressBar::new(s.percent as f32 / 100.)
                                .desired_width(width)
                                .desired_height(7.)
                                .fill(c.primary),
                        );
                        ui.label(format!("{}%", s.percent));
                        if ui
                            .add_enabled(!stopped && s.percent < 100, egui::Button::new("取消"))
                            .on_hover_text("停止后续读取，等待当前写入或 Git 操作完成")
                            .clicked()
                        {
                            ctl.cancel.store(true, Ordering::Relaxed);
                        }
                    });
                    y = bar.bottom() + 12.;
                }
                let bottom = rect.bottom() - 26.;
                rule(ui, pos2(0., bottom), pos2(rect.right(), bottom));
                let pt = pos2(22., bottom + 13.);
                let sync = if self.app.demo {
                    "演示库 · 本机保存".to_owned()
                } else if !self.settings.sync.is_empty() {
                    self.settings.sync.lines().next().unwrap_or("").to_owned()
                } else if field(&self.settings.git, "url").is_empty() {
                    "仅本机".into()
                } else if let Some(last) = self.settings.git["last"].as_str() {
                    format!("上次同步 {}", stamp(last))
                } else {
                    "已连接 · 尚未同步".into()
                };
                ui.painter().circle_filled(
                    pt,
                    3.5,
                    if self.lib.issues.is_empty() {
                        c.success
                    } else {
                        c.warn
                    },
                );
                let status = format!(
                    "Vault {sync}    ·    已汇聚 {} 台设备    ·    MCP  127.0.0.1:{}",
                    self.lib.devices.len(),
                    self.app.port
                );
                line(
                    ui,
                    pt + vec2(11., 0.),
                    rect.width() - 240.,
                    &status,
                    regular(12.),
                    c.muted,
                );
                if self.job.is_some() && self.control.is_none() {
                    right(
                        ui,
                        pos2(rect.right() - 20., pt.y),
                        &self.busy,
                        regular(12.),
                        c.accent,
                    );
                } else if !self.lib.issues.is_empty() {
                    let r = Rect::from_min_size(pos2(rect.right() - 206., bottom), vec2(188., 26.));
                    right(
                        ui,
                        r.right_center(),
                        &format!("{} 条读取告警 · 查看设置", self.lib.issues.len()),
                        regular(12.),
                        c.warn,
                    );
                    if hit(ui, r, "vault-warnings", "查看资料库告警").clicked() {
                        *page = Page::Settings;
                    }
                } else {
                    right(
                        ui,
                        pos2(rect.right() - 20., pt.y),
                        concat!("v", env!("CARGO_PKG_VERSION"), "   ·   Rust egui"),
                        regular(12.),
                        c.muted,
                    );
                }
                if self.page != *page {
                    m.clear_errors();
                    self.problem.clear();
                    self.page = *page;
                }
                if *page != Page::Settings
                    && self.lib.linked_codex
                    && !self.inventory.summary.is_empty()
                {
                    let area = Rect::from_min_size(pos2(18., y), vec2(rect.width() - 36., 40.));
                    let mut reminder = pane(ui, area, "codex-reminder");
                    self.codex_reminder(&mut reminder, m);
                    y += 44.;
                }
                let content =
                    Rect::from_min_max(pos2(18., y), pos2(rect.right() - 18., bottom - 10.));
                let mut body = pane(ui, content, ("page", *page as usize));
                let ui = &mut body;
                match page {
                    Page::History => self.history(ui, m),
                    Page::Knowledge => self.knowledge(ui, m),
                    Page::Cleanup => self.cleanup(ui, m),
                    Page::Settings => {
                        let scroll = egui::ScrollArea::vertical();
                        #[cfg(windows)]
                        let scroll = if self.shots.as_ref().is_some_and(|(_, i, _)| *i == 11) {
                            scroll.animated(false)
                        } else {
                            scroll
                        };
                        scroll.auto_shrink([false, false]).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(strong(ui, "设置", 23.));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.add_enabled_ui(self.job.is_none(), |ui| {
                                            if primary(ui, "扫描本机", Some(Glyph::Refresh)) {
                                                self.refresh(true)
                                            }
                                        });
                                        let mut dark = ui.visuals().dark_mode;
                                        if ui.checkbox(&mut dark, "深色外观").changed() {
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
                                    },
                                );
                            });
                            self.settings(ui, m);
                            #[cfg(windows)]
                            if self.shots.as_ref().is_some_and(|(_, i, _)| *i == 11) {
                                ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                            }
                        });
                    }
                }
            });
        self.preview(&ctx);
        self.show_advice(&ctx, m);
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
        let details = [
            "me",
            "memory",
            "cleanup",
            "settings",
            "project",
            "assets",
            "notices",
            "comparison",
            "search",
            "preview",
            "history-scroll",
            "knowledge-scroll",
            "new-draft",
            "year",
        ];
        if *i >= 8 + details.len() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        *page = match *i {
            8 | 9 | 12 | 19 | 20 => Page::Knowledge,
            10 | 13..=15 => Page::Cleanup,
            11 => Page::Settings,
            16..=18 | 21 => Page::History,
            _ => pages[*i % 4],
        };
        if *i == 8 {
            self.knowledge.tab = 1;
        }
        if *i == 12 {
            self.knowledge.tab = 3;
        }
        if *i == 9 {
            self.knowledge.tab = 2;
            self.knowledge.memory_device.clone_from(&self.vault.device);
        }
        if *i == 13 {
            self.clean.view = 3;
        }
        if *i == 14 {
            self.clean.view = 2;
        }
        if *i == 15 {
            self.clean.view = 0;
            self.clean.detail = self
                .inventory
                .items
                .iter()
                .position(|(_, p)| p.kind == "file" && !p.related.is_empty());
            if *frames == 0 {
                if let Some((_, p)) = self.clean.detail.and_then(|i| self.inventory.items.get(i)) {
                    let other = &p.related[0];
                    self.clean.diff = housekeeping::difference(p, other)
                        .ok()
                        .map(|body| (other.clone(), body));
                }
            }
        }
        if *i == 16 {
            self.history.query = "时区".into();
        }
        if *i == 17 && *frames == 0 {
            self.history.query.clear();
            if let Some((d, s)) = self
                .lib
                .devices
                .iter()
                .filter(|(d, _)| *d == self.vault.device)
                .find_map(|(d, b)| b.sessions.iter().max_by_key(|s| &s.date).map(|s| (d, s)))
            {
                let input = Input::Digest {
                    source: history::source(d, s),
                    turns: vec![],
                };
                if let Ok(messages) = review::preview(&self.vault, &input) {
                    self.preview = Some(
                        json!({"messages":messages,"purpose":"更新本机会话的摘要 · 仅写入 Vault"}),
                    );
                }
            }
        }
        if *frames == 0 {
            match *i {
                18 => {
                    self.preview = None;
                    self.history.period = "全部".into();
                }
                19 => {
                    self.knowledge.tab = 0;
                    self.knowledge.current.clear();
                }
                20 => self.knowledge.new_card(),
                21 => {
                    self.knowledge.editing = None;
                    self.history.period = Local::now().format("%Y").to_string();
                }
                _ => {}
            }
        }
        ctx.set_theme(if *i < 4 || matches!(*i, 13 | 15 | 16 | 18 | 20) {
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
                format!("detail-{}.png", details[*i - 8])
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
fn pane(ui: &mut Ui, rect: Rect, id: impl std::hash::Hash + std::fmt::Debug) -> Ui {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child
}
fn split(ui: &mut Ui, ratio: f32) -> (Ui, Ui) {
    let c = colors(ui);
    let r = ui.available_rect_before_wrap().shrink(1.);
    let x = (r.left() + ratio * r.width()).round();
    ui.painter().rect(
        r,
        9,
        c.surface,
        Stroke::new(1., c.border),
        StrokeKind::Inside,
    );
    rule(ui, pos2(x, r.top()), pos2(x, r.bottom()));
    (
        pane(
            ui,
            Rect::from_min_max(r.min + vec2(1., 1.), pos2(x - 1., r.bottom() - 1.)),
            "catalog",
        ),
        pane(
            ui,
            Rect::from_min_max(pos2(x + 1., r.top()), r.max - vec2(1., 1.)).shrink2(vec2(18., 14.)),
            "reader",
        ),
    )
}
fn item(ui: &mut Ui, height: f32, selected: bool) -> (Rect, egui::Response) {
    let c = colors(ui);
    let (r, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::click());
    if selected || response.hovered() {
        ui.painter()
            .rect_filled(r, 5, if selected { c.tint } else { c.hover });
    }
    if selected {
        ui.painter().rect_filled(
            Rect::from_min_size(r.min, vec2(3., r.height())),
            2,
            c.primary,
        );
    }
    (r, response.on_hover_cursor(egui::CursorIcon::PointingHand))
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
    line(ui, rect.left_center(), width, s, font.clone(), color);
    if ui.painter().layout_no_wrap(s.into(), font, color).size().x > width {
        hover.on_hover_text(s);
    }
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
        .truncate()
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
        ui.spacing_mut().item_spacing.y = 8.;
        for l in text.lines() {
            if l.starts_with('#') {
                ui.add_space(6.);
                ui.label(strong(
                    ui,
                    l.trim_start_matches('#').trim(),
                    if l.starts_with("# ") { 20. } else { 18. },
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
    g["last"] =
        json!(trellis_local::storage::read_text(&v.state().join("last-sync.txt"), 128).ok());
    if g["git"] == true {
        match Sync::new(v).remote() {
            Ok(url) => {
                g["url"] = json!(url);
                if v.root.join(".git").is_dir() {
                    if let Err(e) = git_sync::check_identity(&v.root) {
                        g["identity_error"] = json!(e.to_string());
                    }
                }
            }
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
    // Cancellation must reload disk even when the job loses a race with
    // publication. A deliberately stale view must not survive the stop.
    let totals = work.lib.totals();
    work.lib = Default::default();
    work.controlled("扫描本机记录", |_, _, ctl| {
        ctl.state.lock().unwrap().scanning = true;
        ctl.cancel.store(true, Ordering::Relaxed);
        ctl.check()?;
        unreachable!()
    });
    while work.job.is_some() {
        ensure!(Instant::now() < end, "取消后未完成回滚");
        std::thread::sleep(Duration::from_millis(20));
        work.poll(&ctx, &mut m);
    }
    ensure!(work.lib.totals() == totals, "取消后统计未恢复");
    Ok(())
}
#[test]
fn combined_counts_use_all_vault_rows() {
    let mut lib = Library::default();
    let b = Batch {
        sessions: vec![Default::default()],
        artifacts: vec![Default::default(); 2],
        memories: vec![Default::default(); 3],
        capabilities: vec![
            vault::Capability {
                kind: "skill".into(),
                ..Default::default()
            };
            4
        ],
        ..Default::default()
    };
    lib.devices = vec![("a".into(), b.clone()), ("b".into(), b)];
    let totals = lib.totals();
    for expected in ["2 个会话", "4 个产物引用", "6 条原生记忆", "8 项 Skill"] {
        assert!(totals.contains(expected));
    }
}
