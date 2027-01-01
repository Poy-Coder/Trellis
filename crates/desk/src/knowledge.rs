use super::*;
#[path = "memory_list.rs"]
mod memory_list;
#[derive(Default)]
pub(super) struct Knowledge {
    pub(super) tab: usize,
    pub(super) me: String,
    pub(super) modified: bool,
    pub(super) original: String,
    pub(super) editing: Option<ExperienceCard>,
    base: Option<ExperienceCard>,
    project_edit: Option<ProjectEdit>,
    query: String,
    pub(super) memory_device: String,
    memories: memory_list::List,
    memory_agent: String,
    memory_project: String,
    pub(super) current: String,
    extract: bool,
    scope: String,
    selected: Option<(String, String, String)>,
}
struct ProjectEdit {
    name: String,
    original: Option<String>,
    body: String,
}
const CARD_TEMPLATE: &str =
    "## 触发场景\n\n\n## 共同验证有效的做法\n\n\n## 踩过的坑与边界\n\n\n## 关联\n\n";
const PROJECT_TEMPLATE:&str = "## 项目概要\n\n\n## 关键决定\n\n\n## 环境与密钥位置索引\n\n### 运维配置\n\n主机　　端口　　服务\n\n部署目录\n\n### 凭据位置\n\n|凭据名称|位置|设备|Agent|\n|---|---|---|---|\n";
impl Knowledge {
    pub(super) fn has_edits(&self) -> bool {
        self.modified || self.editing.is_some() || self.project_edit.is_some()
    }
    pub(super) fn saved(&mut self, key: String) {
        if key.starts_with("projects/") {
            self.project_edit = None;
            self.tab = 3;
        } else {
            self.editing = None;
            self.base = None;
            self.tab = 0;
        }
        self.current = key;
        self.query.clear();
        self.extract = false;
    }
    pub(super) fn new_card(&mut self) {
        self.tab = 0;
        self.extract = false;
        self.base = None;
        self.editing = Some(ExperienceCard {
            id: String::new(),
            title: String::new(),
            project: None,
            tags: vec![],
            sources: vec![],
            status: Status::Draft,
            created_at: String::new(),
            updated_at: String::new(),
            markdown: CARD_TEMPLATE.into(),
        });
    }
}
const EXPORT_FORMATS: [&str; 3] = ["AGENTS.md", "CLAUDE.md", "SKILL.md"];
fn matches_card(a: &ExperienceCard, matches: &impl Fn(&str) -> bool) -> bool {
    matches(&a.title)
        || matches(&a.markdown)
        || a.tags.iter().any(|t| matches(t))
        || a.project.as_deref().is_some_and(matches)
}
fn export_menu(ui: &mut Ui, m: &mut Messages) -> Option<PathBuf> {
    for file in EXPORT_FORMATS {
        if ui.button(file).clicked() {
            ui.close();
            return pick(m).map(|dir| dir.join(file));
        }
    }
    None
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
        if d != device || item.restored {
            return false;
        }
        if let Some(r) = item
            .stale_memory_refs
            .iter()
            .find(|r| review::matches_reference(r, s, n + 1, line))
        {
            return r["model_stale"] != false;
        }
        !item.target.is_empty() && cleanup::refers_to(line, &item.target, &item.kind)
    })
}
fn credentials(ui: &mut Ui, body: &str, compact: bool, lib: &Library) {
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
                                    let clients = r[3]
                                        .split('、')
                                        .map(|s| client(s.trim()))
                                        .collect::<Vec<_>>()
                                        .join("、");
                                    let devices = r[2]
                                        .split('、')
                                        .map(|s| {
                                            lib.labels
                                                .get(s.trim())
                                                .map_or(s.trim(), String::as_str)
                                        })
                                        .collect::<Vec<_>>()
                                        .join("、");
                                    ui.label(format!("{clients} · {devices}"));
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
        if k.tab == 2 {
            ui.horizontal_wrapped(|ui| {
                let filtered = !k.memory_device.is_empty()
                    || !k.memory_agent.is_empty()
                    || !k.memory_project.is_empty();
                ui.menu_button(
                    if filtered {
                        "已筛选 ▼"
                    } else {
                        "筛选记忆 ▼"
                    },
                    |ui| {
                        choose(
                            ui,
                            "mem-device",
                            &mut k.memory_device,
                            "全部设备",
                            lib.labels
                                .iter()
                                .map(|(id, label)| (id.clone(), label.clone())),
                        );
                        let memories = || lib.devices.iter().flat_map(|(_, b)| &b.memories);
                        choose(
                            ui,
                            "mem-agent",
                            &mut k.memory_agent,
                            "全部客户端",
                            options(memories().map(|s| s.agent.as_str()))
                                .into_iter()
                                .map(|(id, _)| (id.clone(), client(&id).into())),
                        );
                        choose(
                            ui,
                            "mem-project",
                            &mut k.memory_project,
                            "全部项目",
                            options(memories().map(|s| s.project.as_str())),
                        );
                        if ui.button("完成").clicked() {
                            ui.close();
                        }
                    },
                );
                if filtered && ui.small_button("清除筛选").clicked() {
                    k.memory_device.clear();
                    k.memory_agent.clear();
                    k.memory_project.clear();
                }
            });
        }
        let q = k.query.trim().to_lowercase();
        let matches = |s: &str| q.is_empty() || s.to_lowercase().contains(&q);
        let mut card_selected = None;
        let mut project = None;
        let mut next = None;
        let mut export = None;
        if matches!(k.tab, 0 | 1) {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        k.editing.is_none() && self.job.is_none(),
                        egui::Button::new("新建草稿"),
                    )
                    .clicked()
                {
                    k.new_card();
                }
                if ui
                    .button("从会话提炼")
                    .on_hover_text("选择单个会话或一个项目，先预览再提炼")
                    .clicked()
                {
                    k.extract = true;
                    k.tab = 0;
                }
                ui.menu_button("批量导出", |ui| {
                    let ids = lib
                        .cards
                        .iter()
                        .filter(|a| a.status == Status::Verified && matches_card(a, &matches))
                        .map(|a| a.id.clone())
                        .collect::<Vec<_>>();
                    ui.weak(format!("当前筛选中的 {} 张已验证经验", ids.len()));
                    if !ids.is_empty() {
                        if let Some(file) = export_menu(ui, m) {
                            export = Some((ids, file));
                        }
                    }
                });
            });
        } else if k.tab == 3
            && ui
                .add_enabled(
                    k.project_edit.is_none() && self.job.is_none(),
                    egui::Button::new("新建项目档案"),
                )
                .clicked()
        {
            k.project_edit = Some(ProjectEdit {
                name: String::new(),
                original: None,
                body: PROJECT_TEMPLATE.into(),
            });
        }
        if k.tab == 2 {
            k.memories.prepare(
                &lib,
                [&q, &k.memory_device, &k.memory_agent, &k.memory_project],
                &mut k.current,
            );
            if let Some(key) = k.memories.catalog(ui, &lib, &k.current) {
                next = Some((2, key));
            }
        } else {
            egui::ScrollArea::vertical()
                .id_salt(("list", k.tab, &q))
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
                                    .filter(|a| a.status == status && matches_card(a, &matches))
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
                                        stamp(&a.updated_at).get(..10).unwrap_or_default()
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
        }
        if let Some((tab, key)) = next {
            k.tab = tab;
            k.current = key;
            k.extract = false;
            ui.ctx().request_repaint();
            return;
        }
        let key = match k.tab {
            0 => card_selected.map(|a| a.id.clone()),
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
        let document = k.current.clone();
        let extract = k.extract;
        if let Some((ids, file)) = export {
            self.export_experience(ids, file);
        }
        let area = egui::ScrollArea::vertical()
            .id_salt((
                "document",
                tab,
                &document,
                extract,
                (tab == 2).then_some(&q),
                self.knowledge.editing.is_some(),
            ))
            .auto_shrink([false, false]);
        #[cfg(windows)]
        let scroll_demo = self.shots.as_ref().is_some_and(|(_, i, _)| *i == 19);
        #[cfg(windows)]
        let area = if scroll_demo {
            area.animated(false)
        } else {
            area
        };
        area.show(&mut right, |ui| {
            ui.spacing_mut().item_spacing.y = 11.;
            if self.knowledge.extract {
                self.extract(ui);
                return;
            }
            match tab {
                1 => self.me(ui, m),
                0 => {
                    if self.knowledge.editing.is_some() {
                        self.edit_experience(ui);
                    } else if let Some(a) = card_selected {
                        self.detail(ui, m, a)
                    } else {
                        ui.weak("没有符合条件的经验卡");
                    }
                }
                2 => self.knowledge.memories.read(ui, &lib, &document),
                _ => {
                    if self.knowledge.project_edit.is_some() {
                        self.edit_project(ui);
                    } else if let Some((name, body, _)) = project {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(strong(ui, name, 21.));
                            if ui.button("编辑档案").clicked() {
                                self.knowledge.project_edit = Some(ProjectEdit {
                                    name: name.into(),
                                    original: Some(body.clone()),
                                    body: body.clone(),
                                });
                            }
                        });
                        let info = body.split("### 凭据位置").next().unwrap_or(body);
                        let (summary, ops) = info
                            .split_once("## 环境与密钥位置索引")
                            .unwrap_or((info, ""));
                        let overview = summary
                            .strip_prefix(&format!("# {name}\n"))
                            .unwrap_or(summary)
                            .trim();
                        if !overview.is_empty() {
                            markdown(ui, overview.trim_end_matches("## 关键决定").trim());
                        }
                        if !ops.trim().is_empty() {
                            ui.label(strong(ui, "非敏感运维配置", 16.));
                            markdown(ui, ops.trim().trim_start_matches("### 运维配置").trim());
                        }
                        credentials(ui, body, false, &lib);
                    } else {
                        ui.weak("暂无匹配的项目档案");
                    }
                }
            }
            #[cfg(windows)]
            if scroll_demo {
                ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
            }
        });
    }
    fn edit_experience(&mut self, ui: &mut Ui) {
        let mut save = None;
        if let Some(edit) = &mut self.knowledge.editing {
            let new = edit.id.is_empty();
            ui.label(strong(
                ui,
                if new {
                    "新建经验草稿"
                } else {
                    "编辑经验卡"
                },
                20.,
            ));
            text_box(ui, &mut edit.title, "标题", ui.available_width() - 8.);
            text_box(ui, edit.project.get_or_insert_default(), "项目", 250.);
            let mut tags = edit.tags.join(",");
            text_box(ui, &mut tags, "标签，用逗号分隔", 300.);
            edit.tags = tags.split([',', '，']).map(str::to_owned).collect();
            editor(ui, &mut edit.markdown, 12);
            if ui
                .add_enabled_ui(
                    self.job.is_none()
                        && !edit.title.trim().is_empty()
                        && edit.markdown.trim() != CARD_TEMPLATE.trim(),
                    |ui| primary(ui, if new { "保存草稿" } else { "保存修改" }, None),
                )
                .inner
            {
                edit.tags = edit
                    .tags
                    .iter()
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect();
                edit.project = edit
                    .project
                    .take()
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                save = Some(edit.clone());
            }
            if ui.button("取消编辑").clicked() {
                self.knowledge.editing = None;
                self.knowledge.base = None;
            }
        }
        if let Some(c) = save {
            self.save_card(c)
        }
    }
    fn detail(&mut self, ui: &mut Ui, m: &mut Messages, a: &ExperienceCard) {
        let draft = a.status == Status::Draft;
        let mut save = None;
        let mut export = None;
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
                self.knowledge.base = Some(a.clone());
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
                    export = export_menu(ui, m);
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
            credentials(ui, body, true, &self.lib);
        }
        if let Some(file) = export {
            self.export_experience(vec![a.id.clone()], file);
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
        let original = self
            .knowledge
            .base
            .clone()
            .or_else(|| self.lib.cards.iter().find(|a| a.id == c.id).cloned());
        self.start("更新经验", move |app, v| {
            let id = if c.id.is_empty() {
                v.propose(&c.title, &c.markdown, c.project, c.tags, vec![])?
                    .id
            } else {
                let id = c.id.clone();
                v.edit_card_checked(&original.context("原经验卡已变动，请刷新")?, c)?;
                id
            };
            let mut change = Change::reload(app, v, "已更新经验卡")?;
            change.saved_card = Some(id);
            Ok(change)
        });
    }
    fn export_experience(&mut self, ids: Vec<String>, file: PathBuf) {
        self.start("导出经验", move |_, v| {
            ensure!(!ids.is_empty(), "请选择已验证的经验");
            v.export_cards(&ids, &file)?;
            Ok(Change::say(format!(
                "已导出 {} 张经验 · {}",
                ids.len(),
                file.display()
            )))
        });
    }
    fn edit_project(&mut self, ui: &mut Ui) {
        let Some(edit) = self.knowledge.project_edit.as_mut() else {
            return;
        };
        if edit.original.is_some() {
            ui.label(strong(ui, &format!("编辑档案 · {}", edit.name), 20.));
        } else {
            ui.label(strong(ui, "新建项目档案", 20.));
            text_box(
                ui,
                &mut edit.name,
                "项目名，与历程中的名称一致",
                ui.available_width() - 8.,
            );
        }
        ui.colored_label(
            colors(ui).warn,
            "只登记凭据存放位置，例如钥匙串条目或配置文件路径。请勿粘贴明文密码、令牌或私钥。",
        );
        let mut save = false;
        let mut discard = false;
        ui.horizontal_wrapped(|ui| {
            save = ui
                .add_enabled_ui(
                    self.job.is_none()
                        && !edit.name.trim().is_empty()
                        && edit.body.trim() != PROJECT_TEMPLATE.trim()
                        && !edit.body.trim().is_empty(),
                    |ui| primary(ui, "保存档案", None),
                )
                .inner;
            discard = ui.button("取消编辑").clicked();
        });
        editor(ui, &mut edit.body, 18);
        if save {
            let (name, body, original) = (
                edit.name.trim().to_string(),
                edit.body.clone(),
                edit.original.clone(),
            );
            self.start("保存项目档案", move |app, v| {
                let file = if let Some(old) = original {
                    let file = format!("projects/{name}.md");
                    v.save_note(&file, &old, &body)?;
                    file
                } else {
                    v.create_project(&name, &format!("# {name}\n\n{body}"))?
                };
                let mut change = Change::reload(app, v, "项目档案已保存")?;
                change.saved_card = Some(file);
                Ok(change)
            });
        } else if discard {
            self.knowledge.project_edit = None;
        }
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
