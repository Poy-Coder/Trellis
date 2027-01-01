//! The Hub can acknowledge a notice while the desktop remains open. Only
//! reread the small local ledgers here, never rescan clients on a timer.
use super::*;
use std::time::SystemTime;

type Stamp = (NaiveDate, Vec<Option<(SystemTime, u64)>>);
struct Update {
    stamp: Stamp,
    notices: Vec<Notice>,
    assigned: Vec<cleanup::Assigned>,
    entries: Vec<cleanup::Entry>,
    scopes: Vec<cleanup::RuleScope>,
    warnings: Vec<String>,
}
impl Update {
    fn read(v: Vault, previous: Option<Stamp>) -> Result<Option<Self>> {
        let box_dir = v.state().join("quarantine");
        let mut stamp = vec![];
        for path in [
            v.slot(&v.device)?.join("cleanup-ledger.jsonl"),
            box_dir.join("manifest.json"),
            box_dir.join("pending.json"),
            box_dir.join("notice-rules.json"),
        ] {
            stamp.push(match std::fs::symlink_metadata(path) {
                Ok(meta) => Some((meta.modified()?, meta.len())),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e.into()),
            });
        }
        let stamp = (Local::now().date_naive(), stamp);
        if previous.as_ref() == Some(&stamp) {
            return Ok(None);
        }
        let engine = Engine::new(&v)?;
        let scopes = engine.rule_scopes();
        let warnings = match &scopes {
            Ok(s) if !s.is_empty() => engine
                .maintain_rules()
                .unwrap_or_else(|e| vec![format!("无法维护项目规则 · {e}")]),
            Ok(_) => vec![],
            Err(_) => vec!["项目规则同步范围读取失败，未修改规则".into()],
        };
        Ok(Some(Self {
            stamp,
            notices: v.ledger()?,
            assigned: engine.assigned()?,
            entries: engine.entries()?,
            scopes: scopes.unwrap_or_default(),
            warnings,
        }))
    }
}

#[derive(Default)]
pub(super) struct Tracker {
    stamp: Option<Stamp>,
    checked: Option<Instant>,
    reader: Option<std::thread::JoinHandle<Result<Option<Update>>>>,
    warnings: Vec<String>,
}
impl Work {
    pub(super) fn watch_notices(&mut self, m: &mut Messages) {
        let t = &mut self.tracker;
        if self.job.is_some() {
            *t = Tracker::default();
            return;
        }
        if let Some(reader) = t.reader.take() {
            if !reader.is_finished() {
                t.reader = Some(reader);
                return;
            }
            match reader.join() {
                Ok(Ok(Some(data))) => {
                    t.stamp = Some(data.stamp);
                    t.warnings = data.warnings;
                    if !t.warnings.is_empty() {
                        m.error("部分项目规则未更新，请查看清理告知追踪");
                    }
                    let lib = Arc::make_mut(&mut self.lib);
                    let id = &self.vault.device;
                    lib.notices.retain(|(d, _)| d != id);
                    lib.notices
                        .extend(data.notices.into_iter().map(|n| (id.clone(), n)));
                    lib.entries = data.entries;
                    lib.scopes = data.scopes;
                    lib.assigned = data.assigned;
                }
                Ok(Ok(None)) => {}
                _ => m.error("读取清理账本失败，仍展示上次结果"),
            }
        }
        if t.checked
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(2))
        {
            let v = self.vault.clone();
            let stamp = t.stamp.clone();
            t.checked = Some(Instant::now());
            t.reader = Some(std::thread::spawn(move || Update::read(v, stamp)));
        }
    }

    pub(super) fn track_notices(&mut self, ui: &mut Ui, m: &mut Messages) {
        let lib = self.lib.clone();
        let c = colors(ui);
        if !self.app.demo {
            self.project_rules(ui, m);
        }
        if !lib.assigned.is_empty() {
            card(ui, |ui| {
                ui.heading("已派回 · 等待原端核对");
                for pending in lib.assigned.iter().rev() {
                    let p = &pending.item;
                    let Some(agent) = p.owner.as_deref() else {
                        continue;
                    };
                    ui.separator();
                    ui.strong(format!("{} · {}", client(agent), p.name));
                    ui.weak(format!("{}  ·  {}", stamp(&pending.at), p.target.display()));
                    if let Some(path) = &p.replacement {
                        ui.label(format!("指定替代稿 · {path}"));
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(self.job.is_none(), egui::Button::new("复制清单"))
                            .clicked()
                        {
                            let id = pending.id.clone();
                            self.start("复制核对清单", move |_, v| {
                                let info = Engine::new(v)?.copy_and_jump(&id)?;
                                Ok(Change {
                                    copy: field(&info, "text").to_owned(),
                                    ..Change::say("已复制清单，等待原端核对")
                                })
                            });
                        }
                        if let Some(session) = p.sessions.first() {
                            self.notice_jump(
                                ui,
                                m,
                                &self.vault.device.clone(),
                                agent,
                                session,
                                &pending.at,
                            );
                        }
                        if !trellis_local::supports_mcp(agent)
                            && ui
                                .add_enabled(self.job.is_none(), egui::Button::new("复核处理结果"))
                                .on_hover_text("在原端处理后，核对本机文件和备份状态")
                                .clicked()
                        {
                            let (agent, id) = (agent.to_owned(), pending.id.clone());
                            self.start("复核原端处理结果", move |app, v| {
                                ensure!(
                                    Engine::new(v)?.verify_manual(&agent, &id)?,
                                    "未能核实清单已完成，保留待核对状态"
                                );
                                Change::reload(app, v, "已核对本机结果")
                            });
                        }
                    });
                }
            });
        }
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading("清理告知追踪");
                if ui
                    .add_enabled(self.job.is_none(), egui::Button::new("刷新"))
                    .clicked()
                {
                    self.refresh(false);
                }
                if lib.notices.iter().any(|(d, n)| {
                    d == &self.vault.device && !n.restored && !n.stale_memory_refs.is_empty()
                }) {
                    self.model_picker(ui);
                }
            });
            let mut notices = lib
                .notices
                .iter()
                .filter(|(_, n)| !n.restored)
                .collect::<Vec<_>>();
            notices.sort_by_key(|(_, n)| std::cmp::Reverse(&n.at));
            if notices.is_empty() {
                ui.weak("暂无清理告知");
            }
            for (d, n) in notices {
                ui.separator();
                ui.strong(format!("{} · {}", self.label(d), n.target));
                if !n.reason.is_empty() {
                    let why = n.reason.split('、').map(str::to_owned).collect::<Vec<_>>();
                    ui.weak(format!(
                        "{} · {}",
                        stamp(&n.at),
                        housekeeping::describe_for(&n.kind, &why)
                    ));
                }
                if let Some(path) = &n.replacement {
                    ui.colored_label(c.success, format!("指定替代稿 · {path}"));
                }
                if n.agents.is_empty() {
                    ui.weak("未发现需要告知的原端");
                }
                for a in &n.agents {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(client(a));
                        if let Some(ack) = n.acknowledgements.get(a) {
                            let label = if ack["locally_verified"] == true {
                                "本机已复核处理结果"
                            } else if ack["manual"] == true {
                                "已手动告知"
                            } else if ack["memory_updated"] == true {
                                "已获知 · 原端报告记忆已更新"
                            } else {
                                "已获知"
                            };
                            ui.colored_label(c.success, label)
                                .on_hover_text(stamp(field(ack, "at")));
                        } else if trellis_local::supports_mcp(a) {
                            ui.colored_label(c.warn, "待下次会话送达");
                        } else {
                            ui.weak("需手动转达");
                            if d == &self.vault.device
                                && ui
                                    .add_enabled(
                                        self.job.is_none(),
                                        egui::Button::new("标记已告知"),
                                    )
                                    .on_hover_text("已在原端告知后手动标记，不表示记忆已修改")
                                    .clicked()
                            {
                                let (agent, id) = (a.clone(), n.id.clone());
                                self.start("记录手动告知", move |app, v| {
                                    v.mark_informed(&agent, &id)?;
                                    Change::reload(app, v, "已记录手动告知")
                                });
                            }
                        }
                        if ui.button("复制告知").clicked() {
                            m.copy(ui, cleanup::message(n));
                        }
                        if let Some(source) = cleanup::jump(n, a) {
                            self.notice_jump(ui, m, d, a, field(&source, "session"), &n.at);
                        }
                    });
                }
                if !n.stale_memory_refs.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.weak(format!("{} 处记忆引用", n.stale_memory_refs.len()));
                        if d == &self.vault.device
                            && ui
                                .add_enabled(self.job.is_none(), egui::Button::new("预览引用核查"))
                                .on_hover_text(
                                    "核对摘录后由模型区分现行指令和历史描述，不写入客户端记忆",
                                )
                                .clicked()
                        {
                            self.prepare(Input::Stale {
                                cleanup_id: n.id.clone(),
                            });
                        }
                    });
                    for r in &n.stale_memory_refs {
                        let state = match r["model_stale"].as_bool() {
                            Some(true) => "模型判断可能过时",
                            Some(false) => "模型判断为历史描述",
                            None => "待核查",
                        };
                        ui.weak(format!(
                            "{} · {} 第 {} 行 · {state}  {}",
                            client(field(r, "agent")),
                            field(r, "path"),
                            r["line"],
                            field(r, "reason")
                        ));
                    }
                }
            }
        });
    }

    fn project_rules(&mut self, ui: &mut Ui, m: &mut Messages) {
        let lib = self.lib.clone();
        let title = match lib.scopes.len() {
            0 => "项目规则告知 · 未开启".into(),
            n => format!("项目规则告知 · 已开启 {n} 个项目"),
        };
        for warning in &self.tracker.warnings {
            ui.colored_label(colors(ui).warn, warning);
        }
        egui::CollapsingHeader::new(title).id_salt("project-rules").show(ui, |ui| {
            ui.weak("仅本机生效。维护已有 AGENTS.md 或 CLAUDE.md 中的清理片段，最多保留 14 天内最近 10 条。不会创建规则文件。");
            for scope in &lib.scopes {
                ui.separator();
                ui.label(scope.project.display().to_string());
                ui.weak(scope.files.join("、"));
                ui.add_enabled_ui(self.job.is_none(), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (clear, label) in [(true, "清除片段并关闭"), (false, "仅关闭同步")] {
                            if ui.button(label).clicked() {
                                let scope = scope.clone();
                                self.start(label, move |app, v| {
                                    let n = Engine::new(v)?.stop_rules(&scope, clear)?;
                                    let msg = if clear {format!("已关闭同步，已清除 {n} 个规则片段")} else {"已关闭同步，保留已有片段".into()};
                                    Change::reload(app, v, msg)
                                });
                            }
                        }
                    });
                });
            }
            ui.separator();
            ui.add_enabled_ui(self.job.is_none(), |ui| {
                if let Some(plan) = self.clean.rules_preview.as_ref() {
                    ui.strong(plan.scope.project.display().to_string());
                    ui.label(format!("仅允许更新 {}", plan.scope.files.join("、")));
                    if plan.lines.is_empty() {
                        ui.weak("当前没有适用的清理记录。开启后，新的告知会自动写入以上文件。");
                    }
                    for line in &plan.lines {
                        ui.label(line);
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("确认开启并更新").clicked() {
                            let plan = self.clean.rules_preview.take().unwrap();
                            self.start("开启项目规则告知", move |app, v| {
                                let n = Engine::new(v)?.enable_rules(&plan)?;
                                Change::reload(app, v, format!("已开启项目规则告知，更新了 {n} 个文件"))
                            });
                        }
                        if ui.button("取消").clicked() {
                            self.clean.rules_preview = None;
                        }
                    });
                } else if ui.button("选择项目并预览").clicked() {
                    if let Some(root) = pick(m) {
                        self.start("核对已有规则", move |_, v| {
                            Ok(Change {
                                rules_preview: Some(Engine::new(v)?.preview_rules(&root)?),
                                ..Default::default()
                            })
                        });
                    }
                }
            });
        });
    }
    fn notice_jump(
        &mut self,
        ui: &mut Ui,
        m: &mut Messages,
        device: &str,
        agent: &str,
        session: &str,
        date: &str,
    ) {
        if !session.is_empty()
            && ui
                .add_enabled(self.job.is_none(), egui::Button::new("定位原会话"))
                .clicked()
        {
            self.jump(
                ui,
                m,
                &SourceRef {
                    device: device.into(),
                    agent: agent.into(),
                    session_id: session.into(),
                    date: date.into(),
                },
            );
        }
    }
}
