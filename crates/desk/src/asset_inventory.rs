//! Read-only comparisons. A device snapshot is never a cleanup target.
use super::*;
use trellis_local::vault::Capability;

#[derive(Default)]
pub(super) struct Filters {
    query: String,
    device: String,
    kind: String,
    by_age: bool,
    differences: bool,
}

#[derive(Default)]
struct Copies<'a> {
    devices: BTreeSet<&'a str>,
    agents: BTreeSet<&'a str>,
    fingerprints: BTreeSet<&'a str>,
    unknown: bool,
}
impl<'a> Copies<'a> {
    fn add(&mut self, device: &'a str, item: &'a Capability) {
        self.devices.insert(device);
        self.agents.insert(&item.agent);
        if item.fingerprint.is_empty() || item.issues.iter().any(|s| s == "broken") {
            self.unknown = true;
        } else {
            self.fingerprints.insert(&item.fingerprint);
        }
    }
    fn comparison(&self) -> &'static str {
        if self.devices.len() < 2 {
            "单台设备"
        } else if self.fingerprints.len() > 1 {
            "同名有差异"
        } else if self.unknown {
            "指纹不完整"
        } else {
            "同名同指纹"
        }
    }
}

impl Work {
    pub(super) fn asset_inventory(&mut self, ui: &mut Ui) {
        let c = colors(ui);
        let lib = self.lib.clone();
        let inv = self.inventory.clone();
        let devices = lib
            .devices
            .iter()
            .map(|(d, _)| (d.clone(), self.label(d)))
            .collect::<Vec<_>>();
        let filters = &mut self.clean.assets;
        let mut caches = inv
            .report
            .caches
            .iter()
            .filter(|a| a.bytes > 0)
            .collect::<Vec<_>>();
        let total: u64 = caches.iter().map(|s| s.bytes).sum();
        let largest = caches.iter().map(|s| s.bytes).max().unwrap_or(1);
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(strong(
                    ui,
                    &format!("本机缓存与版本占用  {}", size(total)),
                    18.,
                ));
                ui.weak("含保留项");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.selectable_value(&mut filters.by_age, true, "按闲置时间");
                    ui.selectable_value(&mut filters.by_age, false, "按体积");
                });
            });
            if caches.is_empty() {
                ui.weak("扫描后在这里查看日志、缓存及版本目录。");
            }
            if filters.by_age {
                caches.sort_by_key(|s| std::cmp::Reverse(s.age_days));
            }
            for cache in caches {
                let candidate = inv
                    .items
                    .iter()
                    .any(|(_, p)| p.kind == "cache" && p.target == cache.path);
                let width = ui.available_width();
                let r = ui.allocate_space(vec2(width, 34.)).1;
                let p = r.left_center();
                logo(ui, p + vec2(11., 0.), 21., &cache.agent);
                line(
                    ui,
                    p + vec2(30., 0.),
                    126.,
                    client(&cache.agent),
                    weight(14.),
                    c.ink,
                );
                let name = cache.path.file_name().unwrap_or_default().to_string_lossy();
                line(ui, p + vec2(162., 0.), 112., &name, regular(13.), c.body);
                let track =
                    Rect::from_min_size(p + vec2(285., -5.), vec2((width - 557.).max(36.), 10.));
                ui.painter().rect_filled(track, 4, c.inset);
                ui.painter().rect_filled(
                    Rect::from_min_size(
                        track.min,
                        vec2(
                            (track.width() * cache.bytes as f32 / largest as f32).max(3.),
                            10.,
                        ),
                    ),
                    4,
                    if candidate { c.warn } else { c.primary },
                );
                right(
                    ui,
                    r.right_center() - vec2(173., 0.),
                    &size(cache.bytes),
                    weight(13.),
                    c.ink,
                );
                right(
                    ui,
                    r.right_center() - vec2(80., 0.),
                    &format!("{} 天", cache.age_days),
                    regular(13.),
                    c.muted,
                );
                right(
                    ui,
                    r.right_center(),
                    if candidate { "可核对" } else { "保留" },
                    regular(13.),
                    if candidate { c.warn } else { c.success },
                );
                ui.interact(r, ui.scope_id().with(&cache.path), egui::Sense::hover())
                    .on_hover_text(format!(
                        "{}\n距最近一次文件修改 {} 天",
                        cache.path.display(),
                        cache.age_days
                    ));
            }
        });

        let mut copies = BTreeMap::<(&str, &str), Copies>::new();
        let mut items = vec![];
        for (id, batch) in &lib.devices {
            let tools = if id == &self.vault.device && self.app.demo {
                &inv.report.batch.capabilities
            } else {
                &batch.capabilities
            };
            for tool in tools
                .iter()
                .filter(|x| matches!(x.kind.as_str(), "skill" | "mcp"))
            {
                copies
                    .entry((&tool.kind, &tool.name))
                    .or_default()
                    .add(id, tool);
                items.push((id, tool));
            }
        }
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(strong(ui, "跨设备工具清单", 18.));
                choose(ui, "asset-device", &mut filters.device, "全部设备", devices);
                ui.selectable_value(&mut filters.kind, String::new(), "全部");
                ui.selectable_value(&mut filters.kind, "skill".into(), "Skill");
                ui.selectable_value(&mut filters.kind, "mcp".into(), "MCP");
                ui.checkbox(&mut filters.differences, "只看同名差异");
            });
            let q = filters.query.trim().to_lowercase();
            fn key(t: &Capability) -> (&str, &str) {
                (t.kind.as_str(), t.name.as_str())
            }
            items.retain(|(d, t)| {
                (filters.device.is_empty() || **d == filters.device)
                    && (filters.kind.is_empty() || t.kind == filters.kind)
                    && (!filters.differences || copies[&key(t)].comparison() == "同名有差异")
                    && (q.is_empty()
                        || [t.name.as_str(), t.path.as_str(), client(&t.agent)]
                            .iter()
                            .any(|s| s.to_lowercase().contains(&q)))
            });
            items.sort_by(|(d, a), (e, b)| {
                (&a.kind, &a.name, d, &a.agent).cmp(&(&b.kind, &b.name, e, &b.agent))
            });
            ui.horizontal_wrapped(|ui| {
                text_box(ui, &mut filters.query, "搜索工具、客户端或路径", 260.);
                ui.weak(format!("{} 项 · 只读快照，指纹比对仅供参考", items.len()));
            });
            for (d, t) in items {
                let r = ui.allocate_space(vec2(ui.available_width(), 51.)).1;
                if !ui.is_rect_visible(r) {
                    continue;
                }
                rule(ui, r.left_top(), r.right_top());
                let p = r.left_center();
                let status = copies[&key(t)].comparison();
                let width = r.width();
                let kind = if t.kind == "mcp" { "MCP" } else { "Skill" };
                let mut source = format!(
                    "{} · {}",
                    lib.labels.get(d).unwrap_or(d),
                    if t.shared_skill() {
                        "共享目录 · 多客户端"
                    } else {
                        client(&t.agent)
                    }
                );
                if t.kind == "skill"
                    && !t.shared_skill()
                    && (copies[&key(t)].agents.len() > 1 || copies[&key(t)].devices.len() > 1)
                {
                    source.push_str(" · 多端同名（悬停查看范围）");
                }
                let mut issues = t.issues.clone();
                if t.last_used.is_empty() {
                    issues.retain(|s| s != "unused_90d");
                }
                let usage = if t.last_used.is_empty() {
                    "未采到调用事件".into()
                } else {
                    format!("最近调用 {}", stamp(&t.last_used))
                };
                line(
                    ui,
                    p + vec2(0., -9.),
                    width * 0.4,
                    &format!("{kind}   {}", t.name),
                    weight(14.),
                    c.ink,
                );
                line(
                    ui,
                    p + vec2(0., 12.),
                    width * 0.4,
                    &source,
                    regular(12.),
                    c.muted,
                );
                line(
                    ui,
                    p + vec2(width * 0.43, -9.),
                    width * 0.39,
                    &describe_for(&t.kind, &issues),
                    regular(13.),
                    c.body,
                );
                line(
                    ui,
                    p + vec2(width * 0.43, 12.),
                    width * 0.39,
                    &usage,
                    regular(12.),
                    c.muted,
                );
                right(
                    ui,
                    r.right_center(),
                    status,
                    regular(13.),
                    if status == "同名有差异" {
                        c.warn
                    } else {
                        c.accent
                    },
                );
                ui.interact(
                    r,
                    ui.scope_id()
                        .with((d, &t.agent, &t.path, &t.name, r.top().to_bits())),
                    egui::Sense::hover(),
                )
                .on_hover_text(format!(
                    "{}\n{}\n{}",
                    t.name,
                    t.path,
                    if t.kind == "skill" {
                        format!(
                            "{}\n{}",
                            describe_for(&t.kind, &issues),
                            skill_scope(&lib, &t.name)
                        )
                    } else {
                        describe_for(&t.kind, &issues)
                    }
                ));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_fingerprints_are_not_treated_as_equal() {
        let a = Capability {
            fingerprint: "a".into(),
            ..Default::default()
        };
        let b = Capability {
            fingerprint: "b".into(),
            ..Default::default()
        };
        let missing = Capability::default();
        let mut set = Copies::default();
        set.add("home", &a);
        set.add("office", &missing);
        assert_eq!(set.comparison(), "指纹不完整");
        set.add("other", &b);
        assert_eq!(set.comparison(), "同名有差异");
    }
}
