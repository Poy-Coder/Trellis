//! Global tools live above the page. Horizontal navigation never steals width
//! from the task board, including when the client area is only 880 points.
use super::*;
use chrono::{Datelike, NaiveDate, Timelike, Weekday};
use egui::{pos2, vec2, Align2, Rect, Stroke, StrokeKind};
#[path = "native_continuity.rs"]
mod continuity;
const ORDER: [usize; 14] = [0, 1, 2, 6, 3, 7, 4, 8, 9, 5, 11, 10, 12, 13];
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

fn welcome(date: NaiveDate, hour: u32) -> (&'static str, &'static str) {
    let hello = match hour {
        5..=10 => "早上好",
        11..=13 => "中午好",
        14..=17 => "下午好",
        18..=22 => "晚上好",
        _ => "夜深了",
    };
    let pick = |lines: &[&'static str]| {
        lines[(date.num_days_from_ce() as usize
            + date.month() as usize
            + date.iso_week().week() as usize)
            % lines.len()]
    };
    let message = match (date.month(), date.day(), date.weekday()) {
        (1, 1, _) => "新年好，愿这一年多些从容。",
        (12, 31, _) => "又走过一年，辛苦了。",
        (_, _, _) if !(5..23).contains(&hour) => pick(&[
            "先歇一会儿，明天也来得及。",
            "留好下一步，今晚安心休息。",
            "夜很静，记得给眼睛放个假。",
        ]),
        (_, 1, _) => "新的一个月，按自己的节奏来。",
        (_, _, Weekday::Sat | Weekday::Sun) => pick(&[
            "周末好，给自己留些空白。",
            "慢一点，周末也属于你。",
            "愿今天有一段悠闲的时光。",
        ]),
        (_, _, Weekday::Mon) => pick(&[
            "新的一周，从一件小事开始。",
            "周一好，先挑最想做的那件。",
            "新的一周，愿你忙得从容。",
        ]),
        (_, _, Weekday::Fri) if hour >= 15 => pick(&[
            "这一周辛苦了，给周末留点时间。",
            "快到周末了，收个轻松的尾吧。",
        ]),
        (_, _, _) if hour >= 19 => pick(&[
            "辛苦了，今天可以慢慢收尾。",
            "把明天的第一步留在这里就好。",
            "忙了一天，也别忘了休息。",
        ]),
        (_, _, _) if (11..14).contains(&hour) => {
            pick(&["记得好好吃饭，歇一会儿。", "忙里偷闲，给午后留点精神。"])
        }
        (3..=5, _, _) => pick(&["春光正好，忙完出去走走吧。", "愿你今天也有个轻快的开始。"]),
        (6..=8, _, _) => pick(&["盛夏日长，记得喝杯水。", "愿今天有清风，也有好心情。"]),
        (9..=11, _, _) => pick(&["秋日渐凉，记得添件衣服。", "愿今天的努力有小小的收获。"]),
        _ => pick(&[
            "天气渐冷，手边放杯热茶吧。",
            "冬日里，愿你有暖意，也有余裕。",
        ]),
    };
    (hello, message)
}

pub(super) fn gutter(width: f32) -> f32 {
    if width < 1000. {
        20.
    } else {
        (width * 0.025).clamp(30., 64.).round()
    }
}

impl Screen {
    pub(super) fn shell(&mut self, ui: &mut Ui, d: &Value, busy: bool, send: &mut Option<Action>) {
        let short = ui.available_height() < 690.;
        let height = if short { 108. } else { 145. };
        let nav = if short { 49. } else { 57. };
        let enabled = self.modal_free();
        egui::Panel::top("workspace")
            .exact_size(height + nav)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(colors(ui).surface))
            .show(ui, |ui| {
                let all = ui.max_rect();
                let top = Rect::from_min_size(all.min, vec2(all.width(), height));
                continuity::banner(ui, top);
                let inset = vec2(gutter(all.width()), 0.);
                let area = top.shrink2(inset);
                let compact = area.width() < 980.;
                let left = if compact {
                    211.
                } else {
                    (area.width() * 0.245).clamp(254., 338.)
                };
                let right = if compact {
                    144.
                } else {
                    (area.width() * 0.176).clamp(178., 254.)
                };
                let width = (area.width() - left - right).min(746.);
                let x = area.left() + left + ((area.width() - left - right - width) * 0.5).max(0.);
                let dock = Rect::from_center_size(
                    pos2(x + width * 0.5, area.center().y),
                    vec2(width, if short { 90. } else { 112. }),
                );
                self.identity(ui, area, dock.left(), d, short, busy, send);
                self.assistant_dock(ui, dock, enabled, busy, send);
                self.navigation(
                    ui,
                    Rect::from_min_max(top.left_bottom(), all.max).shrink2(inset),
                    d,
                    enabled,
                    send,
                );
                rule(ui, all.left_bottom(), all.right_bottom());
            });
    }
    pub(super) fn modal_free(&self) -> bool {
        self.prompt.is_none()
            && self.confirm.is_none()
            && self.tools.form.is_none()
            && self.tools.history.is_none()
    }
    fn identity(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        left_end: f32,
        d: &Value,
        short: bool,
        busy: bool,
        send: &mut Option<Action>,
    ) {
        let c = colors(ui);
        let demo = d["hub"]["server"]["demo"] == true;
        let y = r.top() + if short { 24. } else { 33. };
        let brand = pos2(r.left(), y);
        let mark = if short { 28. } else { 34. };
        logo(ui, brand + vec2(mark * 0.5, 0.), mark, "trellis");
        at(
            ui,
            brand + vec2(mark + 9., 0.),
            "Trellis",
            weight(if short { 21. } else { 23. }),
            c.ink,
        );
        if demo {
            badge(ui, brand + vec2(mark + 99., 0.), "演示", c.warn, c.warn_bg);
        }
        if hit(
            ui,
            Rect::from_center_size(brand + vec2(59., 0.), vec2(118., 35.)),
            "brand",
            "返回总览",
        )
        .clicked()
        {
            self.visit(0, send);
        }
        let now = chrono::Local::now();
        let (hello, phrase) = welcome(now.date_naive(), now.hour());
        let greeting = if self.display_name.is_empty() {
            hello.into()
        } else {
            format!("{hello}，{}", self.display_name)
        };
        let max = left_end - r.left() - 14.;
        line(
            ui,
            r.left_top() + vec2(0., if short { 58. } else { 79. }),
            max,
            &greeting,
            weight(if short { 18. } else { 22. }),
            c.ink,
        );
        line(
            ui,
            r.left_top() + vec2(0., if short { 84. } else { 110. }),
            max,
            phrase,
            regular(if max < 222. { 12. } else { 13. }),
            c.muted,
        );
        let control = |dx, w| Rect::from_center_size(pos2(r.right() - dx, y + 2.), vec2(w, 34.));
        let toolbar = control(64., 134.).expand2(vec2(3., 3.));
        ui.painter().rect(
            toolbar,
            19,
            c.surface.gamma_multiply(0.94),
            Stroke::new(1., c.border.gamma_multiply(0.7)),
            StrokeKind::Inside,
        );
        let avatar = control(24., 48.);
        let response = hit(ui, avatar, "profile", "修改名称");
        let dot = avatar.center() - vec2(6., 0.);
        ui.painter().circle_filled(
            dot,
            16.,
            if response.hovered() {
                c.primary_hover
            } else {
                c.primary
            },
        );
        if let Some(first) = self.display_name.chars().next() {
            ui.painter().text(
                dot,
                Align2::CENTER_CENTER,
                first,
                weight(14.),
                Color32::WHITE,
            );
        } else {
            icon(ui, dot, Glyph::Person, 18., Color32::WHITE);
        }
        icon(
            ui,
            avatar.right_center() - vec2(4., 0.),
            Glyph::Down,
            12.,
            c.body,
        );
        let tip = if self.display_name.is_empty() {
            "设置显示名称".into()
        } else {
            format!("{}  ·  修改名称", self.display_name)
        };
        if response.on_hover_text(tip).clicked() && !busy {
            self.edit(work::Form::new(
                "个人信息",
                "display-name",
                json!({"name":self.display_name}),
                vec![work::Field::Line("name", "显示名称")],
            ));
        }
        let dark = ui.visuals().dark_mode;
        if arrow(
            ui,
            control(71., 32.),
            "appearance",
            if dark {
                "切换到浅色"
            } else {
                "切换到深色"
            },
            if dark { Glyph::Sun } else { Glyph::Moon },
        )
        .clicked()
            && !busy
            && self.modal_free()
        {
            *send = Some(("appearance", json!({"dark":!dark})));
        }
        let refresh = control(109., 32.);
        if busy && self.prompt.is_none() {
            ui.place(
                Rect::from_center_size(refresh.center(), vec2(16., 16.)),
                egui::Spinner::new().size(15.).color(c.accent),
            );
        } else {
            let status = if self.refreshed.is_empty() {
                "刷新".to_owned()
            } else {
                format!("刷新  ·  上次同步 {}", self.refreshed)
            };
            if arrow(ui, refresh, "refresh", &status, Glyph::Refresh).clicked() && !busy {
                *send = Some(self.refresh(true));
            }
        }
        let day = ["一", "二", "三", "四", "五", "六", "日"]
            [now.weekday().num_days_from_monday() as usize];
        let date = format!("{}  周{day}", now.format("%-m月%-d日"));
        let center = r.right_bottom() - vec2(60., if short { 25. } else { 34. });
        let chip = Rect::from_center_size(center, vec2(124., 30.));
        ui.painter()
            .rect_filled(chip, 10, c.surface.gamma_multiply(0.9));
        icon(
            ui,
            chip.left_center() + vec2(17., 0.),
            Glyph::Calendar,
            15.,
            c.accent,
        );
        ui.painter().text(
            center + vec2(10., 0.),
            Align2::CENTER_CENTER,
            date,
            regular(12.5),
            c.body,
        );
    }
    fn navigation(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        d: &Value,
        enabled: bool,
        send: &mut Option<Action>,
    ) {
        let c = colors(ui);
        let h = &d["hub"];
        let y = r.center().y;
        let b = |x, w| Rect::from_center_size(pos2(x, y), vec2(w, 35.));
        let narrow = r.width() < 990.;
        let add_width = if narrow { 96. } else { 112. };
        let create = b(r.right() - add_width * 0.5, add_width);
        let response = hit(ui, create, "create", "新建任务");
        solid(ui, create, &response, "新建任务", Some(Glyph::Plus));
        if enabled
            && (response.clicked()
                || ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::N)))
        {
            self.create(h, Value::Null);
        }
        let search_id = egui::Id::unique("top-search");
        if enabled && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::K)) {
            if self.route.page == 10 {
                self.visit(0, send);
            }
            ui.memory_mut(|m| m.request_focus(search_id));
        }
        let search_width = (r.width() * 0.193).clamp(173., 278.);
        let area = b(create.left() - 12. - search_width * 0.5, search_width);
        if self.route.page != 10 {
            let focused = ui.memory(|m| m.has_focus(search_id));
            ui.painter().rect(
                area,
                9,
                if focused {
                    colors(ui).surface
                } else {
                    colors(ui).rail
                },
                Stroke::new(
                    1.,
                    if focused {
                        colors(ui).accent
                    } else {
                        colors(ui).rule
                    },
                ),
                StrokeKind::Inside,
            );
            icon(
                ui,
                area.left_center() + vec2(17., 0.),
                Glyph::Search,
                17.,
                colors(ui).soft,
            );
            let inner = Rect::from_min_max(area.min + vec2(32., 0.), area.max - vec2(52., 0.));
            let edit = egui::TextEdit::singleline(&mut self.route.query)
                .id(search_id)
                .font(regular(13.5))
                .hint_text(
                    RichText::new(if narrow {
                        "搜索"
                    } else if self.route.page == 0 {
                        "搜索任务或会话"
                    } else {
                        "搜索当前页"
                    })
                    .color(colors(ui).soft),
                )
                .frame(egui::Frame::NONE)
                .desired_width(inner.width())
                .align(Align2::LEFT_CENTER);
            if ui.place(inner, edit).changed() {
                self.route.limit = 0;
                self.clear_details();
            }
            if self.route.query.is_empty() {
                let key = b(area.right() - 28., 42.).shrink2(vec2(1., 7.));
                ui.painter().rect(
                    key,
                    5,
                    colors(ui).surface,
                    Stroke::new(1., colors(ui).border),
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
                    colors(ui).muted,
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
                self.route.query.clear();
                self.clear_details();
                self.route.limit = 0;
            }
        }
        let count = items(&h["inbox"])
            .iter()
            .filter(|entry| entry["status"] == "pending")
            .count();
        let size = |id: usize| {
            let title = if narrow { short_title(id) } else { PAGES[id] };
            let extra = if id == 6 && count > 0 { 28. } else { 0. };
            14. * title.chars().count() as f32 + if narrow { 21. } else { 46. } + extra
        };
        let room = area.left() - r.left();
        let has_menu = ORDER.iter().copied().map(size).sum::<f32>() + 6. > room;
        let end = area.left()
            - if !has_menu {
                6.
            } else if narrow {
                78.
            } else {
                93.
            };
        let mut used = 0.;
        let mut visible = Vec::new();
        for id in ORDER {
            let w = size(id);
            if r.left() + used + w > end {
                break;
            }
            visible.push(id);
            used += w;
        }
        if !visible.contains(&self.route.page) {
            while !visible.is_empty() && r.left() + used + size(self.route.page) > end {
                used -= size(visible.pop().unwrap());
            }
            visible.push(self.route.page);
        }
        let mut x = r.left();
        for &page in &visible {
            let width = size(page);
            let title = if narrow {
                short_title(page)
            } else {
                PAGES[page]
            };
            let tile = Rect::from_min_size(pos2(x, r.top()), vec2(width, r.height()));
            let selected = page == self.route.page;
            let res = hit(ui, tile, ("nav", page), PAGES[page]);
            if selected {
                let underline =
                    Rect::from_min_size(tile.left_bottom() + vec2(8., -3.), vec2(width - 16., 3.));
                ui.painter().rect_filled(underline, 2, c.primary);
            } else if res.hovered() {
                ui.painter()
                    .rect_filled(tile.shrink2(vec2(2., 8.)), 9, c.hover);
            }
            let fg = if selected || res.hovered() {
                c.accent
            } else {
                c.body
            };
            if !narrow {
                icon(
                    ui,
                    pos2(x + 18., y),
                    ICONS[page],
                    17.,
                    if selected { fg } else { c.muted },
                );
            }
            at(
                ui,
                pos2(x + if narrow { 10. } else { 33. }, y),
                title,
                if selected { weight(14.) } else { regular(14.) },
                fg,
            );
            if page == 6 && count > 0 {
                let amount = if count > 99 {
                    "99+".to_string()
                } else {
                    count.to_string()
                };
                badge(ui, pos2(tile.right() - 22., y), &amount, c.accent, c.tint);
            }
            if res.clicked() {
                self.visit(page, send);
            }
            x += width;
        }
        if visible.len() == ORDER.len() {
            return;
        }
        let more = b(x + 37., 69.);
        let res = hit(ui, more, "more-views", "更多");
        if res.hovered() {
            ui.painter().rect_filled(more, 8, c.hover);
        }
        at(
            ui,
            more.left_center() + vec2(10., 0.),
            "更多",
            regular(14.),
            c.muted,
        );
        icon(
            ui,
            more.right_center() - vec2(16., 0.),
            Glyph::Down,
            14.,
            c.muted,
        );
        if !items(&d["discovery"]["pending"]).is_empty() && !visible.contains(&13) {
            ui.painter()
                .circle_filled(more.right_top() + vec2(-9., 8.), 3., c.warn);
        }
        egui::Popup::menu(&res).show(|ui| {
            ui.set_width(164.);
            ui.spacing_mut().item_spacing.y = 3.;
            for id in ORDER.into_iter().filter(|id| !visible.contains(id)) {
                let row = ui.allocate_space(vec2(ui.available_width(), 34.)).1;
                let click = hit(ui, row, ("menu", id), PAGES[id]);
                if click.hovered() {
                    ui.painter().rect_filled(row, 7, c.tint);
                }
                icon(
                    ui,
                    row.left_center() + vec2(19., 0.),
                    ICONS[id],
                    17.,
                    c.muted,
                );
                at(
                    ui,
                    row.left_center() + vec2(37., 0.),
                    PAGES[id],
                    regular(14.),
                    c.body,
                );
                if click.clicked() {
                    self.visit(id, send);
                    ui.close();
                }
            }
        });
    }
    pub(super) fn heading(&mut self, ui: &mut Ui) {
        if (self.route.page == 0 && self.route.query.trim().is_empty())
            || matches!(self.route.page, 5 | 8 | 13)
        {
            return;
        }
        if self.route.page == 1 && !self.route.task_focus.is_empty()
            || self.route.page == 2 && self.route.session_focus.is_some()
        {
            return;
        }
        let caption = if self.route.page == 0 {
            "搜索结果"
        } else if self.route.page == 1 && self.route.list_mode {
            "任务列表"
        } else {
            PAGES[self.route.page]
        };
        let r = ui.allocate_space(vec2(ui.available_width(), 35.)).1;
        at(ui, r.left_center(), caption, weight(22.), colors(ui).ink);
        if self.route.page == 1 {
            let mut view = usize::from(self.route.list_mode);
            tabs(
                ui,
                Rect::from_center_size(r.right_center() - vec2(62., 0.), vec2(124., 34.)),
                "task-view",
                &["看板", "列表"],
                &mut view,
            );
            self.route.list_mode = view == 1;
        }
        ui.add_space(2.);
    }
}
fn short_title(page: usize) -> &'static str {
    match page {
        0 => "总览",
        1 => "看板",
        2 => "会话",
        3 => "派单",
        4 => "记忆",
        6 => "项目与收件箱",
        _ => PAGES[page],
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn greeting_follows_local_day_and_time() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();
        assert_eq!(welcome(d, 8).0, "早上好");
        assert_eq!(welcome(d, 16).0, "下午好");
        assert_ne!(welcome(d, 8).1, welcome(d.succ_opt().unwrap(), 8).1);
        assert_ne!(welcome(d, 8).1, welcome(d, 23).1);
        assert_eq!(welcome(d, 9), welcome(d, 9));
        assert!(welcome(NaiveDate::from_ymd_opt(2027, 1, 1).unwrap(), 12)
            .1
            .contains("新年"));
    }
}
