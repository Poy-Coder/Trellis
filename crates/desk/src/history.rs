use super::*;
use chrono::{Datelike, Days};
#[derive(Default)]
pub(super) struct History {
    device: String,
    period: String,
    start: String,
    end: String,
    group: bool,
    selected: Option<(String, String, String)>,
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
fn heatmap(ui: &mut Ui, end: NaiveDate, counts: &BTreeMap<NaiveDate, usize>) {
    let c = colors(ui);
    let pitch = (ui.available_width() / 53.).min(14.);
    let r = ui
        .allocate_space(vec2(ui.available_width(), pitch * 7. + 23.))
        .1;
    let start = end - Days::new(364);
    let offset = start.weekday().num_days_from_monday() as usize;
    let mut last = -5;
    for i in 0..365usize {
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
        if ui.rect_contains_pointer(square) {
            ui.interact(square, ui.scope_id().with(i), egui::Sense::hover())
                .on_hover_text(format!("{date} · {n} 个会话"));
        }
    }
}
impl Work {
    pub(super) fn history(&mut self, ui: &mut Ui, m: &mut Messages) {
        let lib = self.lib.clone();
        let c = colors(ui);
        let today = Local::now().date_naive();
        let mut years = BTreeSet::from([today.year(), today.year() - 1]);
        let mut counts = BTreeMap::new();
        let mut first = today;
        let mut all = vec![];
        for (id, b) in &lib.devices {
            for s in &b.sessions {
                let Ok(day) = NaiveDate::parse_from_str(vault::date_of(&s.date), "%Y-%m-%d") else {
                    continue;
                };
                years.insert(day.year());
                first = first.min(day);
                if !self.history.device.is_empty() && &self.history.device != id {
                    continue;
                }
                *counts.entry(day).or_default() += 1;
                all.push((id, s, day));
            }
        }
        let range = self.history.range(today, first);
        let mut list = Vec::new();
        let mut days = BTreeSet::new();
        let mut projects = BTreeSet::new();
        let mut agents = BTreeMap::new();
        if let Ok(p) = &range {
            for (id, s, day) in all {
                if day >= p.since && day <= p.until {
                    days.insert(day);
                    if !s.project.is_empty() {
                        projects.insert(&s.project);
                    }
                    *agents.entry(s.agent.as_str()).or_insert(0usize) += 1;
                    list.push((id, s));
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
        let devices = lib
            .devices
            .iter()
            .map(|(id, _)| (id.clone(), self.label(id)))
            .collect::<Vec<_>>();
        card(ui, |ui| {
            let w = ui.available_width();
            let left = (w * 0.49).min(w - 460.);
            let mut options = vec![("全部".to_string(), "全部".to_string())];
            options.extend(
                years
                    .iter()
                    .rev()
                    .map(|y| (y.to_string(), format!("{y} 年"))),
            );
            options.extend(["本周", "本月", "本季", "自定义"].map(|x| (x.into(), x.into())));
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(left);
                    let end = range.as_ref().map_or(today, |p| p.until.min(today));
                    heatmap(ui, end, &counts);
                });
                ui.add_space(12.);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        for (num, label) in [
                            (days.len(), "活跃天数"),
                            (projects.len(), "参与项目"),
                            (list.len(), "会话总数"),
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
                        let width = bar.width() * *n as f32 / list.len() as f32;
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
                            ui.weak("当前范围内没有会话");
                        }
                        for (i, (a, n)) in sorted.iter().take(8).enumerate() {
                            ui.label(RichText::new("●").size(11.).color(shades[i]));
                            ui.label(
                                RichText::new(format!(
                                    "{} {:.0}%",
                                    client(a),
                                    *n as f32 * 100. / list.len() as f32
                                ))
                                .size(12.),
                            );
                        }
                    });
                    ui.horizontal(|ui| {
                        choose(ui, "device", &mut self.history.device, "全部设备", devices);
                        choose(ui, "period", &mut self.history.period, "近 30 天", options);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if let Ok(period) = &range {
                                ui.add_enabled_ui(
                                    self.job.is_none()
                                        && self.history.original == self.history.body,
                                    |ui| {
                                        if primary(ui, "生成年度总结", None) {
                                            self.prepare(Input::Annual {
                                                period: period.clone(),
                                            })
                                        }
                                    },
                                );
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
                });
            });
        });
        let (mut catalog, mut reader) = split(ui, 0.42);
        let ui = &mut catalog;
        ui.horizontal(|ui| {
            ui.add_space(8.);
            ui.selectable_value(&mut self.history.group, false, "时间轴");
            ui.selectable_value(&mut self.history.group, true, "按项目");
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
                                egui::Button::new(*key),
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
        let key =
            |id: &String, s: &vault::Session| (id.clone(), s.agent.clone(), s.session_id.clone());
        let mut selected = list
            .iter()
            .position(|(id, s)| self.history.selected.as_ref() == Some(&key(id, s)))
            .unwrap_or_default();
        if list.is_empty() {
            empty(ui, Glyph::History, "请扫描本机或切换时间范围");
        }
        ui.spacing_mut().item_spacing.y = 0.;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, 81., list.len(), |ui, rows| {
                for i in rows {
                    let (id, s) = list[i];
                    let (r, res) = item(ui, 81., i == selected && self.history.file.is_empty());
                    rule(ui, r.left_bottom(), r.right_bottom());
                    let p = r.min + vec2(15., 16.);
                    let w = r.width() - 32.;
                    let title = if self.history.group {
                        format!("{}  /  {}", s.project, s.title)
                    } else {
                        s.title.clone()
                    };
                    line(ui, p, w, &title, weight(15.), c.ink);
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
            .id_salt(("detail", selected, &self.history.file.clone()))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if let Ok(period) = &range {
                    ui.horizontal_wrapped(|ui| {
                        ui.weak(format!("{} 至 {}", period.since, period.until));
                        ui.add_enabled_ui(
                            self.job.is_none() && self.history.original == self.history.body,
                            |ui| {
                                if ui
                                    .button("生成本地总结")
                                    .on_hover_text("按上方筛选范围生成并保存 Markdown")
                                    .clicked()
                                {
                                    let period = period.clone();
                                    self.start("生成本地总结", move |app, v| {
                                        let key = review::basic(v, &period)?;
                                        let mut change = Change::reload(app, v, "总结已保存")?;
                                        change.review = Some(key);
                                        Ok(change)
                                    });
                                }
                            },
                        );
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
                            if h.edit {
                                editor(ui, &mut h.body, 12);
                            } else {
                                markdown(ui, &h.body);
                            }
                        });
                    }

                    return;
                }
                let Some(&(id, s)) = list.get(selected) else {
                    ui.weak("选择左侧的会话或已保存的总结");
                    return;
                };
                ui.label(strong(ui, &s.title, 20.));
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
                    if ui
                        .button("打开原会话")
                        .on_hover_text("定位本机会话，跨设备时复制定位信息")
                        .clicked()
                    {
                        self.jump(ui, m, &source(id, s));
                    }
                    ui.add_enabled_ui(self.job.is_none(), |ui| {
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
                ui.label(strong(ui, "问题与结论摘要", 16.));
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
                    found = true;
                }
                if !found {
                    ui.weak("未发现文件引用");
                }
                if !s.references.is_empty() {
                    ui.weak(format!("关联工具  {}", s.references.join(" · ")));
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
    fn january_window_and_previous_year() {
        let today = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        let mut h = History::default();
        assert_eq!(
            h.range(today, today).unwrap().since.to_string(),
            "2026-12-03"
        );
        h.period = "2026".into();
        assert_eq!(h.range(today, today).unwrap().key(), "2026-annual");
    }
}
