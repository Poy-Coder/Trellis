use super::*;
#[derive(Default)]
pub(super) struct Clean {
    pub(super) root: Option<PathBuf>,
    pub(super) archive: bool,
    pub(super) diff: Option<(PathBuf, String)>,
}
fn size(bytes: u64) -> String {
    for (unit, scale) in [("GB", 1 << 30), ("MB", 1 << 20), ("KB", 1024)] {
        if bytes >= scale {
            return format!("{:.1} {unit}", bytes as f64 / scale as f64);
        }
    }
    format!("{bytes} B")
}
fn reasons(p: &Checklist) -> String {
    p.reasons
        .iter()
        .map(|s| match s.as_str() {
            "draft" => "过程稿",
            "version" => "同名版本",
            "duplicate" => "内容重复",
            "large" => "大文件",
            "untracked_script" => "未跟踪脚本",
            "sleeping" => "沉睡依赖",
            "duplicate_dependency" => "重复依赖",
            "old_cache" => "旧缓存",
            "merged" => "已合并工作树",
            "inactive" => "闲置工作树",
            "unused_90d" => "90 天未用",
            "broken" => "说明异常",
            "high_chars" => "高字符",
            "loaded_only" => "仅加载未调用",
            "missing_path" => "路径失效",
            "invalid" => "配置异常",
            "keep" => "保留",
            other => other,
        })
        .collect::<Vec<_>>()
        .join("、")
}
impl Inventory {
    pub(super) fn scan(app: &App, v: &Vault, selected: Option<PathBuf>) -> Result<Self> {
        let (summary, mut report, roots, root) = if app.demo {
            let (report, root) = trellis_local::demo::scan(&app.dir)?;
            (
                "仅扫描演示样本".into(),
                report,
                vec![root.clone()],
                Some(root),
            )
        } else {
            let (summary, report, roots) = app.inventory()?;
            (summary, report, roots, selected)
        };
        let mut candidates = match cleanup::scan_tools(&report) {
            Ok(c) => c,
            Err(e) => {
                report.warnings.push(e.to_string());
                vec![]
            }
        };
        if let Some(root) = root {
            let keep = v
                .snapshot(&v.device)?
                .artifacts
                .into_iter()
                .filter(|a| {
                    matches!(
                        a.status.as_str(),
                        "kept" | "verified" | "delivered" | "final" | "交付"
                    )
                })
                .map(|a| PathBuf::from(a.path))
                .collect();
            match cleanup::scan_project(&root, &keep, &Default::default()) {
                Ok(list) => candidates.extend(list),
                Err(e) => report.warnings.push(e.to_string()),
            }
            if root.join(".git").is_dir() {
                match cleanup::worktrees(&root) {
                    Ok(list) => candidates.extend(list),
                    Err(e) => report.warnings.push(e.to_string()),
                }
            }
        }
        let engine = Engine::new(v)?;
        let mut items = vec![];
        let mut seen = BTreeSet::new();
        candidates.retain(|c| !(c.protected() && c.issues() == ["keep"]));
        for result in engine.inspect(candidates)? {
            match result {
                Ok((c, p)) if seen.insert((p.target.clone(), p.name.clone())) => items.push((c, p)),
                Ok(_) => (),
                Err(e) => report.warnings.push(e.to_string()),
            }
        }
        items.sort_by_key(|(_, p)| {
            (
                p.protected,
                p.reasons.is_empty(),
                p.owner.is_none(),
                std::cmp::Reverse(p.bytes),
            )
        });
        Ok(Self {
            summary,
            report,
            roots,
            items,
        })
    }
}
fn difference(p: &Checklist, other: &Path) -> Result<String> {
    use crate::artifacts::compare::diff;
    use trellis_local::storage::read_limited;
    ensure!(
        p.kind == "file" && p.related.iter().any(|path| path == other),
        "没有可比对的文档"
    );
    let ext = p
        .target
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    let max = diff::limit(&ext).context("此格式仅支持指纹比对")?;
    let a = read_limited(&p.target, max)?;
    let b = read_limited(other, max)?;
    let r = diff::summary(&ext, &a, &b)?;
    Ok(match field(&r, "kind") {
        "same" => "两份文件内容相同".into(),
        "text" => {
            let mut result = format!(
                "共同 {} 行，当前独有 {} 行，对方独有 {} 行",
                r["shared"], r["left"], r["right"]
            );
            let a = String::from_utf8(a)?;
            let b = String::from_utf8(b)?;
            let (left, right) = (
                a.lines().collect::<BTreeSet<_>>(),
                b.lines().collect::<BTreeSet<_>>(),
            );
            for (sign, items) in [
                ("当前", left.difference(&right)),
                ("对方", right.difference(&left)),
            ] {
                for line in items.take(4) {
                    result.push_str(&format!(
                        "\n{sign}    {}",
                        line.chars().take(160).collect::<String>()
                    ));
                }
            }
            result
        }
        _ => rows(&r["areas"])
            .iter()
            .map(|x| {
                format!(
                    "{}    改动 {}    当前独有 {}    对方独有 {}",
                    field(x, "name"),
                    x["changed"],
                    x["left"],
                    x["right"]
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
    })
}
impl Work {
    fn clean_action(&mut self, c: &Candidate, p: &Checklist, dest: Option<Destination>) {
        let (c, p, root) = (c.clone(), p.clone(), self.clean.root.clone());
        self.start("复核目标与归属", move |app, v| {
            let engine = Engine::new(v)?;
            if let Some(dest) = dest {
                engine.apply_confirmed(&c, dest, &p)?;
                let mut change = Change::reload(
                    app,
                    v,
                    if p.kind == "mcp" {
                        "原配置已备份，服务已移除"
                    } else {
                        "已清理并记账"
                    },
                )?;
                change.inventory = Some(Inventory::scan(app, v, root)?);
                Ok(change)
            } else {
                ensure!(engine.plan(&c, "", None)? == p, "归属已变化，请刷新");
                let pending = engine.send_back(&c, &reasons(&p), None)?;
                let info = engine.copy_and_jump(field(&pending, "id"))?;
                Ok(Change {
                    copy: field(&info, "text").into(),
                    ..Change::say("清单已复制，支持 MCP 的原端也可在下次会话读取")
                })
            }
        })
    }
    fn restore(&mut self, id: String) {
        let root = self.clean.root.clone();
        self.start("还原原件", move |app, v| {
            Engine::new(v)?.restore(&id)?;
            let mut change = Change::reload(app, v, "已还原")?;
            change.inventory = Some(Inventory::scan(app, v, root)?);
            Ok(change)
        })
    }
    pub(super) fn cleanup(&mut self, ui: &mut Ui, m: &mut Messages) {
        let inv = self.inventory.clone();
        let lib = self.lib.clone();
        let bytes = inv
            .items
            .iter()
            .filter(|(_, p)| !p.protected && p.kind != "mcp" && !p.reasons.is_empty())
            .map(|(_, p)| p.bytes)
            .sum();
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(strong(ui, &size(bytes), 26.));
                ui.label("预计可回收");
                ui.weak("不含受保护项和配置备份，隔离后仍占用磁盘。");
            });
            if !self.app.demo {
                ui.horizontal_wrapped(|ui| {
                    let current = self
                        .clean
                        .root
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string();
                    egui::ComboBox::from_id_salt("root")
                        .width(200.)
                        .selected_text(if current.is_empty() {
                            "选择会话工作区"
                        } else {
                            &current
                        })
                        .show_ui(ui, |ui| {
                            for p in &inv.roots {
                                if ui
                                    .selectable_label(
                                        self.clean.root.as_ref() == Some(p),
                                        p.display().to_string(),
                                    )
                                    .clicked()
                                {
                                    self.clean.root = Some(p.clone());
                                    self.refresh(true);
                                }
                            }
                        });
                    if ui.button("选择文件夹扫描").clicked() {
                        if let Some(root) = pick(m) {
                            self.clean.root = Some(root);
                            self.refresh(true)
                        }
                    }
                    if self.clean.root.is_none() {
                        ui.weak("先刷新获取工作区，选择后扫描文档和开发残留。");
                    }
                });
                if let Some(p) = &self.clean.root {
                    ui.weak(p.display().to_string());
                }
            }
            if !inv.report.warnings.is_empty() {
                ui.collapsing(
                    format!("{} 处扫描异常", inv.report.warnings.len()),
                    |ui| {
                        for s in &inv.report.warnings {
                            ui.label(s);
                        }
                    },
                );
            }
        });
        if self.clean.archive {
            card(ui, |ui| {
                section(ui, Glyph::Tray, "本机隔离箱", None, |ui| {
                    if ui.button("打开目录").clicked() {
                        open_file(&self.vault.data.join("quarantine"), m)
                    }
                });
                let mut any = false;
                for e in lib
                    .entries
                    .iter()
                    .rev()
                    .filter(|e| !e.restored && !e.purged)
                {
                    any = true;
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .button(if e.kind == "mcp" {
                                "回滚配置"
                            } else {
                                "还原"
                            })
                            .clicked()
                        {
                            self.restore(e.id.clone());
                        }
                        ui.weak(stamp(&e.at));
                        ui.label(e.original.display().to_string());
                    });
                }
                if !any {
                    ui.weak("暂无可还原的文件或配置");
                }
            });
        }
        for (g, title, kinds) in [
            (Glyph::Files, "废稿与重复文档", &["file"][..]),
            (
                Glyph::Folder,
                "开发残留与客户端存储",
                &["dependency", "worktree", "cache"][..],
            ),
            (Glyph::Blocks, "Skill 清理", &["skill"][..]),
            (Glyph::Link, "MCP Server 清理", &["mcp"][..]),
        ] {
            let list = inv
                .items
                .iter()
                .filter(|(_, p)| kinds.contains(&p.kind.as_str()))
                .collect::<Vec<_>>();
            section(ui, g, title, Some(list.len()), |_| {});
            if list.is_empty() {
                ui.weak(if inv.summary.is_empty() {
                    "刷新扫描后显示本机结果"
                } else {
                    "当前范围没有候选项"
                });
            } else {
                card(ui, |ui| {
                    if kinds[0] == "mcp" {
                        ui.colored_label(
                            colors(ui).warn,
                            "移除前自动备份并校验原配置。只移除选中服务，可在隔离箱回滚。",
                        );
                    }
                    for (i, (c, p)) in list.into_iter().enumerate() {
                        if i > 0 {
                            ui.separator();
                        }
                        ui.push_id((&p.target, &p.name), |ui| {
                            let owner = p.owner.as_deref().map(client).unwrap_or("无主");
                            let reason = reasons(p);
                            let title = format!(
                                "{}     ·     {}     ·     {}     ·     {}",
                                p.name,
                                size(p.bytes),
                                owner,
                                if p.protected {
                                    "已保护"
                                } else if reason.is_empty() && p.kind == "dependency" {
                                    "依赖目录"
                                } else if reason.is_empty() {
                                    "未发现异常"
                                } else {
                                    &reason
                                }
                            );
                            let open = egui::CollapsingHeader::new(strong(ui, &title, 15.))
                                .id_salt("details")
                                .default_open(i == 0 && p.kind == "file")
                                .show(ui, |ui| {
                                    ui.label(p.target.display().to_string());
                                    ui.weak(format!(
                                        "修改于 {}    ·    Git {}    ·    {}",
                                        stamp(&p.modified),
                                        if p.git_tracked {
                                            "已跟踪"
                                        } else {
                                            "未跟踪"
                                        },
                                        p.unowned_reason.as_deref().unwrap_or("来源已匹配")
                                    ));
                                    if !p.sessions.is_empty() {
                                        ui.weak(format!("来源会话   {}", p.sessions.join("、")));
                                    }
                                    for other in &p.related {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(format!("关联版本   {}", other.display()));
                                            if p.kind == "file" && ui.button("比对差异").clicked()
                                            {
                                                match difference(p, other) {
                                                    Ok(text) => {
                                                        self.clean.diff =
                                                            Some((p.target.clone(), text))
                                                    }
                                                    Err(e) => m.error(e.to_string()),
                                                }
                                            }
                                        });
                                    }
                                    if let Some((target, body)) = &self.clean.diff {
                                        if target == &p.target {
                                            inset(ui, |ui| {
                                                ui.label(body);
                                            });
                                        }
                                    }
                                    if p.protected {
                                        ui.weak("受 Git、交付记录、多端归属或工作树状态保护。");
                                        return;
                                    }
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(if p.owner.is_some() {
                                            "我已确认"
                                        } else {
                                            "直接清理"
                                        });
                                        if !matches!(p.kind.as_str(), "mcp" | "worktree")
                                            && ui.button("移入回收站").clicked()
                                        {
                                            self.clean_action(c, p, Some(Destination::Recycle));
                                        }
                                        if ui
                                            .button(if p.kind == "mcp" {
                                                "备份并移除服务"
                                            } else {
                                                "移入隔离箱"
                                            })
                                            .clicked()
                                        {
                                            self.clean_action(c, p, Some(Destination::Quarantine));
                                        }
                                        if p.owner.is_some() {
                                            ui.separator();
                                            ui.weak("拿不准");
                                            if ui.button("派回原 Agent 核对清理").clicked() {
                                                self.clean_action(c, p, None);
                                            }
                                        }
                                    });
                                });
                            if open.body_returned.is_none() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(p.target.display().to_string())
                                            .color(colors(ui).muted),
                                    )
                                    .truncate(),
                                );
                            }
                        });
                    }
                });
            }
            if kinds[0] == "dependency" && !inv.report.caches.is_empty() {
                ui.collapsing("客户端缓存体积排行", |ui| {
                    for c in &inv.report.caches {
                        ui.label(format!(
                            "{}    {}    {} 天前    {}",
                            size(c.bytes),
                            client(&c.agent),
                            c.age_days,
                            c.path.display()
                        ));
                    }
                });
            }
        }
        section(ui, Glyph::Send, "清理告知追踪", None, |_| {});
        card(ui, |ui| {
            if lib.notices.is_empty() {
                ui.weak("清理后会在这里显示各端的确认状态");
            }
            for (d, n) in lib.notices.iter().rev().filter(|(_, n)| !n.restored) {
                ui.label(strong(
                    ui,
                    &format!("{}   ·   {}", self.label(d), n.target),
                    15.,
                ));
                for a in &n.agents {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(client(a));
                        if n.acknowledgements.contains_key(a) {
                            let r = ui.allocate_space(egui::vec2(17., 18.)).1;
                            icon(ui, r.center(), Glyph::Check, 17., colors(ui).success);
                            ui.colored_label(colors(ui).success, "已获知");
                        } else if trellis_local::supports_mcp(a) {
                            let r = ui.allocate_space(egui::vec2(17., 18.)).1;
                            icon(ui, r.center(), Glyph::Clock, 17., colors(ui).warn);
                            ui.colored_label(colors(ui).warn, "待下次会话送达");
                        } else {
                            ui.weak("需手动转达");
                        }
                        if ui.button("一键复制告知").clicked() {
                            m.copy(ui, cleanup::message(n));
                        }
                    });
                }
            }
        });
    }
}
