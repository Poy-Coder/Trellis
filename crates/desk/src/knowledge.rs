use super::*;
#[derive(Default)]
pub(super) struct Knowledge {
    pub(super) tab: usize,
    pub(super) me: String,
    pub(super) modified: bool,
    pub(super) original: String,
    pub(super) editing: Option<ExperienceCard>,
    query: String,
    pub(super) current: String,
    extract: bool,
    scope: String,
    selected: Option<(String, String, String)>,
}
fn row(ui: &mut Ui, title: &str, hint: &str, selected: bool, warn: bool) -> bool {
    let c = colors(ui);
    let (r, res) = item(ui, 59., selected);
    let p = r.min + vec2(13., 17.);
    let width = r.width() - 26.;
    let font = weight(14.5);
    line(ui, p, width, title, font.clone(), c.ink);
    line(
        ui,
        p + vec2(0., 24.),
        width,
        hint,
        regular(12.5),
        if warn { c.warn } else { c.muted },
    );
    let clicked = res.clicked();
    if ui
        .painter()
        .layout_no_wrap(title.into(), font, c.ink)
        .size()
        .x
        > width
    {
        res.on_hover_text(title);
    }
    clicked
}
fn stale(lib: &Library, device: &str, s: &vault::Memory, n: usize, line: &str) -> bool {
    lib.notices.iter().any(|(d, item)| {
        d == device
            && !item.restored
            && (item
                .stale_memory_refs
                .iter()
                .any(|r| r["path"] == s.path && r["agent"] == s.agent && r["line"] == n + 1)
                || (!item.target.is_empty() && line.contains(&item.target)))
    })
}
fn credentials(ui: &mut Ui, body: &str, compact: bool) {
    let Some((_, locations)) = body.split_once("### 凭据位置") else {
        return;
    };
    let rows = locations
        .lines()
        .filter(|l| l.starts_with('|') && !l.starts_with("|---"))
        .skip(1)
        .filter_map(|l| {
            let fields = l.trim_matches('|').split('|').collect::<Vec<_>>();
            (fields.len() == 4).then_some(fields)
        })
        .collect::<Vec<_>>();
    if rows.is_empty() {
        if !compact {
            ui.weak("尚未登记凭据位置");
        }
        return;
    }
    let c = colors(ui);
    egui::Frame::new()
        .inner_margin(12)
        .corner_radius(7)
        .fill(if compact { c.warn_bg } else { c.rail })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.colored_label(
                if compact { c.warn } else { c.ink },
                "密钥与凭据位置索引 · 仅记录位置",
            );
            if compact {
                for r in rows {
                    ui.colored_label(c.warn, format!("{}  →  {}", r[0], r[1]));
                }
            } else {
                let width = (ui.available_width() - 26.).min(540.);
                for r in std::iter::once(vec!["凭据名称", "位置", "设备", "Agent"]).chain(rows)
                {
                    ui.horizontal_top(|ui| {
                        for (j, ratio) in [(0, 0.26), (1, 0.42), (3, 0.32)] {
                            ui.vertical(|ui| {
                                ui.set_width(width * ratio);
                                if j == 3 {
                                    ui.label(format!("{} · {}", r[3], r[2]));
                                } else {
                                    ui.label(r[j]);
                                }
                            });
                        }
                    });
                }
            }
        });
}
impl Work {
    pub(super) fn knowledge(&mut self, ui: &mut Ui, m: &mut Messages) {
        let lib = self.lib.clone();
        let c = colors(ui);
        let (mut left, mut right) = split(ui, 0.34);
        let inner = left.max_rect().shrink2(vec2(12., 14.));
        let mut catalog = pane(&mut left, inner, "directory");
        let ui = &mut catalog;
        let k = &mut self.knowledge;
        let (r, res) = item(ui, 59., k.tab == 1);
        ui.painter()
            .rect_stroke(r, 7, Stroke::new(1., c.primary), StrokeKind::Inside);
        at(
            ui,
            r.min + vec2(13., 17.),
            "个人说明书 (me.md)",
            weight(15.),
            c.ink,
        );
        at(
            ui,
            r.min + vec2(13., 41.),
            &format!(
                "{} 字  ·  MCP 自动注入{}",
                k.me.chars().count(),
                if k.modified { "  ·  未保存" } else { "" }
            ),
            regular(12.5),
            c.accent,
        );
        if res.on_hover_text("编辑个人说明书").clicked() {
            k.tab = 1;
            k.extract = false
        }
        let drafts = lib
            .cards
            .iter()
            .filter(|a| a.status == Status::Draft)
            .count();
        let narrow = ui.available_width() < 340.;
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding.x = 4.;
            ui.spacing_mut().item_spacing.x = 3.;
            let title = if narrow {
                format!("经验卡 ({drafts})")
            } else {
                format!("经验卡 ({drafts} 待确认)")
            };
            for (i, label) in [(0, title.as_str()), (2, "原生记忆"), (3, "项目配置")] {
                if ui
                    .selectable_label(k.tab == i || (k.tab == 1 && i == 0), label)
                    .clicked()
                {
                    k.tab = i;
                    k.query.clear();
                    k.current.clear();
                    k.extract = false;
                }
            }
        });
        text_box(
            ui,
            &mut k.query,
            "搜索标题、标签、项目或正文",
            ui.available_width() - 8.,
        );
        let q = k.query.to_lowercase();
        let matches = |s: &str| q.is_empty() || s.to_lowercase().contains(&q);
        let mut card_selected = None;
        let mut memory = None;
        let mut project = None;
        let mut next = None;
        egui::ScrollArea::vertical()
            .id_salt(("list", k.tab))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.;
                match k.tab {
                    0 | 1 => {
                        for (status, title) in [
                            (Status::Draft, "待确认草稿"),
                            (Status::Verified, "已验证经验"),
                        ] {
                            let list = lib
                                .cards
                                .iter()
                                .filter(|a| {
                                    a.status == status
                                        && (matches(&a.title)
                                            || matches(&a.markdown)
                                            || a.tags.iter().any(|t| matches(t))
                                            || a.project.as_deref().is_some_and(matches))
                                })
                                .collect::<Vec<_>>();
                            ui.add_space(6.);
                            ui.horizontal(|ui| {
                                if status == Status::Draft {
                                    ui.colored_label(rgb(0xe9a137), "●");
                                }
                                ui.weak(format!("{title} ({})", list.len()));
                            });
                            for a in list {
                                if card_selected.is_none() || k.current == a.id {
                                    card_selected = Some(a);
                                }
                                let hint = format!(
                                    "{}   ·   {}",
                                    a.sources.first().map_or("Trellis", |s| client(&s.agent)),
                                    vault::date_of(&a.updated_at)
                                );
                                if row(
                                    ui,
                                    &a.title,
                                    &hint,
                                    k.tab == 0 && !k.extract && k.current == a.id,
                                    false,
                                ) {
                                    next = Some((0, a.id.clone()));
                                }
                            }
                        }
                        ui.add_space(8.);
                        if ui.button("从会话或项目提炼").clicked() {
                            k.extract = true;
                            k.tab = 0;
                        }
                    }
                    2 => {
                        for (d, b) in &lib.devices {
                            for (i, s) in b.memories.iter().enumerate() {
                                if !matches(&s.path)
                                    && !matches(&s.project)
                                    && !matches(client(&s.agent))
                                    && !matches(&s.text)
                                {
                                    continue;
                                }
                                let key = format!("{d}/{i}");
                                if memory.is_none() || k.current == key {
                                    memory = Some((d, s, key.clone()));
                                }
                                if !ui.is_rect_visible(Rect::from_min_size(
                                    ui.cursor().min,
                                    vec2(ui.available_width(), 59.),
                                )) {
                                    ui.allocate_space(vec2(ui.available_width(), 59.));
                                    continue;
                                }
                                let warn = !lib.notices.is_empty()
                                    && s.text
                                        .lines()
                                        .enumerate()
                                        .any(|(n, line)| stale(&lib, d, s, n, line));
                                let hint = format!(
                                    "{}{} · {}",
                                    if warn { "过时引用 · " } else { "" },
                                    lib.labels.get(d).unwrap_or(d),
                                    client(&s.agent)
                                );
                                if row(
                                    ui,
                                    s.path.rsplit(['/', '\\']).next().unwrap_or(&s.path),
                                    &hint,
                                    k.current == key,
                                    warn,
                                ) {
                                    next = Some((2, key));
                                }
                            }
                        }
                    }
                    _ => {
                        for (key, body) in &lib.notes {
                            let Some(name) = key
                                .strip_prefix("projects/")
                                .and_then(|s| s.strip_suffix(".md"))
                            else {
                                continue;
                            };
                            if !matches(name) && !matches(body) {
                                continue;
                            }
                            if project.is_none() || k.current == *key {
                                project = Some((name, body, key));
                            }
                            if row(ui, name, "运维配置 · 凭据位置", k.current == *key, false)
                            {
                                next = Some((3, key.clone()));
                            }
                        }
                    }
                }
            });
        if let Some((tab, key)) = next {
            k.tab = tab;
            k.current = key;
            k.extract = false;
            ui.ctx().request_repaint();
            return;
        }
        let key = match k.tab {
            0 => card_selected.map(|a| a.id.clone()),
            2 => memory.as_ref().map(|x| x.2.clone()),
            3 => project.map(|x| x.2.clone()),
            _ => None,
        };
        if let Some(key) = key {
            if k.current != key {
                k.current = key;
                ui.ctx().request_repaint();
            }
        }
        let tab = k.tab;
        egui::ScrollArea::vertical()
            .id_salt(("document", tab, k.current.clone(), k.extract))
            .auto_shrink([false, false])
            .show(&mut right, |ui| {
                ui.spacing_mut().item_spacing.y = 11.;
                if self.knowledge.extract {
                    self.extract(ui);
                    return;
                }
                match tab {
                    1 => self.me(ui, m),
                    0 => {
                        if let Some(a) = card_selected {
                            self.detail(ui, m, a)
                        } else {
                            ui.weak("没有符合条件的经验卡");
                        }
                    }
                    2 => {
                        if let Some((d, s, _)) = memory {
                            ui.label(strong(ui, "原生记忆 · 只读", 20.));
                            ui.weak(format!(
                                "{} · {} · {}",
                                self.label(d),
                                client(&s.agent),
                                s.path
                            ));
                            ui.separator();
                            for (n, line) in s.text.lines().enumerate() {
                                if stale(&lib, d, s, n, line) {
                                    ui.label(
                                        RichText::new(format!("过时引用  {}  {line}", n + 1))
                                            .background_color(c.warn_bg)
                                            .color(c.warn),
                                    );
                                } else {
                                    ui.label(line);
                                }
                            }
                        } else {
                            ui.weak("暂无匹配的原生记忆");
                        }
                    }
                    _ => {
                        if let Some((name, body, _)) = project {
                            ui.label(strong(ui, name, 21.));
                            let info = body.split("### 凭据位置").next().unwrap_or(body);
                            ui.label(strong(ui, "非敏感运维配置", 16.));
                            markdown(
                                ui,
                                info.split_once("### 运维配置")
                                    .map_or(info, |(_, v)| v.trim()),
                            );
                            credentials(ui, body, false);
                        } else {
                            ui.weak("暂无匹配的项目档案");
                        }
                    }
                }
            });
    }
    fn detail(&mut self, ui: &mut Ui, m: &mut Messages, a: &ExperienceCard) {
        let draft = a.status == Status::Draft;
        let mut save = None;
        if let Some(edit) = &mut self.knowledge.editing {
            if edit.id != a.id {
                ui.colored_label(colors(ui).warn, "另有一张经验卡正在编辑，修改已暂存。");
                if ui.button("返回编辑").clicked() {
                    self.knowledge.current = edit.id.clone();
                    self.knowledge.query.clear();
                }
                return;
            }
            text_box(ui, &mut edit.title, "标题", ui.available_width() - 8.);
            text_box(ui, edit.project.get_or_insert_default(), "项目", 250.);
            let mut tags = edit.tags.join(",");
            text_box(ui, &mut tags, "标签，用逗号分隔", 300.);
            edit.tags = tags.split([',', '，']).map(str::to_owned).collect();
            editor(ui, &mut edit.markdown, 12);
            if ui
                .add_enabled_ui(self.job.is_none(), |ui| primary(ui, "保存修改", None))
                .inner
            {
                edit.tags.retain(|s| !s.trim().is_empty());
                save = Some(edit.clone());
            }
            if ui.button("取消编辑").clicked() {
                self.knowledge.editing = None;
            }
        } else {
            ui.label(strong(ui, &a.title, 22.));
            for s in &a.sources {
                if ui
                    .link(format!(
                        "来源   {}   ·   {}   ·   {}",
                        self.label(&s.device),
                        client(&s.agent),
                        stamp(&s.date)
                    ))
                    .on_hover_text("定位原会话")
                    .clicked()
                {
                    self.jump(ui, m, s);
                }
            }
            if a.sources.is_empty() {
                ui.weak(format!("Trellis · {}", stamp(&a.updated_at)));
            }
            ui.horizontal_wrapped(|ui| {
                if draft
                    && ui
                        .add_enabled_ui(self.job.is_none(), |ui| primary(ui, "确认收录", None))
                        .inner
                {
                    let mut x = a.clone();
                    x.status = Status::Verified;
                    save = Some(x);
                }
                if ui.button("编辑").clicked() {
                    self.knowledge.editing = Some(a.clone());
                }
                ui.menu_button("导出给新 AI  ▼", |ui| {
                    if draft {
                        ui.weak("确认收录后可导出文件");
                    }
                    if ui.button("复制 Markdown").clicked() {
                        m.copy(ui, a.markdown.clone());
                        ui.close();
                    }
                    if !draft {
                        for file in ["AGENTS.md", "CLAUDE.md", "SKILL.md"] {
                            if ui.button(file).clicked() {
                                if let Some(dir) = pick(m) {
                                    match self
                                        .vault
                                        .export_cards(std::slice::from_ref(&a.id), &dir.join(file))
                                    {
                                        Ok(()) => m.success(format!("已导出 {file}")),
                                        Err(e) => m.error(e.to_string()),
                                    }
                                }
                                ui.close();
                            }
                        }
                    }
                });
                if draft
                    && ui
                        .add_enabled(self.job.is_none(), egui::Button::new("丢弃"))
                        .on_hover_text("归档这份草稿")
                        .clicked()
                {
                    let mut x = a.clone();
                    x.status = Status::Archived;
                    save = Some(x);
                }
            });
            ui.separator();
            ui.add_space(4.);
            markdown(ui, &a.markdown);
            ui.add_space(10.);
            if let Some(body) = a
                .project
                .as_ref()
                .and_then(|p| self.lib.notes.get(&format!("projects/{p}.md")))
            {
                credentials(ui, body, true);
            }
        }
        if let Some(c) = save {
            self.save_card(c)
        }
    }
    fn me(&mut self, ui: &mut Ui, m: &mut Messages) {
        let k = &mut self.knowledge;
        ui.scope(|ui| {
            section(
                ui,
                Glyph::Person,
                "个人说明书   /   me.md",
                None,
                |ui| {
                    if ui.add_enabled_ui(self.job.is_none(),|ui|primary(ui, "保存说明", Some(Glyph::Check))).inner {
                        match self.vault.save_note("me.md", &k.original, &k.me) {
                            Ok(()) => {
                                k.modified = false;
                                k.original = k.me.clone();
                                Arc::make_mut(&mut self.lib).me = k.me.clone();
                                m.success("已保存，下次 MCP 握手时生效");
                            }
                            Err(e) => m.error(e.to_string()),
                        }
                    }
                },
            );
            ui.label("告诉 AI 你的偏好、工作方式和协作边界。保存后由 MCP 握手提供，不修改第三方客户端的私有记忆文件。");
            if k.modified && k.original != self.lib.me {
                ui.colored_label(
                    colors(ui).warn,
                    "个人说明已从外部更新，请先复制未保存的修改。",
                );
                if ui.button("放弃编辑并读取新版本").clicked() {
                    k.me = self.lib.me.clone();
                    k.original = k.me.clone();
                    k.modified = false;
                }
            }
            k.modified |= editor(ui, &mut k.me, 12);
            let n = k.me.chars().count();
            ui.colored_label(
                if (200..=300).contains(&n) {
                    colors(ui).success
                } else {
                    colors(ui).warn
                },
                format!("{n} 字   ·   建议 200–300 字，握手最多提供 1,200 字。请勿写入密钥。"),
            );
        });
    }
    fn save_card(&mut self, c: ExperienceCard) {
        self.start("更新经验", move |app, v| {
            let id = c.id.clone();
            v.edit_card(c)?;
            let mut change = Change::reload(app, v, "已更新经验卡")?;
            change.saved_card = Some(id);
            Ok(change)
        });
    }
    fn extract(&mut self, ui: &mut Ui) {
        let lib = self.lib.clone();
        let mut sessions = lib
            .devices
            .iter()
            .flat_map(|(d, b)| b.sessions.iter().map(move |s| (d, s)))
            .collect::<Vec<_>>();
        sessions.sort_by(|a, b| b.1.date.cmp(&a.1.date));
        card(ui, |ui| {
            ui.label(strong(ui, "纠错优先提炼", 16.));
            ui.weak("单个本机会话优先读取公开对话，其他来源用摘要。项目取最近 32 个会话，优先保留纠正、失败与验证片段。");
            let mut request = None;
            ui.horizontal_wrapped(|ui| {
                let k = &mut self.knowledge;
                choose(
                    ui,
                    "scope",
                    &mut k.scope,
                    "选择项目",
                    options(sessions.iter().map(|(_, s)| s.project.as_str())),
                );
                sessions.retain(|(_, s)| k.scope.is_empty() || s.project == k.scope);
                let key = |d: &str, s: &vault::Session| {
                    (d.to_string(), s.agent.clone(), s.session_id.clone())
                };
                let selected = sessions
                    .iter()
                    .find(|(d, s)| k.selected.as_ref() == Some(&key(d, s)));
                if selected.is_none() {
                    k.selected = None;
                }
                egui::ComboBox::from_id_salt("session")
                    .width(290.)
                    .selected_text(selected.map_or("项目内所有会话", |(_, s)| &s.title))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut k.selected, None, "项目内所有会话");
                        for (d, s) in &sessions {
                            ui.selectable_value(
                                &mut k.selected,
                                Some(key(d, s)),
                                format!("{} · {} · {}", stamp(&s.date), s.agent, s.title),
                            );
                        }
                    });
                sessions.retain(|(d, s)| k.selected.as_ref().is_none_or(|id| id == &key(d, s)));
                if (!k.scope.is_empty() || k.selected.is_some())
                    && !sessions.is_empty()
                    && ui
                        .add_enabled(self.job.is_none(), egui::Button::new("预览发送内容"))
                        .clicked()
                {
                    let mut refs = vec![];
                    let mut turns = vec![];
                    for (d, s) in sessions.iter().take(32).rev() {
                        refs.push(history::source(d, s));
                        let (question, answer) =
                            s.digest.split_once("结论 · ").unwrap_or(("", &s.digest));
                        turns.push(review::Turn {
                            role: "user".into(),
                            text: if question.is_empty() {
                                s.title.clone()
                            } else {
                                question.trim_start_matches("问题 · ").into()
                            },
                        });
                        turns.push(review::Turn {
                            role: "assistant".into(),
                            text: answer.into(),
                        });
                    }
                    let source = refs.pop().unwrap();
                    request = Some(Input::Experience {
                        source,
                        project: sessions[0].1.project.clone(),
                        turns,
                        additional: refs,
                    });
                }
                self.model_picker(ui);
            });
            if let Some(input) = request {
                self.prepare(input)
            }
        });
    }
}
