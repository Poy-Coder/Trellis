//! The overview is a read-only projection of this desktop snapshot.
use super::*;
use sessions::{home_rows, session_title};

fn banner(ui: &Ui, r: Rect) {
    let pale = rgb(0xf5f4ff);
    let mut shape = egui::epaint::RectShape::filled(r, 15, pale);
    if let Some(gradient) = texture(ui, "focus-ink", || {
        let colors = (0..64)
            .map(|i| pale.lerp_to_gamma(WHITE, (i as f32 / 49.).min(1.)))
            .collect();
        Some(egui::ColorImage::new([64, 1], colors))
    }) {
        shape = egui::epaint::RectShape::filled(r, 15, WHITE).with_texture(
            gradient.id(),
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
        );
    }
    ui.painter().add(shape);
    ui.painter()
        .rect_stroke(r, 15, Stroke::new(1., rgb(0xded9ff)), StrokeKind::Inside);
}

fn group_header(ui: &Ui, r: Rect, title: &str, count: usize) {
    at(ui, r.left_center() + vec2(22., 0.), title, weight(16.), INK);
    badge(
        ui,
        r.left_center() + vec2(41. + 16. * title.chars().count() as f32, 0.),
        &count.to_string(),
        AMBER,
        rgb(0xfff0e1),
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
        let fallback = s
            .report
            .sessions
            .iter()
            .find(|row| !row.background)
            .or_else(|| s.report.sessions.first())
            .map(|row| &s.data["sessions"][row.index]);
        let inbox = items(&s.data["hub"]["inbox"])
            .iter()
            .any(|e| e["status"] == "pending");
        if upcoming.is_none() && fallback.is_none() && !inbox {
            return false;
        }
        let width = ui.available_width();
        if upcoming.is_some() || fallback.is_some() {
            let r = ui.allocate_space(vec2(width, 122.)).1;
            banner(ui, r);
            let origin = r.min + vec2(25., 30.);
            icon(ui, origin + vec2(7., 0.), Glyph::Spark, 16., PURPLE);
            let (lead, name, summary, status) = if let Some(t) = upcoming {
                ("建议先看", t.title(), t.note(), t.state())
            } else {
                let source = fallback.unwrap();
                (
                    "最近会话",
                    session_title(source),
                    client_name(&s.data["hub"], text(&source["agent"])),
                    text(&source["state"]),
                )
            };
            at(ui, origin + vec2(22., 0.), lead, weight(13.), PURPLE);
            if !matches!(status, "" | "unknown" | "idle") {
                at(
                    ui,
                    origin + vec2(88., 0.),
                    label(status),
                    regular(13.),
                    MUTED,
                );
            }
            let mut end = r.right() - 22.;
            let y = r.center().y;
            if tasks.len() > 1 {
                let change = Rect::from_center_size(pos2(end - 36., y), vec2(76., 35.));
                if text_link(ui, change, "another", "换一项", Some(Glyph::Right)) {
                    self.choice = (self.choice + 1) % tasks.len();
                }
                end -= 86.;
            }
            if let Some(t) = upcoming.filter(|_| width >= 805.) {
                let later = Rect::from_center_size(pos2(end - 38., y), vec2(76., 34.));
                let res = hit(ui, later, "later", "稍后接续");
                ui.painter().rect(
                    later,
                    8,
                    if res.hovered() { LILAC } else { WHITE },
                    Stroke::new(1., BORDER),
                    StrokeKind::Inside,
                );
                icon(
                    ui,
                    later.left_center() + vec2(19., 0.),
                    Glyph::Clock,
                    16.,
                    MUTED,
                );
                at(
                    ui,
                    later.left_center() + vec2(34., 0.),
                    "稍后",
                    regular(13.),
                    BODY,
                );
                if res.clicked() {
                    self.pause_task(t);
                }
                end -= 88.;
            }
            if let Some(t) = upcoming.filter(|_| width >= 735.) {
                let open = Rect::from_center_size(pos2(end - 42., y), vec2(86., 34.));
                if text_link(ui, open, "read-task", "查看任务", Some(Glyph::Arrow)) {
                    self.open_task(&t.id, send);
                }
                end -= 99.;
            }
            let primary = Rect::from_center_size(pos2(end - 53., y), vec2(106., 36.));
            let caption = if upcoming.is_none() {
                "查看会话"
            } else if width >= 735. {
                "接续简报"
            } else {
                "查看任务"
            };
            let res = hit(ui, primary, "brief", caption);
            solid(ui, primary, &res, caption, Some(Glyph::Book));
            let area = Rect::from_min_max(
                origin - vec2(6., 14.),
                pos2(primary.left() - 20., r.bottom() - 14.),
            );
            let body = hit(ui, area, "open-focus", name);
            let max = area.width() - 12.;
            line(
                ui,
                origin + vec2(0., if summary.is_empty() { 41. } else { 31. }),
                max,
                name,
                weight(18.),
                if body.hovered() { PURPLE } else { INK },
            );
            if !summary.is_empty() {
                line(ui, origin + vec2(0., 59.), max, summary, regular(14.), BODY);
            }
            if res.clicked() || body.clicked() {
                if let Some(t) = upcoming {
                    if res.clicked() && width >= 735. {
                        self.handoff(t);
                    } else {
                        self.open_task(&t.id, send);
                    }
                } else if let Some(v) = fallback {
                    self.open_session(text(&v["agent"]), text(&v["id"]), send);
                }
            }
            ui.add_space(10.);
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
        let side = if width >= 755. {
            (width / 3.).clamp(269., 410.)
        } else {
            0.
        };
        let left = if side == 0. {
            width
        } else {
            width - side - 20.
        };
        let shown = home_rows(s, self.home_tab);
        let main_height = 117. + (shown.len().max(1) as f32 * 75.).max(150.);
        let queue_limit = self.queue_limit(queue.len());
        let extra = queue.len() > 5;
        let right_height = if queue.is_empty() {
            208.
        } else {
            65. + 63. * queue_limit as f32 + if extra { 40. } else { 0. }
        };
        let wide = side > 0.;
        let height = if wide {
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
        if queue.is_empty() {
            self.progress_panel(ui, aside, &s.data, send);
        } else {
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
        let edge = r.top() + 66.;
        let head = Rect::from_min_max(r.min, pos2(r.right(), edge));
        at(
            ui,
            head.left_center() + vec2(23., 0.),
            "会话动态",
            weight(16.),
            INK,
        );
        tabs(
            ui,
            Rect::from_center_size(head.right_center() - vec2(162., 0.), vec2(276., 33.)),
            "sessions",
            &["最近更新", "执行中", "关联任务", "已关注"],
            &mut self.home_tab,
        );
        rule(ui, head.left_bottom(), head.right_bottom());
        for (i, row) in rows.iter().enumerate() {
            let area = Rect::from_min_size(
                head.left_bottom() + vec2(0., 75. * i as f32),
                vec2(r.width(), 75.),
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
                ][self.home_tab],
                regular(13.),
                MUTED,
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
        let head = Rect::from_min_size(r.min, vec2(r.width(), 57.));
        group_header(ui, head, "其他待处理", items.len());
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
                head.left_bottom() + vec2(11., 63. * i as f32),
                vec2(r.width() - 22., 63.),
            );
            if !ui.is_rect_visible(area) {
                continue;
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
                ui.painter().rect_filled(area, 8, BG);
            }
            let (fg, bg) = tint(state);
            let mark = Rect::from_center_size(area.left_center() + vec2(28., 0.), vec2(36., 36.));
            ui.painter().rect_filled(mark, 10, bg);
            icon(ui, mark.center(), glyph, 18., fg);
            let start = mark.right_center() + vec2(11., 0.);
            let w = area.right() - start.x - 26.;
            line(ui, start - vec2(0., 11.), w, title, regular(13.5), INK);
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
                    MUTED,
                );
            }
            icon(
                ui,
                area.right_center() - vec2(17., 0.),
                Glyph::Right,
                14.,
                SOFT,
            );
            if res.clicked() {
                match item {
                    Pending::Task(t) => self.open_task(&t.id, send),
                    Pending::Inbox(_) => {
                        self.visit(6, send);
                        self.query = title.to_string();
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
    fn progress_panel(&mut self, ui: &Ui, r: Rect, d: &Value, send: &mut Option<Action>) {
        surface(ui, r, 15, false);
        at(ui, r.min + vec2(22., 29.), "任务进度", weight(16.), INK);
        let mut counts = [0; 4];
        for raw in items(&d["hub"]["tasks"]) {
            let t = Task::read(d, raw);
            if t.status == "hidden" {
                continue;
            }
            if let Some(i) = TASK_STATES.iter().position(|v| v.0 == t.status) {
                counts[i] += 1;
            }
        }
        for (i, (state, name)) in TASK_STATES.iter().enumerate() {
            let b = Rect::from_min_size(
                r.min + vec2(13., 54. + 36. * i as f32),
                vec2(r.width() - 26., 35.),
            );
            let link = hit(ui, b, ("progress", state), name);
            if link.hovered() {
                ui.painter().rect_filled(b, 7, BG);
            }
            ui.painter()
                .circle_filled(b.left_center() + vec2(13., 0.), 4., tint(state).0);
            at(
                ui,
                b.left_center() + vec2(27., 0.),
                name,
                regular(13.),
                BODY,
            );
            right(
                ui,
                b.right_center() - vec2(31., 0.),
                &counts[i].to_string(),
                weight(13.),
                INK,
            );
            icon(
                ui,
                b.right_center() - vec2(13., 0.),
                Glyph::Right,
                14.,
                SOFT,
            );
            if link.clicked() {
                self.visit(1, send);
                self.tools.origin = "hub".into();
                self.tools.task_agent.clear();
                self.tools.project.clear();
                self.tools.status = (*state).into();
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
        at(ui, r.left_center(), "Agent 动态", weight(16.), INK);
        right(ui, r.right_center(), "近 7 天", regular(13.), MUTED);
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
                    INK,
                );
                line(
                    ui,
                    b.left_center() + vec2(65., 12.),
                    b.width() - 90.,
                    &format!("{count} 个会话  ·  {} 执行中  ·  {}", active, time(*last)),
                    regular(12.),
                    MUTED,
                );
                icon(
                    ui,
                    b.right_center() - vec2(24., 0.),
                    Glyph::Right,
                    15.,
                    SOFT,
                );
                if res.clicked() {
                    self.visit(2, send);
                    self.source_filter = (*agent).to_string();
                }
            }
        }
    }
}

enum Pending<'a> {
    Task(&'a Task<'a>),
    Inbox(&'a Value),
}
