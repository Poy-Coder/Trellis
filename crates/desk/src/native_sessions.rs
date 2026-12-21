//! The overview and the full session list render the same local records.
use super::*;
use follow::SessionRow;

pub(in crate::window) fn linked<'a>(
    d: &'a Value,
    row: &'a SessionRow,
) -> impl Iterator<Item = Task<'a>> + 'a {
    row.linked
        .iter()
        .filter_map(|&index| items(&d["hub"]["tasks"]).get(index))
        .map(|t| Task::read(d, t))
        .filter(|t| t.status != "hidden")
}

/// Local, manually linked sessions are just as navigable as a driver session.
/// Do not match an id alone: several clients can reuse the same session id.
pub(in crate::window) fn related_sessions<'a, 'b>(
    snapshot: &'a Snapshot,
    task: &'b Task<'_>,
) -> impl Iterator<Item = &'a Value> + 'b
where
    'a: 'b,
{
    let d = &snapshot.data;
    snapshot.report.sessions.iter().filter_map(move |row| {
        let s = &d["sessions"][row.index];
        let direct = !task.sid.is_empty()
            && !task.agent.is_empty()
            && s["agent"] == task.agent
            && s["id"] == task.sid;
        (direct || linked(d, row).any(|t| t.id == task.id)).then_some(s)
    })
}
pub(in crate::window) fn session_title(s: &Value) -> &str {
    s["title"]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or("未命名会话")
}

/// A single click target for the project and its context. Keep room for the
/// session count or grouping reason even if the project name is very long.
pub(super) fn project_link(
    ui: &Ui,
    room: Rect,
    key: impl std::hash::Hash + std::fmt::Debug,
    name: &str,
    detail: &str,
) -> egui::Response {
    let c = colors(ui);
    let measure = |s: &str, font| {
        ui.painter()
            .layout_no_wrap(s.into(), font, c.body)
            .size()
            .x
            .ceil()
            .max(14.)
    };
    let available = (room.width() - 48.).max(0.);
    let note = measure(detail, regular(12.)).min(available * 0.48);
    let label = measure(name, weight(13.5)).min(available - note);
    let r = Rect::from_min_size(room.min, vec2(label + note + 48., room.height()));
    let res = hit(ui, r, key, name);
    if res.hovered() {
        ui.painter().rect_filled(r, 8, c.tint);
    }
    let start = r.left_center();
    icon(ui, start + vec2(16., 0.), Glyph::Folder, 16., c.accent);
    line(
        ui,
        start + vec2(30., 0.),
        label,
        name,
        weight(13.5),
        if res.hovered() { c.accent } else { c.ink },
    );
    line(
        ui,
        start + vec2(38. + label, 0.),
        note,
        detail,
        regular(12.),
        c.muted,
    );
    res.on_hover_text(joined(&[name, detail]))
}

fn in_tab(snapshot: &Snapshot, row: &SessionRow, tab: usize) -> bool {
    match tab {
        1 => follow::is_active(&snapshot.data["sessions"][row.index]),
        2 => linked(&snapshot.data, row).next().is_some(),
        3 => row.pinned,
        4 => row.routine,
        5 => follow::needs_reply(&snapshot.data["sessions"][row.index]),
        _ => true,
    }
}
/// Use the activity timestamp, even when older pinned rows appear first in
/// the full list. Only fall back to child sessions if there are no parents.
pub(in crate::window) fn recent(
    snapshot: &Snapshot,
    tab: usize,
) -> impl Iterator<Item = &SessionRow> {
    let rows = &snapshot.report.sessions;
    let hide_children = tab == 0 && rows.iter().any(|r| !r.routine && !r.background);
    snapshot
        .report
        .recent
        .iter()
        .map(|&i| &rows[i])
        .filter(move |r| {
            !r.routine
                && r.forwards != Some(0)
                && (!hide_children || !r.background)
                && in_tab(snapshot, r, tab)
        })
}
impl Route {
    fn child_count(&self, snapshot: &Snapshot, q: &str) -> usize {
        if self.session_tab != 0
            || self.forward_group.is_some()
            || !self.source_filter.is_empty()
            || !q.is_empty()
        {
            return 0;
        }
        let rows = &snapshot.report.sessions;
        let n = rows.iter().filter(|r| r.background).count();
        if n < rows.iter().filter(|row| !row.routine).count() {
            n
        } else {
            0
        }
    }
    pub(in crate::window) fn sessions<'a, 'b>(
        &'b self,
        snapshot: &'a Snapshot,
        q: &'b str,
    ) -> impl Iterator<Item = &'a SessionRow> + 'b
    where
        'a: 'b,
    {
        let d = &snapshot.data;
        let hidden = !self.show_children && self.child_count(snapshot, q) > 0;
        snapshot.report.sessions.iter().filter(move |row| {
            let s = &d["sessions"][row.index];
            if let Some((client, id)) = &self.session_focus {
                return s["agent"] == *client && s["id"] == *id;
            }
            let agent = text(&s["agent"]);
            if let Some((source, area)) = &self.forward_group {
                if row.forwards.is_none() || agent != source || s["workspace"] != *area {
                    return false;
                }
            } else if q.is_empty() && row.forwards == Some(0) {
                return false;
            }
            !(hidden && row.background)
                && (!row.routine || self.session_tab == 4 || self.session_tab == 0 && !q.is_empty())
                && (self.session_tab != 4
                    || self
                        .routine_group
                        .as_ref()
                        .is_none_or(|(agent, key)| s["agent"] == *agent && s["routine"] == *key))
                && (self.source_filter.is_empty() || self.source_filter == agent)
                && in_tab(snapshot, row, self.session_tab)
                && match_query(
                    q,
                    &[
                        agent,
                        client_name(&d["hub"], agent),
                        text(&s["view_name"]),
                        text(&s["workspace"]),
                        text(&s["title"]),
                        if row.routine && !q.is_empty() {
                            crate::routines::label(d, agent, text(&s["routine"]))
                        } else {
                            ""
                        },
                    ],
                )
        })
    }
}
impl Screen {
    pub(in crate::window) fn session_controls(&mut self, ui: &mut Ui, d: &Value) {
        let h = &d["hub"];
        let r = ui.allocate_space(vec2(ui.available_width(), 36.)).1;
        if tabs(
            ui,
            Rect::from_min_size(r.min, vec2((r.width() - 214.).min(492.), 35.)),
            "sessions-view",
            &["全部", "执行中", "关联任务", "已关注", "自动运行", "待回复"],
            &mut self.route.session_tab,
        ) {
            self.route.routine_group = None;
            self.filter_changed();
        }
        let menu = Rect::from_center_size(r.right_center() - vec2(103., 0.), vec2(206., 34.));
        let id = &self.route.source_filter;
        let name = if id.is_empty() {
            "全部来源"
        } else {
            client_name(h, id)
        };
        let res = hit(ui, menu, "session-source", name);
        let c = colors(ui);
        ui.painter().rect(
            menu,
            8,
            c.surface,
            Stroke::new(1., if res.hovered() { c.focus } else { c.edge }),
            StrokeKind::Inside,
        );
        if id.is_empty() {
            icon(
                ui,
                menu.left_center() + vec2(19., 0.),
                Glyph::Blocks,
                16.,
                c.muted,
            );
        } else {
            logo(ui, menu.left_center() + vec2(19., 0.), 19., id);
        }
        line(
            ui,
            menu.left_center() + vec2(37., 0.),
            137.,
            name,
            regular(13.5),
            c.body,
        );
        icon(
            ui,
            menu.right_center() - vec2(17., 0.),
            Glyph::Down,
            15.,
            c.muted,
        );
        egui::Popup::menu(&res).show(|ui| {
            ui.set_width(194.);
            ui.spacing_mut().item_spacing.y = 2.;
            egui::ScrollArea::vertical()
                .max_height(295.)
                .show(ui, |ui| {
                    if ui
                        .selectable_label(self.route.source_filter.is_empty(), "全部来源")
                        .clicked()
                    {
                        self.route.routine_group = None;
                        self.route.source_filter.clear();
                        self.filter_changed();
                        ui.close();
                    }
                    for a in items(&h["agents"]).iter().chain(items(&d["feeds"])) {
                        let id = text(&a["id"]);
                        let name = text(&a["name"]);
                        let row = ui.allocate_space(vec2(ui.available_width(), 31.)).1;
                        let item = hit(ui, row, ("client", id), name);
                        if item.hovered() || self.route.source_filter == id {
                            ui.painter().rect_filled(row, 7, c.tint);
                        }
                        logo(ui, row.left_center() + vec2(15., 0.), 20., id);
                        line(
                            ui,
                            row.left_center() + vec2(33., 0.),
                            row.width() - 73.,
                            name,
                            regular(13.5),
                            c.ink,
                        );
                        if let Some(n) = d["client_roots"]["counts"][id].as_u64() {
                            right(
                                ui,
                                row.right_center() - vec2(8., 0.),
                                &n.to_string(),
                                regular(12.),
                                c.muted,
                            );
                        }
                        if item.clicked() {
                            self.route.routine_group = None;
                            self.route.source_filter = id.into();
                            self.filter_changed();
                            ui.close();
                        }
                    }
                });
        });
    }

    pub(super) fn session_line(
        &mut self,
        ui: &Ui,
        r: Rect,
        d: &Value,
        row: &SessionRow,
        send: &mut Option<Action>,
    ) {
        if !ui.is_rect_visible(r) {
            return;
        }
        let h = &d["hub"];
        let s = &d["sessions"][row.index];
        let (agent, id) = (text(&s["agent"]), text(&s["id"]));
        let task = linked(d, row).next();
        let batch = row.forwards.filter(|&n| {
            n > 1 && self.route.forward_group.is_none() && self.route.query.trim().is_empty()
        });
        let summary;
        let title = if let Some(n) = batch {
            summary = format!("{n} 条转发 · 最新一条为「{}」", session_title(s));
            summary.as_str()
        } else {
            session_title(s)
        };
        let c = colors(ui);
        let y = r.center().y;
        let wide = r.width() >= 635.;
        let pin = Rect::from_center_size(r.right_center() - vec2(27., 0.), vec2(30., 32.));
        let action_task = task
            .as_ref()
            .filter(|t| t.rank().is_some() && t.raw["desk_ref"].is_string())
            .map(|t| t.raw)
            .or_else(|| row.candidates.first().map(|&i| &d["extracted"][i]));
        let offer = action_task.filter(|_| wide);
        let edge = if offer.is_some() {
            pin.left() - 36.
        } else {
            pin.left() - 5.
        };
        let touch = Rect::from_min_max(r.min + vec2(7., 3.), pos2(edge, r.bottom() - 3.));
        let body = hit(ui, touch, ("session", agent, id), title);
        let pin_label = if batch.is_some() {
            "关注最新一条"
        } else if row.pinned {
            "取消关注"
        } else {
            "关注"
        };
        let star = hit(ui, pin, ("pin", agent, id), pin_label);
        let show = ui.rect_contains_pointer(r) || body.has_focus() || star.has_focus();
        if show {
            ui.painter()
                .rect_filled(r.shrink2(vec2(7., 3.)), 10, c.hover);
        }
        if body.clicked() {
            if batch.is_some() {
                self.enter_detail(2, send);
                self.route.forward_group = Some((agent.into(), text(&s["workspace"]).into()));
                self.filter_changed();
            } else {
                self.open_session(agent, id, send);
            }
        }
        if star.clicked() {
            *send = Some(pin_session(s, !row.pinned));
        }
        if row.pinned || show || self.route.page == 2 {
            icon(
                ui,
                pin.center(),
                Glyph::Star,
                17.,
                if row.pinned {
                    c.star
                } else if star.hovered() {
                    c.accent
                } else {
                    c.soft
                },
            );
        }
        star.on_hover_text(pin_label);
        if let Some(t) = offer {
            let active = Self::dispatched(h, text(&t["desk_ref"]));
            let caption = if active { "查看工单" } else { "派单" };
            let action = hit(
                ui,
                pin.translate(vec2(-32., 0.)),
                ("send", agent, id),
                caption,
            );
            if show || action.has_focus() || self.route.page == 2 {
                icon(
                    ui,
                    action.rect.center(),
                    Glyph::Send,
                    16.,
                    if action.hovered() { c.accent } else { c.muted },
                );
            }
            if action.on_hover_text(caption).clicked() {
                self.prepare_dispatch(t, agent, h);
            }
        }
        let end = if self.route.page == 2 && wide {
            pin.left() - 45.
        } else {
            pin.left() - 7.
        };
        let show_status = !(show && offer.is_some() && self.route.page == 0);
        let status = task
            .as_ref()
            .map(|t| t.state())
            .unwrap_or_else(|| text(&s["state"]));
        let stamped = !matches!(status, "" | "unknown" | "idle");
        if stamped && show_status {
            let fg = tint(ui, status).0;
            let label = label(status);
            let size = ui
                .painter()
                .layout_no_wrap(label.into(), regular(12.5), fg)
                .size()
                .x;
            ui.painter()
                .circle_filled(pos2(end - size - 9., y - 10.), 3.2, fg);
            right(ui, pos2(end, y - 10.), label, regular(12.5), fg);
        }
        if show_status {
            right(
                ui,
                pos2(end, y + if stamped { 12. } else { 0. }),
                &ago(&s["updated_at"]),
                regular(12.),
                c.muted,
            );
        }
        let x = r.left() + 68.;
        let max = end - x - 83.;
        logo(ui, pos2(x - 30., y), 30., agent);
        let width = max - if task.is_some() { 22. } else { 0. };
        line(
            ui,
            pos2(x, y - 11.5),
            width,
            title,
            weight(14.5),
            if body.hovered() { c.accent } else { c.ink },
        );
        if task.is_some() && width > 15. {
            let w = ui
                .painter()
                .layout_no_wrap(title.chars().take(100).collect(), weight(14.5), c.ink)
                .size()
                .x
                .min(width);
            icon(ui, pos2(x + w + 13., y - 11.), Glyph::Link, 14., c.soft);
        }
        let mut desc = client_name(h, agent).to_owned();
        let project = text(&s["view_name"]);
        if !project.is_empty() {
            desc.push_str("  ·  ");
            desc.push_str(project);
        }
        if batch.is_some() {
            desc.push_str("  ·  展开同一工作区的转发");
        }
        let detail = if let Some(t) = &task {
            if let Some(n) = t.progress() {
                desc.push_str(&format!("  ·  {n}%"));
            }
            t.note()
        } else if project.is_empty() {
            crate::delegation::workspace_label(text(&s["workspace"]))
        } else {
            ""
        };
        if !detail.is_empty() && detail != title {
            desc.push_str("  ·  ");
            desc.push_str(detail);
        }
        line(
            ui,
            pos2(x, y + 12.),
            max,
            &desc,
            regular(12.5),
            colors(ui).muted,
        );
    }

    pub(in crate::window) fn sessions(
        &mut self,
        ui: &mut Ui,
        snapshot: &Snapshot,
        q: &str,
        fits: &mut impl FnMut() -> bool,
        send: &mut Option<Action>,
    ) {
        let d = &snapshot.data;
        if (self.route.session_focus.is_some() || self.route.forward_group.is_some())
            && self.leave_detail(ui)
        {
            fits();
            return;
        }
        if self.route.session_focus.is_some() {
            fits();
            let row = self.route.sessions(snapshot, q).next();
            if let Some(row) = row {
                self.session_detail(ui, d, row, send);
            } else {
                ui.label("会话暂不可用");
            }
            return;
        }
        if self.route.forward_group.is_some() {
            title(ui, "同一工作区的单条转发");
        }
        if self.route.session_tab == 4 {
            if self.route.routine_group.is_none() {
                let filtered;
                let groups = if q.is_empty() {
                    &snapshot.report.routines
                } else {
                    filtered = follow::group_runs(
                        items(&d["sessions"]),
                        self.route.sessions(snapshot, q).map(|r| r.index),
                    );
                    &filtered
                };
                for g in groups {
                    if !self.route.source_filter.is_empty() && self.route.source_filter != g.agent {
                        continue;
                    }
                    if !fits() {
                        continue;
                    }
                    let label = crate::routines::label(d, &g.agent, &g.kind);
                    let latest = &d["sessions"][g.latest];
                    ui.push_id((&g.agent, &g.kind), |ui| {
                        card(ui, |ui| {
                            ui.horizontal(|ui| {
                                let center = ui.allocate_space(vec2(24., 24.)).1.center();
                                logo(ui, center, 20., &g.agent);
                                ui.scope(|ui| {
                                    ui.set_max_width((ui.available_width() - 270.).max(90.));
                                    ui.add(egui::Label::new(strong(ui, label, 15.)).truncate())
                                        .on_hover_text(label);
                                });
                                ui.label(format!("{} 次", g.count));
                                if g.failures > 0 {
                                    ui.colored_label(
                                        colors(ui).warn,
                                        format!("{} 次失败", g.failures),
                                    );
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.button("展开记录").clicked() {
                                            self.route.routine_group =
                                                Some((g.agent.clone(), g.kind.clone()));
                                            self.filter_changed();
                                        }
                                    },
                                );
                            });
                            meta(
                                ui,
                                &[
                                    client_name(&d["hub"], &g.agent),
                                    &format!("最近 {}", time(g.last)),
                                    crate::window::label(text(&latest["state"])),
                                    text(&latest["detail"]),
                                ],
                            );
                        })
                    });
                }
                return;
            }
            if self.route.routine_group.is_some() && back(ui, "返回自动运行") {
                self.route.routine_group = None;
                self.filter_changed();
            }
        }
        if self.route.session_tab == 0 && !q.is_empty() {
            let n = self
                .route
                .sessions(snapshot, q)
                .filter(|r| r.routine)
                .count();
            if n > 0 && fits() && ui.link(format!("另有 {n} 次自动运行 · 按组查看")).clicked()
            {
                let query = self.route.query.clone();
                let source = self.route.source_filter.clone();
                self.visit(2, send);
                self.route.query = query;
                self.route.source_filter = source;
                self.route.session_tab = 4;
                return;
            }
        }
        let children = self.route.child_count(snapshot, q);
        if children > 0
            && ui
                .link(format!(
                    "{}子会话 {children}",
                    if self.route.show_children {
                        "收起"
                    } else {
                        "展开"
                    }
                ))
                .clicked()
        {
            self.route.show_children = !self.route.show_children;
            self.filter_changed();
        }
        let matched: Vec<_> = self
            .route
            .sessions(snapshot, q)
            .filter(|row| !row.routine || self.route.session_tab == 4)
            .filter(|_| fits())
            .collect();
        if matched.is_empty() {
            return;
        }
        if self.route.page == 0 {
            title(ui, "会话");
        }
        panel(ui).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            for (i, row) in matched.iter().enumerate() {
                let r = ui.allocate_space(vec2(ui.available_width(), 75.)).1;
                if i > 0 {
                    rule(
                        ui,
                        r.left_top() + vec2(22., 0.),
                        r.right_top() - vec2(22., 0.),
                    );
                }
                self.session_line(ui, r, d, row, send);
            }
        });
    }
    fn session_detail(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        row: &SessionRow,
        send: &mut Option<Action>,
    ) {
        let h = &d["hub"];
        let s = &d["sessions"][row.index];
        let agent = text(&s["agent"]);
        let sid = text(&s["id"]);
        card(ui, |ui| {
            record_header(ui, agent, client_name(h, agent), text(&s["state"]));
            ui.label(strong(ui, session_title(s), 21.));
            let project = text(&s["view_project"]);
            let name = text(&s["view_name"]);
            let basis = text(&s["view_basis"]);
            if !project.is_empty() || !basis.is_empty() {
                let row = ui.allocate_space(vec2(ui.available_width(), 32.)).1;
                at(
                    ui,
                    row.left_center(),
                    "所属项目",
                    regular(13.),
                    colors(ui).muted,
                );
                let edit =
                    Rect::from_center_size(row.right_center() - vec2(39., 0.), vec2(78., 32.));
                let area =
                    Rect::from_min_max(row.min + vec2(62., 0.), edit.left_bottom() - vec2(8., 0.));
                if project.is_empty() {
                    line(
                        ui,
                        area.left_center(),
                        area.width(),
                        basis,
                        regular(13.),
                        colors(ui).body,
                    );
                } else if project_link(ui, area, "session-project", name, basis).clicked() {
                    self.open_project(project, send);
                }
                if !agent.is_empty()
                    && !sid.is_empty()
                    && text_link(ui, edit, "edit-session-project", "调整归属", None)
                {
                    self.edit_session_project(d, s);
                }
            }
            if s["view_issue"].is_string() {
                Self::project_evidence(ui, s);
            }
            for (key, label) in [
                ("view_user_previous", "你确认接续自"),
                ("view_user_next", "你确认的后续会话"),
                ("view_previous", "接续自"),
                ("view_next", "后续会话"),
                ("view_references", "正文提及的会话 · 未据此归组"),
            ] {
                for idx in items(&s[key]).iter().filter_map(Value::as_u64) {
                    let Some(peer) = items(&d["sessions"]).get(idx as usize) else {
                        continue;
                    };
                    let agent = text(&peer["agent"]);
                    ui.horizontal_wrapped(|ui| {
                        meta(
                            ui,
                            &[
                                label,
                                client_name(h, agent),
                                &time(stamp(&peer["updated_at"])),
                            ],
                        );
                        if link_button(ui, session_title(peer)) {
                            self.open_session(agent, text(&peer["id"]), send);
                        }
                    });
                }
            }
            self.connect_project_session(ui, d, s, send);
            self.project_suggestion(ui, d, s, send);
            let folder = text(&s["view_folder_name"]);
            meta(
                ui,
                &[
                    if folder == name { "" } else { folder },
                    &time(stamp(&s["updated_at"])),
                ],
            );
            if let Some(detail) = s["detail"]
                .as_str()
                .filter(|v| !v.is_empty() && *v != session_title(s))
            {
                ui.label(detail);
            }
            ui.horizontal_wrapped(|ui| {
                if h["server"]["demo"] != true && action(ui, "打开原端") {
                    *send = Some(("navigate", json!({"agent":agent,"session":sid})));
                }
                if ui.button("请求与上下文").clicked() {
                    *send = Some(("handoff-context", json!({"agent":agent,"session":sid})));
                }
                if ui
                    .button(if row.pinned { "取消关注" } else { "关注" })
                    .clicked()
                {
                    *send = Some(pin_session(s, !row.pinned));
                }
                ui.menu_button("更多", |ui| {
                    if ui.button("关联新任务").clicked() {
                        self.create(h, json!({"agent":agent,"session":sid}));
                        ui.close();
                    }
                    self.session_actions(ui, d, s, send);
                    if send.is_some() || self.tools.form.is_some() {
                        ui.close();
                    }
                });
            });
        });
        let mut tasks = linked(d, row).peekable();
        if tasks.peek().is_some() {
            title(ui, "关联任务");
        }
        for task in tasks {
            self.task_row(ui, h, &task, send);
        }
        for &i in &row.candidates {
            let t = &d["extracted"][i];
            ui.push_id(i, |ui| {
                ui.horizontal_wrapped(|ui| {
                    self.dispatch(ui, t, agent, h);
                    ui.label(text(&t["title"]));
                })
            });
        }
    }
}
fn pin_session(s: &Value, value: bool) -> Action {
    (
        "pin",
        json!({"agent":s["agent"],"session":s["id"],"value":value}),
    )
}
