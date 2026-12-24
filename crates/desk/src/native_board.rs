//! Board, compact rows and task details share the same task view and commands.
use super::*;

fn filter(
    ui: &mut Ui,
    label: &'static str,
    width: f32,
    selected: &mut String,
    choices: &[(String, String)],
) -> bool {
    let current = choices
        .iter()
        .find(|(v, _)| v == selected)
        .map(|(_, s)| s.as_str())
        .unwrap_or(if selected.is_empty() {
            label
        } else {
            "筛选项已失效"
        });
    egui::ComboBox::from_id_salt(label)
        .width(width)
        .selected_text(current)
        .truncate()
        .show_ui(ui, |ui| {
            let mut changed = ui
                .selectable_value(selected, String::new(), label)
                .changed();
            for (id, n) in choices {
                changed |= ui.selectable_value(selected, id.clone(), n).changed();
            }
            changed
        })
        .inner
        .unwrap_or(false)
}

const BOARD_LANES: [TaskStatus; 4] = [
    TaskStatus::Todo,
    TaskStatus::Doing,
    TaskStatus::Review,
    TaskStatus::Done,
];

fn lane(t: &Task<'_>) -> usize {
    BOARD_LANES
        .iter()
        .position(|s| s.as_str() == t.status)
        .unwrap_or(0)
}

fn fill_for(ui: &Ui, state: &str) -> Color32 {
    match state {
        "doing" => colors(ui).accent,
        "done" => rgb(0x1eb88b),
        "review" => rgb(0xe2a133),
        "blocked" => colors(ui).danger,
        _ => colors(ui).soft,
    }
}

fn meter(ui: &Ui, area: Rect, task: &Task<'_>) {
    let Some(value) = task.progress() else { return };
    let bar = Rect::from_min_size(
        area.left_center() - vec2(0., 2.),
        vec2((area.width() - 40.).max(0.), 4.),
    );
    let color = fill_for(ui, task.state());
    ui.painter().rect_filled(bar, 4, colors(ui).inset);
    if value > 0 {
        ui.painter().rect_filled(
            Rect::from_min_max(
                bar.min,
                pos2(bar.left() + bar.width() * value as f32 / 100., bar.bottom()),
            ),
            4,
            color,
        );
    }
    right(
        ui,
        area.right_center(),
        &format!("{value}%"),
        regular(12.),
        tint(ui, task.state()).0,
    );
}

fn paragraph(
    ui: &Ui,
    width: f32,
    s: &str,
    font: egui::FontId,
    color: Color32,
) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(
        s.lines().next().unwrap_or_default().trim().into(),
        font,
        color,
        width,
    );
    job.wrap.max_rows = 2;
    job.wrap.break_anywhere = false;
    ui.painter().layout_job(job)
}

fn priority(ui: &Ui, t: &Task<'_>) -> Option<(&'static str, Color32, Color32)> {
    match text(&t.raw["priority"]) {
        "urgent" => Some(("紧急", colors(ui).danger, tint(ui, "blocked").1)),
        "high" => Some(("高优先级", colors(ui).warn, tint(ui, "review").1)),
        "medium" => Some(("中优先级", colors(ui).muted, colors(ui).canvas)),
        "low" => Some(("低优先级", colors(ui).muted, colors(ui).canvas)),
        _ => None,
    }
}

struct DragTask {
    id: String,
    status: String,
    updated: String,
}

impl Screen {
    fn drop_task(&mut self, ui: &Ui, response: &egui::Response, state: &str, tasks: &[Task<'_>]) {
        #[cfg(test)]
        crate::window::interactions::track(ui, &("lane", state), response.rect);
        if let Some(payload) = response.dnd_hover_payload::<DragTask>() {
            if payload.status != state {
                ui.painter().rect_stroke(
                    response.rect.expand(3.),
                    10,
                    Stroke::new(1.5, colors(ui).accent),
                    StrokeKind::Inside,
                );
            }
        }
        if let Some(payload) = response.dnd_release_payload::<DragTask>() {
            if let Some(task) = tasks.iter().find(|t| {
                t.id == payload.id
                    && t.status == payload.status
                    && text(&t.raw["updated_at"]) == payload.updated
            }) {
                self.change_status(task, state);
            }
        }
    }

    pub(in crate::window) fn board_filters(&mut self, ui: &mut Ui, d: &Value) {
        let h = &d["hub"];
        let mut agents = options(&h["agents"], "name");
        agents.extend(options(&d["feeds"], "name"));
        let projects = matching_projects(d, "")
            .map(|p| (text(&p["id"]).to_owned(), project_label(p)))
            .collect::<Options>();
        let states = filter_states()
            .chain(std::iter::once("quiet"))
            .map(|state| (state.into(), label(state).into()))
            .collect::<Options>();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 12.;
            ui.spacing_mut().interact_size.y = 35.;
            let mut changed = filter(
                ui,
                "全部项目",
                152.,
                &mut self.route.board.project,
                &projects,
            );
            changed |= filter(
                ui,
                "全部 Agent",
                140.,
                &mut self.route.board.task_agent,
                &agents,
            );
            if filter(ui, "全部状态", 115., &mut self.route.board.status, &states) {
                self.route.show_status();
                changed = true;
            }
            if !items(&d["extracted"]).is_empty() {
                changed |= filter(
                    ui,
                    "全部来源",
                    115.,
                    &mut self.route.board.origin,
                    &names(&[("hub", "中枢任务"), ("local", "会话任务")]),
                );
            }
            if changed {
                self.filter_changed();
            }
            let add = ui.allocate_space(vec2(105., 35.)).1;
            if secondary(ui, add, "new-project", "新建项目", Glyph::Folder) {
                self.new_project();
            }
        });
        // These destinations stay reachable when the board is scrolled, without
        // compressing the four everyday lanes or adding inactive work to them.
        if !self.route.list_mode && self.route.board.status.is_empty() {
            let q = self.route.query.trim().to_lowercase();
            let rows = self.route.tasks(d, &q).collect::<Vec<_>>();
            let mut choice = None;
            ui.horizontal(|ui| {
                for state in [TaskStatus::Shelved, TaskStatus::Abandoned] {
                    let n = rows.iter().filter(|t| t.state() == state.as_str()).count();
                    let response = ui.add_sized(
                        [118., 30.],
                        egui::Button::new(format!("{}  {n}", state.label())),
                    );
                    if response.clicked() {
                        choice = Some(state.as_str());
                    }
                    self.drop_task(ui, &response, state.as_str(), &rows);
                }
                let n = rows.iter().filter(|t| t.idle.is_some()).count();
                if n > 0
                    && ui
                        .add_sized([138., 30.], egui::Button::new(format!("30 天未更新  {n}")))
                        .on_hover_text("查看久未更新的任务，保持原状态")
                        .clicked()
                {
                    choice = Some("quiet");
                }
                meta(ui, &["拖入搁置或放弃，点击查看"]);
            });
            if let Some(state) = choice {
                self.filter_tasks(state, true, &mut None);
            }
        }
        if self.route.board.status == "quiet" {
            meta(
                ui,
                &["任务和关联会话至少 30 天未更新。已跳过有手动标记、长期维护或需回复的事项。"],
            );
        }
        ui.add_space(2.);
    }

    pub(in crate::window) fn tasks(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        q: &str,
        fits: &mut impl FnMut() -> bool,
        send: &mut Option<Action>,
    ) {
        let h = &d["hub"];
        if !self.route.task_focus.is_empty() {
            fits();
            if self.leave_detail(ui) {
                return;
            }
            let focused = self.route.tasks(d, q).next();
            if let Some(task) = focused {
                self.task_detail(ui, d, &task, send);
            } else {
                ui.label("任务已不可用");
            }
            return;
        }
        let global = self.route.page == 0;
        if !global && self.route.board.project.is_empty() {
            relation_hints(ui, d, q, "follow");
        }
        let as_list = global || self.route.list_mode;
        let mut counts = [0_usize; BOARD_LANES.len()];
        let mut visible = Vec::new();
        let mut limit = 0;
        // Preserve manual order in the Hub and show the most recent work from
        // clients before older imports, even across the first page boundary.
        let mut rows: Vec<_> = self
            .route
            .tasks(d, q)
            .filter(|t| as_list || !stopped(t.state()))
            .collect();
        rows.sort_by_cached_key(|t| {
            (
                t.state() != "blocked",
                matches!(t.state(), "done" | "shelved" | "abandoned"),
                std::cmp::Reverse(if self.route.board.status == "quiet" {
                    t.idle
                } else {
                    None
                }),
                stopped(t.state()),
                t.state() == "unsure",
                !t.hub,
                std::cmp::Reverse(if t.hub {
                    0
                } else {
                    stamp(&t.raw["updated_at"])
                }),
            )
        });
        let pending = rows.iter().any(|t| t.status == "unsure");
        let mut lanes: [Vec<Task<'_>>; BOARD_LANES.len()] = Default::default();
        for t in rows {
            let current = lane(&t);
            counts[current] += 1;
            let include = fits();
            limit += usize::from(include);
            if as_list {
                if include {
                    visible.push(t);
                }
            } else if lanes[current].len() < limit {
                lanes[current].push(t);
            }
        }
        if limit == 0 {
            return;
        }
        if as_list {
            if global {
                title(ui, "任务");
            }
            for task in &visible {
                self.task_row(ui, h, task, send);
            }
            return;
        }
        // Interleave to keep every nonempty lane visible on the first page.
        let mut lanes = lanes.map(Vec::into_iter);
        while visible.len() < limit {
            let previous = visible.len();
            for tasks in &mut lanes {
                if let Some(t) = tasks.next() {
                    visible.push(t);
                }
                if visible.len() >= limit {
                    break;
                }
            }
            if visible.len() == previous {
                break;
            }
        }
        // Keep titles legible when the window cannot fit four lanes.
        egui::ScrollArea::horizontal()
            .id_salt("lanes")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.set_min_width(744.);
                ui.spacing_mut().item_spacing.x = 16.;
                ui.columns(BOARD_LANES.len(), |columns| {
                    for (i, ui) in columns.iter_mut().enumerate() {
                        let (state, name) = (BOARD_LANES[i].as_str(), BOARD_LANES[i].label());
                        let name = if i == 0 && pending {
                            "待办与待确认"
                        } else {
                            name
                        };
                        let c = colors(ui);
                        let (color, background) = tint(ui, state);
                        let head = ui.allocate_space(vec2(ui.available_width(), 40.)).1;
                        let mark = head.left_center() + vec2(14., 0.);
                        ui.painter().rect_filled(
                            Rect::from_center_size(mark, vec2(26., 26.)),
                            8,
                            background,
                        );
                        icon(
                            ui,
                            mark,
                            [Glyph::Tray, Glyph::Clock, Glyph::Tasks, Glyph::Check][i],
                            16.,
                            color,
                        );
                        at(
                            ui,
                            head.left_center() + vec2(36., 0.),
                            name,
                            weight(15.),
                            c.ink,
                        );
                        at(
                            ui,
                            head.left_center() + vec2(46. + 15. * name.chars().count() as f32, 0.),
                            &counts[i].to_string(),
                            regular(13.),
                            c.muted,
                        );
                        ui.spacing_mut().item_spacing.y = 12.;
                        for t in visible.iter().filter(|t| lane(t) == i) {
                            self.task_tile(ui, h, t, send);
                        }
                        let min = ui.clip_rect().bottom().max(head.bottom() + 100.);
                        let target = Rect::from_min_max(
                            head.min,
                            pos2(head.right(), min.max(ui.min_rect().bottom())),
                        );
                        let drop = ui.interact(
                            target,
                            ui.scope_id().with(("lane", i)),
                            egui::Sense::hover(),
                        );
                        self.drop_task(ui, &drop, state, &visible);
                    }
                });
            });
    }

    fn task_tile(&mut self, ui: &mut Ui, h: &Value, t: &Task<'_>, send: &mut Option<Action>) {
        let id = t.id.as_ref();
        let width = ui.available_width();
        let pad = if width >= 225. { 17. } else { 13. };
        let w = width - 2. * pad;
        let c = colors(ui);
        let project = t.project(h);
        let heading = paragraph(ui, w, t.title(), weight(15.5), c.ink);
        let state = t.state();
        let note = t.note();
        let hint = if state == "blocked" {
            c.danger
        } else {
            c.muted
        };
        let sub = !note.is_empty() && note != project;
        // Preserve the complete title/note in details, but keep the lanes
        // scannable even when a source supplied a long paragraph.
        let heading = if heading.size().y > 43. {
            paragraph(ui, w, &format!("{}…", t.title().chars().take(32).collect::<String>()), weight(15.5), c.ink)
        } else { heading };
        let progress = matches!(t.progress(), Some(1..=99));
        let height = 47.
            + heading.size().y
            + if sub { 23. } else { 0. }
            + if progress { 29. } else { 0. }
            + 58.;
        let r = ui.allocate_space(vec2(width, height.ceil())).1;
        if !ui.is_rect_visible(r.expand(2.)) {
            return;
        }
        let p = ui.painter();
        let x = r.left() + pad;
        let end = r.right() - pad;
        let head_y = r.top() + 24.;
        let body = Rect::from_min_max(r.min + vec2(3., 40.), r.max - vec2(3., 40.));
        let detail = hit(ui, body, ("task", id), t.title());
        surface(ui, r, 14, detail.hovered());
        let active = t.pause.is_null();
        let grip = Rect::from_center_size(pos2(x + 6., head_y), vec2(22., 30.));
        if active {
            #[cfg(test)]
            crate::window::interactions::track(ui, &("drag", id), grip);
            let drag = ui
                .interact(grip, ui.scope_id().with(("drag", id)), egui::Sense::drag())
                .on_hover_cursor(egui::CursorIcon::Grab);
            icon(
                ui,
                grip.center(),
                Glyph::Grip,
                15.,
                if drag.hovered() {
                    colors(ui).accent
                } else {
                    colors(ui).soft
                },
            );
            if drag.drag_started() {
                drag.dnd_set_drag_payload(DragTask {
                    id: id.to_string(),
                    status: t.status.into(),
                    updated: text(&t.raw["updated_at"]).into(),
                });
            }
            if drag.dragged() {
                if let Some(point) = ui.ctx().pointer_interact_pos() {
                    let overlay = ui
                        .ctx()
                        .layer_painter(egui::LayerId::new(egui::Order::Tooltip, drag.id));
                    let halo = Rect::from_center_size(point - vec2(0., 26.), vec2(166., 36.));
                    overlay.rect(
                        halo,
                        8,
                        colors(ui).surface,
                        Stroke::new(1., colors(ui).accent),
                        StrokeKind::Inside,
                    );
                    let short: String = t.title().chars().take(10).collect();
                    overlay.text(
                        halo.center(),
                        Align2::CENTER_CENTER,
                        short,
                        weight(13.),
                        colors(ui).ink,
                    );
                }
            }
        } else {
            icon(ui, grip.center(), Glyph::Pause, 14., colors(ui).muted);
        }
        let menu = Rect::from_center_size(pos2(end - 7., head_y), vec2(28., 28.));
        let exceptional = !matches!(state, "todo" | "doing" | "review" | "done");
        if active {
            let res = arrow(ui, menu, ("status", id), "更新状态", Glyph::More);
            egui::Popup::menu(&res).show(|ui| self.status_choices(ui, t));
        }
        let left = x + 22.;
        let mut last = menu.left() - 5.;
        if let Some((caption, fg, bg)) =
            priority(ui, t).filter(|_| matches!(text(&t.raw["priority"]), "urgent" | "high"))
        {
            let short = if caption == "紧急" {
                "紧急"
            } else {
                "优先"
            };
            badge(ui, pos2(last - 18., head_y), short, fg, bg);
            last -= 44.;
        }
        let (context, fg) = if exceptional {
            (label(state), tint(ui, state).0)
        } else if !project.is_empty() {
            (project, c.muted)
        } else if let Some(value) = items(&t.raw["labels"]).first() {
            (text(value), c.muted)
        } else {
            (t.agent_name(h), c.muted)
        };
        line(
            ui,
            pos2(left, head_y),
            last - left,
            context,
            regular(12.),
            fg,
        );
        let mut y = r.top() + 46.;
        let title_h = heading.size().y;
        p.galley(pos2(x, y), heading, c.ink);
        y += title_h;
        if sub {
            line(ui, pos2(x, y + 11.), w, note, regular(13.), hint);
            y += 23.;
        }
        if progress {
            meter(ui, Rect::from_min_size(pos2(x, y + 12.), vec2(w, 14.)), t);
        }
        let row = r.bottom() - 25.;
        let linked = !t.agent.is_empty() && !t.sid.is_empty();
        let client = Rect::from_min_max(pos2(x - 4., row - 14.), pos2(end - 57., row + 14.));
        let clickable = linked || active;
        let hover = clickable && ui.rect_contains_pointer(client);
        if clickable {
            let caption = if linked {
                "打开关联会话"
            } else {
                "交接草稿"
            };
            let res = hit(ui, client, ("task-context", id), caption);
            if res.on_hover_text(caption).clicked() {
                if linked {
                    self.open_session(t.agent, t.sid, send);
                } else {
                    self.handoff(t, send);
                }
            }
        }
        logo(ui, pos2(x + 10., row), 21., t.agent);
        let name = t.agent_name(h);
        let room = client.right() - (x + 27.) - if linked { 17. } else { 0. };
        line(
            ui,
            pos2(x + 27., row),
            room,
            name,
            regular(12.5),
            if hover { c.accent } else { c.body },
        );
        if linked {
            let size = p
                .layout_no_wrap(name.into(), regular(12.5), c.body)
                .size()
                .x
                .min(room);
            icon(ui, pos2(x + 37. + size, row), Glyph::Link, 13., c.soft);
        }
        right(
            ui,
            pos2(end, row),
            &ago(&t.raw["updated_at"]),
            regular(12.),
            c.muted,
        );
        if detail.clicked() {
            self.open_task(id, send);
        } else if detail.hovered() {
            detail.on_hover_text(joined(&[t.title(), note]));
        }
    }
    pub(super) fn task_row(
        &mut self,
        ui: &mut Ui,
        h: &Value,
        t: &Task<'_>,
        send: &mut Option<Action>,
    ) {
        let r = ui.allocate_space(vec2(ui.available_width(), 64.)).1;
        if !ui.is_rect_visible(r) {
            return;
        }
        let held = stopped(t.state());
        let quiet = self.route.page == 1 && self.route.board.status == "quiet" && t.idle.is_some();
        let mut body = r;
        if held || quiet {
            body.max.x -= 123.;
        }
        let res = hit(ui, body, ("task-row", t.id.as_ref()), t.title());
        surface(ui, r, 11, res.hovered());
        let x = r.left() + 58.;
        let y = r.center().y;
        logo(ui, pos2(x - 29., y), 23., t.agent);
        let goal = r.right() - if r.width() > 810. { 380. } else { 220. };
        line(
            ui,
            pos2(x, y - 11.),
            goal - x,
            t.title(),
            weight(14.5),
            colors(ui).ink,
        );
        let since = t
            .idle
            .filter(|_| quiet)
            .map(|n| format!("{n} 天未更新"))
            .unwrap_or_default();
        let subtitle = [since.as_str(), t.agent_name(h), t.project(h), t.note()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("  ·  ");
        line(
            ui,
            pos2(x, y + 12.),
            goal - x,
            &subtitle,
            regular(12.5),
            colors(ui).muted,
        );
        if r.width() > 810. {
            meter(
                ui,
                Rect::from_center_size(pos2(r.right() - 291., y), vec2(143., 18.)),
                t,
            );
        }
        pill(
            ui,
            r.right_center() - vec2(159., 0.),
            label(t.state()),
            t.state(),
        );
        let quick = |key: &str, caption: &str, x: f32, w: f32| {
            let button = Rect::from_center_size(r.right_center() - vec2(x, 0.), vec2(w, 34.));
            let response = hit(ui, button, (key, t.id.as_ref()), caption);
            ui.painter().rect_filled(
                button,
                8,
                if response.hovered() {
                    colors(ui).hover
                } else {
                    colors(ui).tint
                },
            );
            ui.painter().text(
                button.center(),
                Align2::CENTER_CENTER,
                caption,
                weight(13.),
                colors(ui).accent,
            );
            response.clicked()
        };
        if held {
            let caption = if t.pause.is_null() {
                "恢复进行"
            } else {
                "恢复任务"
            };
            if quick("restore", caption, 62., 92.) {
                self.resume_task(t, send);
            }
        } else if quiet {
            if quick("shelved", "搁置", 92., 52.) {
                self.change_status(t, "shelved");
            }
            if quick("abandoned", "放弃", 34., 52.) {
                self.change_status(t, "abandoned");
            }
        } else {
            right(
                ui,
                r.right_center() - vec2(46., 0.),
                &ago(&t.raw["updated_at"]),
                regular(12.),
                colors(ui).muted,
            );
            icon(
                ui,
                r.right_center() - vec2(21., 0.),
                Glyph::Right,
                15.,
                colors(ui).soft,
            );
        }
        if res.clicked() {
            self.open_task(&t.id, send);
        } else if res.hovered() {
            res.on_hover_text(joined(&[t.title(), t.note()]));
        }
    }
    fn task_detail(&mut self, ui: &mut Ui, d: &Value, t: &Task<'_>, send: &mut Option<Action>) {
        let h = &d["hub"];
        ui.push_id(&t.id, |ui| {
            card(ui, |ui| {
                record_header(ui, t.agent, t.agent_name(h), t.state());
                ui.label(strong(ui, t.title(), 21.));
                let tags: Vec<_> = items(&t.raw["labels"]).iter().map(text).collect();
                meta(ui, &tags);
                meta(
                    ui,
                    &[
                        t.project(h),
                        priority(ui, t).map(|v| v.0).unwrap_or_default(),
                        &time(stamp(&t.raw["updated_at"])),
                        text(&t.raw["due"]),
                    ],
                );
                let basis = text(&t.raw["view_basis"]);
                let unresolved = t.raw["view_issue"].is_string();
                if unresolved {
                    Self::project_evidence(ui, t.raw);
                }
                if !t.hub || !basis.is_empty() && !unresolved {
                    ui.horizontal_wrapped(|ui| {
                        if !basis.is_empty() && !unresolved {
                            ui.weak(format!("归属依据 · {basis}"));
                        }
                        if !t.hub && ui.button("更改归属").clicked() {
                            self.edit_task_project(d, t.id.as_ref(), t.raw);
                        }
                    });
                }
                if t.progress().is_some() {
                    let bar = ui
                        .allocate_space(vec2(ui.available_width().min(420.), 20.))
                        .1;
                    meter(ui, bar, t);
                }
                if let Some(maintenance) = t.maintenance {
                    meta(ui, &["长期维护", maintenance]);
                }
                if let Some(note) = t.raw["review_note"].as_str() {
                    ui.label(strong(ui, "复盘依据", 14.));
                    ui.label(note);
                }
                let mut shown = vec![t.title()];
                for (k, caption, color) in [
                    ("blocked_reason", "阻塞原因", colors(ui).danger),
                    ("summary", "摘要", colors(ui).body),
                    ("next_action", "下一步", colors(ui).accent),
                ] {
                    let v = text(&t.raw[k]).trim();
                    if v.is_empty()
                        || shown.contains(&v)
                        || (k == "blocked_reason" && t.state() != "blocked")
                    {
                        continue;
                    }
                    shown.push(v);
                    labeled_text(ui, caption, v, color);
                }
                let snapshot = self.snapshot.clone();
                self.reuse_context(ui, t, &snapshot, send);
                for s in sessions::related_sessions(&snapshot, t) {
                    let agent = text(&s["agent"]);
                    let title = sessions::session_title(s);
                    let name = client_name(h, agent);
                    if ui
                        .link(format!("打开关联会话 · {name} · {title}"))
                        .clicked()
                    {
                        self.open_session(agent, text(&s["id"]), send);
                    }
                }
                ui.separator();
                self.task_actions(ui, d, t, send);
            })
        });
    }
}
