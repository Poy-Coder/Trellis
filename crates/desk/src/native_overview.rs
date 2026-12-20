//! The overview is a read-only projection of this desktop snapshot.
use super::*;
use sessions::{recent, session_title};

fn group_header(ui: &Ui, r: Rect, title: &str, count: usize) {
    at(
        ui,
        r.left_center() + vec2(22., 0.),
        title,
        weight(16.),
        colors(ui).ink,
    );
    badge(
        ui,
        r.left_center() + vec2(41. + 16. * title.chars().count() as f32, 0.),
        &count.to_string(),
        colors(ui).warn,
        colors(ui).warn_bg,
    );
}

impl Screen {
    pub(in crate::window) fn focus_tasks(
        &mut self,
        ui: &mut Ui,
        s: &Snapshot,
        send: &mut Option<Action>,
    ) -> bool {
        let tasks = priorities(&s.data);
        let upcoming = tasks.get(self.choice % tasks.len().max(1));
        let mut shown: Vec<_> = recent(s, self.route.home_tab).take(6).collect();
        let fallback = shown.first().map(|row| &s.data["sessions"][row.index]);
        let inbox = items(&s.data["hub"]["inbox"])
            .iter()
            .any(|e| e["status"] == "pending");
        if upcoming.is_none() && s.report.sessions.is_empty() && !inbox {
            return false;
        }
        let width = ui.available_width();
        if upcoming.is_some() || fallback.is_some() {
            let c = colors(ui);
            let dense = ui.ctx().content_rect().height() < 670.;
            let r = ui
                .allocate_space(vec2(width, if dense { 100. } else { 122. }))
                .1;
            surface(ui, r, 16, false);
            let origin = r.min + vec2(if dense { 19. } else { 25. }, if dense { 23. } else { 26. });
            let hub = &s.data["hub"];
            let session_meta;
            let (lead, name, summary, context) = if let Some(t) = upcoming {
                let lead = match t.state() {
                    "blocked" => "等你决定",
                    "review" => "等你验收",
                    "todo" => "待开始",
                    _ => "继续工作",
                };
                (lead, t.title(), t.note(), t.project(hub))
            } else {
                let source = fallback.unwrap();
                let workspace = text(&source["workspace"]);
                let updated = time(shown[0].updated);
                session_meta = joined(&[
                    if workspace.trim().is_empty() {
                        ""
                    } else {
                        crate::delegation::workspace_label(workspace)
                    },
                    updated.as_str(),
                ]);
                (
                    "接着上次",
                    session_title(source),
                    session_meta.as_str(),
                    client_name(hub, text(&source["agent"])),
                )
            };
            let max = width
                - if upcoming.is_none() {
                    186.
                } else if tasks.len() > 1 {
                    437.
                } else {
                    349.
                };
            let area = Rect::from_min_max(
                origin - vec2(6., 14.),
                pos2(origin.x + max, r.bottom() - 9.),
            );
            let body = hit(ui, area, "open-focus", name);
            icon(ui, origin + vec2(8., 0.), Glyph::Spark, 18., c.accent);
            at(ui, origin + vec2(24., 0.), lead, weight(13.5), c.accent);
            if !context.is_empty() && context != summary {
                let dx = 24. + 14. * lead.chars().count() as f32 + 13.;
                rule(ui, origin + vec2(dx, -6.), origin + vec2(dx, 6.));
                line(
                    ui,
                    origin + vec2(dx + 11., 0.),
                    max - dx - 12.,
                    context,
                    regular(13.),
                    c.muted,
                );
            }
            let title_y = if summary.is_empty() {
                34.
            } else if dense {
                27.
            } else {
                32.
            };
            line(
                ui,
                origin + vec2(0., title_y),
                max,
                name,
                weight(if dense { 18. } else { 20. }),
                if body.hovered() { c.accent } else { c.ink },
            );
            line(
                ui,
                origin + vec2(0., if dense { 53. } else { 62. }),
                max,
                summary,
                regular(14.),
                c.body,
            );
            let start = pos2(
                r.right()
                    - if upcoming.is_none() {
                        138.
                    } else if tasks.len() > 1 {
                        394.
                    } else {
                        307.
                    },
                r.center().y,
            );
            let button = |x, w| Rect::from_center_size(start + vec2(x + w / 2., 0.), vec2(w, 35.));
            let primary = button(0., 112.);
            let caption = if upcoming.is_some() {
                "查看任务"
            } else {
                "查看会话"
            };
            let open = hit(ui, primary, "read-task", caption);
            solid(ui, primary, &open, caption, Some(Glyph::Arrow));
            if let Some(t) = upcoming {
                let briefing = button(123., 112.);
                if secondary(ui, briefing, "brief", "接续简报", Glyph::Book) {
                    self.handoff(t);
                }
                let later = button(246., 35.);
                if arrow(ui, later, "later", "稍后接续", Glyph::Clock).clicked() {
                    self.pause_task(t);
                }
            }
            if tasks.len() > 1
                && text_link(
                    ui,
                    button(292., 82.),
                    "another",
                    "换一项",
                    Some(Glyph::Right),
                )
            {
                self.choice = (self.choice + 1) % tasks.len();
            }
            if open.clicked() || body.clicked() {
                if let Some(t) = upcoming {
                    self.open_task(&t.id, send);
                } else if let Some(v) = fallback {
                    self.open_session(text(&v["agent"]), text(&v["id"]), send);
                }
            } else if body.hovered()
                && (name.chars().count() as f32 * 23. > max
                    || summary.chars().count() as f32 * 14. > max)
            {
                body.on_hover_text(format!("{name}\n{summary}"));
            }
            ui.add_space(if dense { 4. } else { 10. });
        }
        let pending = tasks.iter().filter(|t| {
            matches!(t.state(), "blocked" | "review") && !upcoming.is_some_and(|a| a.id == t.id)
        });
        let mut queue: Vec<_> = pending.map(Pending::Task).collect();
        queue.extend(
            items(&s.data["hub"]["inbox"])
                .iter()
                .filter(|e| e["status"] == "pending")
                .map(Pending::Inbox),
        );
        let counts = if queue.is_empty() {
            state_totals(self.route.tasks(&s.data, ""))
        } else {
            Vec::new()
        };
        let has_side = !counts.is_empty() || !queue.is_empty();
        let (left, side) = if has_side {
            overview_widths(width)
        } else {
            (width, 0.)
        };
        if upcoming.is_none() && self.route.home_tab == 0 && shown.len() > 1 {
            shown.remove(0);
        }
        shown.truncate(5);
        let main_height = 110. + (shown.len().max(1) as f32 * 74.).max(148.);
        let queue_limit = self.queue_limit(queue.len());
        let extra = queue.len() > 5;
        let right_height = if queue.is_empty() {
            66. + counts.len() as f32 * 36.
        } else {
            68. + 75. * queue_limit as f32 + if extra { 40. } else { 0. }
        };
        let wide = side > 0.;
        let height = if !has_side {
            main_height
        } else if wide {
            main_height.max(right_height)
        } else {
            main_height + 16. + right_height
        };
        let space = ui.allocate_space(vec2(width, height)).1;
        let main = Rect::from_min_size(space.min, vec2(left, main_height));
        let aside = Rect::from_min_size(
            if wide {
                main.right_top() + vec2(20., 0.)
            } else {
                main.left_bottom() + vec2(0., 16.)
            },
            vec2(if wide { side } else { width }, right_height),
        );
        self.recent_sessions(ui, main, s, &shown, send);
        if !counts.is_empty() {
            self.progress_panel(ui, aside, &counts, send);
        } else if !queue.is_empty() {
            self.inbox_panel(ui, aside, &queue, &s.data, send);
        }
        self.activity(ui, s, send);
        true
    }

    fn recent_sessions(
        &mut self,
        ui: &Ui,
        r: Rect,
        s: &Snapshot,
        rows: &[&follow::SessionRow],
        send: &mut Option<Action>,
    ) {
        surface(ui, r, 15, false);
        let edge = r.top() + 59.;
        let head = Rect::from_min_max(r.min, pos2(r.right(), edge));
        at(
            ui,
            head.left_center() + vec2(23., 0.),
            "近期会话",
            weight(16.),
            colors(ui).ink,
        );
        if tabs(
            ui,
            Rect::from_center_size(head.right_center() - vec2(162., 0.), vec2(276., 33.)),
            "sessions",
            &["最近更新", "执行中", "关联任务", "已关注"],
            &mut self.route.home_tab,
        ) {
            self.filter_changed();
        }
        rule(ui, head.left_bottom(), head.right_bottom());
        for (i, row) in rows.iter().enumerate() {
            let area = Rect::from_min_size(
                head.left_bottom() + vec2(0., 74. * i as f32),
                vec2(r.width(), 74.),
            );
            if i > 0 {
                rule(
                    ui,
                    area.left_top() + vec2(22., 0.),
                    area.right_top() - vec2(22., 0.),
                );
            }
            self.session_line(ui, area, &s.data, row, send);
        }
        if rows.is_empty() {
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                [
                    "暂无会话",
                    "暂无执行中的会话",
                    "暂无关联任务的会话",
                    "暂无关注的会话",
                ][self.route.home_tab],
                regular(13.),
                colors(ui).muted,
            );
        }
        let foot = Rect::from_min_max(pos2(r.left(), r.bottom() - 51.), r.max);
        rule(ui, foot.left_top(), foot.right_top());
        if text_link(
            ui,
            Rect::from_center_size(foot.center(), vec2(120., 33.)),
            "all-sessions",
            "查看全部会话",
            Some(Glyph::Arrow),
        ) {
            self.visit(2, send);
        }
    }

    fn queue_limit(&self, count: usize) -> usize {
        if self.show_queue {
            count
        } else {
            count.min(5)
        }
    }
    fn inbox_panel(
        &mut self,
        ui: &Ui,
        r: Rect,
        items: &[Pending<'_>],
        d: &Value,
        send: &mut Option<Action>,
    ) {
        surface(ui, r, 15, false);
        let head = Rect::from_min_size(r.min, vec2(r.width(), 59.));
        group_header(ui, head, "待处理", items.len());
        if arrow(
            ui,
            Rect::from_center_size(head.right_center() - vec2(32., 0.), vec2(28., 28.)),
            "inbox",
            "项目与收件箱",
            Glyph::Arrow,
        )
        .clicked()
        {
            self.visit(6, send);
        }
        for (i, item) in items.iter().take(self.queue_limit(items.len())).enumerate() {
            let area = Rect::from_min_size(
                head.left_bottom() + vec2(11., 75. * i as f32),
                vec2(r.width() - 22., 75.),
            );
            if !ui.is_rect_visible(area) {
                continue;
            }
            if i > 0 {
                rule(
                    ui,
                    area.left_top() + vec2(10., 0.),
                    area.right_top() - vec2(10., 0.),
                );
            }
            let (title, agent, time, state, caption, glyph) = match item {
                Pending::Task(t) => (
                    t.title(),
                    t.agent_name(&d["hub"]),
                    &t.raw["updated_at"],
                    t.state(),
                    label(t.state()),
                    if t.state() == "blocked" {
                        Glyph::Alert
                    } else {
                        Glyph::Tasks
                    },
                ),
                Pending::Inbox(v) => {
                    let (caption, icon) = match text(&v["kind"]) {
                        "memory" => ("记忆建议", Glyph::Files),
                        "progress" => ("进度建议", Glyph::Check),
                        _ => ("任务建议", Glyph::Clock),
                    };
                    (
                        text(&v["title"]),
                        client_name(&d["hub"], text(&v["agent_id"])),
                        &v["created_at"],
                        "doing",
                        caption,
                        icon,
                    )
                }
            };
            let res = hit(ui, area, ("queued", i), title);
            if res.hovered() {
                ui.painter().rect_filled(area, 8, colors(ui).hover);
            }
            let (fg, bg) = tint(ui, state);
            let mark = Rect::from_center_size(area.left_center() + vec2(28., 0.), vec2(36., 36.));
            ui.painter().rect_filled(mark, 10, bg);
            icon(ui, mark.center(), glyph, 18., fg);
            let start = mark.right_center() + vec2(11., 0.);
            let w = area.right() - start.x - 26.;
            line(
                ui,
                start - vec2(0., 11.),
                w,
                title,
                weight(14.),
                colors(ui).ink,
            );
            at(ui, start + vec2(0., 11.), caption, regular(12.), fg);
            let label_width = caption.chars().count() as f32 * 12. + 5.;
            let desc = [agent, &ago(time)]
                .into_iter()
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            if !desc.is_empty() {
                line(
                    ui,
                    start + vec2(label_width, 11.),
                    w - label_width,
                    &format!("·  {desc}"),
                    regular(12.),
                    colors(ui).muted,
                );
            }
            icon(
                ui,
                area.right_center() - vec2(17., 0.),
                Glyph::Right,
                14.,
                colors(ui).soft,
            );
            if res.clicked() {
                match item {
                    Pending::Task(t) => self.open_task(&t.id, send),
                    Pending::Inbox(_) => {
                        self.visit(6, send);
                        self.route.query = title.to_string();
                    }
                }
            }
        }
        if items.len() > 5
            && text_link(
                ui,
                Rect::from_center_size(r.center_bottom() - vec2(0., 22.), vec2(122., 32.)),
                "queue-size",
                if self.show_queue {
                    "收起"
                } else {
                    "展开更多"
                },
                None,
            )
        {
            self.show_queue = !self.show_queue;
        }
    }
    fn progress_panel(
        &mut self,
        ui: &Ui,
        r: Rect,
        counts: &[(&str, usize)],
        send: &mut Option<Action>,
    ) {
        surface(ui, r, 15, false);
        at(
            ui,
            r.min + vec2(22., 29.),
            "任务进度",
            weight(16.),
            colors(ui).ink,
        );
        for (i, &(state, count)) in counts.iter().enumerate() {
            let name = label(state);
            let b = Rect::from_min_size(
                r.min + vec2(13., 54. + 36. * i as f32),
                vec2(r.width() - 26., 35.),
            );
            let link = hit(ui, b, ("progress", state), name);
            if link.hovered() {
                ui.painter().rect_filled(b, 7, colors(ui).canvas);
            }
            ui.painter()
                .circle_filled(b.left_center() + vec2(13., 0.), 4., tint(ui, state).0);
            at(
                ui,
                b.left_center() + vec2(27., 0.),
                name,
                regular(13.),
                colors(ui).body,
            );
            right(
                ui,
                b.right_center() - vec2(31., 0.),
                &count.to_string(),
                weight(13.),
                colors(ui).ink,
            );
            icon(
                ui,
                b.right_center() - vec2(13., 0.),
                Glyph::Right,
                14.,
                colors(ui).soft,
            );
            if link.clicked() {
                self.filter_tasks(state, false, send);
            }
        }
    }
    fn activity(&mut self, ui: &mut Ui, s: &Snapshot, send: &mut Option<Action>) {
        let d = &s.data;
        let h = &d["hub"];
        let rows = &s.report.week;
        if rows.is_empty() {
            return;
        }
        ui.add_space(11.);
        let r = ui.allocate_space(vec2(ui.available_width(), 37.)).1;
        at(
            ui,
            r.left_center(),
            "Agent 动态",
            weight(16.),
            colors(ui).ink,
        );
        right(
            ui,
            r.right_center(),
            "近 7 天",
            regular(13.),
            colors(ui).muted,
        );
        let cols = rows.len().min(if r.width() >= 900. { 3 } else { 2 });
        for group in rows.chunks(cols) {
            let band = ui.allocate_space(vec2(r.width(), 83.)).1;
            let width = (r.width() + 16.) / cols as f32;
            for (
                i,
                follow::Activity {
                    agent,
                    count,
                    active,
                    last,
                },
            ) in group.iter().enumerate()
            {
                let b = Rect::from_min_size(
                    band.min + vec2(width * i as f32, 0.),
                    vec2(width - 16., 83.),
                );
                let name = client_name(h, agent);
                let res = hit(ui, b, ("activity", agent), name);
                surface(ui, b, 13, res.hovered());
                logo(ui, b.left_center() + vec2(36., 0.), 28., agent);
                line(
                    ui,
                    b.left_center() + vec2(65., -11.),
                    b.width() - 108.,
                    name,
                    weight(14.),
                    colors(ui).ink,
                );
                line(
                    ui,
                    b.left_center() + vec2(65., 12.),
                    b.width() - 90.,
                    &format!("{count} 个会话  ·  {} 执行中  ·  {}", active, time(*last)),
                    regular(12.),
                    colors(ui).muted,
                );
                icon(
                    ui,
                    b.right_center() - vec2(24., 0.),
                    Glyph::Right,
                    15.,
                    colors(ui).soft,
                );
                if res.clicked() {
                    self.show_source(agent, send);
                }
            }
        }
    }
}

enum Pending<'a> {
    Task(&'a Task<'a>),
    Inbox(&'a Value),
}
