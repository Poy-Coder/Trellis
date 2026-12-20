//! The window frame is independent of the page, so changing views never
//! moves the search, refresh or task creation controls.
use super::*;
use egui::{pos2, vec2, Align, Align2, Layout, Rect, Stroke, StrokeKind, UiBuilder};

const ICONS: [Glyph; 14] = [
    Glyph::Dashboard,
    Glyph::Tasks,
    Glyph::Chat,
    Glyph::Send,
    Glyph::Book,
    Glyph::Settings,
    Glyph::Tray,
    Glyph::Files,
    Glyph::Idea,
    Glyph::Blocks,
    Glyph::Map,
    Glyph::Spark,
    Glyph::History,
    Glyph::Clock,
];

impl Screen {
    fn nav_row(&mut self, ui: &mut Ui, page: usize, count: usize, send: &mut Option<Action>) {
        let r = ui.allocate_space(vec2(ui.available_width(), 31.)).1;
        let res = hit(ui, r, ("nav", page), PAGES[page]);
        let selected = self.page == page;
        let color = if selected { PURPLE } else { BODY };
        if selected || res.hovered() {
            ui.painter()
                .rect_filled(r, 8, if selected { LILAC } else { BG });
        }
        let y = r.center().y;
        let x = if self.small_nav {
            r.center().x
        } else {
            r.left() + 23.
        };
        icon(
            ui,
            pos2(x, y),
            ICONS[page],
            18.,
            if selected { color } else { MUTED },
        );
        if !self.small_nav {
            at(
                ui,
                pos2(x + 22., y),
                PAGES[page],
                if selected { weight(14.) } else { regular(14.) },
                color,
            );
            if count > 0 {
                badge(
                    ui,
                    pos2(r.right() - 22., y),
                    &count.to_string(),
                    AMBER,
                    rgb(0xfff1de),
                );
            }
        }
        if res.clicked() {
            self.visit(page, send);
        }
        if self.small_nav {
            res.on_hover_text(PAGES[page]);
        }
    }
    fn side(&mut self, ui: &mut Ui, d: &Value, send: &mut Option<Action>) {
        let h = &d["hub"];
        let sidebar = ui.max_rect();
        let brand = sidebar.left_top()
            + vec2(
                if self.small_nav {
                    sidebar.width() * 0.5
                } else {
                    43.
                },
                36.,
            );
        logo(ui, brand, 34., "trellis");
        if !self.small_nav {
            at(ui, brand + vec2(27., 0.), "Trellis", weight(24.), INK);
            if h["server"]["demo"] == true {
                let b = Rect::from_center_size(brand + vec2(116., 0.), vec2(34., 21.));
                ui.painter().rect_filled(b, 6, rgb(0xfff1dc));
                ui.painter().text(
                    b.center(),
                    Align2::CENTER_CENTER,
                    "演示",
                    regular(12.),
                    AMBER,
                );
            }
        }
        rule(ui, sidebar.right_top(), sidebar.right_bottom());
        let bottom = sidebar.bottom() - 66.;
        let nav_area = Rect::from_min_max(
            sidebar.left_top() + vec2(15., 71.),
            pos2(sidebar.right() - 15., bottom - 10.),
        );
        let mut nav = ui.new_child(
            UiBuilder::new()
                .max_rect(nav_area)
                .layout(Layout::top_down(Align::Min)),
        );
        nav.set_clip_rect(nav.clip_rect().intersect(nav_area));
        nav.spacing_mut().item_spacing.y = 2.;
        egui::ScrollArea::vertical()
            .id_salt("navigation")
            .auto_shrink([false; 2])
            .show(&mut nav, |ui| {
                for (i, page) in [0, 6, 1, 2, 3, 7, 4, 8, 9, 11].into_iter().enumerate() {
                    if i == 5 {
                        nav_rule(ui);
                    }
                    let count = match page {
                        6 => items(&h["inbox"])
                            .iter()
                            .filter(|entry| entry["status"] == "pending")
                            .count(),
                        _ => 0,
                    };
                    self.nav_row(ui, page, count, send);
                }
                let more = [10, 12, 13];
                let r = ui.allocate_space(vec2(ui.available_width(), 31.)).1;
                let res = hit(ui, r, "more-views", "更多");
                let current = more.contains(&self.page);
                if current || res.hovered() {
                    ui.painter()
                        .rect_filled(r, 8, if current { LILAC } else { BG });
                }
                let center = if self.small_nav {
                    r.center()
                } else {
                    r.left_center() + vec2(23., 0.)
                };
                icon(
                    ui,
                    center,
                    if current {
                        ICONS[self.page]
                    } else {
                        Glyph::More
                    },
                    18.,
                    if current { PURPLE } else { MUTED },
                );
                if !self.small_nav {
                    at(
                        ui,
                        center + vec2(22., 0.),
                        if current { PAGES[self.page] } else { "更多" },
                        regular(14.),
                        if current { PURPLE } else { BODY },
                    );
                    icon(
                        ui,
                        r.right_center() - vec2(15., 0.),
                        Glyph::Right,
                        14.,
                        SOFT,
                    );
                }
                if !items(&d["discovery"]["pending"]).is_empty() {
                    ui.painter()
                        .circle_filled(center + vec2(8., -7.), 3., AMBER);
                }
                egui::Popup::menu(&res)
                    .align(egui::RectAlign::RIGHT_START)
                    .show(|ui| {
                        ui.set_min_width(133.);
                        for page in more {
                            if ui
                                .selectable_label(self.page == page, PAGES[page])
                                .clicked()
                            {
                                self.visit(page, send);
                                ui.close();
                            }
                        }
                    });
                if self.small_nav {
                    res.on_hover_text("更多");
                }
                if !self.small_nav {
                    nav_rule(ui);
                    let r = ui.allocate_space(vec2(ui.available_width(), 26.)).1;
                    at(
                        ui,
                        r.left_center() + vec2(12., 0.),
                        "我的 Agent",
                        regular(12.),
                        MUTED,
                    );
                    if arrow(
                        ui,
                        Rect::from_center_size(r.right_center() - vec2(16., 0.), vec2(24., 24.)),
                        "connect",
                        "接入来源",
                        Glyph::Plus,
                    )
                    .clicked()
                    {
                        self.visit(5, send);
                    }
                    for a in items(&h["agents"]).iter().chain(items(&d["feeds"])) {
                        let id = text(&a["id"]);
                        let name = text(&a["name"]);
                        let r = ui.allocate_space(vec2(ui.available_width(), 31.)).1;
                        let res = hit(ui, r, ("client", id), name);
                        let selected = self.page == 2 && self.source_filter == id;
                        if res.hovered() || selected {
                            ui.painter()
                                .rect_filled(r, 7, if selected { LILAC } else { BG });
                        }
                        logo(ui, r.left_center() + vec2(24., 0.), 21., id);
                        line(
                            ui,
                            r.left_center() + vec2(46., 0.),
                            r.width() - 80.,
                            name,
                            regular(14.),
                            if selected { PURPLE } else { BODY },
                        );
                        if let Some(c) = d["client_roots"]["counts"][id].as_u64() {
                            right(
                                ui,
                                r.right_center() - vec2(12., 0.),
                                &c.to_string(),
                                regular(12.),
                                MUTED,
                            );
                        }
                        if res.clicked() {
                            self.visit(2, send);
                            self.source_filter = id.into();
                        }
                    }
                }
            });
        let foot = Rect::from_min_max(pos2(sidebar.left(), bottom), sidebar.right_bottom());
        rule(ui, foot.left_top(), foot.right_top());
        let r = foot.shrink2(vec2(9., 8.));
        let res = hit(ui, r, "local", PAGES[5]);
        if self.page == 5 || res.hovered() {
            ui.painter()
                .rect_filled(r, 9, if self.page == 5 { LILAC } else { BG });
        }
        let point = if self.small_nav {
            r.center()
        } else {
            r.left_center() + vec2(26., 0.)
        };
        ui.painter().rect_filled(
            Rect::from_center_size(point, vec2(33., 33.)),
            10,
            rgb(0xeff1fa),
        );
        icon(ui, point, Glyph::Settings, 19., BODY);
        let live = self.problem.is_empty() && h["server"].is_object();
        ui.painter().circle(
            point + vec2(12., 12.),
            4.6,
            if live { rgb(0x13b48a) } else { SOFT },
            Stroke::new(2., WHITE),
        );
        if !self.small_nav {
            at(ui, point + vec2(28., -9.), PAGES[5], weight(13.5), INK);
            at(
                ui,
                point + vec2(28., 10.),
                if h["server"]["demo"] == true {
                    "演示工作区"
                } else if live {
                    "本机 Hub"
                } else {
                    "正在连接"
                },
                regular(12.),
                MUTED,
            );
            icon(
                ui,
                r.right_center() - vec2(15., 0.),
                Glyph::Right,
                15.,
                SOFT,
            );
        }
        if res.clicked() {
            self.visit(5, send);
        }
        if self.small_nav {
            res.on_hover_text(PAGES[5]);
        }
    }
    pub(super) fn shell(&mut self, ui: &mut Ui, d: &Value, busy: bool, send: &mut Option<Action>) {
        let narrow = ui.available_width() < 1030.;
        self.small_nav = self.fold_nav.unwrap_or(narrow);
        egui::Panel::left("sidebar")
            .exact_size(if self.small_nav { 68. } else { 222. })
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(WHITE))
            .show(ui, |ui| self.side(ui, d, send));
        egui::Panel::top("actions")
            .exact_size(68.)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(WHITE))
            .show(ui, |ui| {
                let h = &d["hub"];
                let r = ui.max_rect();
                let y = r.center().y;
                let b = |center: f32, w: f32| Rect::from_center_size(pos2(center, y), vec2(w, 35.));
                rule(ui, r.left_bottom(), r.right_bottom());
                if arrow(
                    ui,
                    b(r.left() + 42., 34.),
                    "layout",
                    "切换侧栏",
                    Glyph::Sidebar,
                )
                .clicked()
                {
                    self.fold_nav = Some(!self.small_nav);
                }
                rule(
                    ui,
                    pos2(r.left() + 75., y - 10.),
                    pos2(r.left() + 75., y + 10.),
                );
                let search_id = egui::Id::unique("top-search");
                let available = self.confirm.is_none()
                    && self.tools.form.is_none()
                    && self.tools.history.is_none();
                if available
                    && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::K))
                {
                    if matches!(self.page, 10 | 11) {
                        self.visit(0, send);
                    }
                    ui.memory_mut(|m| m.request_focus(search_id));
                }
                if !matches!(self.page, 10 | 11) {
                    let w = (r.width() - 369.).clamp(190., 384.);
                    let area = b(r.left() + 93. + w * 0.5, w);
                    let focused = ui.memory(|m| m.has_focus(search_id));
                    ui.painter().rect(
                        area,
                        9,
                        if focused { WHITE } else { BG },
                        Stroke::new(1., if focused { PURPLE } else { RULE }),
                        StrokeKind::Inside,
                    );
                    icon(
                        ui,
                        area.left_center() + vec2(17., 0.),
                        Glyph::Search,
                        17.,
                        SOFT,
                    );
                    let inner =
                        Rect::from_min_max(area.min + vec2(32., 0.), area.max - vec2(52., 0.));
                    let edit = egui::TextEdit::singleline(&mut self.query)
                        .id(search_id)
                        .font(regular(13.5))
                        .hint_text(
                            RichText::new(if self.page == 0 {
                                "搜索任务或会话"
                            } else {
                                "搜索当前页"
                            })
                            .color(SOFT),
                        )
                        .frame(egui::Frame::NONE)
                        .desired_width(inner.width())
                        .align(Align2::LEFT_CENTER);
                    if ui.place(inner, edit).changed() {
                        self.limit = 0;
                        self.clear_details();
                    }
                    if self.query.is_empty() {
                        let key = b(area.right() - 28., 42.).shrink2(vec2(1., 7.));
                        ui.painter().rect(
                            key,
                            5,
                            WHITE,
                            Stroke::new(1., BORDER),
                            StrokeKind::Inside,
                        );
                        ui.painter().text(
                            key.center(),
                            Align2::CENTER_CENTER,
                            if cfg!(target_os = "macos") {
                                "⌘ K"
                            } else {
                                "Ctrl K"
                            },
                            regular(11.),
                            MUTED,
                        );
                    } else if arrow(
                        ui,
                        b(area.right() - 18., 29.),
                        "clear",
                        "清空搜索",
                        Glyph::Close,
                    )
                    .clicked()
                    {
                        self.query.clear();
                        self.clear_details();
                        self.limit = 0;
                    }
                }
                let refresh = b(r.right() - 219., 112.);
                let res = hit(ui, refresh, "refresh", "刷新");
                let fg = if res.hovered() { PURPLE } else { MUTED };
                if busy {
                    ui.place(
                        Rect::from_center_size(
                            refresh.left_center() + vec2(9., 0.),
                            vec2(16., 16.),
                        ),
                        egui::Spinner::new().size(15.).color(PURPLE),
                    );
                } else {
                    icon(
                        ui,
                        refresh.left_center() + vec2(9., 0.),
                        Glyph::Refresh,
                        16.,
                        fg,
                    );
                }
                let status = if busy {
                    "同步中".into()
                } else if self.refreshed.is_empty() {
                    "刷新".into()
                } else {
                    format!("{} 已同步", self.refreshed)
                };
                at(
                    ui,
                    refresh.left_center() + vec2(23., 0.),
                    &status,
                    regular(12.5),
                    fg,
                );
                if res.on_hover_text("刷新").clicked() && !busy {
                    *send = Some(self.refresh(true));
                }
                let create = b(r.right() - 90., 110.);
                let add = hit(ui, create, "create", "新建任务");
                solid(ui, create, &add, "新建任务", Some(Glyph::Plus));
                if available
                    && (add.clicked()
                        || ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::N)))
                {
                    self.create(h, Value::Null);
                }
            });
    }
    pub(super) fn heading(&mut self, ui: &mut Ui) {
        let r = ui.allocate_space(vec2(ui.available_width(), 38.)).1;
        let caption = if self.page == 1 && !self.task_focus.is_empty() {
            "任务详情"
        } else if self.page == 2 && self.session_focus.is_some() {
            "会话详情"
        } else if self.page == 1 && self.list_mode {
            "任务列表"
        } else if self.page == 0 && !self.query.trim().is_empty() {
            "搜索结果"
        } else {
            PAGES[self.page]
        };
        at(ui, r.left_center(), caption, weight(24.), INK);
        if self.page == 0 && self.query.trim().is_empty() {
            let day = chrono::Local::now();
            let week = ["一", "二", "三", "四", "五", "六", "日"]
                [chrono::Datelike::weekday(&day).num_days_from_monday() as usize];
            icon(
                ui,
                r.left_center() + vec2(123., 0.),
                Glyph::Calendar,
                15.,
                MUTED,
            );
            at(
                ui,
                r.left_center() + vec2(136., 0.),
                &format!("{}星期{week}", day.format("%-m月%-d日")),
                regular(13.),
                MUTED,
            );
        }
        if self.page == 1 && self.task_focus.is_empty() {
            let mut view = usize::from(self.list_mode);
            tabs(
                ui,
                Rect::from_center_size(r.right_center() - vec2(61., 0.), vec2(122., 34.)),
                "task-view",
                &["看板", "列表"],
                &mut view,
            );
            self.list_mode = view == 1;
        }
        if self.page == 2 && !self.source_filter.is_empty() && self.session_focus.is_none() {
            let name = client_name(&self.snapshot.data["hub"], &self.source_filter);
            let area = Rect::from_min_size(r.min + vec2(117., 4.), vec2(158., 30.));
            ui.painter().rect_filled(area, 8, LILAC);
            logo(
                ui,
                area.left_center() + vec2(16., 0.),
                16.,
                &self.source_filter,
            );
            line(
                ui,
                area.left_center() + vec2(30., 0.),
                102.,
                name,
                regular(13.),
                PURPLE,
            );
            icon(
                ui,
                area.right_center() - vec2(15., 0.),
                Glyph::Close,
                14.,
                PURPLE,
            );
            if hit(ui, area, "clear-agent", "取消来源筛选").clicked() {
                self.source_filter.clear();
                self.limit = 0;
            }
        }
        ui.add_space(10.);
    }
}
fn nav_rule(ui: &mut Ui) {
    let r = ui.allocate_space(vec2(ui.available_width(), 12.)).1;
    rule(
        ui,
        r.left_center() + vec2(10., 0.),
        r.right_center() - vec2(10., 0.),
    );
}
