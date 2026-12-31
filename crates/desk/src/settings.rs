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
            if inv.summary.is_empty() {
                ui.weak("扫描 8 个深度适配客户端及声明式注册表，读取会话、原生记忆和工具配置。");
            } else if !self.app.demo {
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
                    if ui.button("打开 Vault").clicked() {
                        open_file(&self.vault.root, m);
                    }
                },
            );
            ui.label(self.vault.root.display().to_string());
            ui.weak("GitHub 请使用私有仓库。NAS 可填写已挂载的裸仓库路径，云服务器可填写私有 SSH 地址。");
            ui.horizontal_wrapped(|ui| {
                for (id, date) in &self.lib.seen {
                    ui.colored_label(colors(ui).success, format!("•  {}", self.label(id)));
                    ui.weak(stamp(date));
                }
            });
            if self.app.demo {
                ui.weak("演示 Vault 独立保存，不连接远程仓库。");
            } else {
                let g = self.settings.git.clone();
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
                            self.controlled("同步 Vault", |app, v, ctl| {
                                let git = Sync::new(v);
                                git.init()?;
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
                ui.weak("迁移包未加密。仅导入至全新目录，不覆盖现用 Vault。");
                text_box(
                    ui,
                    &mut self.settings.zip,
                    "ZIP 文件绝对路径",
                    ui.available_width(),
                );
                text_box(
                    ui,
                    &mut self.settings.dest,
                    "导入目标目录（尚不存在）",
                    ui.available_width(),
                );
                ui.horizontal_wrapped(|ui| {
                    let file = PathBuf::from(&self.settings.zip);
                    let dest = PathBuf::from(&self.settings.dest);
                    if ui.button("导出 ZIP").clicked() {
                        let file = file.clone();
                        self.start("导出迁移包", move |_, v| {
                            v.export_zip(&file)?;
                            Ok(Change::say("已导出迁移包"))
                        });
                    }
                    if !self.app.demo && ui.button("导入新目录").clicked() {
                        self.start("导入迁移包", move |_, v| {
                            ensure!(
                                file.is_absolute()
                                    && dest.is_absolute()
                                    && !dest.starts_with(&v.root),
                                "请指定 Vault 外的绝对路径"
                            );
                            Vault::import_zip(&file, &dest)?;
                            Ok(Change::say("已解包到新目录，当前 Vault 保持不变"))
                        });
                    }
                });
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
            ui.weak("仅在生成深度总结或提炼经验时按需调用自选模型，发送前可核对目标和完整摘录。");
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
