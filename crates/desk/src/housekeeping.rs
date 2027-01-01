use super::*;
#[path = "asset_inventory.rs"]
mod asset_inventory;
#[derive(Default)]
pub(super) struct Clean {
    pub(super) root: Option<PathBuf>,
    pub(super) view: usize,
    pub(super) rules_preview: Option<cleanup::RulePlan>,
    assets: asset_inventory::Filters,
    filter: Option<usize>,
    selected: BTreeSet<usize>,
    replacements: BTreeMap<PathBuf, PathBuf>,
    by_time: bool,
    expiry: Option<Vec<cleanup::Entry>>,
    pub(super) detail: Option<usize>,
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
fn skill_scope(lib: &Library, name: &str) -> String {
    let mut peers = BTreeSet::new();
    let mut shared = false;
    for (id, b) in &lib.devices {
        for t in b
            .capabilities
            .iter()
            .filter(|t| t.kind == "skill" && t.name == name)
        {
            shared |= t.shared_skill();
            peers.insert(format!(
                "{} / {}",
                lib.labels.get(id).unwrap_or(id),
                if t.shared_skill() {
                    "共享目录"
                } else {
                    client(&t.agent)
                }
            ));
        }
    }
    let impact = if shared {
        "共享目录变更可能影响所有引用它的客户端"
    } else {
        "操作仅针对所选安装目录"
    };
    format!(
        "{impact} · 同名来源：{}",
        peers.into_iter().collect::<Vec<_>>().join("、")
    )
}
fn reasons(p: &Checklist) -> String {
    describe_for(&p.kind, &p.reasons)
}
pub(super) fn describe_for(kind: &str, issues: &[String]) -> String {
    issues
        .iter()
        .map(|s| match s.as_str() {
            "draft" => "过程稿",
            "version" => "同名版本",
            "duplicate" if kind == "skill" => "说明文件相同",
            "identical_skill" => "完整目录重复",
            "duplicate" => "内容重复",
            "large" => "大文件",
            "untracked_script" => "未跟踪脚本",
            "sleeping" => "沉睡依赖",
            "duplicate_dependency" => "重复依赖",
            "old_cache" => "旧缓存",
            "merged" => "已合并工作树",
            "inactive" => "闲置工作树",
            "unused_90d" => "最近一次实际调用超过 90 天",
            "old_file" => "文件超过 90 天未修改",
            "array_readonly" => "数组配置 · 仅供查看",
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
    pub(super) fn scan(
        app: &App,
        v: &Vault,
        selected: Option<PathBuf>,
        ctl: &Control,
    ) -> Result<Self> {
        let (summary, mut report, roots, root) = if app.demo {
            let (report, root) = trellis_local::demo::scan(&app.dir)?;
            (
                "仅扫描演示样本".into(),
                report,
                vec![root.clone()],
                Some(root),
            )
        } else {
            let (summary, report, roots) = app.inventory(v, ctl)?;
            (summary, report, roots, selected)
        };
        ctl.check()?;
        ctl.step(91, "B · 核对 Skill、MCP 与缓存候选");
        let mut candidates = vec![];
        let mut tools = Report::default();
        tools.batch.capabilities = report
            .batch
            .capabilities
            .iter()
            .filter(|c| c.kind == "skill" && c.cleanup_issue())
            .cloned()
            .collect();
        tools.configs = report
            .configs
            .iter()
            .filter(|c| !c.issues.is_empty())
            .cloned()
            .collect();
        tools.caches = report
            .caches
            .iter()
            .filter(|c| c.eligible())
            .cloned()
            .collect();
        let start = Instant::now();
        let tools = Arc::new(tools);
        let n = tools.batch.capabilities.len() + tools.configs.len() + tools.caches.len();
        for i in 0..n {
            ctl.check()?;
            if start.elapsed() > Duration::from_secs(6) {
                report
                    .warnings
                    .push("工具候选检查超时，已跳过剩余目录".into());
                break;
            }
            ctl.step(
                91 + i * 3 / n,
                format!("B · 核对 Skill、MCP 与缓存候选 ({}/{n})", i + 1),
            );
            let name = if let Some(cap) = tools.batch.capabilities.get(i) {
                cap.name.clone()
            } else if let Some(cfg) = tools.configs.get(i - tools.batch.capabilities.len()) {
                cfg.name.clone()
            } else {
                tools.caches[i - tools.batch.capabilities.len() - tools.configs.len()]
                    .path
                    .display()
                    .to_string()
            };
            let t = tools.clone();
            match ctl.read(1200, move || cleanup::scan_tool(&t, i)) {
                Ok(Some(c)) => candidates.push(c),
                Ok(None) => (),
                Err(e) => report.warnings.push(format!("工具候选 {name} · {e}")),
            }
        }
        if let Some(root) = root {
            ctl.step(94, "B · 工作区废稿与开发残留");
            let starred = Engine::new(v)?
                .pins()?
                .into_iter()
                .map(|p| p.path)
                .collect();
            let keep = v
                .activity(&v.device)?
                .artifacts
                .into_iter()
                .filter(|a| {
                    matches!(
                        a.status.as_str(),
                        "kept" | "keep" | "verified" | "delivered" | "final" | "交付"
                    )
                })
                .map(|a| PathBuf::from(a.path))
                .collect();
            let path = root.clone();
            match ctl.read(6000, move || cleanup::scan_project(&path, &starred, &keep)) {
                Ok(list) => candidates.extend(list),
                Err(e) => report.warnings.push(format!("工作区 · {e}")),
            }
            match ctl.read(1800, move || {
                if root.join(".git").is_dir() {
                    cleanup::worktrees(&root)
                } else {
                    Ok(vec![])
                }
            }) {
                Ok(list) => candidates.extend(list),
                Err(e) => report.warnings.push(format!("工作树 · {e}")),
            }
        }
        ctl.step(96, "B · 校验候选归属与保护状态");
        let mut items = vec![];
        let mut seen = BTreeSet::new();
        candidates
            .retain(|c| !c.protected() && (!c.issues().is_empty() || c.kind() == "dependency"));
        let vault = v.clone();
        let results = ctl
            .read(4500, move || Engine::new(&vault)?.inspect(candidates))
            .unwrap_or_else(|e| {
                report.warnings.push(format!("候选归属 · {e}"));
                vec![]
            });
        for result in results {
            match result {
                Ok((c, p)) if !p.protected && seen.insert((p.target.clone(), p.name.clone())) => {
                    items.push((c, p))
                }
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
pub(super) fn difference(p: &Checklist, other: &Path) -> Result<String> {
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

const NAMES: [&str; 4] = ["废稿与重复", "开发残留与缓存", "Skill 清理", "MCP 清理"];
fn category(p: &Checklist) -> usize {
    match p.kind.as_str() {
        "file" => 0,
        "skill" => 2,
        "mcp" => 3,
        _ => 1,
    }
}
#[derive(Default)]
struct Totals {
    bytes: [u64; 4],
    count: usize,
    owned: usize,
}
impl Totals {
    fn sum<'a>(plans: impl Iterator<Item = &'a Checklist>) -> Self {
        let mut t = Self::default();
        for p in plans.filter(|p| !p.protected) {
            t.bytes[category(p)] += p.bytes;
            t.owned += usize::from(p.owner.is_some());
            t.count += 1;
        }
        t
    }
    fn total(&self) -> u64 {
        self.bytes.iter().sum()
    }
}
impl Clean {
    // Selecting a reference never selects a target for cleanup. Only a
    // retained file from this scan can be offered to the original client.
    fn reviewed(&self, candidate: &Candidate, item: &Checklist) -> Checklist {
        let mut result = item.clone();
        result.replacement = self
            .replacements
            .get(candidate.target())
            .filter(|path| {
                candidate.kind() == "file" && candidate.retained().iter().any(|k| &k.path == *path)
            })
            .and_then(|path| path.to_str().map(str::to_owned));
        result
    }

    pub(super) fn reset(&mut self) {
        self.selected.clear();
        self.replacements.clear();
        self.diff = None;
        self.detail = None;
        self.expiry = None;
    }
}
fn short_path(ui: &Ui, path: &str, width: f32) -> String {
    let fit = |s: &str| {
        ui.painter()
            .layout_no_wrap(s.into(), regular(12.), colors(ui).muted)
            .size()
            .x
            <= width
    };
    if fit(path) {
        return path.into();
    }
    let start = path.chars().take(7).collect::<String>();
    let mut tail = String::new();
    for ch in path.chars().rev().take(140) {
        let s = format!("{ch}{tail}");
        if !fit(&format!("{start}…{s}")) {
            break;
        }
        tail = s;
    }
    format!("{start}…{tail}")
}
impl Work {
    fn batch(&mut self, dest: Option<Destination>) {
        let list = self
            .clean
            .selected
            .iter()
            .filter_map(|i| self.inventory.items.get(*i))
            .filter(|(_, p)| dest.is_some() || p.owner.is_some())
            .map(|(c, p)| (c.clone(), self.clean.reviewed(c, p)))
            .collect::<Vec<_>>();
        let root = self.clean.root.clone();
        self.controlled("复核目标与归属", move |app, v, ctl| {
            let engine = Engine::new(v)?;
            let mut selection = cleanup::Selection::default();
            let mut copies = vec![];
            let mut failed = vec![];
            let mut done = 0;
            for (i, (c, p)) in list.iter().enumerate() {
                ctl.step(
                    i * 100 / list.len(),
                    format!("正在复核目标与归属 ({}/{})", i + 1, list.len()),
                );
                if ctl.check().is_err() {
                    break;
                }
                let result = (|| -> Result<()> {
                    if let Some(dest) = dest {
                        selection.apply(&engine, c, dest, p)?;
                    } else {
                        ensure!(
                            engine.plan(c, "", p.replacement.clone())? == *p,
                            "目标已变化，请刷新"
                        );
                        let pending = engine.send_back(c, &reasons(p), p.replacement.clone())?;
                        let info = engine.copy_and_jump(field(&pending, "id"))?;
                        copies.push(field(&info, "text").to_owned());
                    }
                    Ok(())
                })();
                match result {
                    Ok(()) => done += 1,
                    Err(e) => failed.push(format!("{} · {e}", p.name)),
                }
            }
            let msg = format!(
                "已处理 {done} 项，未完成 {} 项{}",
                list.len() - done,
                if copies.is_empty() {
                    ""
                } else {
                    " · 已复制核对清单"
                }
            );
            let mut change = Change::reload(app, v, msg)?;
            change.copy = copies.join("\n\n");
            let mut inv = if ctl.check().is_ok() {
                Inventory::scan(app, v, root, ctl).unwrap_or_else(|e| {
                    failed.push(format!("请重新扫描 · {e}"));
                    Inventory::default()
                })
            } else {
                Inventory::default()
            };
            inv.report.warnings.extend(failed);
            change.inventory = Some(inv);
            Ok(change)
        });
    }
    fn restore(&mut self, id: String) {
        let root = self.clean.root.clone();
        self.controlled("还原原件", move |app, v, ctl| {
            Engine::new(v)?.restore(&id)?;
            let mut change = Change::reload(app, v, "已还原原件")
                .context("原件已经还原，界面刷新失败，请重新读取资料库")?;
            change.inventory = Some(Inventory::scan(app, v, root, ctl).unwrap_or_else(|e| {
                change.message = "原件已经还原，请稍后重新扫描".into();
                let mut inv = Inventory::default();
                inv.report
                    .warnings
                    .push(format!("还原后未能刷新清理列表 · {e}"));
                inv
            }));
            Ok(change)
        })
    }

    fn expiry_review(&mut self, ui: &mut Ui, active: &[&cleanup::Entry]) {
        let eligible: Vec<_> = active
            .iter()
            .copied()
            .filter(|e| e.eligible_for_expiry())
            .collect();
        ui.weak("隔离超过 30 天的普通项目可移入系统回收站。保留 Git 工作树和 MCP 配置备份。");
        if let Some(list) = &self.clean.expiry {
            ui.separator();
            ui.strong(format!("即将移出隔离箱的 {} 项", list.len()));
            ui.weak("移出后无法在 Trellis 内还原。请核对以下原路径和隔离时间。");
            egui::ScrollArea::vertical()
                .id_salt("expiry-list")
                .max_height(180.)
                .show(ui, |ui| {
                    for e in list {
                        ui.label(format!("{}  ·  {}", stamp(&e.at), e.original.display()));
                    }
                });
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(self.job.is_none(), egui::Button::new("确认移至系统回收站"))
                    .clicked()
                {
                    let reviewed = self.clean.expiry.take().unwrap();
                    self.start("核对隔离原件", move |app, v| {
                        let n = Engine::new(v)?.expire_selected(&reviewed)?;
                        Change::reload(app, v, format!("已将 {n} 项移至系统回收站"))
                            .context("隔离项已移到系统回收站，请重新读取资料库")
                    });
                }
                if ui.button("取消").clicked() {
                    self.clean.expiry = None;
                }
            });
        } else if !eligible.is_empty()
            && ui
                .add_enabled(
                    self.job.is_none(),
                    egui::Button::new(format!("复核超期项目 ({})", eligible.len())),
                )
                .clicked()
        {
            self.clean.expiry = Some(eligible.into_iter().cloned().collect());
        }
    }
    pub(super) fn cleanup(&mut self, ui: &mut Ui, m: &mut Messages) {
        let inv = self.inventory.clone();
        let lib = self.lib.clone();
        let c = colors(ui);
        let active = lib
            .entries
            .iter()
            .rev()
            .filter(|e| !e.restored && !e.purged)
            .collect::<Vec<_>>();
        let pending = lib
            .notices
            .iter()
            .filter(|(_, n)| !n.restored)
            .map(|(_, n)| {
                n.agents
                    .iter()
                    .filter(|a| !n.acknowledgements.contains_key(*a))
                    .count()
            })
            .sum::<usize>();
        ui.horizontal(|ui| {
            ui.label(strong(ui, "大扫除", 23.));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(self.job.is_none(), |ui| {
                    if primary(ui, "重新扫描", None) {
                        self.refresh(true)
                    }
                });
                let tracking = if lib.assigned.is_empty() {
                    format!("告知追踪 ({pending} 待送达)")
                } else {
                    format!(
                        "告知追踪 ({} 待核对 · {pending} 待送达)",
                        lib.assigned.len()
                    )
                };
                if ui.button(tracking).clicked() {
                    self.clean.view = 2;
                }
                if ui
                    .button(format!("本机隔离箱 ({})", active.len()))
                    .clicked()
                {
                    self.clean.view = 1;
                }
                if ui
                    .button("工具与占用")
                    .on_hover_text("查看客户端缓存体积，跨设备对照 Skill 与 MCP")
                    .clicked()
                {
                    self.clean.view = 3;
                }
            });
        });
        if self.clean.view > 0 || self.clean.detail.is_some() {
            if ui.button("返回清理列表").clicked() {
                self.clean.view = 0;
                self.clean.expiry = None;
                self.clean.detail = None;
                self.clean.diff = None;
            }
            egui::ScrollArea::vertical()
                .id_salt(("cleanup-view", self.clean.view, self.clean.detail))
                .show(ui, |ui| {
                    if self.clean.view == 1 {
                        card(ui, |ui| {
                            section(
                                ui,
                                Glyph::Tray,
                                "本机隔离箱",
                                Some(active.len()),
                                |ui| {
                                    if ui.button("打开目录").clicked() {
                                        open_file(&self.vault.state().join("quarantine"), m)
                                    }
                                },
                            );
                            if active.is_empty() {
                                ui.weak("暂无可还原的文件或配置");
                            } else {
                                self.expiry_review(ui, &active);
                                ui.separator();
                            }
                            for e in active {
                                ui.horizontal_wrapped(|ui| {
                                    if ui
                                        .add_enabled(
                                            self.job.is_none() && self.clean.expiry.is_none(),
                                            egui::Button::new(if e.kind == "mcp" {
                                                "回滚原配置"
                                            } else {
                                                "还原"
                                            }),
                                        )
                                        .clicked()
                                    {
                                        self.restore(e.id.clone())
                                    }
                                    ui.weak(stamp(&e.at));
                                    ui.label(e.original.display().to_string());
                                });
                            }
                        });
                    } else if self.clean.view == 2 {
                        self.track_notices(ui, m);
                    } else if self.clean.view == 3 {
                        self.asset_inventory(ui);
                    } else if let Some((candidate, p)) =
                        self.clean.detail.and_then(|i| inv.items.get(i))
                    {
                        card(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.heading(&p.name);
                                if ui
                                    .add_enabled(self.job.is_none(), egui::Button::new("加星保留"))
                                    .on_hover_text("本机以后跳过此目标。可随时在清理列表解除保留。")
                                    .clicked()
                                {
                                    let target = candidate.clone();
                                    self.start("加星保留", move |_, v| {
                                        Ok(Change {
                                            pins: Some(Engine::new(v)?.pin(&target)?),
                                            ..Change::say("已加入本机保留清单")
                                        })
                                    });
                                }
                            });
                            ui.label(p.target.display().to_string());
                            ui.weak(format!(
                                "{} · {} · {} · {}",
                                stamp(&p.modified),
                                size(p.bytes),
                                reasons(p),
                                p.owner
                                    .as_deref()
                                    .map(client)
                                    .or(p.unowned_reason.as_deref())
                                    .unwrap_or("无主")
                            ));
                            if p.kind == "skill" {
                                let scope = skill_scope(&self.lib,&p.name);
                                ui.colored_label(colors(ui).warn,scope);
                            }
                            if !p.sessions.is_empty() {
                                ui.label(format!("关联会话   {}", p.sessions.join("、")));
                            }
                            if p.related.is_empty() {
                                ui.weak("没有可比对的关联版本");
                            }
                            let readable = |p: &Path| {
                                p.extension().and_then(|ext| ext.to_str()).is_some_and(|s| {
                                    matches!(
                                        s.to_ascii_lowercase().as_str(),
                                        "md" | "txt" | "tmp" | "csv" | "bak"
                                    )
                                })
                            };
                            let reviewable = p.kind == "file" && readable(&p.target);
                            if reviewable {
                                ui.horizontal_wrapped(|ui| {
                                    self.model_picker(ui);
                                    if ui
                                        .add_enabled(
                                            self.job.is_none(),
                                            egui::Button::new("预览稿件判断"),
                                        )
                                        .on_hover_text("仅提取当前文件的脱敏文本，确认后给出建议")
                                        .clicked()
                                    {
                                        let file = candidate.clone();
                                        self.prepare_with(move || {
                                            Ok(Input::Documents {
                                                files: file.documents(None)?,
                                            })
                                        });
                                    }
                                });
                            }
                            for other in &p.related {
                                if let Some(kept) =
                                    candidate.retained().iter().find(|k| &k.path == other)
                                {
                                    ui.colored_label(
                                        c.success,
                                        format!("本次保留 · {}   {}", kept.reason, other.display()),
                                    );
                                    if p.kind=="file" {
                                        let chosen = self.clean.replacements.get(&p.target)==Some(other);
                                        let label=if chosen { "已指定为替代稿 · 取消" } else {"在告知中指定为替代稿"};
                                        if ui.add_enabled(self.job.is_none(), egui::Button::new(label).selected(chosen))
                                            .on_hover_text("仅在清理或派回此文件时附上该路径，不会自动勾选或移动文件")
                                            .clicked() {
                                            if chosen {
                                                self.clean.replacements.remove(&p.target);
                                            } else {
                                                self.clean.replacements.insert(p.target.clone(),other.clone());
                                            }
                                        }
                                    }
                                } else {
                                    ui.label(format!("关联版本   {}", other.display()));
                                }
                                ui.horizontal_wrapped(|ui| {
                                    if p.kind == "file" && ui.button("比对差异").clicked() {
                                        match difference(p, other) {
                                            Ok(body) => {
                                                self.clean.diff = Some((other.clone(), body))
                                            }
                                            Err(e) => m.error(e.to_string()),
                                        }
                                    }
                                    if reviewable
                                        && readable(other)
                                        && ui
                                            .add_enabled(
                                                self.job.is_none(),
                                                egui::Button::new("预览两稿判断"),
                                            )
                                            .on_hover_text(
                                                "仅比较当前稿件和本行关联版本，确认后发送脱敏摘录",
                                            )
                                            .clicked()
                                    {
                                        let file = candidate.clone();
                                        let related = other.clone();
                                        self.prepare_with(move || {
                                            Ok(Input::Documents {
                                                files: file.documents(Some(&related))?,
                                            })
                                        });
                                    }
                                });
                                if let Some((_, body)) =
                                    self.clean.diff.as_ref().filter(|(path, _)| path == other)
                                {
                                    ui.label(body);
                                }
                            }
                        });
                    }
                });
            return;
        }
        let before_filter = self.clean.filter;
        let totals = Totals::sum(inv.items.iter().map(|(_, p)| p));
        let shades = [c.primary, rgb(0x22ae9d), rgb(0xeca52d), rgb(0xe85571)];
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(strong(ui, &format!("{} 可清理", size(totals.total())), 23.));
                ui.weak(format!("共 {} 项", totals.count));
                if !lib.pins.is_empty() {
                    ui.menu_button(format!("已保留 ({})", lib.pins.len()), |ui| {
                        ui.set_max_width(540.);
                        egui::ScrollArea::vertical()
                            .max_height(255.)
                            .show(ui, |ui| {
                                for item in &lib.pins {
                                    ui.horizontal_wrapped(|ui| {
                                        if ui
                                            .add_enabled(
                                                self.job.is_none(),
                                                egui::Button::new("解除保留"),
                                            )
                                            .clicked()
                                        {
                                            let pin = item.clone();
                                            self.start("解除保留", move |_, v| {
                                                Ok(Change {
                                                    pins: Some(Engine::new(v)?.unpin(&pin)?),
                                                    ..Change::say("已解除保留，下次扫描重新评估")
                                                })
                                            });
                                            ui.close();
                                        }
                                        if let Some(name) = &item.service {
                                            ui.strong(name);
                                        }
                                        ui.label(item.path.display().to_string());
                                    });
                                }
                            });
                    });
                }
                if !inv.report.warnings.is_empty() {
                    ui.menu_button(format!("{} 条告警", inv.report.warnings.len()), |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(205.)
                            .show(ui, |ui| {
                                for s in &inv.report.warnings {
                                    ui.label(s);
                                }
                            });
                    });
                }
                if !self.app.demo {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_enabled_ui(self.job.is_none(), |ui| {
                            if ui.button("选择文件夹").clicked() {
                                if let Some(root) = pick(m) {
                                    self.clean.root = Some(root);
                                    self.refresh(true);
                                }
                            }
                            ui.menu_button("会话工作区", |ui| {
                                if ui.button("仅本机工具与缓存").clicked() {
                                    self.clean.root = None;
                                    self.refresh(true);
                                    ui.close();
                                }
                                egui::ScrollArea::vertical()
                                    .max_height(220.)
                                    .show(ui, |ui| {
                                        for root in &inv.roots {
                                            if ui.button(root.display().to_string()).clicked() {
                                                self.clean.root = Some(root.clone());
                                                self.refresh(true);
                                                ui.close();
                                            }
                                        }
                                    });
                            })
                            .response
                            .on_hover_text(
                                self.clean.root.as_ref().map_or(
                                    "选择工作区扫描文档与开发残留".into(),
                                    |p| p.display().to_string(),
                                ),
                            );
                        });
                    });
                }
            });
            let bar = ui.allocate_space(vec2(ui.available_width(), 12.)).1;
            ui.painter().rect_filled(bar, 5, c.inset);
            let mut x = bar.left();
            let nonempty = totals.bytes.iter().filter(|n| **n > 0).count() as f32;
            // Keep even tiny configuration slices usable as click targets.
            let scale = (bar.width() - nonempty * 12.).max(0.);
            for (i, bytes) in totals.bytes.iter().enumerate() {
                if *bytes == 0 {
                    continue;
                }
                let width = 12. + scale * *bytes as f32 / totals.total() as f32;
                let r = Rect::from_min_size(pos2(x, bar.top()), vec2((width - 2.).max(1.), 12.));
                ui.painter().rect_filled(r, 3, shades[i]);
                if hit(ui, r, ("category", i), NAMES[i])
                    .on_hover_text(format!("{} · {}", NAMES[i], size(*bytes)))
                    .clicked()
                {
                    self.clean.filter = Some(i)
                }
                x += width;
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                ui.selectable_value(&mut self.clean.filter, None, "全部");
                for i in 0..4 {
                    ui.colored_label(shades[i], "●");
                    ui.selectable_value(
                        &mut self.clean.filter,
                        Some(i),
                        format!("{} ({})", NAMES[i], size(totals.bytes[i])),
                    );
                }
            });
        });
        if before_filter != self.clean.filter {
            self.clean.selected.clear();
        }
        let mut list = inv
            .items
            .iter()
            .enumerate()
            .filter(|(_, (_, p))| self.clean.filter.is_none_or(|i| i == category(p)))
            .collect::<Vec<_>>();
        list.sort_by(|(_, (_, a)), (_, (_, b))| {
            if self.clean.by_time {
                b.modified.cmp(&a.modified)
            } else {
                b.bytes.cmp(&a.bytes)
            }
        });
        let narrow = ui.available_width() < 1020.;
        let mut area = ui.available_rect_before_wrap().shrink(1.);
        let footer = Rect::from_min_max(
            pos2(area.left(), area.bottom() - if narrow { 80. } else { 54. }),
            area.max,
        );
        area.max.y = footer.top() - 7.;
        ui.painter().rect(
            area,
            8,
            c.surface,
            Stroke::new(1., c.border),
            StrokeKind::Inside,
        );
        let mut foot = pane(ui, footer, "footer");
        let mut table = pane(ui, area.shrink2(vec2(10., 2.)), "items");
        let ui = &mut table;
        let w = ui.available_width();
        let agent = w * 0.43;
        let tags = agent + if narrow { 110. } else { 145. };
        let amount = w - 80.;
        let mut all = !list.is_empty() && list.iter().all(|(i, _)| self.clean.selected.contains(i));
        ui.horizontal(|ui| {
            if ui
                .checkbox(&mut all, "")
                .on_hover_text("全选或取消当前分类")
                .changed()
            {
                for (i, _) in &list {
                    if all {
                        self.clean.selected.insert(*i);
                    } else {
                        self.clean.selected.remove(i);
                    }
                }
            }
            ui.weak("文件 / 资产路径");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.weak("操作");
                ui.add_space(16.);
                ui.selectable_value(&mut self.clean.by_time, false, "体积");
                ui.selectable_value(&mut self.clean.by_time, true, "时间");
            });
        });
        let y = ui.min_rect().bottom() - 15.;
        at(
            ui,
            pos2(ui.max_rect().left() + agent, y),
            "归属 Agent",
            regular(13.),
            c.muted,
        );
        at(
            ui,
            pos2(ui.max_rect().left() + tags, y),
            "属性标签",
            regular(13.),
            c.muted,
        );
        ui.spacing_mut().item_spacing.y = 0.;
        if list.is_empty() {
            empty(
                ui,
                Glyph::Tray,
                if inv.summary.is_empty() {
                    "点击重新扫描获取本机候选"
                } else {
                    "当前范围没有可清理项"
                },
            );
        }
        let area = egui::ScrollArea::vertical().auto_shrink([false, false]);
        #[cfg(windows)]
        let area = if self.shots.as_ref().is_some_and(|(_, i, _)| *i == 10) {
            area.vertical_scroll_offset((53. * list.len() as f32 - ui.available_height()).max(0.))
        } else {
            area
        };
        area.show_rows(ui, 53., list.len(), |ui, rows| {
            for j in rows {
                let (i, (_, p)) = list[j];
                let r = ui.allocate_space(vec2(ui.available_width(), 53.)).1;
                let a = r.left_center();
                rule(ui, r.left_top(), r.right_top());
                let mut selected = self.clean.selected.contains(&i);
                let mut check = pane(
                    ui,
                    Rect::from_min_size(r.min + vec2(0., 11.), vec2(30., 32.)),
                    ("check", i),
                );
                if check.checkbox(&mut selected, "").changed() {
                    if selected {
                        self.clean.selected.insert(i);
                    } else {
                        self.clean.selected.remove(&i);
                    }
                }
                let width = agent - 48.;
                line(ui, a + vec2(33., -10.), width, &p.name, weight(14.), c.ink);
                let path = p.target.display().to_string();
                line(
                    ui,
                    a + vec2(33., 11.),
                    width,
                    &short_path(ui, &path, width),
                    regular(12.),
                    c.muted,
                );
                ui.interact(
                    Rect::from_min_size(r.min + vec2(32., 0.), vec2(width, 52.)),
                    ui.scope_id().with(("path", i)),
                    egui::Sense::hover(),
                )
                .on_hover_text(format!("{}\n修改于 {}", path, stamp(&p.modified)));
                let reason = match p.kind.as_str() {
                    "file" => format!("Git 未跟踪 · {}", reasons(p)),
                    "dependency" if p.reasons.is_empty() => "依赖目录".into(),
                    "skill" => format!("Skill · {}", reasons(p)),
                    "mcp" => format!("MCP · {}", reasons(p)),
                    _ => reasons(p),
                };
                for (x, width, text, fg, bg) in [
                    (
                        agent,
                        tags - agent - 10.,
                        p.owner
                            .as_deref()
                            .map(client)
                            .unwrap_or(if p.kind == "skill" {
                                "共享"
                            } else {
                                "无主"
                            }),
                        if p.owner.is_some() { c.accent } else { c.muted },
                        if p.owner.is_some() { c.tint } else { c.inset },
                    ),
                    (
                        tags,
                        amount - tags - 85.,
                        reason.as_str(),
                        [c.danger, c.success, c.warn, c.danger][category(p)],
                        [c.danger_bg, c.success_bg, c.warn_bg, c.danger_bg][category(p)],
                    ),
                ] {
                    let width = width.min(
                        ui.painter()
                            .layout_no_wrap(text.into(), regular(12.), fg)
                            .size()
                            .x
                            + 16.,
                    );
                    let badge = Rect::from_min_size(a + vec2(x, -11.), vec2(width, 22.));
                    ui.painter().rect_filled(badge, 8, bg);
                    line(
                        ui,
                        badge.left_center() + vec2(7., 0.),
                        width - 12.,
                        text,
                        regular(12.),
                        fg,
                    );
                    if x == tags {
                        ui.interact(
                            badge,
                            ui.scope_id().with(("reason", i)),
                            egui::Sense::hover(),
                        )
                        .on_hover_text(text);
                    }
                }
                right(
                    ui,
                    a + vec2(amount, 0.),
                    &size(p.bytes),
                    regular(13.),
                    c.ink,
                );
                let button =
                    Rect::from_center_size(r.right_center() - vec2(28., 0.), vec2(49., 30.));
                at(
                    ui,
                    button.left_center() + vec2(10., 0.),
                    "比对",
                    regular(13.),
                    c.accent,
                );
                if hit(ui, button, ("compare", i), "比对")
                    .on_hover_text("查看属性、来源与关联版本差异")
                    .clicked()
                {
                    self.clean.detail = Some(i);
                }
            }
        });
        self.footer(&mut foot, narrow);
    }
    fn footer(&mut self, ui: &mut Ui, narrow: bool) {
        let inv = self.inventory.clone();
        let plans = || self.clean.selected.iter().map(|i| &inv.items[*i].1);
        let t = Totals::sum(plans());
        let recycle = plans().all(|p| !matches!(p.kind.as_str(), "mcp" | "worktree"));
        let enabled = self.job.is_none() && t.count > 0;
        let c = colors(ui);
        let status = format!(
            "已选 {} 项 · 合计 {}（{} 项有主、{} 项无主）",
            t.count,
            size(t.total()),
            t.owned,
            t.count - t.owned
        );
        let replacements = plans()
            .filter(|p| self.clean.replacements.contains_key(&p.target))
            .count();
        let status = if replacements > 0 {
            format!("{status} · {replacements} 项将告知替代稿")
        } else {
            status
        };
        let mut commands = |ui: &mut Ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(
                        enabled && t.owned > 0,
                        egui::Button::new(
                            RichText::new("拿不准：派回原 Agent 核对").color(c.accent),
                        ),
                    )
                    .on_hover_text("只派回选中的有主项，无主项保持原状")
                    .on_disabled_hover_text("请至少选择一项有主候选")
                    .clicked()
                {
                    self.batch(None);
                }
                ui.separator();
                if ui
                    .add_enabled(
                        enabled,
                        egui::Button::new(RichText::new("移入隔离箱（可还原）").color(c.accent))
                            .fill(c.tint),
                    )
                    .on_hover_text("隔离仍占用磁盘，MCP 先备份再移除选中服务")
                    .clicked()
                {
                    self.batch(Some(Destination::Quarantine));
                }
                if ui
                    .add_enabled(
                        enabled && recycle,
                        egui::Button::new(RichText::new("移入回收站").color(c.danger))
                            .fill(c.danger_bg),
                    )
                    .on_disabled_hover_text("请选择文件、缓存或 Skill，MCP 和工作树仅支持隔离")
                    .clicked()
                {
                    self.batch(Some(Destination::Recycle));
                }
            });
        };
        if narrow {
            ui.label(status);
            ui.horizontal(commands);
        } else {
            ui.horizontal_centered(|ui| {
                ui.label(status);
                commands(ui);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacement_is_an_explicit_choice_from_retained_documents() -> Result<()> {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let v = Vault::open(&root.join("data"))?;
        let project = root.join("docs");
        std::fs::create_dir(&project)?;
        let original = project.join("notes-v1.md");
        let kept = project.join("notes-v2.md");
        std::fs::write(&original, "first")?;
        std::fs::write(&kept, "final")?;
        let mut cleaner = Clean::default();
        let engine = Engine::new(&v)?;
        let c = cleanup::scan_project(
            &project,
            &BTreeSet::from([kept.clone()]),
            &Default::default(),
        )?
        .into_iter()
        .find(|c| c.target() == original)
        .unwrap();
        let plan = engine.plan(&c, "", None)?;
        assert!(cleaner.reviewed(&c, &plan).replacement.is_none());
        cleaner
            .replacements
            .insert(original.clone(), root.join("outside.md"));
        assert!(cleaner.reviewed(&c, &plan).replacement.is_none());
        cleaner.replacements.insert(original.clone(), kept.clone());
        let reviewed = cleaner.reviewed(&c, &plan);
        assert_eq!(reviewed.replacement.as_deref(), kept.to_str());
        assert!(cleaner.selected.is_empty());
        let n = engine.apply_confirmed(&c, Destination::Quarantine, &reviewed)?;
        assert!(cleanup::message(&n).contains("notes-v2.md"));
        engine.restore(&n.id)?;
        cleaner.reset();
        assert!(cleaner.replacements.is_empty());
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
    #[test]
    fn total_includes_fresh_dependency_and_matches_select_all() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let v = Vault::open(&root.join("data")).unwrap();
        let dir = root.join("project");
        std::fs::create_dir_all(dir.join("node_modules")).unwrap();
        std::fs::write(dir.join("node_modules/file"), vec![1; 224000]).unwrap();
        std::fs::write(dir.join("draft.tmp"), vec![1; 3000]).unwrap();
        let list = cleanup::scan_project(&dir, &Default::default(), &Default::default()).unwrap();
        let items = Engine::new(&v)
            .unwrap()
            .inspect(list)
            .unwrap()
            .into_iter()
            .collect::<Result<Vec<_>>>()
            .unwrap();
        let t = Totals::sum(items.iter().map(|(_, p)| p));
        assert_eq!(t.total(), 227000);
        assert_eq!(t.bytes, [3000, 224000, 0, 0]);
        std::fs::remove_dir_all(root).unwrap();
    }
}
