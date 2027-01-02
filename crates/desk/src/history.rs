use super::*;
use chrono::{Datelike, Days};
#[path = "insights.rs"]
mod insights;
#[derive(Default)]
pub(super) struct History {
    pub(super) view: usize,
    pub(super) grain: usize,
    exported: Option<PathBuf>,
    device: String,
    pub(super) period: String,
    start: String,
    end: String,
    group: bool,
    project: String,
    sessions_only: bool,
    review_page: usize,
    show_children: bool,
    pub(super) query: String,
    selected: Option<(String, String, String)>,
    file: String,
    original: String,
    body: String,
    edit: bool,
    #[cfg(windows)]
    image: Option<(PathBuf, egui::TextureHandle)>,
}
#[derive(Clone)]
pub(super) struct Row {
    device: usize,
    session: usize,
    event: Option<vault::Session>,
    sliced: bool,
    time: chrono::NaiveDateTime,
    words: String,
}
fn search_text(s: &vault::Session) -> String {
    let fields = [
        &s.title[..],
        &s.digest,
        &s.project,
        &s.agent,
        client(&s.agent),
        &s.workspace,
        &s.session_id,
    ];
    fields.join("\n").to_lowercase()
}
fn matches_session(words: &str, query: &str) -> bool {
    query.split_whitespace().all(|term| words.contains(term))
}
impl Library {
    pub(super) fn index_sessions(&mut self) {
        let mut rows = vec![];
        for (device, (_, batch)) in self.devices.iter().enumerate() {
            let mut files = BTreeMap::<_, String>::new();
            for a in &batch.artifacts {
                let text = files.entry((&a.agent, &a.session_id)).or_default();
                text.push('\n');
                text.push_str(&a.path.to_lowercase());
            }
            let mut sliced = BTreeSet::new();
            let indices: BTreeMap<_, _> = batch
                .sessions
                .iter()
                .enumerate()
                .map(|(i, s)| ((&s.agent, &s.session_id), i))
                .collect();
            for e in &batch.events {
                let Some(time) = vault::local_time(&e.date) else {
                    continue;
                };
                let session = indices
                    .get(&(&e.agent, &e.session_id))
                    .copied()
                    .unwrap_or(usize::MAX);
                let parent = batch.sessions.get(session);
                if parent.is_some_and(|s| s.derived()) {
                    continue;
                }
                sliced.insert(session);
                let location = if e.agent == "git" {
                    e.session_id.clone()
                } else {
                    format!("{} #{}", e.source, e.line)
                };
                let title = format!(
                    "{} · {}",
                    e.kind,
                    e.digest.chars().take(72).collect::<String>()
                );
                let s = vault::Session {
                    agent: e.agent.clone(),
                    session_id: e.session_id.clone(),
                    date: e.date.clone(),
                    project: e.project.clone(),
                    title,
                    digest: e.digest.clone(),
                    workspace: parent.map(|p| p.workspace.clone()).unwrap_or_default(),
                    references: vec![location],
                    ..Default::default()
                };
                let words = search_text(&s)
                    + "\n"
                    + &e.body.to_lowercase()
                    + files
                        .get(&(&s.agent, &s.session_id))
                        .map_or("", String::as_str);
                rows.push(Row {
                    device,
                    session,
                    event: Some(s),
                    time,
                    words,
                    sliced: false,
                });
            }
            for (session, item) in batch.sessions.iter().enumerate() {
                if let Some(time) = vault::local_time(&item.date) {
                    rows.push(Row {
                        device,
                        session,
                        event: None,
                        sliced: sliced.contains(&session),
                        time,
                        words: search_text(item)
                            + files
                                .get(&(&item.agent, &item.session_id))
                                .map_or("", String::as_str),
                    });
                }
            }
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.time));
        self.timeline = rows;
    }
}
fn image_reference(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|v| v.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp"
    )
}
#[cfg(windows)]
fn preview_png(ctx: &egui::Context, path: &Path) -> Result<egui::TextureHandle> {
    let bytes = trellis_local::storage::read_limited(path, 8 * 1024 * 1024)?;
    let mut input =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(48 * 1024 * 1024);
    input.limits(limits);
    let pixels = input.decode()?.thumbnail(900, 600).to_rgba8();
    let size = [pixels.width() as usize, pixels.height() as usize];
    Ok(ctx.load_texture(
        "本机图片",
        egui::ColorImage::from_rgba_unmultiplied(size, &pixels),
        Default::default(),
    ))
}
fn checked_image(path: &Path) -> Result<()> {
    use std::io::Read;
    ensure!(image_reference(path), "不支持的图片类型");
    #[cfg(windows)]
    ensure!(
        matches!(path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
            && !path.components().any(
                |p| matches!(p,std::path::Component::Normal(n) if n.to_string_lossy().contains(':'))
            ),
        "仅支持本机图片"
    );
    let mut bytes = [0; 12];
    trellis_local::storage::open_regular(path)?.read_exact(&mut bytes)?;
    let valid = match path
        .extension()
        .unwrap()
        .to_string_lossy()
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "jpeg" | "jpg" => bytes.starts_with(&[255, 216, 255]),
        "webp" => bytes.starts_with(b"RIFF") && &bytes[8..] == b"WEBP",
        "bmp" => bytes.starts_with(b"BM"),
        "gif" => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        _ => false,
    };
    ensure!(valid, "图片格式不匹配");
    Ok(())
}

// Filenames are generated from Period::key, including for old, edited
// reports where the first paragraph may no longer contain the date.
fn review_scope(key: &str, labels: &BTreeMap<String, String>) -> String {
    let parse = || -> Option<_> {
        let year = key.get(..4)?.parse().ok()?;
        let rest = key.get(5..)?;
        if rest.starts_with("annual") {
            let p = Period::for_date(NaiveDate::from_ymd_opt(year, 1, 1)?, "year", false).ok()?;
            Some((p.since, p.until, 11))
        } else if let Some(q) = rest.strip_prefix('Q') {
            let q: u32 = q.get(..1)?.parse().ok()?;
            if !(1..=4).contains(&q) {
                return None;
            }
            let p = Period::for_date(
                NaiveDate::from_ymd_opt(year, 3 * q - 2, 1)?,
                "quarter",
                false,
            )
            .ok()?;
            Some((p.since, p.until, 7))
        } else if let (Some(start), Some(end)) = (
            key.get(..10).and_then(|s| s.parse::<NaiveDate>().ok()),
            key.get(11..21).and_then(|s| s.parse::<NaiveDate>().ok()),
        ) {
            Some((start, end, 21))
        } else {
            let p = Period::for_date(
                NaiveDate::from_ymd_opt(year, rest.get(..2)?.parse().ok()?, 1)?,
                "month",
                false,
            )
            .ok()?;
            Some((p.since, p.until, 7))
        }
    };
    let Some((start, end, n)) = parse() else {
        return "范围未记录".into();
    };
    let suffix = key[n..].trim_end_matches(".md").trim_start_matches('-');
    let known = labels
        .iter()
        .filter(|(id, _)| {
            suffix == id.as_str()
                || suffix
                    .strip_prefix(id.as_str())
                    .is_some_and(|s| s.starts_with('-'))
        })
        .max_by_key(|(id, _)| id.len());
    let suffix = suffix.rsplit_once('-').map_or(suffix, |(prefix, hash)| {
        if hash.len() == 8 && hash.bytes().all(|c| c.is_ascii_hexdigit()) {
            prefix
        } else {
            suffix
        }
    });
    let device = known.map_or_else(
        || match suffix.trim_end_matches("-deep") {
            "" | "deep" => "全部设备",
            s if s.len() == 8 && s.bytes().all(|c| c.is_ascii_hexdigit()) => "全部设备",
            s => s,
        },
        |(_, label)| label.as_str(),
    );
    format!("{start} 至 {end} · {device}")
}
impl History {
    pub(super) fn clear_preview(&mut self) {
        #[cfg(windows)]
        {
            self.image = None;
        }
    }
    pub(super) fn modified(&self) -> bool {
        self.body != self.original
    }
    pub(super) fn open(&mut self, lib: &Library, key: &str) {
        self.review_page = 0;
        self.file = format!("reviews/{key}");
        self.original = lib.notes.get(&self.file).cloned().unwrap_or_default();
        self.body = self.original.clone();
        self.edit = false;
    }
    fn range(&self, today: NaiveDate, first: NaiveDate) -> Result<Period> {
        let parse = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d");
        let (since, until) = match self.period.as_str() {
            "" => (today - Days::new(29), today),
            "全部" => (first, today),
            "自定义" => (parse(&self.start)?, parse(&self.end)?),
            other => {
                let (d, kind) = match other {
                    "本月" => (today, "month"),
                    "本周" => (today, "week"),
                    "本季" => (today, "quarter"),
                    year => (parse(&format!("{year}-01-01"))?, "year"),
                };
                let p = Period::for_date(d, kind, false)?;
                (p.since, p.until)
            }
        };
        ensure!(since <= until, "日期顺序无效");
        Ok(Period {
            since,
            until,
            local: false,
            device: (!self.device.is_empty()).then(|| self.device.clone()),
        })
    }
}
fn calendar(period: Option<&Period>, today: NaiveDate) -> (NaiveDate, NaiveDate) {
    if let Some(p) = period.filter(|p| {
        p.since.year() == p.until.year()
            && p.since.ordinal() == 1
            && (p.until.month(), p.until.day()) == (12, 31)
    }) {
        return (p.since, p.until);
    }
    let end = period.map_or(today, |p| p.until.min(today));
    (
        end.checked_sub_days(Days::new(364))
            .unwrap_or(NaiveDate::MIN),
        end,
    )
}
fn heatmap(
    ui: &mut Ui,
    period: Option<&Period>,
    today: NaiveDate,
    counts: &BTreeMap<NaiveDate, usize>,
) -> Option<NaiveDate> {
    let c = colors(ui);
    let (start, end) = calendar(period, today);
    let days = (end - start).num_days() as usize + 1;
    let offset = start.weekday().num_days_from_monday() as usize;
    let columns = (days + offset).div_ceil(7);
    let pitch = (ui.available_width() / columns.max(53) as f32).min(14.);
    let r = ui
        .allocate_space(vec2(ui.available_width(), pitch * 7. + 46.))
        .1;
    let mut last = -5;
    let mut selected = None;
    for i in 0..days {
        let date = start + Days::new(i as u64);
        let n = counts.get(&date).copied().unwrap_or(0);
        let col = ((i + offset) / 7) as i32;
        let p = r.min + vec2(col as f32 * pitch, 22. + ((i + offset) % 7) as f32 * pitch);
        if (date.day() == 1 || i == 0) && col - last >= 4 && col < 50 {
            at(
                ui,
                pos2(p.x, r.top() + 9.),
                &format!("{}月", date.month()),
                regular(11.),
                c.muted,
            );
            last = col;
        }
        let square = Rect::from_min_size(p, vec2(pitch - 1.6, pitch - 1.6));
        let val = match n {
            0 => 0.,
            1 => 0.28,
            2..=3 => 0.5,
            4..=7 => 0.72,
            _ => 1.,
        };
        ui.painter()
            .rect_filled(square, 2, c.inset.lerp_to_gamma(c.primary, val));
        if period.is_some_and(|p| date == p.since && date == p.until) {
            ui.painter()
                .rect_stroke(square, 2., Stroke::new(1.5, c.primary), StrokeKind::Outside);
        }
        if ui.rect_contains_pointer(square)
            && period.is_some_and(|p| date >= p.since && date <= p.until)
        {
            let hint = format!("{date} · {n} 条记录");
            if n > 0 {
                if ui
                    .interact(square, ui.scope_id().with(i), egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(format!("{hint} · 点击查看当日"))
                    .clicked()
                {
                    selected = Some(date);
                }
            } else {
                ui.interact(square, ui.scope_id().with(i), egui::Sense::hover())
                    .on_hover_text(hint);
            }
        }
    }
    at(
        ui,
        pos2(r.left(), r.bottom() - 9.),
        &format!("{start} 至 {end}   ·   点击亮格查看当日"),
        regular(11.),
        c.muted,
    );
    selected
}
impl Work {
    pub(super) fn history(&mut self, ui: &mut Ui, m: &mut Messages) {
        let lib = self.lib.clone();
        let c = colors(ui);
        let today = Local::now().date_naive();
        let mut years = BTreeSet::from([today.year(), today.year() - 1]);
        let mut first = today;
        let mut all = vec![];
        for row in &lib.timeline {
            let (id, b) = &lib.devices[row.device];
            if self.history.sessions_only && row.event.is_some()
                || !self.history.sessions_only && row.sliced
            {
                continue;
            }
            let s = row
                .event
                .as_ref()
                .unwrap_or_else(|| &b.sessions[row.session]);
            let day = row.time.date();
            years.insert(day.year());
            if !self.history.device.is_empty() && &self.history.device != id {
                continue;
            }
            if !s.derived() {
                first = first.min(day);
            }
            all.push((id, s, day, &row.words));
        }
        let range = self.history.range(today, first);
        let mut list = Vec::new();
        let mut children = vec![];
        let mut stats = insights::Stats::default();
        let mut active_devices = BTreeSet::new();
        let mut days = BTreeMap::new();
        let mut unique = BTreeSet::new();
        let mut projects = BTreeSet::new();
        let mut agents = BTreeMap::new();
        if let Ok(p) = &range {
            for (id, s, day, words) in all {
                if day >= p.since && day <= p.until {
                    if s.derived() {
                        children.push((id, s, words));
                        continue;
                    }
                    *days.entry(day).or_insert(0usize) += 1;
                    if s.agent != "git" && unique.insert((id, &s.agent, &s.session_id)) {
                        *agents.entry(s.agent.as_str()).or_insert(0usize) += 1;
                    }
                    active_devices.insert(id);
                    if !s.project.is_empty() {
                        projects.insert(&s.project);
                    }

                    list.push((id, s, words));
                }
            }
        }
        if let Ok(p) = &range {
            for (id, batch) in &lib.devices {
                if !self.history.device.is_empty() && id != &self.history.device {
                    continue;
                }
                for s in batch.sessions.iter().filter(|s| !s.derived()) {
                    if let Some(at) = vault::local_time(&s.date)
                        .filter(|at| (p.since..=p.until).contains(&at.date()))
                    {
                        stats.add(at.date(), s)
                    }
                }
            }
        }
        let can_generate = !list.is_empty() && self.job.is_none() && !self.history.modified();
        let devices = lib
            .devices
            .iter()
            .map(|(id, _)| (id.clone(), self.label(id)))
            .collect::<Vec<_>>();
        card(ui, |ui| {
            let w = ui.available_width();
            let left = (w * 0.55).min(w - 370.);
            let mut options = vec![("全部".to_string(), "全部".to_string())];
            options.extend(
                years
                    .iter()
                    .rev()
                    .map(|y| (y.to_string(), format!("{y} 年"))),
            );
            options.extend(["本周", "本月", "本季", "自定义"].map(|x| (x.into(), x.into())));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.;
                let switch = ui.allocate_space(vec2(164., 30.)).1;
                tabs(
                    ui,
                    switch,
                    "overview",
                    &["活跃度", "Token 用量"],
                    &mut self.history.view,
                );
                choose(ui, "device", &mut self.history.device, "全部设备", devices);
                choose(ui, "period", &mut self.history.period, "近 30 天", options);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(can_generate, |ui| {
                        if let Ok(p) = &range {
                            if primary(
                                ui,
                                if p.key().ends_with("-annual") {
                                    "生成年度总结"
                                } else {
                                    "生成深度总结"
                                },
                                None,
                            ) {
                                self.prepare(Input::Annual { period: p.clone() });
                            }
                        }
                    });
                    if ui
                        .add_enabled(!list.is_empty(), egui::Button::new("导出战报卡片"))
                        .on_hover_text("导出战报卡片 (PNG) · 仅含汇总数据")
                        .clicked()
                    {
                        if let Ok(p) = &range {
                            match insights::export(
                                &self.app.dir,
                                p,
                                &stats,
                                active_devices.len(),
                                agents.len(),
                                ui.visuals().dark_mode,
                                self.app.demo,
                            ) {
                                Ok(path) => {
                                    self.history.exported = Some(path);
                                    m.success("战报已保存 · 点击「打开战报」查看");
                                }
                                Err(e) => m.error(format!("导出失败 · {e}")),
                            }
                        }
                    }
                    if let Some(path) = &self.history.exported {
                        if ui
                            .small_button("打开战报")
                            .on_hover_text(path.display().to_string())
                            .clicked()
                        {
                            match checked_image(path) {
                                Ok(()) => open_file(path, m),
                                Err(e) => m.error(e.to_string()),
                            }
                        }
                    }
                    if w > 940. {
                        ui.add_enabled_ui(self.job.is_none(), |ui| {
                            if ui.button("扫描本机").clicked() {
                                self.refresh(true);
                            }
                            if ui.button("刷新 Vault").clicked() {
                                self.refresh(false);
                            }
                        });
                    }
                });
            });
            if self.history.period == "自定义" {
                ui.horizontal(|ui| {
                    text_box(ui, &mut self.history.start, "YYYY-MM-DD", 106.);
                    ui.weak("至");
                    text_box(ui, &mut self.history.end, "YYYY-MM-DD", 106.);
                    if range.is_err() {
                        ui.colored_label(c.warn, "请输入有效日期");
                    }
                });
            }
            if self.history.view == 1 {
                if let Ok(p) = &range {
                    insights::show(ui, &stats, agents.len(), p, &mut self.history.grain);
                }
                return;
            }
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(left);
                    if let Some(day) = heatmap(ui, range.as_ref().ok(), today, &days) {
                        self.history.period = "自定义".into();
                        self.history.start = day.to_string();
                        self.history.end = day.to_string();
                        if !self.history.modified() {
                            self.history.file.clear();
                        }
                        ui.ctx().request_repaint();
                    }
                });
                ui.add_space(12.);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        for (num, label) in [
                            (days.len(), "活跃天数"),
                            (projects.len(), "参与项目"),
                            (unique.len(), "主会话"),
                        ] {
                            ui.weak(label);
                            ui.label(strong(ui, &num.to_string(), 20.));
                            ui.add_space(10.);
                        }
                    });
                    let mut sorted = agents.into_iter().collect::<Vec<_>>();
                    sorted.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
                    let shades = [
                        c.primary,
                        rgb(0x9aa7ec),
                        rgb(0x727dd5),
                        rgb(0x40aac6),
                        rgb(0x22a995),
                        rgb(0xc18e58),
                        rgb(0xb3759f),
                        rgb(0x678eae),
                    ];
                    let bar = ui.allocate_space(vec2(ui.available_width(), 7.)).1;
                    ui.painter().rect_filled(bar, 3, c.inset);
                    let mut x = bar.left();
                    for (i, (_, n)) in sorted.iter().enumerate() {
                        let width = bar.width() * *n as f32 / unique.len().max(1) as f32;
                        ui.painter().rect_filled(
                            Rect::from_min_size(pos2(x, bar.top()), vec2((width - 1.).max(1.), 7.)),
                            2,
                            shades[i % 8],
                        );
                        x += width;
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.;
                        if sorted.is_empty() {
                            ui.weak("没有主会话，请扫描本机或切换日期范围");
                        }
                        for (i, (a, n)) in sorted.iter().take(8).enumerate() {
                            let text = format!(
                                "{} {:.0}%",
                                client(a),
                                *n as f32 * 100. / unique.len().max(1) as f32
                            );
                            let width = ui
                                .painter()
                                .layout_no_wrap(text.clone(), regular(12.), c.body)
                                .size()
                                .x;
                            let (r, res) = ui.allocate_exact_size(
                                vec2(width.min(142.) + 17., 19.),
                                egui::Sense::hover(),
                            );
                            ui.painter().circle_filled(
                                r.left_center() + vec2(4., 0.),
                                3.5,
                                shades[i],
                            );
                            line(
                                ui,
                                r.left_center() + vec2(13., 0.),
                                r.width() - 13.,
                                &text,
                                regular(12.),
                                c.body,
                            );
                            res.on_hover_text(format!("{} · {} 个主会话", client(a), n));
                        }
                    });
                });
            });
        });
        let (mut catalog, mut reader) = split(ui, 0.42);
        let ui = &mut catalog;
        ui.horizontal(|ui| {
            ui.add_space(8.);
            ui.selectable_value(&mut self.history.group, false, "时间轴");
            ui.selectable_value(&mut self.history.group, true, "按项目");
            ui.checkbox(&mut self.history.sessions_only, "按会话更新");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(8.);
                let reviews = lib
                    .notes
                    .keys()
                    .filter_map(|s| s.strip_prefix("reviews/"))
                    .collect::<Vec<_>>();
                ui.menu_button(format!("查看总结 ({})", reviews.len()), |ui| {
                    if reviews.is_empty() {
                        ui.weak("暂无已保存的总结");
                    }
                    for key in reviews.iter().rev() {
                        if ui
                            .add_enabled(
                                self.history.original == self.history.body,
                                egui::Button::new(format!(
                                    "{}\n{key}",
                                    review_scope(key, &lib.labels)
                                )),
                            )
                            .clicked()
                        {
                            self.history.open(&lib, key);
                            ui.close();
                        }
                    }
                });
            });
        });
        let key = |id: &String, s: &vault::Session| {
            (
                id.clone(),
                s.agent.clone(),
                format!("{}:{}:{:?}", s.session_id, s.date, s.references.first()),
            )
        };
        ui.horizontal_wrapped(|ui| {
            choose(
                ui,
                "history-project",
                &mut self.history.project,
                "全部项目",
                projects.iter().map(|p| ((*p).clone(), (*p).clone())),
            );
            ui.weak("本地总结按项目与日期生成");
        });
        ui.horizontal(|ui| {
            ui.add_space(8.);
            let width = ui.available_width()
                - if self.history.query.is_empty() {
                    12.
                } else {
                    58.
                };
            text_box(
                ui,
                &mut self.history.query,
                "搜索问题、结论、项目或文件名",
                width,
            );
            if !self.history.query.is_empty() && ui.small_button("清空").clicked() {
                self.history.query.clear();
            }
        });
        if !children.is_empty() {
            ui.checkbox(
                &mut self.history.show_children,
                format!("显示 {} 条派生与审核线程（不计入总结）", children.len()),
            );
            if self.history.show_children {
                list.extend(children);
                list.sort_by(|a, b| b.1.date.cmp(&a.1.date));
            }
        }
        if self.history.group {
            list.sort_by_key(|(_, a, _)| &a.project);
        }
        if !self.history.project.is_empty() {
            list.retain(|(_, s, _)| s.project == self.history.project);
        }
        let q = self.history.query.trim().to_lowercase();
        if !q.is_empty() {
            list.retain(|(_, _, words)| matches_session(words, &q));
            ui.weak(format!("  找到 {} 条记录 · 搜索不影响总结范围", list.len()));
        }
        let mut selected = list
            .iter()
            .position(|(id, s, _)| self.history.selected.as_ref() == Some(&key(id, s)))
            .unwrap_or_default();
        if list.is_empty() {
            empty(
                ui,
                Glyph::History,
                if q.is_empty() {
                    "请扫描本机或切换时间范围"
                } else {
                    "请更换关键词或扩大时间范围"
                },
            );
        }
        ui.spacing_mut().item_spacing.y = 0.;
        let area = egui::ScrollArea::vertical()
            .id_salt((
                "history-list",
                &q,
                &self.history.device,
                &self.history.period,
                self.history.group,
                &self.history.project,
                self.history.sessions_only,
            ))
            .auto_shrink([false, false]);
        #[cfg(windows)]
        let area = if self.shots.as_ref().is_some_and(|(_, i, _)| *i == 18) {
            area.vertical_scroll_offset((81. * list.len() as f32 - ui.available_height()).max(0.))
        } else if self.shots.as_ref().is_some_and(|(_, i, _)| *i >= 21) {
            area.vertical_scroll_offset(0.)
        } else {
            area
        };
        area.show_rows(ui, 81., list.len(), |ui, rows| {
            for i in rows {
                let (id, s, _) = list[i];
                let (r, res) = item(ui, 81., i == selected && self.history.file.is_empty());
                rule(ui, r.left_bottom(), r.right_bottom());
                let p = r.min + vec2(15., 16.);
                let w = r.width() - 32.;
                let title = if self.history.group {
                    format!("{}  /  {}", s.project, s.title)
                } else {
                    s.title.clone()
                };
                line(
                    ui,
                    p,
                    w,
                    &title,
                    weight(15.),
                    if s.agent == "git" { c.accent } else { c.ink },
                );
                let answer = s
                    .digest
                    .split_once("结论 · ")
                    .map_or(s.digest.as_str(), |(_, a)| a);
                line(ui, p + vec2(0., 25.), w, answer, regular(13.5), c.body);
                logo(ui, p + vec2(8., 47.), 16., &s.agent);
                line(
                    ui,
                    p + vec2(22., 47.),
                    w - 22.,
                    &format!(
                        "{}   ·   {}   ·   {}",
                        client(&s.agent),
                        self.label(id),
                        stamp(&s.date)
                    ),
                    regular(12.),
                    c.muted,
                );
                if res.clicked() {
                    if self.history.body != self.history.original {
                        m.info("请先保存修改或放弃编辑");
                        continue;
                    }
                    selected = i;
                    self.history.selected = Some(key(id, s));
                    self.history.file.clear();
                }
            }
        });
        let ui = &mut reader;
        egui::ScrollArea::vertical()
            .id_salt((
                "detail",
                list.get(selected).map(|(d, s, _)| key(d, s)),
                &self.history.file,
            ))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if let Ok(period) = &range {
                    let device = period
                        .device
                        .as_deref()
                        .map(|id| self.label(id))
                        .unwrap_or_else(|| "全部设备".into());
                    let scope =
                        format!("新建范围 · {} 至 {} · {device}", period.since, period.until);
                    let narrow = ui.available_width() < 600.;
                    if narrow {
                        ui.weak(&scope);
                    }
                    ui.horizontal_wrapped(|ui| {
                        if !narrow {
                            ui.weak(&scope);
                        }
                        ui.add_enabled_ui(can_generate, |ui| {
                            if ui
                                .button(if self.history.project.is_empty() {
                                    "生成本地总结".into()
                                } else {
                                    format!("生成 {} 项目总结", self.history.project)
                                })
                                .on_hover_text("按上方筛选范围生成并保存 Markdown")
                                .clicked()
                            {
                                let period = period.clone();
                                let project = self.history.project.clone();
                                self.start("生成本地总结", move |app, v| {
                                    let key = if project.is_empty() {
                                        review::basic(v, &period)?
                                    } else {
                                        review::project_review(v, &period, &project)?
                                    };
                                    let mut change = Change::reload(app, v, "总结已保存")?;
                                    change.review = Some(key);
                                    Ok(change)
                                });
                            }
                        });
                        self.model_picker(ui);
                    });
                    ui.separator();
                }
                if !self.history.file.is_empty() {
                    let h = &mut self.history;
                    {
                        ui.scope(|ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(strong(ui, "阶段总结", 17.));
                                ui.toggle_value(&mut h.edit, "编辑");
                                if ui.button("打开 Markdown").clicked() {
                                    open_file(&self.vault.root.join(&h.file), m)
                                }
                                if h.body != h.original
                                    && ui
                                        .add_enabled(
                                            self.job.is_none(),
                                            egui::Button::new("保存修改"),
                                        )
                                        .clicked()
                                {
                                    match self.vault.save_note(&h.file, &h.original, &h.body) {
                                        Ok(()) => {
                                            h.original = h.body.clone();
                                            Arc::make_mut(&mut self.lib)
                                                .notes
                                                .insert(h.file.clone(), h.body.clone());
                                            h.edit = false;
                                            m.success("已保存");
                                        }
                                        Err(e) => m.error(e.to_string()),
                                    }
                                }
                                if h.body != h.original && ui.button("放弃编辑").clicked() {
                                    h.body = h.original.clone();
                                    h.edit = false;
                                }
                                if h.body == h.original && ui.button("收起").clicked() {
                                    h.file.clear();
                                }
                            });
                            let key = h.file.trim_start_matches("reviews/");
                            ui.colored_label(
                                c.accent,
                                format!("正在阅读 · {}", review_scope(key, &lib.labels)),
                            );
                            if h.edit {
                                editor(ui, &mut h.body, 12);
                            } else {
                                // Large multi-week timelines are paged, never clipped.
                                let pages = h.body.lines().count().div_ceil(60).max(1);
                                h.review_page = h.review_page.min(pages - 1);
                                if pages > 1 {
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add_enabled(
                                                h.review_page > 0,
                                                egui::Button::new("上一页"),
                                            )
                                            .clicked()
                                        {
                                            h.review_page -= 1
                                        }
                                        ui.label(format!("{} / {}", h.review_page + 1, pages));
                                        if ui
                                            .add_enabled(
                                                h.review_page + 1 < pages,
                                                egui::Button::new("下一页"),
                                            )
                                            .clicked()
                                        {
                                            h.review_page += 1
                                        }
                                    });
                                }
                                markdown(
                                    ui,
                                    &h.body
                                        .lines()
                                        .skip(60 * h.review_page)
                                        .take(60)
                                        .collect::<Vec<_>>()
                                        .join("\n"),
                                );
                            }
                        });
                    }

                    return;
                }
                let Some(&(id, s, _)) = list.get(selected) else {
                    ui.weak("选择左侧的会话或已保存的总结");
                    return;
                };
                ui.label(strong(ui, &s.title, 20.));
                if s.agent == "git" {
                    ui.colored_label(
                        c.accent,
                        format!("本机 Git · 提交时间 {} · {}", stamp(&s.date), s.project),
                    );
                    ui.label(&s.digest);
                    if ui.button("复制提交哈希").clicked() {
                        m.copy(ui, s.session_id.clone());
                    }
                    return;
                }
                let original = lib
                    .devices
                    .iter()
                    .find(|(d, _)| d == id)
                    .and_then(|(_, b)| {
                        b.sessions
                            .iter()
                            .find(|p| p.agent == s.agent && p.session_id == s.session_id)
                    })
                    .unwrap_or(s);
                let event = !std::ptr::eq(original, s);
                if event {
                    if let Some(record) =
                        lib.devices
                            .iter()
                            .find(|(d, _)| d == id)
                            .and_then(|(_, b)| {
                                b.events.iter().find(|e| {
                                    e.session_id == s.session_id
                                        && e.agent == s.agent
                                        && e.date == s.date
                                        && e.digest == s.digest
                                        && !e.body.is_empty()
                                })
                            })
                    {
                        ui.collapsing("展开脱敏正文", |ui| {
                            ui.label(&record.body);
                        });
                    }
                    ui.label(format!(
                        "原始发生 {} · 会话更新 {}",
                        stamp(&s.date),
                        stamp(&original.date)
                    ));
                    ui.weak(format!("原会话 · {} · {}", original.title, s.session_id));
                    if ui.small_button("复制来源定位").clicked() {
                        m.copy(
                            ui,
                            format!(
                                "{} · {} · {}",
                                s.agent,
                                s.session_id,
                                s.references.join(" ")
                            ),
                        )
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    ui.weak(format!(
                        "{}   ·   {}   ·   {}   ·   {}",
                        self.label(id),
                        client(&s.agent),
                        stamp(&s.date),
                        s.project
                    ));
                });
                ui.horizontal_wrapped(|ui| {
                    if !matches!(s.agent.as_str(), "hermes" | "antigravity")
                        && ui
                            .button("打开原会话")
                            .on_hover_text("定位本机会话，跨设备时复制定位信息")
                            .clicked()
                    {
                        self.jump(ui, m, &source(id, original));
                    }
                    ui.add_enabled_ui(self.job.is_none(), |ui| {
                        if event {
                            return;
                        }
                        let label = if id != &self.vault.device {
                            "生成只读摘要"
                        } else if s.model_digest {
                            "重新提炼摘要"
                        } else {
                            "提炼摘要"
                        };
                        if ui
                            .button(label)
                            .on_hover_text("预览本地摘录，确认后由所选模型生成问题与结论")
                            .clicked()
                        {
                            self.prepare(Input::Digest {
                                source: source(id, s),
                                turns: vec![],
                            });
                        }
                        if primary(ui, "提炼为经验卡", None) {
                            let (q, a) = s.digest.split_once("结论 · ").unwrap_or((&s.title, ""));
                            self.prepare(Input::Experience {
                                source: source(id, s),
                                project: s.project.clone(),
                                turns: vec![
                                    review::Turn {
                                        role: "user".into(),
                                        text: q.trim_start_matches("问题 · ").trim().to_owned(),
                                    },
                                    review::Turn {
                                        role: "assistant".into(),
                                        text: a.into(),
                                    },
                                ],
                                additional: vec![],
                            });
                        }
                    });
                });
                ui.add_space(7.);
                ui.label(strong(
                    ui,
                    if s.model_digest {
                        "问题与结论摘要 · 模型提炼"
                    } else {
                        if event {
                            "事件摘要"
                        } else {
                            "问题与结论摘要"
                        }
                    },
                    16.,
                ));
                if s.digest.is_empty() {
                    ui.weak("尚无摘要");
                } else {
                    markdown(ui, &s.digest.replace("结论 · ", "\n\n结论 · "));
                }
                ui.add_space(9.);
                ui.label(strong(ui, "引用文件", 16.));
                let mut found = false;
                for a in lib
                    .devices
                    .iter()
                    .filter(|(d, _)| d == id)
                    .flat_map(|(_, b)| &b.artifacts)
                    .filter(|a| a.agent == s.agent && a.session_id == s.session_id)
                {
                    ui.label(&a.path);
                    let path = Path::new(&a.path);
                    if id != &self.vault.device {
                        ui.weak(format!("来源设备 · {}", self.label(id)));
                    } else if !self.app.demo && image_reference(path) {
                        if checked_image(path).is_err() {
                            ui.colored_label(c.warn, "图片已失效或无法安全打开");
                        } else {
                            #[cfg(windows)]
                            if path
                                .extension()
                                .is_some_and(|s| s.eq_ignore_ascii_case("png"))
                            {
                                if let Some((_, texture)) =
                                    self.history.image.as_ref().filter(|(p, _)| p == path)
                                {
                                    ui.add(
                                        egui::Image::new(texture)
                                            .max_width(ui.available_width())
                                            .max_height(340.),
                                    );
                                    if ui.button("收起图片").clicked() {
                                        self.history.image = None;
                                    }
                                } else if ui.button("预览本机图片").clicked() {
                                    match preview_png(ui.ctx(), path) {
                                        Ok(texture) => {
                                            self.history.image = Some((path.into(), texture))
                                        }
                                        Err(_) => m.error("无法预览，图片过大或格式无效"),
                                    }
                                }
                            }
                            if ui.button("打开图片原件").clicked() {
                                if checked_image(path).is_ok() {
                                    open_file(path, m)
                                } else {
                                    m.error("图片已失效");
                                }
                            }
                        }
                    }
                    found = true;
                }
                if !found {
                    ui.weak("未发现文件引用");
                }
                if !s.references.is_empty() {
                    ui.weak(format!(
                        "{}  {}",
                        if event {
                            "原文定位"
                        } else {
                            "关联工具"
                        },
                        s.references.join(" · ")
                    ));
                }
                if !s.workspace.is_empty() {
                    ui.weak(format!("工作区  {}", s.workspace));
                }
            });
    }
}
pub(super) fn source(id: &str, s: &vault::Session) -> SourceRef {
    SourceRef {
        device: id.into(),
        agent: s.agent.clone(),
        session_id: s.session_id.clone(),
        date: s.date.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn review_scope_uses_saved_interval_and_device() {
        let labels = BTreeMap::from([("office".into(), "单位工作机".into())]);
        assert_eq!(
            review_scope("2026-annual-office-deep-1234abcd.md", &labels),
            "2026-01-01 至 2026-12-31 · 单位工作机"
        );
        assert_eq!(
            review_scope("2026-12-03-2027-01-01-12345678.md", &labels),
            "2026-12-03 至 2027-01-01 · 全部设备"
        );
        assert!(review_scope("2026-Q2.md", &labels).contains("06-30"));
        assert!(review_scope("2024-02.md", &labels).contains("02-29"));
    }
    #[test]
    #[cfg(windows)]
    fn png_preview_only_accepts_real_local_images() -> Result<()> {
        let path = std::env::temp_dir().join(format!("{}.png", uuid::Uuid::new_v4()));
        std::fs::write(&path, b"plain text, not an image")?;
        assert!(checked_image(&path).is_err());
        std::fs::write(&path, include_bytes!("../icon.png"))?;
        checked_image(&path)?;
        let texture = preview_png(&egui::Context::default(), &path)?;
        assert!(texture.resolution()[0] <= 900);
        std::fs::remove_file(&path)?;
        assert!(checked_image(&path).is_err());
        assert!(checked_image(Path::new(r"\\server\share\remote.png")).is_err());
        Ok(())
    }
    #[test]
    fn filenames_are_scoped_by_device_client_and_session() {
        let mut lib = Library::default();
        let mut b = Batch::default();
        for agent in ["codex", "dsh"] {
            b.sessions.push(vault::Session {
                agent: agent.into(),
                session_id: "same".into(),
                date: "2026-01-01".into(),
                ..Default::default()
            });
        }
        lib.devices.push(("other".into(), b.clone()));
        b.artifacts.push(vault::Artifact {
            agent: "dsh".into(),
            session_id: "same".into(),
            path: r"C:\Temp\Mug_preview.png".into(),
            ..Default::default()
        });
        lib.devices.push(("local".into(), b));
        lib.index_sessions();
        let hits: Vec<_> = lib
            .timeline
            .iter()
            .filter(|r| matches_session(&r.words, "mug_preview.png"))
            .collect();
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].device, hits[0].session), (1, 1));
        assert!(checked_image(Path::new("missing.png")).is_err());
        assert!(!image_reference(Path::new("image.png.exe")));
    }
    #[test]
    fn january_window_and_previous_year() {
        let today = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        let mut h = History::default();
        assert_eq!(
            h.range(today, today).unwrap().since.to_string(),
            "2026-12-03"
        );
        h.period = "2026".into();
        assert_eq!(h.range(today, today).unwrap().key(), "2026-annual");
        h.period = "2027".into();
        let (a, b) = calendar(Some(&h.range(today, today).unwrap()), today);
        assert_eq!(a, today);
        assert_eq!(b.to_string(), "2027-12-31");
        h.period = "2024".into();
        let (a, b) = calendar(Some(&h.range(today, today).unwrap()), today);
        assert_eq!((b - a).num_days() + 1, 366);
        assert_eq!(a.ordinal(), 1);
        assert_eq!(calendar(None, today).0.to_string(), "2026-01-02");
    }
    #[test]
    fn history_terms_can_span_project_client_and_conclusion() {
        let s = vault::Session {
            agent: "codex".into(),
            title: "TLS 连接失败".into(),
            project: "潮汐手册".into(),
            digest: "更新根证书".into(),
            ..Default::default()
        };
        let s = search_text(&s);
        assert!(matches_session(&s, "tls 潮汐 证书 codex"));
        assert!(!matches_session(&s, "tls 断网"));
        assert!(matches_session(&s, ""));
    }
}
