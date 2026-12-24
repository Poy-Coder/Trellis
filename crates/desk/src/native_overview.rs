//! The overview is a read-only projection of this desktop snapshot.
use super::*;
use sessions::{project_link, recent, session_title};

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
        let now = chrono::Utc::now().timestamp_millis();
        let needs = s.brief.active(now);
        let focus = s.brief.focus(&s.data, now, self.choice);
        let chosen = focus.need;
        let upcoming = focus.task.as_ref();
        let count = focus.count;
        let mut shown: Vec<_> = recent(s, self.route.home_tab).take(6).collect();
        let fallback = shown
            .first()
            .filter(|row| row.forwards.is_none())
            .map(|row| &s.data["sessions"][row.index]);
        if upcoming.is_none()
            && chosen.is_none()
            && !s.report.sessions.iter().any(|r| !r.routine)
            && needs.is_empty()
            && !s.brief.needs.iter().any(|n| n.old_review(now))
        {
            return false;
        }
        let width = ui.available_width();
        let dense = ui.ctx().content_rect().height() < 670.;
        let featured = upcoming.is_some() || chosen.is_some() || fallback.is_some();
        if featured {
            let c = colors(ui);
            let r = ui
                .allocate_space(vec2(width, if dense { 100. } else { 122. }))
                .1;
            surface(ui, r, 16, false);
            let origin = r.min + vec2(if dense { 19. } else { 25. }, if dense { 23. } else { 26. });
            let hub = &s.data["hub"];
            let session_meta;
            let (lead, name, summary, context) = if let Some(n) = chosen {
                let context = upcoming.map_or_else(|| client_name(hub, &n.agent), |t| t.project(hub));
                (n.label, n.title.as_str(), n.detail.as_str(), context)
            } else if let Some(t) = upcoming {
                let lead = if t.state() == "todo" { "待开始" } else { "继续工作" };
                (lead, t.title(), t.note(), t.project(hub))
            } else {
                let source = fallback.unwrap();
                let workspace = text(&source["workspace"]);
                let project = text(&source["view_name"]);
                let updated = time(shown[0].updated);
                session_meta = joined(&[
                    if !project.is_empty() {
                        project
                    } else if workspace.trim().is_empty() {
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
                    if count > 1 { 274. } else { 186. }
                } else if count > 1 {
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
                        if count > 1 { 226. } else { 138. }
                    } else if count > 1 {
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
            } else if chosen.is_some() {
                "查看事项"
            } else {
                "查看会话"
            };
            let open = hit(ui, primary, "read-task", caption);
            solid(ui, primary, &open, caption, Some(Glyph::Arrow));
            if let Some(t) = upcoming {
                let briefing = button(123., 112.);
                if secondary(ui, briefing, "brief", "接续简报", Glyph::Book) {
                    self.handoff(t, send);
                }
                let later = button(246., 35.);
                if arrow(ui, later, "later", "稍后接续", Glyph::Clock).clicked() {
                    self.pause_task(t);
                }
            }
            if count > 1
                && text_link(
                    ui,
                    button(if upcoming.is_some() { 292. } else { 123. }, 82.),
                    "another",
                    "换一项",
                    Some(Glyph::Right),
                )
            {
                self.choice = (self.choice + 1) % count;
            }
            if open.clicked() || body.clicked() {
                if let Some(n) = chosen {
                    n.open(self, send);
                } else if let Some(t) = upcoming {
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
        }
        if !self.recent_projects(ui, &s.data, dense, send) && featured {
            ui.add_space(if dense { 4. } else { 10. });
        }
        let queue = needs.into_iter()
            .filter(|n| !chosen.is_some_and(|current| std::ptr::eq(*n, current)))
            .collect::<Vec<_>>();
        let older = s.brief.needs.iter()
            .filter(|n| n.old_review(now) && !n.paused(now))
            .map(|n| n.count).sum::<usize>();
        if older > 0 && ui.link(format!("较早待验收 · {older}")).clicked() {
            self.assistant.open_needs();
        }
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
        if upcoming.is_none() && chosen.is_none() && fallback.is_some() && self.route.home_tab == 0 && shown.len() > 1 {
            shown.remove(0);
        }
        shown.truncate(5);
        let main_height = 110. + (shown.len().max(1) as f32 * 74.).max(148.);
        let queue_limit = queue.len().min(5);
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
            let has_featured = chosen.is_some();
            self.inbox_panel(ui, aside, &queue, &s.data, has_featured, send);
        }
        true
    }

    fn recent_projects(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        dense: bool,
        send: &mut Option<Action>,
    ) -> bool {
        let width = ui.available_width();
        let slots = (((width - 164.) / 205.) as usize).clamp(1, 4);
        let mut recent: Vec<_> = items(&d["project_views"])
            .iter()
            .filter(|p| !items(&p["sessions"]).is_empty())
            .take(slots)
            .collect();
        let Some(first) = recent.first() else {
            return false;
        };
        let unassigned = first["kind"] == "unassigned";
        if !unassigned {
            recent.retain(|p| p["kind"] != "unassigned");
        }
        let r = ui
            .allocate_space(vec2(width, if dense { 30. } else { 36. }))
            .1;
        let title = if unassigned {
            "会话归类"
        } else {
            "最近项目"
        };
        at(ui, r.left_center(), title, weight(14.), colors(ui).ink);
        let all = Rect::from_center_size(r.right_center() - vec2(47., 0.), vec2(94., 30.));
        if text_link(ui, all, "all-projects", "全部项目", Some(Glyph::Arrow)) {
            self.visit(6, send);
        }
        // Reserve the full-list link and keep all shortcuts on one line.
        let mut x = r.left() + 70.;
        for (i, p) in recent.iter().enumerate() {
            let w = (all.left() - x) / (recent.len() - i) as f32;
            let cell = Rect::from_min_size(pos2(x, r.top()), vec2(w - 8., r.height()));
            let id = text(&p["id"]);
            let link = project_link(
                ui,
                cell,
                ("recent-project", id),
                &project_label(p),
                &format!("{} 个会话", items(&p["sessions"]).len()),
            );
            if link.clicked() {
                self.open_project(id, send);
            }
            x = link.rect.right() + 8.;
        }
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

    fn inbox_panel(
        &mut self,
        ui: &Ui,
        r: Rect,
        items: &[&attention::Need],
        d: &Value,
        has_featured: bool,
        send: &mut Option<Action>,
    ) {
        surface(ui, r, 15, false);
        let head = Rect::from_min_size(r.min, vec2(r.width(), 59.));
        group_header(
            ui,
            head,
            if has_featured {
                "其他待处理"
            } else {
                "待处理"
            },
            items.iter().map(|n| n.count).sum(),
        );
        if arrow(
            ui,
            Rect::from_center_size(head.right_center() - vec2(32., 0.), vec2(28., 28.)),
            "inbox",
            "查看全部待处理",
            Glyph::Arrow,
        )
        .clicked()
        {
            self.assistant.open_needs();
        }
        for (i, item) in items.iter().take(5).enumerate() {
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
            let title = &item.title;
            let agent = client_name(&d["hub"], &item.agent);
            let state = item.state;
            let caption = item.label;
            let glyph = item.glyph();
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
            let note = if item.count > 1 {
                format!("{} 项", item.count)
            } else if item.when > 0 {
                time(item.when)
            } else {
                String::new()
            };
            let desc = [agent, &note]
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
                item.open(self, send);
            }
        }
        if items.len() > 5
            && text_link(
                ui,
                Rect::from_center_size(r.center_bottom() - vec2(0., 22.), vec2(122., 32.)),
                "queue-size",
                "查看全部",
                None,
            )
        {
            self.assistant.open_needs();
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
    pub(in crate::window) fn activity(
        &mut self,
        ui: &mut Ui,
        s: &Snapshot,
        send: &mut Option<Action>,
    ) {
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
