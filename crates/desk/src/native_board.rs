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
        .unwrap_or(label);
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

fn lane(t: &Task<'_>) -> usize {
    TASK_STATES
        .iter()
        .position(|(k, _)| *k == t.status)
        .unwrap_or(0)
}

fn fill_for(state: &str) -> Color32 {
    match state {
        "doing" => PURPLE,
        "done" => rgb(0x1eb88b),
        "review" => rgb(0xe2a133),
        "blocked" => RED,
        _ => SOFT,
    }
}

fn meter(ui: &Ui, area: Rect, task: &Task<'_>) {
    let Some(value) = task.progress() else { return };
    let bar = Rect::from_min_size(
        area.left_center() - vec2(0., 3.),
        vec2((area.width() - 40.).max(0.), 6.),
    );
    let color = fill_for(task.state());
    ui.painter().rect_filled(bar, 4, rgb(0xeff0f5));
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
        tint(task.state()).0,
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

fn priority(t: &Task<'_>) -> Option<(&'static str, Color32, Color32)> {
    match text(&t.raw["priority"]) {
        "urgent" => Some(("紧急", RED, tint("blocked").1)),
        "high" => Some(("高优先级", AMBER, tint("review").1)),
        "medium" => Some(("中优先级", MUTED, BG)),
        "low" => Some(("低优先级", MUTED, BG)),
        _ => None,
    }
}

struct DragTask {
    id: String,
    status: String,
    updated: String,
}

impl Screen {
    pub(in crate::window) fn board_filters(&mut self, ui: &mut Ui, d: &Value) {
        let h = &d["hub"];
        let mut agents = options(&h["agents"], "name");
        agents.extend(options(&d["feeds"], "name"));
        let mut states = names(TASK_STATES);
        states.extend(names(&[
            ("blocked", "已阻塞"),
            ("paused", "已暂存"),
            ("hidden", "已隐藏"),
            ("unsure", "待确认"),
        ]));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 12.;
            ui.spacing_mut().interact_size.y = 35.;
            let mut changed = filter(
                ui,
                "全部项目",
                152.,
                &mut self.tools.project,
                &options(&h["projects"], "name"),
            );
            changed |= filter(ui, "全部 Agent", 140., &mut self.tools.task_agent, &agents);
            changed |= filter(ui, "全部状态", 115., &mut self.tools.status, &states);
            if !items(&d["extracted"]).is_empty() {
                changed |= filter(
                    ui,
                    "全部来源",
                    115.,
                    &mut self.tools.origin,
                    &names(&[("hub", "中枢任务"), ("local", "会话任务")]),
                );
            }
            if changed {
                self.limit = 0;
            }
            let add = ui.allocate_space(vec2(105., 35.)).1;
            let res = hit(ui, add, "new-project", "新建项目");
            ui.painter().rect(
                add,
                8,
                WHITE,
                Stroke::new(1., if res.hovered() { PURPLE } else { BORDER }),
                StrokeKind::Inside,
            );
            icon(
                ui,
                add.left_center() + vec2(21., 0.),
                Glyph::Folder,
                16.,
                BODY,
            );
            at(
                ui,
                add.left_center() + vec2(36., 0.),
                "新建项目",
                regular(13.5),
                BODY,
            );
            if res.clicked() {
                self.new_project();
            }
        });
        ui.add_space(7.);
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
        let mut all = items(&h["tasks"])
            .iter()
            .chain(items(&d["extracted"]))
            .map(|raw| Task::read(d, raw));
        if !self.task_focus.is_empty() {
            fits();
            if self.leave_detail(ui) {
                return;
            }
            if let Some(task) = all.find(|t| t.id == self.task_focus) {
                self.task_detail(ui, d, &task, send);
            } else {
                ui.label("任务已不可用");
            }
            return;
        }
        let global = self.page == 0;
        if !global && self.tools.project.is_empty() {
            relation_hints(ui, d, q, "follow");
        }
        let unrestricted = Tools::default();
        let filters = if global { &unrestricted } else { &self.tools };
        let as_list = global || self.list_mode || !self.tools.status.is_empty();
        let mut counts = [0_usize; 4];
        let mut visible = Vec::new();
        let mut limit = 0;
        // A long stream from one client must not crowd all the other lanes
        // off the first page. Only keep a page per lane, then interleave.
        let mut lanes: [Vec<Task<'_>>; 4] = Default::default();
        for t in all.filter(|t| t.matches(filters, q, h)) {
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
        let mut lanes = lanes.map(|mut tasks| {
            tasks.sort_by_key(|t| t.state() != "blocked");
            tasks.into_iter()
        });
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
        // All four lanes stay usable in a compact window. With an explicitly
        // expanded sidebar the board can scroll without shrinking card titles.
        egui::ScrollArea::horizontal()
            .id_salt("lanes")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.set_min_width(744.);
                ui.spacing_mut().item_spacing.x = 16.;
                ui.columns(TASK_STATES.len(), |columns| {
                    for (i, ui) in columns.iter_mut().enumerate() {
                        let (state, name) = TASK_STATES[i];
                        let color = tint(state).0;
                        let head = ui.allocate_space(vec2(ui.available_width(), 40.)).1;
                        ui.painter()
                            .circle_filled(head.left_center() + vec2(8., 0.), 4.5, color);
                        at(
                            ui,
                            head.left_center() + vec2(22., 0.),
                            name,
                            weight(15.),
                            color,
                        );
                        badge(
                            ui,
                            head.left_center() + vec2(50. + 15. * name.chars().count() as f32, 0.),
                            &counts[i].to_string(),
                            MUTED,
                            rgb(0xebedf4),
                        );
                        ui.spacing_mut().item_spacing.y = 14.;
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
                        if let Some(payload) = drop.dnd_hover_payload::<DragTask>() {
                            if payload.status != state {
                                ui.painter().rect_stroke(
                                    target.expand(3.),
                                    10,
                                    Stroke::new(1.5, PURPLE),
                                    StrokeKind::Inside,
                                );
                            }
                        }
                        if let Some(payload) = drop.dnd_release_payload::<DragTask>() {
                            if let Some(t) = visible.iter().find(|t| {
                                t.id == payload.id
                                    && t.status == payload.status
                                    && text(&t.raw["updated_at"]) == payload.updated
                            }) {
                                self.change_status(t, state);
                            }
                        }
                    }
                });
            });
    }

    fn task_tile(&mut self, ui: &mut Ui, h: &Value, t: &Task<'_>, send: &mut Option<Action>) {
        let id = t.id.as_ref();
        let width = ui.available_width();
        let pad = if width >= 232. { 18. } else { 13. };
        let w = width - 2. * pad;
        let heading = paragraph(ui, w, t.title(), weight(15.), INK);
        let note = t.note();
        let hint = if t.state() == "blocked" { RED } else { BODY };
        let sub = paragraph(ui, w, note, regular(13.), hint);
        let labels = items(&t.raw["labels"]);
        let project = t.project(h);
        let info = priority(t).is_some() || !project.is_empty();
        let mut height = 57. + heading.size().y + 102.;
        if info {
            height += 32.;
        }
        if !labels.is_empty() {
            height += 33.;
        }
        if !note.is_empty() && note != project {
            height += sub.size().y + 12.;
        }
        if t.progress().is_some() {
            height += 23.;
        }
        let r = ui.allocate_space(vec2(width, height.ceil())).1;
        if !ui.is_rect_visible(r.expand(2.)) {
            return;
        }
        let p = ui.painter();
        let x = r.left() + pad;
        let end = r.right() - pad;
        let head_y = r.top() + 32.;
        let body = Rect::from_min_max(
            pos2(r.left(), r.top() + 50.),
            r.right_bottom() - vec2(0., 48.),
        );
        let detail = hit(ui, body, ("task", id), t.title());
        surface(ui, r, 12, detail.hovered());
        let active = t.pause.is_null();
        let grip = Rect::from_center_size(pos2(x + 6., head_y), vec2(22., 30.));
        if active {
            let drag = ui
                .interact(grip, ui.scope_id().with(("drag", id)), egui::Sense::drag())
                .on_hover_cursor(egui::CursorIcon::Grab);
            icon(
                ui,
                grip.center(),
                Glyph::Grip,
                15.,
                if drag.hovered() { PURPLE } else { SOFT },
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
                    overlay.rect(halo, 8, WHITE, Stroke::new(1., PURPLE), StrokeKind::Inside);
                    let short: String = t.title().chars().take(10).collect();
                    overlay.text(
                        halo.center(),
                        Align2::CENTER_CENTER,
                        short,
                        weight(13.),
                        INK,
                    );
                }
            }
        } else {
            icon(ui, grip.center(), Glyph::Pause, 14., MUTED);
        }
        let state = t.state();
        let caption = if state.is_empty() {
            "待确认"
        } else {
            label(state)
        };
        let status_box = Rect::from_center_size(pos2(x + 63., head_y), vec2(86., 30.));
        status_mark(ui, status_box.center(), caption, state, active);
        if active {
            let response = hit(ui, status_box, ("status", id), "更新状态");
            egui::Popup::menu(&response).show(|ui| self.status_choices(ui, t));
        }
        let mut y = r.top() + 59.;
        if info {
            let mut start = x;
            if let Some((caption, color, bg)) = priority(t) {
                badge(ui, pos2(x + 30., y + 10.), caption, color, bg);
                start += 68.;
            }
            let max = end - start;
            let galley = p.layout_no_wrap(project.into(), regular(11.5), MUTED);
            if galley.size().x <= max {
                right(ui, pos2(end, y + 10.), project, regular(11.5), MUTED);
            } else {
                line(ui, pos2(start, y + 10.), max, project, regular(11.5), MUTED);
            }
            y += 32.;
        }
        let h0 = heading.size().y;
        p.galley(pos2(x, y), heading, INK);
        y += h0 + 12.;
        if !labels.is_empty() {
            let mut left = x;
            for value in labels {
                let tag = text(value);
                let width = p.layout_no_wrap(tag.into(), regular(11.5), PURPLE).size().x + 13.;
                if left + width > end {
                    break;
                }
                badge(
                    ui,
                    pos2(left + width * 0.5, y + 10.),
                    tag,
                    PURPLE,
                    rgb(0xf1efff),
                );
                left += width + 6.;
            }
            y += 33.;
        }
        if !note.is_empty() && note != project {
            let h1 = sub.size().y;
            p.galley(pos2(x, y), sub, hint);
            y += h1 + 12.;
        }
        if t.progress().is_some() {
            meter(ui, Rect::from_min_size(pos2(x, y), vec2(w, 14.)), t);
        }
        let foot = r.bottom() - 46.;
        let row = foot - 22.;
        logo(ui, pos2(x + 9., row), 20., t.agent);
        line(
            ui,
            pos2(x + 26., row),
            w - 95.,
            t.agent_name(h),
            regular(12.),
            MUTED,
        );
        right(
            ui,
            pos2(end, row),
            &ago(&t.raw["updated_at"]),
            regular(11.5),
            MUTED,
        );
        rule(ui, pos2(x, foot), pos2(end, foot));
        let btn = |x: f32, w: f32| Rect::from_center_size(pos2(x, foot + 23.), vec2(w, 29.));
        if !t.agent.is_empty() && !t.sid.is_empty() {
            if text_link(
                ui,
                btn(x + 33., 77.),
                ("open-task-session", id),
                "打开会话",
                Some(Glyph::Arrow),
            ) {
                self.open_session(t.agent, t.sid, send);
            }
        } else if active && text_link(ui, btn(x + 26., 66.), ("brief", id), "交接草稿", None) {
            self.handoff(t);
        }
        if text_link(ui, btn(end - 15., 42.), ("details", id), "详情", None) || detail.clicked() {
            self.open_task(id, send);
        }
    }
    pub(super) fn task_row(
        &mut self,
        ui: &mut Ui,
        h: &Value,
        t: &Task<'_>,
        send: &mut Option<Action>,
    ) {
        let r = ui.allocate_space(vec2(ui.available_width(), 74.)).1;
        if !ui.is_rect_visible(r) {
            return;
        }
        let res = hit(ui, r, ("task-row", t.id.as_ref()), t.title());
        surface(ui, r, 11, res.hovered());
        let x = r.left() + 58.;
        let y = r.center().y;
        logo(ui, pos2(x - 29., y), 23., t.agent);
        let goal = r.right() - if r.width() > 810. { 380. } else { 220. };
        line(ui, pos2(x, y - 11.), goal - x, t.title(), weight(14.5), INK);
        let subtitle = [t.agent_name(h), t.project(h), t.note()]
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
            MUTED,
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
        right(
            ui,
            r.right_center() - vec2(46., 0.),
            &ago(&t.raw["updated_at"]),
            regular(12.),
            MUTED,
        );
        icon(
            ui,
            r.right_center() - vec2(21., 0.),
            Glyph::Right,
            15.,
            SOFT,
        );
        if res.clicked() {
            self.open_task(&t.id, send);
        }
    }
    fn task_detail(&mut self, ui: &mut Ui, d: &Value, t: &Task<'_>, send: &mut Option<Action>) {
        let h = &d["hub"];
        ui.push_id(&t.id, |ui| {
            card(ui, |ui| {
                let r = ui.allocate_space(vec2(ui.available_width(), 30.)).1;
                logo(ui, r.left_center() + vec2(12., 0.), 24., t.agent);
                line(
                    ui,
                    r.left_center() + vec2(35., 0.),
                    r.width() - 142.,
                    t.agent_name(h),
                    weight(14.),
                    BODY,
                );
                pill(
                    ui,
                    r.right_center() - vec2(47., 0.),
                    label(t.state()),
                    t.state(),
                );
                ui.label(strong(t.title(), 20.));
                meta(
                    ui,
                    &[
                        t.project(h),
                        priority(t).map(|v| v.0).unwrap_or_default(),
                        &time(stamp(&t.raw["updated_at"])),
                        text(&t.raw["due"]),
                    ],
                );
                if t.progress().is_some() {
                    let bar = ui
                        .allocate_space(vec2(ui.available_width().min(420.), 20.))
                        .1;
                    meter(ui, bar, t);
                }
                let mut shown = vec![t.title()];
                for (k, caption, color) in [
                    ("blocked_reason", "阻塞原因", RED),
                    ("summary", "摘要", BODY),
                    ("next_action", "下一步", PURPLE),
                ] {
                    let v = text(&t.raw[k]).trim();
                    if v.is_empty()
                        || shown.contains(&v)
                        || (k == "blocked_reason" && t.state() != "blocked")
                    {
                        continue;
                    }
                    shown.push(v);
                    ui.label(RichText::new(format!("{caption}    {v}")).color(color));
                }
                if !t.sid.is_empty() && !t.agent.is_empty() && ui.link("打开关联会话").clicked()
                {
                    self.open_session(t.agent, t.sid, send);
                }
                ui.separator();
                self.task_actions(ui, d, t, send);
            })
        });
    }
}
