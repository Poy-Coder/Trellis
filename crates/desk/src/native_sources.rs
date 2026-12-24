//! Reading local records and granting a client MCP access are separate actions.
use super::*;
use egui::{Align, Layout, Rect, UiBuilder, vec2};

impl Screen {
    pub(super) fn sources(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        q: &str,
        fits: &mut impl FnMut() -> bool,
        send: &mut Option<Action>,
    ) {
        let h = &d["hub"];
        let setup = h["server"]["demo"] == false;
        let clients: Vec<_> = matching_clients(d, q).filter(|_| fits()).collect();
        section(
            ui,
            Glyph::Settings,
            "接入来源",
            Some(clients.len()),
            |ui| {
                if setup {
                    ui.menu_button("接入自定义 Agent", |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.agent_name)
                                .hint_text("Agent 名称")
                                .char_limit(64),
                        );
                        if !self.agent_name.trim().is_empty() && action(ui, "注册") {
                            *send =
                                Some(("agent-register", json!({"name":self.agent_name.trim()})));
                            ui.close();
                        }
                    });
                }
                if ui.button("查询足迹").clicked() {
                    self.open_audit(send);
                }

                ui.menu_button("本机选项", |ui| {
                    if ui.button("打开接入目录").clicked() {
                        *send = Some(("open-feeds", json!({})))
                    }
                    #[cfg(windows)]
                    if h["server"]["demo"] == false {
                        for (k, n) in [("desktop", "桌面快捷方式"), ("start", "添加到开始菜单")]
                        {
                            if ui.button(n).clicked() {
                                *send = Some(("shortcut", json!({"target":k})))
                            }
                        }
                        if ui.button("运行记录").clicked() {
                            *send = Some(("open-diagnostics", json!({})))
                        }
                    }
                    if send.is_some() {
                        ui.close();
                    }
                });
            },
        );
        if !clients.is_empty() {
            panel(ui)
                .inner_margin(egui::Margin::symmetric(22, 10))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.;
                    for (index, (a, registered)) in clients.into_iter().enumerate() {
                        let id = text(&a["id"]);
                        let name = text(&a["name"]);
                        let count = d["client_roots"]["counts"][id].as_u64().unwrap_or_default();
                        let location = &d["client_roots"]["folders"][id];
                        let local = setup && location.is_object();
                        let custom = local && location["custom"] == true;
                        let error = items(&d["errors"]).iter().find(|e| e["id"] == id);
                        let (label, state) = if error.is_some() {
                            ("读取异常", "failed")
                        } else if count > 0 {
                            ("可读取", "ready")
                        } else if local && location["missing"] == true {
                            ("未找到目录", "waiting")
                        } else {
                            ("暂无记录", "")
                        };
                        let r = ui
                            .allocate_space(vec2(
                                ui.available_width(),
                                if custom { 79. } else { 62. },
                            ))
                            .1;
                        if index != 0 {
                            rule(ui, r.left_top(), r.right_top());
                        }
                        let span = if setup {
                            if r.width() > 760. { 310. } else { 203. }
                        } else {
                            0.
                        };
                        let row = r.shrink2(vec2(3., 4.));
                        let target = Rect::from_min_max(row.min, row.max - vec2(span, 0.));
                        let res = hit(ui, target, ("agent-records", id), name);
                        if res.hovered() {
                            ui.painter().rect_filled(target, 6, colors(ui).canvas);
                        }
                        logo(ui, target.left_center() + vec2(15., 0.), 32., id);
                        let p = target.left_center() + vec2(47., 0.);
                        line(
                            ui,
                            p - vec2(0., if custom { 10. } else { 0. }),
                            target.width() - 251.,
                            name,
                            weight(14.),
                            colors(ui).ink,
                        );
                        if custom {
                            line(
                                ui,
                                p + vec2(0., 12.),
                                target.width() - 230.,
                                text(&location["path"]),
                                regular(12.),
                                colors(ui).muted,
                            );
                        }
                        right(
                            ui,
                            target.right_center() - vec2(120., 0.),
                            &format!("{count} 个会话"),
                            regular(13.),
                            colors(ui).muted,
                        );
                        pill(ui, target.right_center() - vec2(55., 0.), label, state);
                        if res.clicked() {
                            self.show_source(id, send);
                        }
                        if setup {
                            let mut buttons = ui.new_child(
                                UiBuilder::new()
                                    .id_salt(("client-config", id))
                                    .max_rect(Rect::from_min_max(
                                        row.right_top() - vec2(span, 0.),
                                        row.max,
                                    ))
                                    .layout(Layout::right_to_left(Align::Center)),
                            );
                            let ui = &mut buttons;
                            if local {
                                let mut paths = |ui: &mut Ui| {
                                    if ui.button("选择本地目录").clicked() {
                                        match choose_folder() {
                                            Ok(Some(path)) => {
                                                self.confirm = Some((
                                                    format!(
                                                        "{name} · 仅在本机读取所选实际目录：{}",
                                                        path.display()
                                                    ),
                                                    ("client-root", json!({"id":id,"path":path})),
                                                ));
                                            }
                                            Err(e) => self.messages.error(e.to_string()),
                                            Ok(None) => (),
                                        }
                                    }
                                    if custom && ui.button("恢复自动识别").clicked() {
                                        *send =
                                            Some(("client-root", json!({"id":id,"reset":true})));
                                    }
                                };
                                if custom && span < 300. {
                                    ui.menu_button("本地目录", paths);
                                } else {
                                    paths(ui);
                                }
                            }
                            if registered && trellis_local::supports_mcp(id) {
                                ui.menu_button("MCP", |ui| {
                                    ui.label(strong(ui, name, 14.));
                                    for (op, caption, detail) in [
                                        (
                                            "issue",
                                            "复制配置",
                                            "生成私密接入配置并复制到剪贴板，请勿分享",
                                        ),
                                        (
                                            "rotate",
                                            "重新生成",
                                            "原配置立即失效，新配置将复制到剪贴板",
                                        ),
                                        (
                                            "revoke",
                                            "撤销接入",
                                            "撤销凭据和待交接授权，保留历史工作",
                                        ),
                                        (
                                            "remove_registration",
                                            "删除注册",
                                            "仅删除未使用的自定义注册和相关凭据",
                                        ),
                                    ] {
                                        if op == "remove_registration"
                                            && !trellis_local::custom_mcp(id)
                                        {
                                            continue;
                                        }
                                        if ui.button(caption).clicked() {
                                            self.confirm = Some((
                                                format!("{name} · {detail}"),
                                                ("agent-setup", json!({"id":id,"action":op})),
                                            ));
                                            ui.close();
                                        }
                                    }
                                });
                            }
                        }
                        if local {
                            for e in items(&d["errors"]).iter().filter(|e| e["id"] == id) {
                                ui.colored_label(colors(ui).warn, text(&e["error"]));
                                if id == "codex" {
                                    ui.label("目录迁移后请选择真实目录（不支持联接）。");
                                }
                                ui.add_space(8.);
                            }
                        }
                    }
                });
        }
        for m in items(&d["mappings"]) {
            let name = text(&m["profile"]["name"]);
            if !match_query(q, &[name, text(&m["agent"])]) || !fits() {
                continue;
            }
            card(ui, |ui| {
                title(ui, name);
                if let Some(e) = m["error"].as_str() {
                    ui.colored_label(colors(ui).warn, e);
                } else {
                    ui.label(format!("已读取 {} 条记录", m["count"]));
                }
                self.remove_mapping(ui, m);
            });
        }
        for e in items(&d["errors"]) {
            if setup && d["client_roots"]["folders"][text(&e["id"])].is_object() {
                continue;
            }
            ui.colored_label(
                colors(ui).warn,
                format!("{}   {}", text(&e["id"]), text(&e["error"])),
            );
        }
    }
}
