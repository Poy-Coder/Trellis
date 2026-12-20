//! Local workspace panels. Keep review, activation and deletion as separate choices.
use super::*;
pub(super) fn agents(h: &Value) -> Options {
    items(&h["agents"])
        .iter()
        .filter(|a| trellis_local::supports_mcp(text(&a["id"])) && a["id"] == a["kind"])
        .map(|a| (text(&a["id"]).into(), text(&a["name"]).into()))
        .collect()
}
fn mapping(name: &str, path: &Value, plan: &Value) -> Form {
    let cols = items(&plan["columns"]);
    let mut fields = vec![
        Line("profile.name", "来源名称"),
        Choice(
            "profile.mode",
            "记录用途",
            names(&[
                ("sessions", "会话"),
                ("tasks", "任务"),
                ("memories", "记忆"),
            ]),
        ),
    ];
    for (key, title) in [
        ("profile.fields.title", "标题"),
        ("profile.fields.id", "记录编号"),
        ("profile.fields.session", "会话编号"),
        ("profile.fields.updated", "更新时间"),
        ("profile.fields.state", "执行状态"),
        ("profile.fields.workspace", "项目目录"),
        ("profile.fields.detail", "内容摘要"),
    ] {
        if cols.is_empty() {
            fields.push(Line(key, title))
        } else {
            let mut opts = names(&[("", "不导入")]);
            opts.extend(cols.iter().map(|c| (text(c).into(), text(c).into())));
            fields.push(Choice(key, title, opts));
        }
    }
    let profile = json!({"name":name,"path":path,"kind":plan["kind"],"list":plan["list"],"mode":plan["mode"],"fields":plan["fields"]});
    Form::new(
        "字段映射 · 先预览，再保存",
        "source-preview",
        json!({"profile":profile}),
        fields,
    )
}
fn profile(info: Option<&Value>) -> Form {
    let mut p = json!({});
    if let Some(m) = info {
        for k in ["id", "name", "revision", "model", "base_url"] {
            p[k] = m[k].clone()
        }
    }
    Form::new(
        "模型配置 · 保存后另行授权",
        "manager-profile-save",
        p,
        vec![
            Line("name", "名称"),
            Line("model", "模型"),
            Line("base_url", "服务地址"),
            Line("api_key", "API Key · 不在记录中展示"),
        ],
    )
}
fn upkeep(existing: Option<&Value>) -> Form {
    let mut p = existing
        .cloned()
        .unwrap_or_else(|| json!({"id":uuid::Uuid::new_v4().to_string(),"days":30,"refs":[]}));
    p["action"] = json!("save");
    Form::new(
        "维护与定期复核",
        "upkeep",
        p,
        vec![
            Line("title", "名称"),
            Choice(
                "kind",
                "类型",
                names(&[
                    ("project", "项目"),
                    ("site", "网站"),
                    ("server", "服务器"),
                    ("service", "服务"),
                    ("process", "流程"),
                    ("other", "其他"),
                ]),
            ),
            Line("owner", "负责人"),
            Line("agent", "执行端"),
            Line("last", "上次复核 YYYY-MM-DD"),
            Number("days", "复核周期（天）"),
            Choice(
                "state",
                "状态",
                names(&[
                    ("active", "维护中"),
                    ("paused", "暂停"),
                    ("archived", "归档"),
                    ("ignored", "忽略"),
                ]),
            ),
            Body("note", "备注"),
        ],
    )
}
impl Screen {
    pub(in crate::window) fn more(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        q: &str,
        send: &mut Option<Action>,
    ) {
        let h = &d["hub"];
        match self.route.page {
            6 => self.projects(ui, d, q, send),
            7 => self.artifacts(ui, q, send),
            8 => self.methods(ui, h, q, send),
            9 => self.capabilities(ui, d, q, send),
            10 => self.discovery(ui, d, send),
            11 => self.manager(ui, d, send),
            12 => self.review(ui, d, q, send),
            13 => self.audit(ui, d, q, send),
            _ => (),
        }
    }
    fn projects(&mut self, ui: &mut Ui, d: &Value, q: &str, send: &mut Option<Action>) {
        relation_hints(ui, d, q, "project");
        panes(ui, |ui, main| {
            if main {
                self.inbox(ui, &d["hub"], q);
            } else {
                self.project_list(ui, d, q, send);
            }
        });
    }

    fn project_list(&mut self, ui: &mut Ui, d: &Value, q: &str, send: &mut Option<Action>) {
        let h = &d["hub"];
        let c = colors(ui);
        let projects: Vec<_> = matching_projects(h, q).collect();
        section(
            ui,
            Glyph::Folder,
            "项目进展",
            Some(projects.len()),
            |ui| {
                if primary(ui, "新建项目", Some(Glyph::Plus)) {
                    self.new_project();
                }
            },
        );
        for p in projects {
            let counts = tasks::project_totals(d, &p["id"]);
            let total: usize = counts.iter().map(|(_, count)| count).sum();
            card(ui, |ui| {
                let name = text(&p["name"]);
                let head = ui.allocate_space(egui::vec2(ui.available_width(), 26.)).1;
                line(
                    ui,
                    head.left_center(),
                    head.width() - 36.,
                    name,
                    weight(16.),
                    c.ink,
                );
                icon(
                    ui,
                    head.right_center() - egui::vec2(10., 0.),
                    Glyph::Arrow,
                    16.,
                    c.accent,
                );
                if hit(ui, head, ("project", &p["id"].as_str()), name)
                    .on_hover_text("进入项目任务")
                    .clicked()
                {
                    self.project_tasks(text(&p["id"]), send);
                }
                let description = text(&p["description"]);
                if !description.is_empty() {
                    ui.label(RichText::new(description).size(13.).color(c.muted));
                }
                if total != 0 {
                    ui.add_space(4.);
                    let bar = ui.allocate_space(egui::vec2(ui.available_width(), 6.)).1;
                    let mut offset = bar.left();
                    for (state, n) in &counts {
                        let width = bar.width() * *n as f32 / total as f32;
                        let segment = egui::Rect::from_min_size(
                            egui::pos2(offset, bar.top()),
                            egui::vec2((width - 2.).max(1.), bar.height()),
                        );
                        ui.painter().rect_filled(segment, 3, tint(ui, state).0);
                        offset += width;
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.;
                        for (state, n) in &counts {
                            ui.label(
                                RichText::new(format!("{} {n}", label(state)))
                                    .size(12.5)
                                    .color(tint(ui, state).0),
                            );
                        }
                    });
                }
            });
        }
        section(ui, Glyph::Calendar, "维护与复核", None, |ui| {
            if ui.button("新增维护项").clicked() {
                self.edit(upkeep(None));
            }
        });
        for r in items(&d["local"]["upkeep"]) {
            if !match_query(q, &[text(&r["title"]), text(&r["note"])]) {
                continue;
            }
            card(ui, |ui| {
                title(ui, text(&r["title"]));
                let last = text(&r["last"]).trim();
                let date = if last.is_empty() {
                    String::new()
                } else {
                    format!("上次复核 {last}")
                };
                let interval = match r["days"].as_u64().unwrap_or_default() {
                    0 => String::new(),
                    1 => "每天".into(),
                    n => format!("每 {n} 天"),
                };
                let state = match text(&r["state"]) {
                    "active" => "维护中",
                    "paused" => "已暂停",
                    "ignored" => "已忽略",
                    v => label(v),
                };
                meta(ui, &[state, &date, &interval, text(&r["owner"])]);
                let refs = items(&r["refs"]);
                if !refs.is_empty() {
                    ui.push_id(("upkeep-refs", text(&r["id"])), |ui| {
                        ui.collapsing(format!("关联依据 · {} 条", refs.len()), |ui| {
                            for reference in refs {
                                let agent = text(&reference["agent"]);
                                let id = text(&reference["id"]);
                                if id.is_empty() {
                                    continue;
                                }
                                match text(&reference["kind"]) {
                                    "session" => {
                                        if let Some(v) = items(&d["sessions"])
                                            .iter()
                                            .find(|v| v["id"] == id && v["agent"] == agent)
                                        {
                                            if ui
                                                .link(format!("会话 · {}", text(&v["title"])))
                                                .clicked()
                                            {
                                                self.open_session(agent, id, send);
                                            }
                                        } else {
                                            meta(
                                                ui,
                                                &[
                                                    client_name(&d["hub"], agent),
                                                    "会话已不在当前读取范围",
                                                ],
                                            );
                                        }
                                    }
                                    "memory" => {
                                        if let Some(v) = crate::memory_checks::SOURCES
                                            .iter()
                                            .flat_map(|p| {
                                                items(d.pointer(p).unwrap_or(&Value::Null))
                                            })
                                            .find(|v| {
                                                v["source_id"] == agent
                                                    && (v["id"] == id
                                                        || (!text(&reference["path"]).is_empty()
                                                            && v["rel_path"] == reference["path"]
                                                            && v["workspace"]
                                                                == reference["workspace"]))
                                            })
                                        {
                                            let path = text(&v["rel_path"]);
                                            let name = text(&v["title"]);
                                            if ui
                                                .link(format!(
                                                    "记忆 · {}",
                                                    if name.is_empty() { path } else { name }
                                                ))
                                                .clicked()
                                            {
                                                self.open_filtered(
                                                    4,
                                                    if path.is_empty() { name } else { path },
                                                    send,
                                                );
                                            }
                                        } else {
                                            meta(
                                                ui,
                                                &[
                                                    client_name(&d["hub"], agent),
                                                    "记忆已不在当前读取范围",
                                                ],
                                            );
                                        }
                                    }
                                    "task" => {
                                        if let Some(t) = Route::default()
                                            .tasks(d, "")
                                            .find(|t| t.id.as_ref() == id)
                                            .map(|t| t.title().to_owned())
                                        {
                                            if ui.link(format!("任务 · {}", t)).clicked() {
                                                self.open_task(id, send);
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        });
                    });
                }
                let note = text(&r["note"]).trim();
                if !note.is_empty() {
                    ui.label(note);
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("记录复核").clicked() {
                        self.edit(Form::new(
                            "记录本次复核",
                            "upkeep",
                            json!({"action":"check","id":r["id"],"updated":r["updated"],
                                "date":chrono::Local::now().format("%Y-%m-%d").to_string(),
                                "days":r["days"],"state":r["state"]}),
                            vec![
                                Line("date", "日期"),
                                Number("days", "下次复核间隔"),
                                Body("note", "复核结论"),
                            ],
                        ))
                    }
                    if ui.button("编辑维护项").clicked() {
                        self.edit(upkeep(Some(r)))
                    }
                });
                if !items(&r["history"]).is_empty() {
                    ui.collapsing("历次复核", |ui| describe(ui, &r["history"]));
                }
            });
        }
    }
    fn artifacts(&mut self, ui: &mut Ui, q: &str, send: &mut Option<Action>) {
        let scan = |ui: &mut Ui| primary(ui, "盘点交付物", Some(Glyph::Search));
        let Some(view) = self.tools.results.get("artifacts") else {
            card(ui, |ui| {
                empty(ui, Glyph::Files, "本机引用和已授权项目中的文件");
                ui.vertical_centered(|ui| {
                    if scan(ui) {
                        *send = Some(("artifacts", json!({})));
                    }
                    ui.add_space(20.);
                });
            });
            return;
        };
        section(
            ui,
            Glyph::Files,
            "本机文件",
            Some(items(&view["items"]).len()),
            |ui| {
                if scan(ui) {
                    *send = Some(("artifacts", json!({})));
                }
            },
        );
        if view["truncated"] == true {
            ui.colored_label(colors(ui).warn, "部分来源未完整扫描");
        }
        let selected = &mut self.tools.files;
        if !selected.is_empty() {
            inset(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(strong(ui, &format!("已选 {} 项", selected.len()), 14.));
                    if ui.button("清空").clicked() {
                        selected.clear()
                    }
                    centers::inventory::selection_actions(
                        ui,
                        view,
                        selected,
                        &mut self.confirm,
                        send,
                    );
                })
                .inner
            });
        }
        let mut count = 0;
        records(ui, |ui| {
            for f in items(&view["items"]) {
                if !match_query(q, &[text(&f["name"]), text(&f["path"]), text(&f["owner"])]) {
                    continue;
                }
                count += 1;
                if count > self.route.limit.max(40) {
                    continue;
                }
                if count > 1 {
                    divider(ui);
                }
                ui.push_id(text(&f["id"]),|ui|{
                egui::Frame::new().inner_margin(egui::Margin::symmetric(14,12)).show(ui,|ui|{
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y=5.;
                    let reference=crate::artifacts::file_pick(f);
                    let mut checked=selected.contains(&reference);
                    ui.horizontal(|ui|{
                        let available=ui.available_width();
                        ui.allocate_ui_with_layout(egui::vec2(available-206.,28.),egui::Layout::left_to_right(egui::Align::Center),|ui|{
                            if ui.checkbox(&mut checked,strong(ui,text(&f["name"]),15.)).changed(){
                                if checked{selected.push(reference);}else{selected.retain(|x|x!=&reference);}
                            }
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                            if ui.button(if f["kept"]==true{"取消保留"}else{"标为保留"}).clicked(){
                                *send=Some(("artifact-keep",json!({"id":f["id"],"stamp":f["stamp"],"expected":f["kept"]})))
                            }
                            if ui.link("定位文件").clicked(){*send=Some(("artifact-reveal",json!({"id":f["id"]})));}
                        });
                    });
                    meta(ui,&[text(&f["owner"]),&time(stamp(&f["modified_at"])),text(&f["reason"])]);
                    ui.collapsing("路径与交付依据",|ui|{
                        ui.add(egui::Label::new(text(&f["path"])).wrap().selectable(true));
                        describe(ui,&f["sources"]);
                    });
                });
            });
            }
            if count == 0 {
                empty(ui, Glyph::Files, "未找到匹配的文件");
            }
        });
        if count > self.route.limit.max(40) && ui.button("继续加载文件").clicked() {
            self.route.limit = self.route.limit.max(40) + 40
        }
    }
    fn capabilities(&mut self, ui: &mut Ui, d: &Value, q: &str, send: &mut Option<Action>) {
        let c = &d["capabilities"];
        ui.horizontal_wrapped(|ui| {
            if action(ui, "重新盘点") {
                *send = Some(("capability-scan", json!({})))
            }
            if d["hub"]["server"]["demo"] == false && ui.button("添加项目目录").clicked() {
                self.edit(Form::new(
                    "登记目录供本机盘点",
                    "capability-project",
                    json!({}),
                    vec![
                        Choice("id", "项目", options(&d["hub"]["projects"], "name")),
                        Line("path", "完整路径"),
                    ],
                ))
            }
        });
        if let Some(roots) = c["roots"].as_object() {
            for (id, path) in roots {
                ui.horizontal(|ui| {
                    ui.label(text(path));
                    if ui.button("解除关联").clicked() {
                        self.confirm = Some((
                            "停止盘点此目录，保留原文件".into(),
                            (
                                "capability-project",
                                json!({"remove":true,"id":id,"path":path}),
                            ),
                        ))
                    }
                });
            }
        }
        card(ui, |ui| {
            ui.collapsing("来源和变更历史", |ui| {
                describe(ui, &c["sources"]);
                describe(ui, &c["events"]);
            });
        });
        // Same-named skills can be installed by different packages. Only
        // disambiguate those rows, always act on the original inventory id.
        fn identity(e: &Value) -> [&str; 3] {
            [text(&e["agent"]), text(&e["kind"]), text(&e["name"])]
        }
        let entries = items(&c["items"]);
        let mut names = std::collections::HashMap::new();
        for e in entries {
            *names.entry(identity(e)).or_insert(0usize) += 1;
        }
        let mut count = 0;
        records(ui, |ui| {
            for e in entries {
                let [agent, kind, name] = identity(e);
                let label = match kind {
                    "skill" => "技能",
                    "plugin" => "插件",
                    "command" => "命令",
                    "agent" => "助手",
                    "hook" => "钩子",
                    "mcp" => "MCP 服务",
                    s => s,
                };
                let client = client_name(&d["hub"], agent);
                let origin = text(&e["origin"]);
                let project = items(&d["hub"]["projects"])
                    .iter()
                    .find(|p| p["id"].is_string() && p["id"] == e["scope"])
                    .map(|p| text(&p["name"]))
                    .unwrap_or_default();
                if !match_query(q, &[agent, client, name, kind, label, project, origin]) {
                    continue;
                }
                count += 1;
                if count > self.route.limit.max(40) {
                    continue;
                }
                if count > 1 {
                    divider(ui);
                }
                let id = text(&e["id"]);
                let rule = &c["rules"][id];
                let issue = text(&e["issue"]);
                let status = if e["unverified"] == true
                    || (!issue.is_empty() && issue != "仅手动调用")
                {
                    "需核查"
                } else if rule["protect"] == true {
                    "已保护"
                } else if rule["mute"] == true {
                    "已静默"
                } else {
                    ""
                };
                let duplicate = names[&identity(e)] > 1;
                let path = if duplicate {
                    origin.strip_suffix("/SKILL.md").unwrap_or(origin)
                } else {
                    ""
                };
                let detail = joined(&[client, label, project, path]);
                ui.push_id(id, |ui| {
                    record(
                        ui,
                        Mark::Client(agent),
                        name,
                        &detail,
                        text(&e["version"]),
                        status,
                        |ui| {
                            let description = text(&e["description"]).trim();
                            if !description.is_empty() && description != name {
                                ui.label(description);
                            }
                            meta(ui, &[origin, issue]);
                            ui.horizontal_wrapped(|ui| {
                                if ui.button("保护与提醒").clicked() {
                                    let expected = if rule.is_object() {
                                        rule.clone()
                                    } else {
                                        json!({})
                                    };
                                    self.edit(Form::new(
                                        "能力设置",
                                        "capability-rule",
                                        json!({"id":id,"rule":expected,"expected":expected}),
                                        vec![
                                            Bool("rule.protect", "保护该能力"),
                                            Bool("rule.mute", "静默"),
                                            Line("rule.aliases", "别名"),
                                        ],
                                    ))
                                }
                                centers::capability_actions(
                                    ui,
                                    e,
                                    client,
                                    &mut self.confirm,
                                    false,
                                );
                            });
                        },
                    );
                });
            }
            if count == 0 {
                empty(ui, Glyph::Blocks, "暂无匹配能力");
            }
        });
        if count > self.route.limit.max(40) && ui.button("查看更多能力").clicked() {
            self.route.limit = self.route.limit.max(40) + 40;
        }
    }

    fn discovery(&mut self, ui: &mut Ui, d: &Value, send: &mut Option<Action>) {
        panes(ui, |ui, main| {
            if !main {
                self.mappings(ui, d);
                return;
            }
            section(ui, Glyph::Map, "添加本机记录", None, |_| {});
            card(ui, |ui| {
                let mut changed = false;
                for (field, caption) in [
                    (&mut self.tools.source, "来源名称"),
                    (&mut self.tools.path, "文件或目录"),
                ] {
                    ui.label(strong(ui, caption, 13.));
                    changed |= ui
                        .add(
                            egui::TextEdit::singleline(field)
                                .desired_width(f32::INFINITY)
                                .margin(egui::Margin::symmetric(11, 8)),
                        )
                        .changed();
                }
                if changed {
                    for key in ["source-search", "source-inspect", "source-preview"] {
                        self.tools.results.remove(key);
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    if primary(ui, "检查文件", Some(Glyph::Files)) {
                        *send = Some(("source-inspect", json!({"path":self.tools.path})));
                    }
                    if ui.button("查找记录").clicked() {
                        *send = Some((
                            "source-search",
                            json!({"path":self.tools.path,"name":self.tools.source}),
                        ));
                    }
                });
            });
            if let Some(search) = self.tools.results.get("source-search") {
                ui.collapsing(
                    format!("候选文件   {}", items(&search["files"]).len()),
                    |ui| {
                        for f in items(&search["files"]) {
                            if ui.button(text(&f["path"])).clicked() {
                                self.tools.path = text(&f["path"]).into();
                                *send = Some(("source-inspect", json!({"path":f["path"]})))
                            }
                        }
                    },
                );
            }
            if let Some(data) = self.tools.results.get("source-inspect").cloned() {
                ui.colored_label(colors(ui).muted, text(&data["path"]));
                for p in items(&data["plans"]) {
                    if ui
                        .button(format!(
                            "设置字段   ·   {}    {}",
                            text(&p["list"]),
                            match text(&p["mode"]) {
                                "sessions" => "会话",
                                "tasks" => "任务",
                                "memories" => "记忆",
                                _ => "记录",
                            }
                        ))
                        .clicked()
                    {
                        self.edit(mapping(&self.tools.source, &data["path"], p))
                    }
                }
            }
            if let Some(result) = self.tools.results.get("source-preview").cloned() {
                card(ui, |ui| {
                    let profile = &result["profile"];
                    ui.strong(format!(
                        "{}   ·   {}",
                        text(&profile["name"]),
                        text(&profile["path"])
                    ));
                    ui.label(format!(
                        "{} 个会话   {} 个任务   {} 条记忆",
                        result["sessions"], result["tasks"], result["memories"]
                    ));
                    describe(ui, &result["titles"]);
                    if action(ui, "保存映射") {
                        *send = Some(("source-save", json!({"profile":profile})))
                    }
                });
            }
        });
    }
    fn mappings(&mut self, ui: &mut Ui, d: &Value) {
        let rows = items(&d["mappings"]);
        section(ui, Glyph::Folder, "已配置映射", Some(rows.len()), |_| {});
        if rows.is_empty() {
            card(ui, |ui| empty(ui, Glyph::Map, "尚未添加映射"));
        }

        for m in items(&d["mappings"]) {
            let p = &m["profile"];
            card(ui, |ui| {
                title(ui, text(&p["name"]));
                meta(ui, &[text(&p["path"])]);
                if let Some(error) = m["error"].as_str() {
                    ui.colored_label(colors(ui).warn, error);
                }
                ui.horizontal_wrapped(|ui| {
                    if link_button(ui, "调整字段") {
                        self.edit(mapping(text(&p["name"]), &p["path"], p))
                    }
                    self.remove_mapping(ui, m);
                });
            });
        }
    }
    pub(in crate::window) fn remove_mapping(&mut self, ui: &mut Ui, m: &Value) {
        if ui.button("移除映射").clicked() {
            self.confirm = Some((
                format!(
                    "移除「{}」的映射，保留原始文件",
                    text(&m["profile"]["name"])
                ),
                ("source-remove", json!({"id":m["id"]})),
            ));
        }
    }
    fn manager(&mut self, ui: &mut Ui, d: &Value, send: &mut Option<Action>) {
        let demo = d["hub"]["server"]["demo"] != false;
        panes(ui, |ui, main| {
            if !main {
                section(ui, Glyph::Spark, "提问方式", None, |_| {});
                card(ui, |ui| {
                    title(ui, "本机查询");
                    ui.label("查进度、找会话或查看下一步，在当前页面打开助手即可。");
                    meta(ui, &["默认在本机处理，无需配置模型"]);
                    if self.selected_model().is_some() && ui.button("切回本机查询").clicked()
                    {
                        self.assistant.model.clear();
                    }
                    if action(ui, "打开对话") {
                        self.assistant.open_chat(true);
                    }
                });
                if !demo {
                    self.profile_list(ui, send);
                }
                return;
            }
            section(ui, Glyph::Clock, "后台复盘", None, |_| {});
            card(ui, |ui| {
                title(ui, "自动核对本机变化");
                ui.label(
                    "关联新会话、记忆和产物，按回执更新阶段。自动运行归组显示，交付等你验收。",
                );
                if demo {
                    meta(ui, &["示例数据 · 未启动定期复盘"]);
                } else {
                    let current = review_policy(d);
                    ui.horizontal_wrapped(|ui| {
                        ui.label("复盘频率");
                        egui::ComboBox::from_id_salt("review-interval")
                            .selected_text(current)
                            .width(146.)
                            .show_ui(ui, |ui| {
                                for (seconds, caption) in crate::review::POLICIES {
                                    let label = if seconds == 0 { "暂停" } else { caption };
                                    if ui.selectable_label(current == caption, label).clicked()
                                        && current != caption
                                    {
                                        *send =
                                            Some(("review-interval", json!({"seconds":seconds})));
                                    }
                                }
                            });
                    });
                    let last = time(stamp(&d["activity"]["last"]));
                    if !last.is_empty() {
                        meta(ui, &[&format!("最近核对 {last}")]);
                    }
                    if let Some(msg) = d["activity"]["error"].as_str() {
                        ui.colored_label(colors(ui).warn, msg);
                    }
                    ui.label("收进托盘后停止页面刷新。暂停复盘会让当前一轮先完成，手动补查和外部计划仍可运行。");
                    meta(ui, &["后台复盘不调用对话模型"]);
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("查看已整理").clicked() {
                        self.assistant.show(1);
                    }
                    if ui.button("历史复盘").clicked() {
                        self.visit(12, send);
                    }
                });
            });
            section(ui, Glyph::Idea, "工作经验助手", None, |_| {});
            card(ui, |ui| {
                ui.label("从验收过的交付中整理检查方法，在接手时复用。分享范围和授权可在工作方法中管理。");
                if ui.button("查看工作方法").clicked() {
                    self.visit(8, send);
                }
            });
        });
    }
    fn profile_list(&mut self, ui: &mut Ui, send: &mut Option<Action>) {
        section(ui, Glyph::Settings, "模型与授权", None, |ui| {
            if ui.button("新增模型").clicked() {
                self.edit(profile(None));
            }
        });
        meta(
            ui,
            &["选用仅对本次启动生效。提问及后续发送的记录均需逐次核对。"],
        );
        let Some(info) = self.tools.results.get("manager-info").cloned() else {
            if ui.button("读取模型设置").clicked() {
                *send = Some(("manager-info", json!({})));
            }
            return;
        };
        for m in items(&info["profiles"]) {
            let trusted = m["trusted"] == true;
            ui.push_id(text(&m["id"]), |ui| {
                card(ui, |ui| {
                    title(ui, text(&m["name"]));
                    meta(
                        ui,
                        &[
                            text(&m["model"]),
                            if trusted {
                                "已授权"
                            } else if m["configured"] == true {
                                "未授权"
                            } else {
                                "尚未配置"
                            },
                        ],
                    );
                    let url = text(&m["base_url"]);
                    if !url.is_empty() {
                        ui.add(egui::Label::new(url).wrap());
                    }
                    ui.horizontal_wrapped(|ui| {
                        if trusted && m["configured"] == true {
                            if m["id"] == self.assistant.model {
                                ui.label(strong(ui, "本次已选用", 13.));
                            } else if link_button(ui, "选用") {
                                self.assistant.model = text(&m["id"]).into();
                            }
                        }
                        if ui.button("编辑配置").clicked() {
                            self.edit(profile(Some(m)));
                        }
                        if m["configured"] == true
                            && ui
                                .button(if trusted {
                                    "撤销授权"
                                } else {
                                    "启用模型"
                                })
                                .clicked()
                        {
                            self.confirm = Some((
                                format!(
                                    "{} · {}",
                                    if trusted {
                                        "撤销授权"
                                    } else {
                                        "允许使用该服务"
                                    },
                                    url
                                ),
                                (
                                    "manager-trust",
                                    json!({"identity":m["identity"],"trusted":!trusted}),
                                ),
                            ));
                        }
                        if m["id"] != "hub" && ui.button("移除配置").clicked() {
                            self.confirm = Some((
                                "移除该模型配置和已保存的密钥".into(),
                                (
                                    "manager-profile-remove",
                                    json!({"id":m["id"],"revision":m["revision"]}),
                                ),
                            ));
                        }
                    });
                });
            });
        }
    }
    fn review(&mut self, ui: &mut Ui, d: &Value, q: &str, send: &mut Option<Action>) {
        let h = &d["hub"];
        panes(ui, |ui, main| {
            if main {
                section(ui, Glyph::History, "历史工作", None, |ui| {
                    if h["server"]["demo"] == false {
                        if primary(ui, "补查记录", Some(Glyph::Refresh)) {
                            *send = Some(("review-rescan", json!({"sessions":[]})));
                        }
                        if ui.button("回看依据").clicked() {
                            *send = Some(("review-evidence", json!({})));
                        }
                    }
                });
            } else {
                section(ui, Glyph::Calendar, "执行与计划", None, |_| {});
            }
            let rows = if main {
                items(&d["review"]["items"])
            } else {
                items(&d["jobs"])
            };
            let mut count = 0;
            records(ui, |ui| {
                for (i, row) in rows.iter().enumerate() {
                    let agent = text(&row["agent"]);
                    let title = row["title"].as_str().unwrap_or(text(&row["name"]));
                    let day = text(&row["day"]);
                    let name = client_name(h, agent);
                    if !match_query(q, &[name, agent, title, day, text(&row["name"])]) {
                        continue;
                    }
                    count += 1;
                    if count > self.route.limit.max(40) {
                        continue;
                    }
                    if count > 1 {
                        divider(ui);
                    }
                    let status = if main {
                        day
                    } else {
                        label(text(&row["state"]))
                    };
                    ui.push_id((i, agent, title), |ui| {
                        record(ui, Mark::Client(agent), title, name, status, "", |ui| {
                            describe(ui, row);
                            if main && row["desk_ref"].is_string() {
                                self.dispatch(ui, row, agent, h);
                            }
                        });
                    });
                }
                if count == 0 {
                    empty(
                        ui,
                        if main {
                            Glyph::History
                        } else {
                            Glyph::Calendar
                        },
                        if main {
                            "暂无历史工作"
                        } else {
                            "暂无计划"
                        },
                    );
                }
            });
            if count > self.route.limit.max(40) && ui.button("查看更多记录").clicked() {
                self.route.limit = self.route.limit.max(40) + 40;
            }
            if !main {
                card(ui, |ui| {
                    ui.collapsing("活动汇总", |ui| describe(ui, &d["activity"]));
                });
            }
        });
    }
    pub(in crate::window) fn order_buttons(
        &mut self,
        ui: &mut Ui,
        o: &Value,
        send: &mut Option<Action>,
    ) {
        let status = text(&o["status"]);
        let name = text(&o["target"]["name"]);
        let cap = !o["target"]["goal"].is_object();
        ui.collapsing("派单范围与历史", |ui| {
            describe(ui, &o["target"]);
            describe(ui, &o["history"]);
        });
        ui.horizontal_wrapped(|ui| {
            if status == "todo" {
                if ui.button("复制交接内容").clicked() {
                    *send = Some(("capability-copy", json!({"id":o["id"]})))
                }
                if ui.button("打开原端").clicked() {
                    *send = Some(("capability-open", json!({"id":o["id"]})))
                }
            }
            if cap && status == "done" && ui.button("申请恢复").clicked() {
                self.confirm = Some((
                    format!("请求原端恢复 {name}"),
                    ("capability-restore", json!({"id":o["id"]})),
                ))
            }
            for (op, n, ok) in [
                ("accept", "验收", status == "review"),
                ("retry", "退回补充", matches!(status, "blocked" | "review")),
                ("cancel", "撤回", matches!(status, "todo" | "blocked")),
            ] {
                if ok && ui.button(n).clicked() {
                    self.edit(Form::new(
                        format!("{n}工单 · {name}"),
                        "capability-resolve",
                        json!({"id":o["id"],"decision":op,"revision":o["revision"]}),
                        vec![Line("reason", "依据或意见（不含路径与私密信息）")],
                    ))
                }
            }
        });
    }
}
