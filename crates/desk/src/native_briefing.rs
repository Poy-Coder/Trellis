//! Decision rows point to the existing views. The second tab only reports
//! observations already in the snapshot, without starting a scan.
use super::*;
use attention::Need;

impl Screen {
    pub(super) fn decisions(&mut self, ui: &mut Ui, busy: bool, send: &mut Option<Action>) {
        let snapshot = self.snapshot.clone();
        let now = chrono::Utc::now().timestamp_millis();
        let needs = &snapshot.brief.needs;
        let active = snapshot.brief.active(now);
        let preview = self.has_preview();
        if preview {
            card(ui, |ui| {
                title(ui, "模型请求读取本机记录");
                ui.label("核对摘录后再决定是否发送。");
                if action(ui, "查看发送内容") {
                    self.assistant.open_chat(false);
                }
            });
        }
        if !preview && active.is_empty() {
            card(ui, |ui| {
                empty(
                    ui,
                    Glyph::Check,
                    if snapshot.data.is_null() {
                        "正在读取工作记录"
                    } else {
                        "暂无需要你处理的事项"
                    },
                );
                if ui.link("查看已整理的内容").clicked() {
                    self.assistant.show(1);
                }
            });
        }
        for (i, n) in active.into_iter().enumerate() {
            self.decision_row(ui, i, n, now, busy, send);
        }
        let older = needs.iter().enumerate()
            .filter(|(_, n)| n.old_review(now) && !n.paused(now))
            .collect::<Vec<_>>();
        if !older.is_empty() {
            ui.collapsing(format!("较早待验收 · {}", older.iter().map(|(_, n)| n.count).sum::<usize>()), |ui| {
                let mut sources = std::collections::BTreeMap::new();
                for (i, n) in older {
                    sources.entry(n.source_group()).or_insert_with(Vec::new).push((i, n));
                }
                for ((agent, source), group) in sources {
                    if group.len() == 1 {
                        let (i, n) = group[0];
                        self.decision_row(ui, needs.len() + i, n, now, busy, send);
                    } else {
                        let name = client_name(&snapshot.data["hub"], agent);
                        ui.push_id(("old-source", agent, source), |ui| {
                            ui.collapsing(format!("{name} · {} 项", group.len()), |ui| {
                                for (i, n) in group {
                                    self.decision_row(ui, needs.len() + i, n, now, busy, send);
                                }
                            });
                        });
                    }
                }
            });
        }
        let deferred = needs.iter().filter(|n| n.paused(now)).count();
        if deferred > 0 {
            ui.collapsing(format!("已收起 · {deferred}"), |ui| {
                for (i, n) in needs.iter().enumerate().filter(|(_, n)| n.paused(now)) {
                    self.decision_row(ui, i, n, now, busy, send);
                }
            });
        }
    }

    fn decision_row(
        &mut self,
        ui: &mut Ui,
        i: usize,
        n: &Need,
        now: i64,
        busy: bool,
        send: &mut Option<Action>,
    ) {
        let h = &self.snapshot.data["hub"];
        let c = colors(ui);
        let paused = n.paused(now);
        let brief = if n.detail.trim() == n.title.trim() {
            ""
        } else {
            n.detail.trim()
        };
        let row = ui
            .allocate_space(vec2(
                ui.available_width(),
                if brief.is_empty() { 82. } else { 104. },
            ))
            .1;
        if !ui.is_rect_visible(row) {
            return;
        }
        let open = Rect::from_min_max(row.min, row.max - vec2(0., row.height() - 39.));
        let caption = if paused {
            "恢复提醒"
        } else {
            "收起一天"
        };
        let later = Rect::from_center_size(open.right_center() - vec2(46., 0.), vec2(72., 26.));
        let body = Rect::from_min_max(row.left_top() + vec2(0., 38.), row.max);
        let select = hit(ui, body, ("decision", i), &n.title);
        surface(ui, row, 12, select.hovered());
        let (fg, bg) = tint(ui, n.state);
        let g = row.min + vec2(24., 21.);
        ui.painter().circle_filled(g, 13., bg);
        icon(ui, g, n.glyph(), 15., fg);
        at(ui, g + vec2(20., 0.), n.label, weight(13.), fg);
        let x = 52. + n.label.chars().count() as f32 * 13.;
        let info = if paused {
            format!("{} 恢复", time(n.until))
        } else if n.count > 1 {
            format!("{} 项", n.count)
        } else {
            joined(&[client_name(h, &n.agent), &time(n.when)])
        };
        line(
            ui,
            row.min + vec2(x, 21.),
            row.width() - x - 92.,
            &info,
            regular(12.),
            c.muted,
        );
        if n.can_defer() {
            let res = hit(ui, later, ("defer", i), caption);
            if res.hovered() && !busy {
                ui.painter().rect_filled(later, 7, c.tint);
            }
            ui.painter().text(
                later.center(),
                Align2::CENTER_CENTER,
                caption,
                regular(12.5),
                if busy { c.soft } else { c.accent },
            );
            if res.clicked() && !busy {
                *send = n.snooze(now);
            }
            res.on_hover_text(if paused {
                "立即恢复这条提醒"
            } else {
                "24 小时后恢复提醒。内容有变化会提前出现，任务状态不变。"
            });
        }
        let left = row.min + vec2(15., 55.);
        line(
            ui,
            left,
            row.width() - 52.,
            &n.title,
            weight(15.),
            if select.hovered() { c.accent } else { c.ink },
        );
        if !brief.is_empty() {
            line(
                ui,
                left + vec2(0., 24.),
                row.width() - 52.,
                brief,
                regular(13.),
                c.muted,
            );
        }
        icon(
            ui,
            body.right_center() - vec2(20., 5.),
            Glyph::Right,
            15.,
            c.soft,
        );
        if select.clicked() {
            n.open(self, send);
        } else if select.hovered() {
            select.on_hover_text(joined(&[&n.title, brief]));
        }
    }

    pub(super) fn organized(&mut self, ui: &mut Ui, send: &mut Option<Action>) {
        let snapshot = self.snapshot.clone();
        let d = &snapshot.data;
        let a = &d["activity"];
        let brief = &snapshot.brief;
        let report = &snapshot.report;
        let last = time(stamp(&a["last"]));
        let mut jump = None;
        let mut link = |ui: &mut Ui, s: String, page, tab| {
            if ui.link(s).clicked() {
                jump = Some((page, tab));
            }
        };
        card(ui, |ui| {
            title(ui, "本机复盘");
            let policy = review_policy(d);
            meta(
                ui,
                &[
                    policy,
                    &if last.is_empty() {
                        String::new()
                    } else {
                        format!("最近核对 {last}")
                    },
                ],
            );
            if let Some(issue) = a["error"].as_str() {
                ui.colored_label(colors(ui).warn, issue);
            }
            let receipts = d["stage_receipts"].as_u64().unwrap_or(0);
            if receipts > 0 {
                ui.label(format!(
                    "根据回执收起 {receipts} 个已完成阶段，交付仍需验收。"
                ));
            }
            if brief.idle > 0 {
                link(ui, format!("{} 项工作有一段时间没推进", brief.idle), 1, 0);
            }
            link(ui, "查看复盘依据".into(), 12, 0);
        });
        if brief.runs > 0 || brief.forwards > 0 {
            card(ui, |ui| {
                title(ui, "合并重复记录");
                if brief.runs > 0 {
                    link(
                        ui,
                        format!(
                            "自动运行 · {} 次已归为 {} 组",
                            brief.runs,
                            report.routines.len()
                        ),
                        2,
                        4,
                    );
                    if brief.failed > 0 {
                        ui.colored_label(
                            colors(ui).warn,
                            format!("{} 组最近运行失败", brief.failed),
                        );
                    }
                }
                if brief.forwards > 0 {
                    link(
                        ui,
                        format!(
                            "{} 条同工作区转发已归为 {} 组",
                            brief.forwards, brief.groups
                        ),
                        2,
                        0,
                    );
                }
                meta(ui, &["仅合并显示，原记录与运行计划保持不变"]);
            });
        }
        let compared = self
            .tools
            .results
            .get("artifacts")
            .map(|a| items(&a["compared"]["sets"]).len())
            .unwrap_or_default();
        if brief.checks + brief.carried + brief.docs + brief.caps + compared > 0 {
            card(ui, |ui| {
                title(ui, "积累与清理");
                if brief.checks + brief.carried > 0 {
                    link(
                        ui,
                        format!(
                            "{} 轮有核验依据 · {} 轮有复用线索",
                            brief.checks, brief.carried
                        ),
                        LEARN,
                        0,
                    );
                }
                if brief.docs + brief.caps + compared > 0 {
                    let mut parts = vec![];
                    if brief.docs > 0 {
                        parts.push(format!("{} 条记忆与规则", brief.docs));
                    }
                    if brief.caps > 0 {
                        parts.push(format!("{} 项能力", brief.caps));
                    }
                    if compared > 0 {
                        parts.push(format!("{compared} 组重复文件"));
                    }
                    link(ui, format!("可核查 · {}", parts.join("、")), CLEAN, 0);
                }
            });
        }
        let days = items(&a["recent"]);
        if !days.is_empty() {
            card(ui, |ui| {
                title(ui, "近期变化");
                meta(ui, &["每条记录只计最近一次变化"]);
                for day in days {
                    let mut summary = Vec::new();
                    for (key, noun) in [
                        ("sessions", "会话"),
                        ("docs", "文档"),
                        ("tasks", "任务"),
                        ("files", "文件"),
                    ] {
                        let n = day[key].as_u64().unwrap_or_default();
                        if n > 0 {
                            summary.push(format!("{noun} {n}"));
                        }
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(strong(ui, text(&day["day"]), 13.));
                        ui.label(summary.join(" · "));
                    });
                }
            });
        }
        if let Some((page, tab)) = jump {
            self.assistant.hide();
            if page == 1 {
                self.filter_tasks("quiet", false, send);
            } else {
                self.visit(page, send);
                if page == 2 {
                    self.route.session_tab = tab;
                }
            }
        }
    }
}
