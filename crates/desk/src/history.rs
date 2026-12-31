use super::*;
#[derive(Default)]
pub(super) struct History {
    device: String,
    period: usize,
    start: String,
    end: String,
    group: bool,
    limit: usize,
    file: String,
    original: String,
    body: String,
    edit: bool,
}
impl History {
    pub(super) fn open(&mut self, lib: &Library, key: &str) {
        self.file = format!("reviews/{key}");
        self.original = lib.notes.get(&self.file).cloned().unwrap_or_default();
        self.body = self.original.clone();
        self.edit = false;
    }
    fn range(&self) -> Result<Period> {
        let mut p = if self.period == 4 {
            let parse = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d");
            Period {
                since: parse(&self.start)?,
                until: parse(&self.end)?,
                local: false,
                device: None,
            }
        } else {
            Period::for_date(
                Local::now().date_naive(),
                ["month", "week", "quarter", "year"][self.period],
                false,
            )?
        };
        ensure!(p.since <= p.until, "开始时间应早于结束时间");
        if !self.device.is_empty() {
            p.device = Some(self.device.clone())
        }
        Ok(p)
    }
}
impl Work {
    pub(super) fn history(&mut self, ui: &mut Ui, m: &mut Messages) {
        let lib = self.lib.clone();
        let c = colors(ui);
        ui.horizontal_wrapped(|ui| {
            let devices = lib
                .devices
                .iter()
                .map(|(id, _)| (id.clone(), self.label(id)))
                .collect::<Vec<_>>();
            let h = &mut self.history;
            choose(ui, "device", &mut h.device, "全部设备", devices);
            for (i, label) in [
                (1, "本周"),
                (0, "本月"),
                (2, "本季"),
                (3, "本年"),
                (4, "自定义"),
            ] {
                if ui.selectable_value(&mut h.period, i, label).clicked() {
                    h.limit = 0;
                }
            }
            if h.period == 4 {
                text_box(ui, &mut h.start, "YYYY-MM-DD", 104.);
                ui.weak("至");
                text_box(ui, &mut h.end, "YYYY-MM-DD", 104.);
            }
        });
        let Ok(p) = self.history.range() else {
            ui.colored_label(c.warn, "请按 2026-01-01 的格式填写有效的起止日期");
            return;
        };
        let from = p.since.to_string();
        let to = p.until.to_string();
        let mut list = vec![];
        let mut days = BTreeSet::new();
        let mut projects = BTreeSet::new();
        let mut agents = BTreeMap::new();
        for (id, b) in &lib.devices {
            if p.device.as_ref().is_some_and(|d| d != id) {
                continue;
            }
            for s in &b.sessions {
                if vault::range(&s.date, &from, &to) {
                    days.insert(vault::date_of(&s.date));
                    if !s.project.is_empty() {
                        projects.insert(&s.project);
                    }
                    *agents.entry(s.agent.as_str()).or_insert(0usize) += 1;
                    list.push((id, s))
                }
            }
        }
        list.sort_by(|(_, a), (_, b)| {
            if self.history.group {
                a.project.cmp(&b.project)
            } else {
                std::cmp::Ordering::Equal
            }
            .then_with(|| b.date.cmp(&a.date))
        });
        card(ui, |ui| {
            ui.horizontal(|ui| {
                for (n, key) in [
                    (days.len(), "活跃天数"),
                    (projects.len(), "参与项目"),
                    (list.len(), "会话总数"),
                ] {
                    ui.vertical(|ui| {
                        ui.set_width(84.);
                        ui.weak(key);
                        ui.label(strong(ui, &n.to_string(), 27.));
                    });
                    ui.separator();
                }
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    let mut sorted = agents.into_iter().collect::<Vec<_>>();
                    sorted.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
                    let shades = [
                        c.primary,
                        rgb(0x239e97),
                        rgb(0xd58b43),
                        rgb(0x5992d6),
                        rgb(0xb85d90),
                    ];
                    ui.horizontal_wrapped(|ui| {
                        for (i, (a, n)) in sorted.iter().enumerate() {
                            let dot = ui.allocate_space(egui::vec2(9., 18.)).1;
                            ui.painter().circle_filled(dot.center(), 4., shades[i % 5]);
                            ui.label(format!("{}  {n}", client(a)));
                            ui.add_space(6.);
                        }
                        if sorted.is_empty() {
                            ui.weak("区间内暂无会话");
                        }
                    });
                    let bar = ui.allocate_space(egui::vec2(ui.available_width(), 8.)).1;
                    let mut x = bar.left();
                    for (i, (_, n)) in sorted.iter().enumerate() {
                        let w = bar.width() * *n as f32 / list.len() as f32;
                        ui.painter().rect_filled(
                            egui::Rect::from_min_size(
                                egui::pos2(x, bar.top()),
                                egui::vec2((w - 2.).max(1.), 8.),
                            ),
                            3,
                            shades[i % 5],
                        );
                        x += w;
                    }
                });
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.weak("已汇聚设备");
                for (id, date) in &lib.seen {
                    ui.colored_label(c.success, format!("•  {}", self.label(id)))
                        .on_hover_text(id);
                    ui.weak(if date.is_empty() {
                        "未记录".into()
                    } else {
                        format!("已采集  {}", stamp(date))
                    });
                }
                if lib.devices.is_empty() {
                    ui.label("点击「汇聚本机记录」开始");
                }
            });
        });
        let reviews = lib
            .notes
            .keys()
            .filter_map(|s| s.strip_prefix("reviews/"))
            .collect::<Vec<_>>();
        ui.horizontal_wrapped(|ui| {
            ui.label(strong(ui, "阶段总结", 16.));
            if self.history.body != self.history.original {
                ui.colored_label(colors(ui).warn, "有未保存的修改，请先保存或放弃编辑。");
                return;
            }
            if primary(ui, "生成基础总结", Some(Glyph::Files)) {
                let period = p.clone();
                self.start("汇总会话与交付", move |app, v| {
                    let key = review::basic(v, &period)?;
                    let mut change = Change::reload(app, v, "总结已保存")?;
                    change.review = Some(key);
                    Ok(change)
                });
            }
            if ui
                .button("深度年度总结")
                .on_hover_text("预览所选区间结束年份的全年资料")
                .clicked()
            {
                if let Ok(mut period) = Period::for_date(p.until, "year", false) {
                    period.device = p.device.clone();
                    self.prepare(Input::Annual { period });
                }
            }
            self.model_picker(ui);
            if !reviews.is_empty() {
                egui::ComboBox::from_id_salt("reviews")
                    .selected_text(format!("已保存  {}", reviews.len()))
                    .show_ui(ui, |ui| {
                        for key in reviews.iter().rev() {
                            if ui.button(*key).clicked() {
                                self.history.open(&lib, key);
                                ui.close();
                            }
                        }
                    });
            }
        });
        let h = &mut self.history;
        if !h.file.is_empty() {
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(strong(ui, &h.file, 15.));
                    ui.toggle_value(&mut h.edit, "编辑");
                    if ui.button("打开 Markdown").clicked() {
                        open_file(&self.vault.root.join(&h.file), m)
                    }
                    if h.body != h.original && ui.button("保存修改").clicked() {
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
                if h.edit {
                    editor(ui, &mut h.body, 12);
                } else {
                    markdown(ui, &h.body);
                }
            });
        }
        section(ui, Glyph::History, "会话历程", Some(list.len()), |ui| {
            ui.selectable_value(&mut h.group, true, "按项目");
            ui.selectable_value(&mut h.group, false, "时间轴");
        });
        if list.is_empty() {
            empty(ui, Glyph::History, "当前范围内没有会话");
            return;
        }
        let limit = 30 + self.history.limit;
        let mut last = None;
        card(ui, |ui| {
            for (i, (id, s)) in list.iter().take(limit).enumerate() {
                if i > 0 {
                    ui.separator();
                }
                if self.history.group && last != Some(&s.project) {
                    ui.colored_label(
                        c.accent,
                        if s.project.is_empty() {
                            "未归类"
                        } else {
                            &s.project
                        },
                    );
                    last = Some(&s.project);
                }
                let source = source(id, s);
                let (rect, r) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 77.),
                    egui::Sense::click(),
                );
                if r.hovered() {
                    ui.painter().rect_filled(rect, 8, c.hover);
                }
                logo(ui, rect.left_center() + egui::vec2(22., 0.), 32., &s.agent);
                let x = rect.left() + 54.;
                let w = rect.width() - 100.;
                let (q, a) = s.digest.split_once("结论 · ").unwrap_or(("", &s.digest));
                let question = q.trim_start_matches("问题 · ").trim();
                line(
                    ui,
                    egui::pos2(x, rect.top() + 12.),
                    w,
                    if question.is_empty() {
                        &s.title
                    } else {
                        question
                    },
                    weight(15.5),
                    c.ink,
                );
                line(
                    ui,
                    egui::pos2(x, rect.top() + 39.),
                    w,
                    if a.is_empty() || a.starts_with("问题 · ") {
                        "尚无结论记录"
                    } else {
                        a
                    },
                    regular(14.),
                    c.body,
                );
                line(
                    ui,
                    egui::pos2(x, rect.top() + 65.),
                    w,
                    &format!(
                        "{}    ·    {}    ·    {}    ·    {}",
                        s.project,
                        self.label(id),
                        client(&s.agent),
                        stamp(&s.date)
                    ),
                    regular(13.),
                    c.muted,
                );
                icon(
                    ui,
                    rect.right_center() - egui::vec2(18., 0.),
                    Glyph::Arrow,
                    18.,
                    c.accent,
                );
                if r.on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(format!(
                        "{}\n{}\n{}\n点击定位原会话",
                        s.title, s.digest, s.session_id
                    ))
                    .clicked()
                {
                    self.jump(ui, m, &source);
                }
            }
            if list.len() > limit && ui.button("显示更多会话").clicked() {
                self.history.limit += 30;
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
