use super::*;
#[derive(Default)]
pub(super) struct Knowledge {
    pub(super) tab: usize,
    pub(super) me: String,
    pub(super) modified: bool,
    pub(super) original: String,
    query: String,
    project: String,
    tag: String,
    pub(super) editing: Option<ExperienceCard>,
    extract: bool,
    scope: String,
    selected: Option<(String, String, String)>,
    device: String,
    agent: String,
    workspace: String,
}
impl Work {
    pub(super) fn knowledge(&mut self, ui: &mut Ui, m: &mut Messages) {
        ui.horizontal(|ui| {
            for (i, title) in [(1, "个人说明书"), (0, "经验卡"), (2, "原生记忆与项目配置")]
            {
                ui.selectable_value(&mut self.knowledge.tab, i, title);
            }
        });
        match self.knowledge.tab {
            0 => self.cards(ui, m),
            1 => self.me(ui, m),
            _ => self.memories(ui),
        }
    }
    fn me(&mut self, ui: &mut Ui, m: &mut Messages) {
        let k = &mut self.knowledge;
        card(ui, |ui| {
            section(
                ui,
                Glyph::Person,
                "个人说明书   /   me.md",
                None,
                |ui| {
                    if primary(ui, "保存说明", Some(Glyph::Check)) {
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
    fn cards(&mut self, ui: &mut Ui, m: &mut Messages) {
        let lib = self.lib.clone();
        let k = &mut self.knowledge;
        ui.horizontal_wrapped(|ui| {
            text_box(ui, &mut k.query, "搜索标题或正文", 185.);
            let verified = || lib.cards.iter().filter(|c| c.status == Status::Verified);
            choose(
                ui,
                "project",
                &mut k.project,
                "全部项目",
                options(verified().filter_map(|c| c.project.as_deref())),
            );
            choose(
                ui,
                "tag",
                &mut k.tag,
                "全部标签",
                options(verified().flat_map(|c| c.tags.iter().map(String::as_str))),
            );
            if primary(ui, "从会话或项目提炼", Some(Glyph::Spark)) {
                k.extract = !k.extract;
            }
        });
        if k.extract {
            self.extract(ui)
        }
        let k = &mut self.knowledge;
        let mut save = None;
        if let Some(edit) = &mut k.editing {
            let mut close = false;
            card(ui, |ui| {
                ui.label(strong(ui, "编辑经验卡", 16.));
                text_box(ui, &mut edit.title, "标题", ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    text_box(ui, edit.project.get_or_insert_default(), "项目", 200.);
                    let mut tags = edit.tags.join(",");
                    text_box(ui, &mut tags, "标签，用逗号分隔", 350.);
                    edit.tags = tags.split([',', '，']).map(str::to_owned).collect();
                });
                editor(ui, &mut edit.markdown, 6);
                ui.collapsing("Markdown 预览", |ui| markdown(ui, &edit.markdown));
                ui.horizontal(|ui| {
                    if primary(ui, "保存修改", None) {
                        edit.tags.retain(|t| !t.trim().is_empty());
                        save = Some(edit.clone());
                    }
                    if ui.button("取消").clicked() {
                        close = true;
                    }
                });
            });
            if close {
                k.editing = None;
            }
        }
        let k = &self.knowledge;
        let q = k.query.to_lowercase();
        let matches = |c: &&ExperienceCard| {
            c.status == Status::Verified
                && (k.project.is_empty() || c.project.as_ref() == Some(&k.project))
                && (k.tag.is_empty() || c.tags.contains(&k.tag))
                && (c.title.to_lowercase().contains(&q) || c.markdown.to_lowercase().contains(&q))
        };
        let verified = lib.cards.iter().filter(matches).collect::<Vec<_>>();
        let drafts = lib
            .cards
            .iter()
            .filter(|c| c.status == Status::Draft)
            .collect::<Vec<_>>();
        for (draft, group) in [(true, drafts), (false, verified)] {
            section(
                ui,
                if draft { Glyph::Idea } else { Glyph::Book },
                if draft {
                    "待确认草稿"
                } else {
                    "已验证经验"
                },
                Some(group.len()),
                |_| {},
            );
            if group.is_empty() {
                ui.weak(if draft {
                    "暂无待确认草稿。MCP 提案与模型提炼结果会出现在这里。"
                } else {
                    "没有符合筛选条件的经验。"
                });
                continue;
            }
            for c in group {
                ui.push_id(&c.id, |ui| {
                    card(ui, |ui| {
                        ui.horizontal(|ui| {
                            let width =
                                (ui.available_width() - if draft { 285. } else { 100. }).max(120.);
                            column(ui, &c.title, width, weight(16.), colors(ui).ink);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if draft
                                        && ui.button("丢弃").on_hover_text("标记为已归档").clicked()
                                    {
                                        let mut x = c.clone();
                                        x.status = Status::Archived;
                                        save = Some(x);
                                    }
                                    if ui.button("编辑").clicked() {
                                        self.knowledge.editing = Some(c.clone());
                                    }
                                    if draft && primary(ui, "确认收录", Some(Glyph::Check)) {
                                        let mut x = c.clone();
                                        x.status = Status::Verified;
                                        save = Some(x);
                                    }
                                },
                            );
                        });
                        ui.add(
                            egui::Label::new(
                                c.markdown.lines().find(|s| !s.is_empty()).unwrap_or(""),
                            )
                            .truncate(),
                        );
                        let detail = format!(
                            "{}    ·    {}    ·    {}",
                            c.project.as_deref().unwrap_or("通用"),
                            c.tags.join("  /  "),
                            if draft {
                                "预览与来源"
                            } else {
                                "全文、来源与导出"
                            }
                        );
                        ui.collapsing(detail, |ui| {
                            markdown(ui, &c.markdown);
                            for s in &c.sources {
                                if ui
                                    .link(format!(
                                        "{}   /   {}   /   {}   /   {}",
                                        self.label(&s.device),
                                        client(&s.agent),
                                        s.session_id,
                                        stamp(&s.date)
                                    ))
                                    .clicked()
                                {
                                    self.jump(ui, m, s);
                                }
                            }
                            if !draft {
                                ui.horizontal_wrapped(|ui| {
                                    ui.weak("导出至新文件");
                                    for file in ["AGENTS.md", "CLAUDE.md", "SKILL.md"] {
                                        if ui.button(file).clicked() {
                                            if let Some(dir) = pick(m) {
                                                match self.vault.export_cards(
                                                    std::slice::from_ref(&c.id),
                                                    &dir.join(file),
                                                ) {
                                                    Ok(()) => m.success(format!("已导出 {file}")),
                                                    Err(e) => m.error(e.to_string()),
                                                }
                                            }
                                        }
                                    }
                                });
                            }
                        });
                    })
                });
            }
        }
        if let Some(c) = save {
            self.save_card(c)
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
                    && ui.button("预览发送内容").clicked()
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
    fn memories(&mut self, ui: &mut Ui) {
        let lib = &self.lib;
        let devices = lib
            .devices
            .iter()
            .map(|(id, _)| (id.clone(), self.label(id)))
            .collect::<Vec<_>>();
        let k = &mut self.knowledge;
        let all = || {
            lib.devices
                .iter()
                .flat_map(|(d, b)| b.memories.iter().map(move |s| (d, s)))
        };
        ui.horizontal_wrapped(|ui| {
            choose(ui, "memory-device", &mut k.device, "全部设备", devices);
            choose(
                ui,
                "memory-agent",
                &mut k.agent,
                "全部客户端",
                options(all().map(|(_, s)| s.agent.as_str())),
            );
            choose(
                ui,
                "memory-project",
                &mut k.workspace,
                "全部项目",
                options(
                    all().map(|(_, s)| s.project.as_str()).chain(
                        lib.notes
                            .keys()
                            .filter_map(|p| p.strip_prefix("projects/")?.strip_suffix(".md")),
                    ),
                ),
            );
        });
        section(ui, Glyph::Folder, "项目档案", None, |_| {});
        for (key, body) in &lib.notes {
            let Some(project) = key
                .strip_prefix("projects/")
                .and_then(|p| p.strip_suffix(".md"))
            else {
                continue;
            };
            if !k.workspace.is_empty() && k.workspace != project {
                continue;
            }
            card(ui, |ui| {
                ui.label(strong(ui, project, 16.));
                let (info, locations) = body.split_once("### 凭据位置").unwrap_or((body, ""));
                ui.label("非敏感运维配置");
                markdown(
                    ui,
                    info.split_once("### 运维配置")
                        .map_or(info, |(_, s)| s.trim()),
                );
                ui.separator();
                ui.label("密钥与凭据位置索引   ·   不存明文密钥");
                for row in locations
                    .lines()
                    .filter(|r| r.starts_with('|') && !r.starts_with("|---"))
                {
                    let cells = row.trim_matches('|').split('|').collect::<Vec<_>>();
                    if cells.len() == 4 {
                        ui.columns(3, |cols| {
                            for (i, j) in [0, 1, 3].into_iter().enumerate() {
                                cols[i].label(cells[j]);
                            }
                        });
                    }
                }
            });
        }
        section(ui, Glyph::Book, "原生记忆   /   只读", None, |_| {});
        let filter = |value: &str, actual: &str| value.is_empty() || value == actual;
        let device = k.device.clone();
        let agent = k.agent.clone();
        let project = k.workspace.clone();
        for (i, (d, s)) in all()
            .filter(|(d, s)| {
                filter(&device, d) && filter(&agent, &s.agent) && filter(&project, &s.project)
            })
            .enumerate()
        {
            let stale = |n: usize, line: &str| {
                lib.notices.iter().any(|(id, item)| {
                    id == d
                        && !item.restored
                        && (item.stale_memory_refs.iter().any(|r| {
                            r["path"] == s.path && r["agent"] == s.agent && r["line"] == n + 1
                        }) || (!item.target.is_empty() && line.contains(&item.target)))
                })
            };
            ui.push_id(i, |ui| {
                card(ui, |ui| {
                    ui.label(strong(
                        ui,
                        &format!(
                            "{}   ·   {}   ·   {}",
                            self.label(d),
                            client(&s.agent),
                            s.project
                        ),
                        15.,
                    ));
                    let count = s
                        .text
                        .lines()
                        .enumerate()
                        .filter(|(n, l)| stale(*n, l))
                        .count();
                    if count > 0 {
                        ui.colored_label(colors(ui).warn, format!("{count} 行引用已清理的项目"));
                    }
                    egui::CollapsingHeader::new(&s.path)
                        .default_open(count > 0)
                        .show(ui, |ui| {
                            for (n, line) in s.text.lines().enumerate() {
                                if stale(n, line) {
                                    ui.colored_label(
                                        colors(ui).warn,
                                        format!("过时引用   {}    {line}", n + 1),
                                    );
                                } else {
                                    ui.label(line);
                                }
                            }
                        });
                })
            });
        }
    }
}
