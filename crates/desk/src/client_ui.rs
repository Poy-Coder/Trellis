use super::*;
use crate::{client_discovery, local::Startup};

#[derive(Default)]
pub(super) struct Discovery {
    pub rows: Arc<Vec<Client>>,
    pub choices: Vec<Choice>,
    pub guide: bool,
    pub pending: bool,
    loaded: bool,
    started: Option<Instant>,
    preference: Startup,
    consent: bool,
    waiting: Option<PathBuf>,
}
impl Discovery {
    pub(super) fn new(app: &App) -> Result<Self> {
        let preference = if app.demo {
            Startup::Manual
        } else {
            Startup::load(&app.local.lock().unwrap())?
        };
        Ok(Self {
            preference,
            pending: preference == Startup::Auto,
            consent: true,
            ..Default::default()
        })
    }
    pub(super) fn opened(&mut self, lib: &Library) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let empty = lib.cards.is_empty()
            && lib.notes.is_empty()
            && lib.issues.is_empty()
            && lib.devices.iter().all(|(_, b)| {
                b.sessions.is_empty()
                    && b.artifacts.is_empty()
                    && b.memories.is_empty()
                    && b.capabilities.is_empty()
            });
        self.guide = self.preference.prompt(false, empty)
    }
    pub(super) fn first(&self) -> Option<&Choice> {
        self.rows.iter().flat_map(|r| &r.candidates).next()
    }
}
impl Change {
    pub(super) fn discover(&mut self, v: &Vault) {
        match client_discovery::discover(v) {
            Ok(rows) => self.discovery = Some(rows),
            Err(e) => self.warning = format!("未能读取客户端清单 · {e}"),
        }
    }
}
fn choice_row(ui: &mut Ui, c: &Choice, dropped: bool) -> bool {
    let mut accept = false;
    inset(ui, |ui| {
        ui.label(strong(ui, &format!("{}  ·  {}", c.name, c.source), 15.));
        ui.weak(&c.evidence);
        if c.id.is_empty() {
            ui.weak("通用目录会检查 Markdown、会话索引和工具配置，并将规则保存到 agents-registry.local.json。");
        }
        ui.label(c.path.display().to_string());
        accept = primary(
            ui,
            if dropped {
                "确认接入并扫描"
            } else {
                "一键采纳并扫描"
            },
            Some(Glyph::Refresh),
        );
    });
    accept
}

impl Work {
    fn preference(&mut self, auto: bool, m: &mut Messages) -> bool {
        match Startup::save(&self.app.local.lock().unwrap(), auto) {
            Ok(v) => {
                self.clients.preference = v;
                self.clients.pending = false;
                self.clients.guide = false;
                true
            }
            Err(e) => {
                m.error(e.to_string());
                false
            }
        }
    }
    fn select_root(&mut self, id: &str, path: Option<&Path>, m: &mut Messages) {
        match self.app.command(
            "client-root",
            json!({"id":id,"path":path,"reset":path.is_none()}),
        ) {
            Ok(_) => self.refresh(true),
            Err(e) => m.error(e.to_string()),
        }
    }
    pub(super) fn client_preferences(&mut self, ui: &mut Ui, m: &mut Messages) {
        let mut auto = self.clients.preference == Startup::Auto;
        if ui
            .checkbox(&mut auto, "启动时自动增量扫描本机新记录")
            .changed()
        {
            self.preference(auto, m);
        }
        ui.weak("可直接将客户端桌面图标或真实数据文件夹拖入窗口");
    }
    pub(super) fn client_reminder(&mut self, ui: &mut Ui, m: &mut Messages) {
        let Some(c) = self.clients.first().cloned() else {
            return;
        };
        ui.horizontal_centered(|ui| {
            ui.colored_label(colors(ui).accent, format!("{} · {}", c.name, c.source));
            let text = c.path.display().to_string();
            column(
                ui,
                &text,
                (ui.available_width() - 175.).max(120.),
                regular(14.),
                colors(ui).ink,
            );
            ui.add_enabled_ui(self.job.is_none(), |ui| {
                if primary(ui, "一键采纳并补扫", Some(Glyph::Refresh)) {
                    self.select_root(&c.id, Some(&c.path), m)
                }
            });
        });
    }
    pub(super) fn client_rows(&mut self, ui: &mut Ui, m: &mut Messages) {
        let rows = self.clients.rows.clone();
        for row in rows.iter() {
            ui.push_id(&row.id, |ui| {
                let selected = crate::client_dirs::selected(&row.id);
                let counts = self.inventory.report.counts.get(&row.id).copied();
                let inv = self.inventory.clone();
                let warning = inv.report.warnings.iter().find(|w| {
                    [&row.name, &row.id].iter().any(|k| {
                        w.strip_prefix(k.as_str())
                            .is_some_and(|rest| rest.starts_with(" · ") || rest.starts_with(": "))
                    })
                });
                let error = row.restricted.as_ref().or(warning);
                let c = colors(ui);
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.label(strong(ui, &row.name, 15.));
                    if !row.candidates.is_empty() {
                        ui.colored_label(c.accent, "发现候选目录待确认");
                    } else if error.is_some() {
                        ui.colored_label(c.warn, "读取受限");
                    } else if row.roots.is_empty() {
                        ui.weak("未安装或未发现");
                    } else if self.inventory.summary.is_empty() {
                        ui.weak("已定位目录 · 尚未扫描");
                    } else if counts.is_some() {
                        ui.colored_label(c.success, "已读到真实数据");
                    } else {
                        ui.weak("未发现可读记录");
                    }
                    if let Some(n) = counts {
                        ui.label(format!(
                            "{} 个会话 · {} 条记忆 · {} 项工具",
                            n.sessions, n.memories, n.tools
                        ));
                    }
                    if ui
                        .add_enabled(self.job.is_none(), egui::Button::new("选择目录"))
                        .clicked()
                    {
                        if let Some(path) = pick(m) {
                            self.select_root(&row.id, Some(&path), m)
                        }
                    }
                    if selected.is_some()
                        && ui
                            .add_enabled(self.job.is_none(), egui::Button::new("恢复默认"))
                            .clicked()
                    {
                        self.select_root(&row.id, None, m);
                    }
                });
                for p in &row.roots {
                    ui.weak(p.display().to_string());
                }
                if let Some(e) = error.filter(|_| row.candidates.is_empty()) {
                    ui.colored_label(c.warn, e);
                }
                if !row.related.is_empty() {
                    ui.collapsing("配置中声明的附属目录", |ui| {
                        for (key, p) in &row.related {
                            ui.weak(format!("{key} · {}", p.display()));
                        }
                    });
                }
                for candidate in &row.candidates {
                    ui.add_enabled_ui(self.job.is_none(), |ui| {
                        if choice_row(ui, candidate, false) {
                            self.select_root(&candidate.id, Some(&candidate.path), m)
                        }
                    });
                }
            });
        }
    }

    fn first_scan(&mut self, ctx: &egui::Context, m: &mut Messages) {
        let mut adopt = None;
        let mut scan = false;
        let mut later = false;
        modal(ctx, "first_scan").show(ctx, |ui| {
            ui.set_width(470.);
            ui.spacing_mut().item_spacing.y = 12.;
            ui.label(strong(ui, "从本机记录开始", 22.));
            ui.label(
                "只读扫描本机 AI 客户端的记录、记忆与产物。不会修改原文件，也不会上传到外部模型。",
            );
            ui.checkbox(
                &mut self.clients.consent,
                "以后启动时自动增量扫描本机新记录",
            );
            ui.weak("可随时在「设置 → 本机客户端」更改。");
            if let Some(c) = self.clients.first() {
                egui::ScrollArea::vertical()
                    .max_height(168.)
                    .show(ui, |ui| {
                        if choice_row(ui, c, false) {
                            adopt = Some(c.clone())
                        }
                    });
                if self
                    .clients
                    .rows
                    .iter()
                    .map(|r| r.candidates.len())
                    .sum::<usize>()
                    > 1
                {
                    ui.weak("其余候选可在设置中逐项确认。");
                }
            }
            ui.horizontal(|ui| {
                scan = primary(ui, "开始扫描", Some(Glyph::Refresh));
                later = ui.button("稍后手动").clicked();
            });
        });
        if (scan || later || adopt.is_some()) && self.preference(!later && self.clients.consent, m)
        {
            if let Some(c) = adopt {
                self.select_root(&c.id, Some(&c.path), m)
            } else if scan {
                self.refresh(true)
            }
        }
    }

    fn confirm_drop(&mut self, ctx: &egui::Context, m: &mut Messages) {
        let mut accept = None;
        let result = modal(ctx, "confirm_drop").show(ctx, |ui| {
            ui.set_width(470.);
            ui.spacing_mut().item_spacing.y = 12.;
            ui.label(strong(ui, "确认接入本机目录", 21.));
            ui.weak("只读取数据，不启动程序。确认后会保存目录并扫描。");
            if self.clients.guide {
                ui.checkbox(
                    &mut self.clients.consent,
                    "以后启动时自动增量扫描本机新记录",
                );
            }
            egui::ScrollArea::vertical()
                .max_height(296.)
                .show(ui, |ui| {
                    for c in &self.clients.choices {
                        if choice_row(ui, c, true) {
                            accept = Some(c.clone())
                        }
                    }
                });
            if ui.button("取消").clicked() {
                ui.close()
            }
        });
        if result.should_close() || accept.is_some() {
            self.clients.choices.clear()
        }
        if let Some(c) = accept {
            if self.clients.guide && !self.preference(self.clients.consent, m) {
                return;
            }
            self.clients.pending = false;
            if c.id.is_empty() {
                let root = c.path;
                let selected = self.clean.root.clone();
                self.controlled("接入通用目录", move |app, v, ctl| {
                    Radar::local()?.register(v, &root)?;
                    let inventory = Inventory::scan(app, v, selected, ctl)?;
                    let mut change = Change::reload(app, v, "已接入并扫描")?;
                    change.inventory = Some(inventory);
                    Ok(change)
                });
            } else {
                self.select_root(&c.id, Some(&c.path), m)
            }
        }
    }
    pub(super) fn client_dialogs(&mut self, ui: &mut Ui, m: &mut Messages) {
        let ctx = ui.ctx().clone();
        let elapsed = self
            .clients
            .started
            .get_or_insert_with(Instant::now)
            .elapsed();
        let hover = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if let Some(p) = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_owned())) {
            self.clients.waiting = Some(p);
            self.clients.choices.clear();
        }
        if self.job.is_none() {
            if let Some(path) = self.clients.waiting.take() {
                self.controlled("识别本机目录", move |_, v, ctl| {
                    let vault = v.clone();
                    let choices =
                        ctl.read(5000, move || client_discovery::dropped(&vault, &path))?;
                    Ok(Change {
                        dropped: Some(choices),
                        ..Default::default()
                    })
                });
            } else if !self.clients.choices.is_empty() {
                self.confirm_drop(&ctx, m)
            } else if self.clients.guide {
                self.first_scan(&ctx, m)
            } else if self.clients.pending && self.clients.loaded && !hover {
                if self.clients.preference.due(self.app.demo, elapsed) {
                    self.refresh(true)
                } else {
                    ctx.request_repaint_after(Duration::from_millis(800).saturating_sub(elapsed));
                }
            }
        }
        if hover {
            let rect = ctx.content_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Tooltip,
                egui::Id::unique("drag_hint"),
            ));
            painter.rect_filled(rect, 0., Color32::from_black_alpha(60));
            painter.rect_filled(
                Rect::from_center_size(rect.center(), vec2(338., 68.)),
                14.,
                colors(ui).surface,
            );
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "松手识别客户端或数据目录",
                weight(17.),
                colors(ui).accent,
            );
        }
    }
}
