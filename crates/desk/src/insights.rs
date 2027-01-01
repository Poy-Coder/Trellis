use super::*;
use vault::TokenUsage;
#[path = "report.rs"]
mod report;
pub(super) use report::export;

#[derive(Default)]
pub(super) struct Stats {
    by_client: BTreeMap<String, TokenUsage>,
    by_day: BTreeMap<NaiveDate, TokenUsage>,
    pub(super) activity: BTreeMap<NaiveDate, usize>,
    distribution: BTreeMap<&'static str, usize>,
    total: TokenUsage,
    measured: usize,
    sessions: usize,
}

impl Stats {
    pub(super) fn add(&mut self, day: NaiveDate, s: &vault::Session) {
        self.sessions += 1;
        *self.activity.entry(day).or_default() += 1;
        let name = trellis_local::clients::builtin(&s.agent).map_or("其他", |a| a.name.as_str());
        *self.distribution.entry(name).or_default() += 1;
        if let Some(t) = s.tokens {
            self.measured += 1;
            self.total = self.total.combine(t);
            let entry = self.by_client.entry(s.agent.clone()).or_default();
            *entry = entry.combine(t);
            let slot = self.by_day.entry(day).or_default();
            *slot = slot.combine(t);
        }
    }
    fn coverage(&self, clients: usize) -> String {
        format!(
            "本地计量覆盖 {}/{} 个客户端 · {}/{} 个主会话",
            self.by_client.len(),
            clients,
            self.measured,
            self.sessions
        )
    }
}

fn short(n: u64) -> String {
    for (unit, label) in [(1_000_000_000, "B"), (1_000_000, "M"), (1_000, "K")] {
        if n >= unit {
            return format!("{:.2}{label}", n as f64 / unit as f64);
        }
    }
    n.to_string()
}
fn detail(t: TokenUsage) -> String {
    format!(
        "已记录 {} Token\n输入 {} · 输出 {}\n缓存读取 {} · 写入 {}",
        t.total, t.input, t.output, t.cache_read, t.cache_write
    )
}
fn percent(n: u64, total: u64) -> String {
    if total == 0 {
        "—".into()
    } else {
        format!("{:.1}%", 100. * n as f64 / total as f64)
    }
}
fn shade(i: usize) -> Color32 {
    [
        0x7779e5, 0x22ac97, 0xe39859, 0x4aa2db, 0xc67abb, 0x7996b6, 0xbda54a, 0x9e86dc,
    ]
    .map(rgb)[i % 8]
}
fn bucket(d: NaiveDate, grain: usize) -> i64 {
    let n = i64::from(d.num_days_from_ce()) - 1;
    match grain {
        1 => n.div_euclid(7),
        2 => i64::from(d.year()) * 12 + i64::from(d.month0()),
        _ => n,
    }
}
fn start(index: i64, grain: usize) -> Option<NaiveDate> {
    match grain {
        2 => NaiveDate::from_ymd_opt(
            index.div_euclid(12) as i32,
            index.rem_euclid(12) as u32 + 1,
            1,
        ),
        _ => NaiveDate::from_num_days_from_ce_opt(
            (1 + index * if grain == 1 { 7 } else { 1 }) as i32,
        ),
    }
}

fn trend(ui: &mut Ui, range: &Period, grain: usize, stats: &Stats) {
    let c = colors(ui);
    let first = bucket(range.since, grain);
    let last = bucket(range.until, grain);
    let mut series = BTreeMap::<_, TokenUsage>::new();
    for (&d, &t) in &stats.by_day {
        let b = series.entry(bucket(d, grain)).or_default();
        *b = b.combine(t);
    }
    let peak = series.values().map(|t| t.total).max().unwrap_or(0).max(1);
    let count = (last - first + 1) as f32;
    let pitch = (ui.available_width() / count).max(8.);
    egui::ScrollArea::horizontal()
        .id_salt(("trend", first, last, grain))
        .stick_to_right(true)
        .show_viewport(ui, |ui, visible| {
            let r = ui.allocate_space(vec2(pitch * count, 94.)).1;
            let base = r.bottom() - 22.;
            rule(ui, pos2(r.left(), base), pos2(r.right(), base));
            let visible_start = first + (visible.left() / pitch).floor() as i64;
            let visible_end = last.min(first + (visible.right() / pitch).floor() as i64);
            let interval = (56. / pitch).ceil() as i64;
            for index in visible_start.max(first)..=visible_end {
                let from = start(index, grain).unwrap_or(range.since).max(range.since);
                let to = start(index + 1, grain)
                    .and_then(|d| d.pred_opt())
                    .unwrap_or(range.until)
                    .min(range.until);
                let x = r.left() + pitch * (index - first) as f32;
                let slot = Rect::from_min_size(pos2(x, r.top()), vec2(pitch, r.height()));
                let t = series.get(&index).copied();
                let response = ui.interact(
                    slot,
                    ui.scope_id().with(("usage", index)),
                    egui::Sense::hover(),
                );
                let h = t.map_or(0., |t| 68. * t.total as f32 / peak as f32);
                let w = (pitch * 0.69).min(30.);
                let bar = Rect::from_min_size(
                    pos2(slot.center().x - w / 2., base - h.max(2.)),
                    vec2(w, h.max(2.)),
                );
                ui.painter().rect_filled(
                    bar,
                    3,
                    if response.hovered() {
                        c.accent
                    } else if h > 0. {
                        shade(0)
                    } else {
                        c.border
                    },
                );
                response.on_hover_text(format!(
                    "{from} 至 {to}\n{}",
                    t.map_or_else(|| "无本地计量".into(), detail)
                ));
                if (index - first) % interval == 0 && x + 43. <= r.right() {
                    at(
                        ui,
                        pos2(x + (pitch / 2. - 18.).max(0.), base + 12.),
                        &from
                            .format(if grain == 2 { "%y/%m" } else { "%m/%d" })
                            .to_string(),
                        regular(11.),
                        c.muted,
                    );
                }
            }
        });
}

pub(super) fn show(ui: &mut Ui, stats: &Stats, clients: usize, range: &Period, grain: &mut usize) {
    let c = colors(ui);
    let t = stats.total;
    let width = ui.available_width();
    let a = ui.allocate_space(vec2(width, 48.)).1;
    let mut x = a.left();
    for (i, (label, value)) in [
        ("已记录 Token", short(t.total)),
        ("输入", short(t.input)),
        ("输出", short(t.output)),
        ("缓存读取", short(t.cache_read)),
        ("缓存命中率", percent(t.cache_read, t.input)),
    ]
    .into_iter()
    .enumerate()
    {
        at(ui, pos2(x, a.top() + 8.), label, regular(12.), c.muted);
        at(
            ui,
            pos2(x, a.top() + 34.),
            if stats.measured == 0 { "—" } else { &value },
            weight(if i == 0 { 25. } else { 20. }),
            if i == 0 { c.accent } else { c.ink },
        );
        x += width * if i == 0 { 0.24 } else { 0.19 };
    }
    let hint = if stats.measured == 0 {
        "没有可用的计量字段，不做估算".into()
    } else {
        format!(
            "{}\n输入含缓存，命中率 = 缓存读取 / 输入。优先采用客户端报告总量。",
            detail(t)
        )
    };
    ui.interact(a, ui.scope_id().with("usage totals"), egui::Sense::hover())
        .on_hover_text(hint);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(stats.coverage(clients))
                .size(12.)
                .color(c.muted),
        );
        ui.label(
            RichText::new("按会话更新时间统计 · 仅计已读取的日志片段")
                .size(12.)
                .color(c.muted),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let r = ui.allocate_space(vec2(118., 26.)).1;
            tabs(ui, r, "grain", &["日", "周", "月"], grain);
        });
    });
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(width * 0.39);
            let mut sorted = stats.by_client.iter().collect::<Vec<_>>();
            sorted.sort_by_key(|(_, t)| std::cmp::Reverse(t.total));
            if sorted.is_empty() {
                ui.weak("本区间暂无本地计量记录");
            }
            egui::ScrollArea::vertical()
                .id_salt("token-clients")
                .max_height(96.)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.;
                    for (i, (id, tokens)) in sorted.into_iter().enumerate() {
                        let (r, res) = ui.allocate_exact_size(
                            vec2(ui.available_width(), 21.),
                            egui::Sense::hover(),
                        );
                        line(ui, r.left_center(), 99., client(id), regular(12.), c.body);
                        let track = Rect::from_min_max(
                            r.left_center() + vec2(104., -3.),
                            r.right_center() - vec2(68., -3.),
                        );
                        ui.painter().rect_filled(track, 3, c.inset);
                        let w = track.width() * tokens.total as f32 / t.total.max(1) as f32;
                        ui.painter().rect_filled(
                            Rect::from_min_size(track.min, vec2(w, 6.)),
                            3,
                            shade(i),
                        );
                        right(
                            ui,
                            r.right_center(),
                            &short(tokens.total),
                            regular(12.),
                            c.body,
                        );
                        res.on_hover_text(format!(
                            "{} · {}\n{}",
                            client(id),
                            percent(tokens.total, t.total),
                            detail(*tokens)
                        ));
                    }
                });
        });
        ui.add_space(14.);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            trend(ui, range, *grain, stats);
        });
    });
}

#[test]
fn week_starts_monday_and_month_crosses_year() {
    let day = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
    for (grain, expected) in [(0, "2027-01-01"), (1, "2026-12-28"), (2, "2027-01-01")] {
        assert_eq!(
            start(bucket(day, grain), grain).unwrap().to_string(),
            expected
        );
    }
}
