use super::*;
#[derive(Default)]
pub(super) struct Settings {
    pub(super) git: Value,
    pub(super) sync: String,
    pub(super) url: String,
    repo: String,
    pub(super) snippet: Option<(String, String)>,
    new_client: String,
    confirm: Option<(String, String)>,
    pub(super) rule: Option<trellis_local::radar::Rule>,
    pub(super) selection: Option<vault::SwitchPlan>,
    pub(super) migration: Option<vault::MigrationPlan>,
    device_name: String,
    zip: String,
    dest: String,
    name: String,
    endpoint: String,
    model: String,
    key: String,
    edit: Value,
}
impl Work {
    pub(super) fn settings(&mut self, ui: &mut Ui, m: &mut Messages) {
        if !self.lib.issues.is_empty() {
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(colors(ui).warn, "部分资料未载入，已保留原件");
                    if ui.button("打开 Vault").clicked() {
                        open_file(&self.vault.root, m);
                    }
                    if ui
                        .add_enabled(self.job.is_none(), egui::Button::new("重新读取"))
                        .clicked()
                    {
                        self.refresh(false);
                    }
                });
                egui::ScrollArea::vertical()
                    .id_salt("unreadable")
                    .max_height(135.)
                    .show(ui, |ui| {
                        for issue in &self.lib.issues {
                            ui.label(issue);
                        }
                    });
            });
        }
        self.radar(ui, m);
        self.git(ui, m);
        self.profiles(ui);
        self.mcp(ui, m);
        #[cfg(windows)]
        if !self.app.demo && ui.button("打开诊断目录").clicked() {
            if let Err(e) = self.app.command("open-diagnostics", Value::Null) {
                m.error(e.to_string());
            }
        }
    }
    pub(super) fn codex_reminder(&mut self, ui: &mut Ui, m: &mut Messages) {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(
                colors(ui).warn,
                "Codex 目录是联接或符号链接，已跳过该目录的会话、记忆和工具。",
            );
            ui.add_enabled_ui(self.job.is_none(), |ui| {
                if primary(ui, "选择真实目录", Some(Glyph::Folder)) {
                    if let Some(path) = pick(m) {
                        match self
                            .app
                            .command("client-root", json!({"id":"codex","path":path}))
                        {
                            Ok(_) => self.refresh(true),
                            Err(e) => m.error(e.to_string()),
                        }
                    }
                }
            });
        });
    }
    fn radar(&mut self, ui: &mut Ui, m: &mut Messages) {
        let inv = self.inventory.clone();
        let c = colors(ui);
        card(ui, |ui| {
            section(
                ui,
                Glyph::Search,
                "本机 Agent 与 CLI",
                Some(inv.report.found.len()),
                |ui| {
                    if !self.app.demo
                        && ui
                            .add_enabled(self.job.is_none(), egui::Button::new("接入通用目录"))
                            .clicked()
                    {
                        if let Some(root) = pick(m) {
                            self.controlled("核对目录", move |_, _, ctl| {
                                let rule = ctl
                                    .read(3500, move || Radar::local()?.preview_directory(&root))?;
                                Ok(Change {
                                    rule: Some(rule),
                                    ..Default::default()
                                })
                            });
                        }
                    }
                },
            );
            if self.lib.linked_codex {
                self.codex_reminder(ui, m);
            }
            if inv.summary.is_empty() {
                ui.weak("扫描 8 个深度适配客户端及声明式注册表，读取会话、原生记忆和工具配置。");
            } else if !self.app.demo {
                ui.label(self.lib.totals());
                ui.weak(&inv.summary);
            }
            if let Some(rule) = self.settings.rule.clone() {
                inset(ui, |ui| {
                    ui.label(strong(ui, &format!("核对目录   ·   {}", rule.name), 15.));
                    ui.label(&rule.data_roots[0]);
                    ui.label(format!(
                        "记忆 {}    ·    会话 {}    ·    Skill {}    ·    MCP 配置 {} 项",
                        rule.memory_globs.join(", "),
                        rule.session_hints.join(", "),
                        rule.skills_dirs.join(", "),
                        rule.mcp_configs.len()
                    ));
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                self.job.is_none(),
                                egui::Button::new("写入 agents-registry.local.json"),
                            )
                            .clicked()
                        {
                            let root = PathBuf::from(&rule.data_roots[0]);
                            self.settings.rule = None;
                            let selected = self.clean.root.clone();
                            self.controlled("接入通用目录", move |app, v, ctl| {
                                Radar::local()?.register_preview(v, &root, &rule)?;
                                let inventory = Inventory::scan(app, v, selected, ctl)?;
                                let mut c = Change::reload(app, v, "已接入并扫描")?;
                                c.inventory = Some(inventory);
                                Ok(c)
                            });
                        }
                        if ui.button("取消").clicked() {
                            self.settings.rule = None;
                        }
                    });
                });
            }
            for f in &inv.report.found {
                ui.horizontal(|ui| {
                    let r = ui.allocate_space(egui::vec2(32., 32.)).1;
                    if f.deep {
                        logo(ui, r.center(), 26., &f.id)
                    } else {
                        icon(ui, r.center(), Glyph::Blocks, 21., c.accent)
                    }
                    column(ui, &f.name, 132., weight(15.), c.ink);
                    column(
                        ui,
                        if f.deep {
                            "深度适配"
                        } else {
                            "声明式接入"
                        },
                        90.,
                        regular(14.),
                        if f.deep { c.success } else { c.accent },
                    );
                    let path = f
                        .roots
                        .iter()
                        .chain(&f.binaries)
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>();
                    ui.add(
                        egui::Label::new(RichText::new(path.join("    ")).color(c.muted))
                            .truncate(),
                    )
                    .on_hover_text(path.join("\n"));
                });
            }
            if !self.app.demo {
                ui.collapsing("手选数据目录", |ui| {
                    for id in ["codex", "claude-code", "doubao"] {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(client(id));
                            if let Some(p) = crate::client_dirs::selected(id) {
                                ui.weak(p.display().to_string());
                            }
                            let mut body = None;
                            if ui
                                .add_enabled(self.job.is_none(), egui::Button::new("选择目录"))
                                .clicked()
                            {
                                if let Some(path) = pick(m) {
                                    body = Some(json!({"id":id,"path":path}));
                                }
                            }
                            if ui
                                .add_enabled(self.job.is_none(), egui::Button::new("恢复默认"))
                                .clicked()
                            {
                                body = Some(json!({"id":id,"reset":true}));
                            }
                            if let Some(body) = body {
                                match self.app.command("client-root", body) {
                                    Ok(_) => self.refresh(true),
                                    Err(e) => m.error(e.to_string()),
                                }
                            }
                        });
                    }
                    ui.weak("其他客户端可用「接入通用目录」检查并添加数据源。");
                });
                if !inv.report.warnings.is_empty() {
                    ui.collapsing("查看扫描异常", |ui| {
                        for s in &inv.report.warnings {
                            ui.label(s);
                        }
                    });
                }
            }
        });
    }
    fn git(&mut self, ui: &mut Ui, m: &mut Messages) {
        card(ui, |ui| {
            section(
                ui,
                Glyph::Folder,
                "跨设备 Vault 与 Git 同步",
                None,
                |ui| {
                    if !self.app.demo
                        && ui
                            .add_enabled(self.job.is_none(), egui::Button::new("切换资料库"))
                            .clicked()
                    {
                        if let Some(root) = pick(m) {
                            self.check_vault(root);
                        }
                    }
                    if ui.button("打开 Vault").clicked() {
                        open_file(&self.vault.root, m);
                    }
                },
            );
            ui.label(self.vault.root.display().to_string());
            self.vault_selection(ui);
            ui.weak("GitHub 请使用私有仓库。NAS 可填写已挂载的裸仓库路径，云服务器可填写私有 SSH 地址。");
            ui.horizontal_wrapped(|ui| {
                for (id, date) in &self.lib.seen {
                    ui.colored_label(colors(ui).success, format!("•  {}", self.label(id)));
                    if *id == self.vault.device {
                        ui.weak("本机");
                    }
                    if !date.is_empty() {
                        ui.weak(stamp(date));
                    }
                }
            });
            if self.app.demo {
                ui.weak("演示 Vault 独立保存，不连接远程仓库。");
            } else {
                let g = self.settings.git.clone();
                if let Some(issue) = g["identity_error"].as_str() {
                    ui.colored_label(colors(ui).warn, issue);
                }
                ui.collapsing("本机名称与索引", |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.weak("本机名称");
                        let current = self.label(&self.vault.device);
                        text_box(ui, &mut self.settings.device_name, &current, 180.);
                        let name = self.settings.device_name.trim().to_owned();
                        if ui
                            .add_enabled(
                                self.job.is_none() && !name.is_empty(),
                                egui::Button::new("保存名称"),
                            )
                            .on_hover_text("仅修改显示名称，设备编号保持不变")
                            .clicked()
                        {
                            self.start("修改本机名称", move |app, v| {
                                v.rename_local(&name)?;
                                Change::reload(app, v, "设备名称已保存")
                            });
                        }
                        if ui
                            .add_enabled(self.job.is_none(), egui::Button::new("重建本机索引"))
                            .on_hover_text("重新读取 Vault，不改写 Markdown、设备记录或外部客户端")
                            .clicked()
                        {
                            self.controlled("重建本机索引", move |app, v, ctl| {
                                let count = v.rebuild_with(|i, n| {
                                    ctl.check()?;
                                    ctl.step(i * 99 / n.max(1), format!("重建索引 · {i}/{n}"));
                                    Ok(())
                                })?;
                                Change::reload(app, v, format!("本机索引已更新 · {count} 份文件"))
                            });
                        }
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(if g["git"] == true {
                        "Git 可用"
                    } else {
                        "未检测到 Git"
                    });
                    ui.label(if g["gh_logged_in"] == true {
                        "gh 已登录"
                    } else if g["gh"] == true {
                        "gh 未登录"
                    } else {
                        "未检测到 gh"
                    });
                    if ui.button("重新检测").clicked() {
                        self.start("检测 Git", |_, v| {
                            Ok(Change {
                                git: Some(git_status(v)),
                                ..Default::default()
                            })
                        });
                    }
                    ui.weak(format!(
                        "上次远程同步   {}",
                        g["last"]
                            .as_str()
                            .map(stamp)
                            .unwrap_or_else(|| "暂无记录".into())
                    ));
                });
                if let Some(e) = g["error"].as_str() {
                    ui.colored_label(colors(ui).warn, e);
                }
                if !field(&g, "url").is_empty() {
                    ui.label(format!("已连接   {}", field(&g, "url")));
                }
                ui.horizontal_wrapped(|ui| {
                    text_box(ui, &mut self.settings.url, "私有 Git URL 或 NAS 路径", 345.);
                    let url = self.settings.url.trim().to_string();
                    if ui.button("测试连接").clicked() {
                        let url = url.clone();
                        self.start("测试连接", move |_, v| {
                            ensure!(Sync::new(v).probe(&url)?, "连接失败，请核对地址和凭据");
                            Ok(Change::say("可读取远程仓库"))
                        });
                    }
                    if ui
                        .button(if field(&g, "url").is_empty() {
                            "保存远程地址"
                        } else {
                            "更换远程地址"
                        })
                        .clicked()
                    {
                        self.connect(url, false)
                    }
                    if ui
                        .add_enabled_ui(self.job.is_none(), |ui| {
                            primary(ui, "立即同步", Some(Glyph::Refresh))
                        })
                        .inner
                    {
                        if self.settings.url.trim() != field(&g, "url") {
                            m.error("地址已改变，请先保存远程地址");
                        } else {
                            let expected = self.settings.url.trim().to_string();
                            self.controlled("同步 Vault", move |app, v, ctl| {
                                let git = Sync::new(v);
                                git.init()?;
                                ensure!(
                                    git.remote()? == expected,
                                    "远端地址已从外部更改，请重新检测并核对"
                                );
                                let status = match git.sync_with(|n, label| {
                                    ctl.check()?;
                                    ctl.step(n, format!("同步 · {label}"));
                                    Ok(())
                                })? {
                                    Outcome::Local => "已提交到本机，尚未连接远程仓库".into(),
                                    Outcome::Published => "远程同步完成".into(),
                                    Outcome::Offline => "远端暂不可用，本机提交已保留".into(),
                                    Outcome::Conflict { files, recovery } => format!(
                                        "存在冲突，未推送\n{}\n{recovery}",
                                        files.join("\n")
                                    ),
                                };
                                let mut c = Change::reload(app, v, "")?;
                                c.sync = Some(status);
                                c.git = Some(git_status(v));
                                Ok(c)
                            });
                        }
                    }
                });
                if !self.settings.sync.is_empty() {
                    ui.label(strong(ui, &self.settings.sync, 14.));
                }
                if g["gh"] == true {
                    ui.horizontal_wrapped(|ui| {
                        text_box(
                            ui,
                            &mut self.settings.repo,
                            "GitHub 用户或组织/仓库名",
                            250.,
                        );
                        if ui.button("创建并连接 GitHub 私有仓").clicked() {
                            self.connect(self.settings.repo.trim().to_string(), true);
                        }
                        if g["gh_logged_in"] != true {
                            ui.weak("先在终端运行 gh auth login");
                        }
                    });
                }
            }
            ui.collapsing("ZIP 迁移包   ·   导入与导出", |ui| {
                self.migrate(ui, m)
            });
        });
    }

    fn migrate(&mut self, ui: &mut Ui, m: &mut Messages) {
        m.show_migration_error(ui);
        ui.weak("迁移包未加密。仅导入至全新目录，不覆盖现用 Vault。");
        ui.add_enabled_ui(self.job.is_none(), |ui| {
            text_box(ui, &mut self.settings.zip, "ZIP 文件绝对路径", ui.available_width());
            if !self.app.demo {
                text_box(ui, &mut self.settings.dest, "导入目标目录（尚不存在）", ui.available_width());
            }
            let file = PathBuf::from(self.settings.zip.trim());
            ui.horizontal_wrapped(|ui| {
                if ui.button("导出 ZIP").clicked() {
                    self.export_migration(file.clone(), None);
                }
                if ui.button("预检脱敏副本").on_hover_text("检查旧版记忆是否需要重新脱敏，不写文件").clicked() {
                    self.settings.migration = None;
                    self.controlled("检查迁移内容", |_,v,ctl| {
                        let plan = v.plan_redacted_zip_with(migration_progress(ctl,"检查文件"))?;
                        Ok(Change { migration:Some(plan), ..Default::default() })
                    });
                }
                if !self.app.demo && ui.button("导入新目录").clicked() {
                    let archive = file.clone();
                    let dest = PathBuf::from(self.settings.dest.trim());
                    self.settings.migration = None;
                    self.settings.selection = None;
                    self.controlled("导入迁移包", move |_, v, ctl| {
                        ensure!(archive.is_absolute() && dest.is_absolute(), "请输入 ZIP 与目标目录的绝对路径");
                        v.check_target(&dest)?;
                        Vault::import_zip_with(&archive, &dest, migration_progress(ctl,"核对并导入"))?;
                        ctl.step(99,"已导入，核对新库");
                        let plan = v.plan_switch(&dest)
                            .with_context(||format!("已导入 {}，请核对新库后再切换",dest.display()))?;
                        Ok(Change {
                            selection: Some(plan),
                            ..Change::say("已导入新目录，核对后可切换资料库")
                        })
                    });
                }
            });
            let Some(plan) = self.settings.migration.as_ref() else { return; };
            ui.label(format!("预检通过 · {} 个文件 · 解压后 {:.1} MiB", plan.files, plan.bytes as f64 / 1048576.));
            if plan.redacted.is_empty() {
                ui.weak("未发现需再次脱敏的记忆。可直接导出 ZIP。");
                return;
            }
            ui.colored_label(colors(ui).warn,format!("{} 份旧记忆需要再次脱敏。仅在新包中隐藏疑似敏感行或代码块，更新对应索引。原库和 Git 历史不变。",plan.redacted.len()));
            ui.collapsing("核对受影响的记忆文件", |ui|{
                egui::ScrollArea::vertical().max_height(145.).show(ui, |ui| {
                    for rel in &plan.redacted { ui.label(rel); }
                });
            });
            if file.is_absolute(){
                ui.label(format!("导出到 {}",file.display()));
            } else {
                ui.weak("请先填写新 ZIP 文件的绝对路径");
            }
            ui.horizontal_wrapped(|ui|{
                if ui.add_enabled(file.is_absolute(),egui::Button::new("确认导出脱敏副本")).clicked(){
                    let plan = self.settings.migration.take();
                    self.export_migration(file,plan);
                }
                if ui.button("取消").clicked() { self.settings.migration=None; }
            });
        });
    }

    fn export_migration(&mut self, file: PathBuf, reviewed: Option<vault::MigrationPlan>) {
        self.settings.migration = None;
        self.controlled("导出迁移包", move |_, v, ctl| {
            ensure!(file.is_absolute(), "请输入新 ZIP 文件的绝对路径");
            v.export_zip_with(
                &file,
                reviewed.as_ref(),
                migration_progress(ctl, "核对并导出"),
            )?;
            Ok(Change::say(if reviewed.is_some() {
                "已导出脱敏副本，原库未改动"
            } else {
                "已导出迁移包"
            }))
        });
    }

    fn check_vault(&mut self, root: PathBuf) {
        self.settings.selection = None;
        self.start("核对资料库", move |_, v| {
            Ok(Change {
                selection: Some(v.plan_switch(&root)?),
                ..Change::default()
            })
        });
    }
    fn vault_selection(&mut self, ui: &mut Ui) {
        let Some(plan) = self.settings.selection.clone() else {
            return;
        };
        let dirty = self.knowledge.has_edits() || self.history.modified();
        inset(ui, |ui| {
            ui.strong(plan.target.display().to_string());
            if plan.vault_id.is_none() {
                ui.label("空文件夹 · 确认后在此新建资料库。");
            } else {
                ui.label(format!(
                    "已有资料库 · {} 台设备 · {} 个会话 · {} 张经验卡",
                    plan.devices, plan.sessions, plan.cards
                ));
            }
            ui.weak("保留原库和本机设备编号。已授权的 MCP 客户端将使用新库。");
            if dirty {
                ui.colored_label(
                    colors(ui).warn,
                    "请先保存或放弃正在编辑的说明、经验卡和总结。",
                );
            }
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(self.job.is_none() && !dirty, egui::Button::new("确认切换"))
                    .clicked()
                {
                    self.switching = true;
                    self.start("切换资料库", move |app, _| {
                        let reply = app.hub_request("vault/switch", Some(&json!(plan)))?;
                        ensure!(
                            reply["switched"] == true && reply["root"] == json!(plan.target),
                            "Hub 未确认切换"
                        );
                        let selected = Vault::open(&app.dir)?;
                        ensure!(
                            selected.root == plan.target,
                            "当前路径已变化，请重新打开 Trellis"
                        );
                        let (library, message) = match Library::read(app, &selected) {
                            Ok(lib) => (Some(lib), "已切换资料库，原库保留在原位置".to_string()),
                            Err(e) => (None, format!("已切换，读取新库失败，请刷新 Vault · {e}")),
                        };
                        Ok(Change {
                            library,
                            git: Some(git_status(&selected)),
                            switched: Some(selected),
                            message,
                            ..Default::default()
                        })
                    });
                }
                if ui.button("保留当前库").clicked() {
                    self.settings.selection = None;
                }
            });
        });
    }
    fn connect(&mut self, mut url: String, create: bool) {
        self.start("连接仓库", move |_, v| {
            if create {
                ensure!(
                    url.split('/').count() == 2,
                    "请输入 GitHub 用户或组织/仓库名"
                );
                git_sync::create_private(&url)?;
                url = format!("https://github.com/{url}.git");
            }
            let git = Sync::new(v);
            git.init()?;
            git.connect(&url)?;
            Ok(Change {
                git: Some(git_status(v)),
                ..Change::say("已连接，点击立即同步以发布 Vault")
            })
        });
    }
    fn profile(&mut self, op: &'static str, body: Value) {
        self.start("更新模型配置", move |app, v| {
            app.hub_request("manager/profiles", Some(&json!({"op":op,"body":body})))?;
            Change::reload(app, v, "已更新，请核对模型授权状态")
        });
    }
    fn profiles(&mut self, ui: &mut Ui) {
        let lib = self.lib.clone();
        card(ui, |ui| {
            section(ui, Glyph::Spark, "模型与语义分析", None, |_| {});
            ui.weak("摘要、总结、经验提炼、稿件判断与引用核查按需使用模型。核对目标和摘录并确认后才发送。");
            if self.app.demo {
                ui.label("演示模式不加载真实模型或凭据。");
                return;
            }
            for p in rows(&lib.models["profiles"]) {
                ui.horizontal_wrapped(|ui| {
                    let trusted = p["trusted"] == true;
                    let label = [field(p, "name"), field(p, "model"), field(p, "base_url")]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("  ·  ");
                    ui.add(egui::Label::new(strong(ui, &label, 15.)).truncate());
                    if ui
                        .button(if trusted {
                            "取消授权"
                        } else {
                            "授权调用"
                        })
                        .clicked()
                    {
                        self.profile(
                            "profile-trust",
                            json!({"id":p["id"],"revision":p["revision"],"trusted":!trusted}),
                        );
                    }
                    if ui.button("编辑").clicked() {
                        let s = &mut self.settings;
                        s.name = field(p, "name").into();
                        s.endpoint = field(p, "base_url").into();
                        s.model = field(p, "model").into();
                        s.key.clear();
                        s.edit = p.clone();
                    }
                    if p["id"] != "hub" && ui.button("移除配置").clicked() {
                        self.profile("profile-remove", p.clone())
                    }
                });
            }
            ui.horizontal_wrapped(|ui| {
                let s = &mut self.settings;
                text_box(ui, &mut s.name, "配置名", 125.);
                text_box(ui, &mut s.endpoint, "OpenAI 兼容接口地址", 238.);
                text_box(ui, &mut s.model, "模型名", 135.);
                ui.add(
                    egui::TextEdit::singleline(&mut s.key)
                        .password(true)
                        .desired_width(145.)
                        .hint_text("API Key"),
                );
                let edit = !s.edit.is_null();
                if ui
                    .add_enabled(
                        self.job.is_none(),
                        egui::Button::new(if edit { "保存修改" } else { "添加模型" }),
                    )
                    .clicked()
                {
                    let body = json!({
                        "name":s.name,
                        "base_url":s.endpoint,
                        "model":s.model,
                        "api_key":std::mem::take(&mut s.key),
                        "id":field(&s.edit,"id"),
                        "revision":field(&s.edit,"revision")
                    });
                    s.edit = Value::Null;
                    self.profile("profile-save", body);
                } else if edit && ui.button("取消").clicked() {
                    s.edit = Value::Null;
                    s.key.clear();
                }
            });
        });
    }
    fn setup(&mut self, id: String, action: String) {
        self.settings.snippet = None;
        self.start("更新客户端凭据", move |app, _| {
            let r = app.hub_request(
                &format!("agents/{id}/setup"),
                Some(&json!({"action":action})),
            )?;
            ensure!(
                r["requires_rotation"] != true,
                "已签发过，未保存的 Token 需要轮换后重新复制"
            );
            if action == "revoke" {
                return Ok(Change::say("已撤销该客户端凭据"));
            }
            let snippet = r["snippet"].as_str().context("未返回配置")?.to_owned();
            Ok(Change {
                copy: snippet.clone(),
                snippet: Some((id, snippet)),
                ..Change::say("独立 Bearer 配置已复制，请保密")
            })
        });
    }
    fn mcp(&mut self, ui: &mut Ui, m: &mut Messages) {
        let lib = self.lib.clone();
        card(ui, |ui| {
            let url = format!("http://127.0.0.1:{}/mcp", self.app.port);
            section(ui, Glyph::Link, "本机 MCP", None, |ui| {
                if ui.button("复制地址").clicked() {
                    m.copy(ui, url.clone());
                }
            });
            ui.label(&url);
            ui.weak("每个客户端使用独立 Bearer Token。仅签发或轮换时返回配置，复制后请妥善保管。");
            if let Some((id, text)) = &self.settings.snippet {
                ui.horizontal(|ui| {
                    if ui.button(format!("再次复制 {} 配置", client(id))).clicked() {
                        m.copy(ui, text.clone());
                    }
                });
                if ui.button("清除本页副本").clicked() {
                    self.settings.snippet = None;
                }
            }
            if let Some((id, a)) = self.settings.confirm.clone() {
                ui.horizontal(|ui| {
                    ui.colored_label(
                        colors(ui).warn,
                        format!("{} 原 Token 将立即失效", client(&id)),
                    );
                    if ui
                        .button(if a == "rotate" {
                            "确认轮换并复制"
                        } else {
                            "确认撤销"
                        })
                        .clicked()
                    {
                        self.setup(id, a);
                        self.settings.confirm = None;
                    }
                    if ui.button("取消").clicked() {
                        self.settings.confirm = None;
                    }
                });
            }
            for agent in rows(&lib.agents["agents"]) {
                let id = field(agent, "id");
                if !trellis_local::supports_mcp(id) {
                    continue;
                }
                ui.horizontal(|ui| {
                    let r = ui.allocate_space(egui::vec2(30., 28.)).1;
                    logo(ui, r.center(), 21., id);
                    ui.label(field(agent, "name"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        for (action, name) in [
                            ("revoke", "撤销"),
                            ("rotate", "轮换"),
                            ("issue", "签发并复制"),
                        ] {
                            if ui.button(name).clicked() {
                                if action == "issue" {
                                    self.setup(id.into(), action.into())
                                } else {
                                    self.settings.confirm = Some((id.into(), action.into()))
                                }
                            }
                        }
                    });
                });
            }
            ui.horizontal_wrapped(|ui| {
                text_box(
                    ui,
                    &mut self.settings.new_client,
                    "其他 MCP 客户端名称",
                    220.,
                );
                if ui.button("注册客户端").clicked() {
                    let body = json!({"name":self.settings.new_client});
                    self.start("注册客户端", move |app, v| {
                        app.hub_request("agents/register", Some(&body))?;
                        Change::reload(app, v, "已注册")
                    });
                }
            });
        });
    }
}

fn migration_progress<'a>(
    ctl: &'a Control,
    label: &'static str,
) -> impl FnMut(usize, usize) -> Result<()> + 'a {
    move |done, total| {
        ctl.check()?;
        ctl.step(
            done * 98 / total.max(1),
            format!("{label} ({done}/{total})"),
        );
        Ok(())
    }
}
