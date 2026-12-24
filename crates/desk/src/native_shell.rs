//! Global tools live above the page. Horizontal navigation never steals width
//! from the task board, including when the client area is only 880 points.
use super::*;
use chrono::{Datelike, NaiveDate, Timelike, Weekday};
use egui::{pos2, vec2, Align2, Rect, Stroke, StrokeKind};
#[path = "native_continuity.rs"]
pub(super) mod continuity;
// Deep links remain stable. Each view has one home in the shell.
const WORK_PAGES: &[usize] = &[0, 1, 6, 2, 3];
const LEARN_PAGES: &[usize] = &[LEARN, 8, 4, 9];
const CLEAN_PAGES: &[usize] = &[CLEAN, 7];
const SETTINGS: &[usize] = &[5, 11, 10, 12, 13];
fn family(page: usize) -> &'static [usize] {
    [WORK_PAGES, LEARN_PAGES, CLEAN_PAGES, SETTINGS]
        .into_iter()
        .find(|pages| pages.contains(&page))
        .unwrap_or(WORK_PAGES)
}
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
        let enabled = self.modal_free();
        let height = if ui.available_height() < 690. {
            58.
        } else {
            68.
        };
        if enabled && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::J)) {
            self.assistant.open_chat(true);
        }
        egui::Panel::top("workspace")
            .exact_size(height)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(colors(ui).surface))
            .show(ui, |ui| {
                let all = ui.max_rect();
                let r = all.shrink2(vec2(gutter(all.width()), 0.));
                let left = self.identity(ui, r, d, busy, send);
                let n = self.pending_count();
                let assistant =
                    Rect::from_center_size(r.right_center() - vec2(210., 0.), vec2(100., 36.));
                self.assistant_button(ui, assistant, n);
                let main = Rect::from_min_max(
                    pos2(left, r.top()),
                    pos2(assistant.left() - 14., r.bottom()),
                );
                self.navigation(ui, main, d, enabled, send);
                rule(
                    ui,
                    all.left_bottom() - vec2(0., 0.5),
                    all.right_bottom() - vec2(0., 0.5),
                );
            });
    }
    pub(super) fn modal_free(&self) -> bool {
        !self.updates.as_ref().is_some_and(|u| u.open)
            && self.prompt.is_none()
            && self.confirm.is_none()
            && self.tools.form.is_none()
            && self.tools.history.is_none()
    }
    fn identity(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        d: &Value,
        busy: bool,
        send: &mut Option<Action>,
    ) -> f32 {
        let c = colors(ui);
        let demo = d["hub"]["server"]["demo"] == true;
        let compact = r.width() < 930.;
        let brand = r.left_center();
        let mark = if compact { 28. } else { 31. };
        logo(ui, brand + vec2(mark * 0.5, 0.), mark, "trellis");
        let mut end = mark + 8.;
        if !(compact && demo) {
            at(
                ui,
                brand + vec2(end, 0.),
                "Trellis",
                weight(if compact { 19. } else { 21. }),
                c.ink,
            );
            end += if compact { 61. } else { 68. };
        }
        if demo {
            badge(ui, brand + vec2(end + 20., 0.), "演示", c.warn, c.warn_bg);
            end += 43.;
        }
        if hit(
            ui,
            Rect::from_min_size(brand - vec2(0., 18.), vec2(end, 36.)),
            "brand",
            "返回总览",
        )
        .clicked()
        {
            self.visit(0, send);
        }
        let control = |dx| Rect::from_center_size(r.right_center() - vec2(dx, 0.), vec2(34., 34.));
        let avatar = control(17.);
        let response = hit(ui, avatar, "profile", "修改名称");
        let dot = avatar.center();
        ui.painter().circle_filled(
            dot,
            15.,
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
        let now = chrono::Local::now();
        let (hello, phrase) = welcome(now.date_naive(), now.hour());
        let name = if self.display_name.is_empty() {
            hello.into()
        } else {
            format!("{hello}，{}", self.display_name)
        };
        if response
            .on_hover_text(format!("{name}\n{phrase}\n修改显示名称"))
            .clicked()
            && !busy
        {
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
            control(95.),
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
        let refresh = control(132.);
        if busy && self.prompt.is_none() {
            ui.place(
                Rect::from_center_size(refresh.center(), vec2(16., 16.)),
                egui::Spinner::new().size(15.).color(c.accent),
            );
        } else {
            let issue = self.messages.issue();
            let status = if !issue.is_empty() {
                ui.painter()
                    .circle_filled(refresh.right_top() + vec2(-5., 5.), 4., c.danger);
                format!("同步失败，点击重试\n{issue}")
            } else if self.refreshed.is_empty() {
                "刷新".into()
            } else {
                format!("刷新  ·  上次同步 {}", self.refreshed)
            };
            if arrow(ui, refresh, "refresh", &status, Glyph::Refresh).clicked() && !busy {
                *send = Some(if issue.is_empty() {
                    self.refresh(true)
                } else {
                    ("state", json!({"rescan":true}))
                });
            }
        }
        let more = control(57.);
        if family(self.route.page) == SETTINGS {
            ui.painter().rect_filled(more, 9, c.tint);
        }
        let res = arrow(ui, more, "more-views", "设置与记录", Glyph::Settings);
        if self.updates.as_ref().is_some_and(|u| u.available()) {
            ui.painter()
                .circle_filled(more.right_top() + vec2(-5., 5.), 4., c.accent);
        }
        self.settings_menu(ui, &res, send);
        let sep = brand + vec2(end + if compact { 7. } else { 18. }, 0.);
        rule(ui, sep - vec2(0., 10.), sep + vec2(0., 10.));
        sep.x + if compact { 7. } else { 16. }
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
        let narrow = r.width() < 572.;
        let width = if narrow {
            70.
        } else if r.width() < 725. {
            84.
        } else {
            97.
        };
        let gap = if narrow { 1. } else { 5. };
        let add_width = if narrow { 72. } else { 104. };
        let create = b(r.right() - add_width * 0.5, add_width);
        let response = hit(ui, create, "create", "新建任务");
        solid(
            ui,
            create,
            &response,
            if narrow { "新建" } else { "新建任务" },
            Some(Glyph::Plus),
        );
        if enabled
            && (response.clicked()
                || ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::N)))
        {
            self.assistant.hide();
            self.create(h, Value::Null);
        }
        let search_id = egui::Id::unique("top-search");
        if enabled && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::K)) {
            self.assistant.hide();
            if matches!(self.route.page, 10 | 11) {
                self.visit(0, send);
            }
            ui.memory_mut(|m| m.request_focus(search_id));
        }
        let search_width = (r.width() - 3. * (width + gap) - add_width - 25.).clamp(95., 285.);
        let area = b(create.left() - 11. - search_width * 0.5, search_width);
        if !matches!(self.route.page, 10 | 11) {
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
            let show_key = area.width() >= 148.;
            let inset = if !self.route.query.is_empty() {
                32.
            } else if show_key {
                52.
            } else {
                9.
            };
            let inner = Rect::from_min_max(area.min + vec2(32., 0.), area.max - vec2(inset, 0.));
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
            if self.route.query.is_empty() && show_key {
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
            } else if !self.route.query.is_empty()
                && arrow(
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
        let mut x = r.left();
        let current = family(self.route.page)[0];
        for (page, title, glyph) in [
            (0, "工作", Glyph::Dashboard),
            (LEARN, "积累", Glyph::Idea),
            (CLEAN, "清理", Glyph::Tray),
        ] {
            let tile = Rect::from_min_size(pos2(x, r.top()), vec2(width, r.height()));
            let res = hit(ui, tile, ("primary-nav", page), title);
            let selected = current == page;
            let fg = if selected || res.hovered() {
                c.accent
            } else {
                c.body
            };
            if selected {
                let bar = Rect::from_center_size(
                    tile.center_bottom() - vec2(0., 1.5),
                    vec2(width - 24., 3.),
                );
                ui.painter().rect_filled(bar, 2, c.primary);
            } else if res.hovered() {
                ui.painter()
                    .rect_filled(tile.shrink2(vec2(3., 9.)), 9, c.hover);
            }
            icon(ui, tile.center() - vec2(21., 0.), glyph, 18., fg);
            at(
                ui,
                tile.center() - vec2(5., 0.),
                title,
                if selected { weight(16.) } else { regular(16.) },
                fg,
            );
            if res.clicked() {
                self.visit(page, send);
            }
            x += width + gap;
        }
    }
    fn settings_menu(&mut self, ui: &Ui, res: &egui::Response, send: &mut Option<Action>) {
        let c = colors(ui);
        egui::Popup::menu(res).show(|ui| {
            ui.set_width(164.);
            ui.spacing_mut().item_spacing.y = 3.;
            for &id in SETTINGS {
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
            if let Some(updates) = &mut self.updates {
                ui.separator();
                let label = if updates.available() {
                    "Trellis 有新版本"
                } else {
                    "Trellis 更新"
                };
                if ui
                    .add_sized([ui.available_width(), 34.], egui::Button::new(label))
                    .clicked()
                {
                    updates.open = true;
                    ui.close();
                }
            }
        });
    }
    pub(super) fn heading(&mut self, ui: &mut Ui, send: &mut Option<Action>) {
        let r = ui.allocate_space(vec2(ui.available_width(), 35.)).1;
        let c = colors(ui);
        let mut x = r.left();
        for &id in family(self.route.page) {
            let caption = match id {
                0 if self.route.page == 0 && !self.route.query.trim().is_empty() => "搜索结果",
                0 => "当前工作",
                1 if self.route.list_mode => "任务列表",
                LEARN => "可复用",
                CLEAN => "清理建议",
                7 => "全部交付物",
                _ => PAGES[id],
            };
            let w = caption.chars().count() as f32 * 14. + 26.;
            let button = Rect::from_min_size(pos2(x, r.top()), vec2(w, 33.));
            let response = hit(ui, button, ("nav", id), caption);
            let selected = id == self.route.page;
            if selected || response.hovered() {
                ui.painter()
                    .rect_filled(button, 9, if selected { c.tint } else { c.hover });
            }
            at(
                ui,
                button.left_center() + vec2(13., 0.),
                caption,
                if selected { weight(14.) } else { regular(14.) },
                if selected { c.accent } else { c.body },
            );
            if response.clicked() {
                self.visit(id, send);
            }
            x += w + 4.;
        }
        if self.route.page == 0 && self.route.query.is_empty() && r.right() - x > 182. {
            let now = chrono::Local::now();
            let (hello, _) = welcome(now.date_naive(), now.hour());
            let day = ["一", "二", "三", "四", "五", "六", "日"]
                [now.weekday().num_days_from_monday() as usize];
            let greeting = if self.display_name.is_empty() {
                hello.to_owned()
            } else {
                format!("{hello}，{}", self.display_name)
            };
            let date = format!("{}  周{day}", now.format("%-m月%-d日"));
            let font = regular(13.);
            let w = ui
                .painter()
                .layout_no_wrap(greeting.clone(), font.clone(), c.muted)
                .size()
                .x;
            if w + 124. <= r.right() - x {
                right(
                    ui,
                    r.right_center() - vec2(121., 0.),
                    &greeting,
                    font,
                    c.body,
                );
                let sep = r.right_center() - vec2(108., 0.);
                rule(ui, sep - vec2(0., 6.), sep + vec2(0., 6.));
            }
            right(ui, r.right_center(), &date, regular(13.), c.muted);
        }
        if self.route.page == 1 && self.route.task_focus.is_empty() {
            let mut view = usize::from(self.route.list_mode);
            tabs(
                ui,
                Rect::from_center_size(r.right_center() - vec2(62., 0.), vec2(124., 34.)),
                "task-view",
                &["看板", "列表"],
                &mut view,
            );
            if view == 0
                && self.route.list_mode
                && (crate::lifecycle::stopped(&self.route.board.status)
                    || self.route.board.status == "quiet")
            {
                self.route.board.status.clear();
                self.filter_changed();
            }
            self.route.list_mode = view == 1;
        }
        ui.add_space(2.);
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
