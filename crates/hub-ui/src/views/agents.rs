use crate::icons::Icon;
use crate::theme::*;
use crate::widgets::{self, ButtonKind};
use crate::TrellisApp;
use eframe::egui::{
    self, Align, Align2, CornerRadius, Label, Layout, Margin, Pos2, RichText, ScrollArea, Sense,
    Stroke, Ui, Vec2,
};
use hub_core::{Agent, AgentStatus, AppState};
use std::time::Instant;

pub fn show(app: &mut TrellisApp, ui: &mut Ui, state: &AppState) {
    ScrollArea::vertical()
        .id_salt("agents-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_space(10.0);
            crate::views::page_heading(
                ui,
                "Agent 接入",
                "Agent 只是执行者。任务、记忆与交接留在 Hub，因此换一个 Agent 不需要重讲前情。",
            );
            ui.add_space(14.0);

            let total = ui.available_width();
            let gap = 16.0;
            let card_w = (total - gap * 2.0) / 3.0;
            let query = app.search.trim().to_lowercase();
            let agents: Vec<&Agent> = state
                .agents
                .iter()
                .filter(|agent| {
                    if query.is_empty() {
                        return true;
                    }
                    let haystack = format!(
                        "{} {} {} {} {}",
                        agent.name,
                        agent.kind,
                        agent.tagline,
                        agent.description,
                        agent.capabilities.join(" ")
                    )
                    .to_lowercase();
                    haystack.contains(&query)
                })
                .collect();
            if agents.is_empty() {
                egui::Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(20))
                    .inner_margin(Margin::same(22))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("没有匹配的 Agent")
                                .font(display(20.0))
                                .color(INK),
                        );
                        ui.add_space(4.0);
                        widgets::label_wrapped(
                            ui,
                            "试试 Codex、DSH、MyAgents 或「记忆」等关键词。",
                            12.0,
                            MUTED,
                        );
                    });
            } else {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for (index, agent) in agents.iter().enumerate() {
                        ui.allocate_ui_with_layout(
                            Vec2::new(card_w, 0.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_width(card_w);
                                agent_card(app, ui, agent);
                            },
                        );
                        if index + 1 < agents.len() {
                            ui.add_space(gap);
                        }
                    }
                });
            }
            ui.add_space(18.0);

            let total = ui.available_width();
            let right_w = (total * 0.3).clamp(310.0, 356.0);
            let left_w = total - right_w - 18.0;
            widgets::two_col(
                ui,
                left_w,
                right_w,
                18.0,
                |ui| continuity_card(ui),
                |ui| endpoint_card(app, ui, state),
            );
            ui.add_space(28.0);
        });
}

fn agent_card(app: &mut TrellisApp, ui: &mut Ui, agent: &Agent) {
    let accent = color(&agent.accent);
    let status_color = widgets::agent_status_color(agent.status);
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::same(19))
        .shadow(soft_shadow())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(298.0);
            ui.horizontal_top(|ui| {
                widgets::agent_avatar(ui, agent, 48.0);
                ui.add_space(11.0);
                ui.vertical(|ui| {
                    ui.add_space(2.0);
                    ui.label(RichText::new(&agent.name).font(display(22.0)).color(INK));
                    ui.add_space(1.0);
                    ui.label(
                        RichText::new(&agent.tagline)
                            .font(font(11.2))
                            .color(MUTED),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    widgets::badge_with_dot(
                        ui,
                        widgets::agent_status_label(agent.status),
                        mix(status_color, INK, 0.22),
                        alpha(status_color, 24),
                        Some(status_color),
                    );
                });
            });
            ui.add_space(13.0);
            widgets::label_wrapped(ui, &agent.description, 12.4, MUTED);
            ui.add_space(12.0);
            for row in agent.capabilities.chunks(3) {
                ui.horizontal(|ui| {
                    for capability in row {
                        widgets::badge(
                            ui,
                            capability,
                            mix(accent, INK, 0.35),
                            alpha(accent, 26),
                        );
                    }
                });
            }
            ui.add_space(14.0);
            widgets::hairline(ui);
            ui.add_space(11.0);
            meta_line(ui, "Runtime", agent.model_hint.as_deref().unwrap_or("由 Agent 配置决定"));
            ui.add_space(5.0);
            meta_line(ui, "传输", &agent.transport);
            ui.add_space(5.0);
            meta_line(
                ui,
                "最近活动",
                &agent
                    .last_seen
                    .as_deref()
                    .map(relative_time)
                    .unwrap_or_else(|| "等待首次连接".into()),
            );
            ui.add_space(16.0);
            if widgets::pill_button(ui, "查看接入配置", ButtonKind::Secondary, Some(Icon::Copy))
                .clicked()
            {
                app.open_setup(agent);
            }
            if agent.status == AgentStatus::Pending {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("还没有收到过这个 Agent 的调用")
                        .font(font(10.2))
                        .color(FAINT),
                );
            }
        });
}

fn meta_line(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .font(font(10.8))
                .color(FAINT),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(value)
                    .font(font(10.8))
                    .color(TEXT),
            );
        });
    });
}

fn continuity_card(ui: &mut Ui) {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::same(20))
        .shadow(tiny_shadow())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::eyebrow(ui, "CONTINUITY");
            ui.add_space(2.0);
            ui.label(
                RichText::new("Agent 可以更换，主线不用重讲。")
                    .font(font(17.5))
                    .color(INK),
            );
            ui.add_space(4.0);
            widgets::label_wrapped(
                ui,
                "任务上下文、决策与记忆都留在 Hub。新 Agent 只需要拿到 task_id，就能从交接包继续。",
                12.0,
                MUTED,
            );
            ui.add_space(16.0);
            let steps = [
                (
                    "01",
                    "读取上下文",
                    "get_context 与 get_resume_packet",
                    TERRA,
                ),
                ("02", "认领任务", "claim_task 记录当前执行者", GOLD),
                (
                    "03",
                    "回传进度",
                    "report_progress 更新状态与阻塞",
                    MINT_DARK,
                ),
                (
                    "04",
                    "交接与记忆",
                    "release_task 与 submit_memory",
                    BLUE,
                ),
            ];
            let total = ui.available_width();
            let gap = 12.0;
            let step_w = (total - gap * 3.0) / 4.0;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (index, (number, title, body, accent)) in steps.into_iter().enumerate() {
                    ui.allocate_ui_with_layout(
                        Vec2::new(step_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(step_w);
                            ui.horizontal(|ui| {
                                let (rect, _) =
                                    ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                                ui.painter().circle_filled(
                                    rect.center(),
                                    13.0,
                                    alpha(accent, 26),
                                );
                                ui.painter().text(
                                    rect.center(),
                                    Align2::CENTER_CENTER,
                                    number,
                                    font(9.8),
                                    mix(accent, INK, 0.25),
                                );
                                if index < 3 {
                                    let start = Pos2::new(rect.right() + 5.0, rect.center().y);
                                    let end = Pos2::new(
                                        rect.right() + step_w - 26.0,
                                        rect.center().y,
                                    );
                                    ui.painter().line_segment(
                                        [start, end],
                                        Stroke::new(1.0, alpha(BORDER_STRONG, 150)),
                                    );
                                }
                            });
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(title)
                                    .font(font(12.5))
                                    .color(INK),
                            );
                            ui.add_space(3.0);
                            widgets::label_wrapped(ui, body, 10.8, MUTED);
                        },
                    );
                    if index < 3 {
                        ui.add_space(gap);
                    }
                }
            });
        });
}

fn endpoint_card(app: &mut TrellisApp, ui: &mut Ui, state: &AppState) {
    let endpoint = state.server.endpoint.clone();
    let demo = state.server.demo;
    let frame = egui::Frame::new()
        .fill(HERO)
        .stroke(Stroke::new(1.0, alpha(CREAM, 20)))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::same(20));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        let painter = ui.painter().clone();
        let rect = ui.max_rect().expand(18.0);
        painter.circle_filled(
            Pos2::new(rect.right() - 20.0, rect.top() + 40.0),
            120.0,
            alpha(MINT, 16),
        );
        painter.circle_filled(
            Pos2::new(rect.left() + 20.0, rect.bottom() + 30.0),
            110.0,
            alpha(TERRA, 16),
        );
        ui.label(
            RichText::new("LOCAL MCP ENDPOINT")
                .font(font(10.0))
                .color(HERO_MUTED)
                .strong(),
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new("一个端点，三种 Agent。")
                .font(display(21.0))
                .color(HERO_TEXT),
        );
        ui.add_space(9.0);
        let (code_rect, _) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), 36.0),
            Sense::hover(),
        );
        ui.painter().rect_filled(
            code_rect,
            CornerRadius::same(10),
            alpha(CREAM, 18),
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(code_rect.shrink2(Vec2::new(11.0, 8.0)))
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.label(
            RichText::new(&endpoint)
                .font(mono(10.7))
                .color(HERO_TEXT),
        );
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            dark_pill(ui, if demo { "127.0.0.1 · 示例" } else { "127.0.0.1 only" });
            dark_pill(ui, "Streamable HTTP");
            dark_pill(ui, "10 个工具");
        });
        ui.add_space(12.0);
        if widgets::pill_button(ui, "复制 MCP 端点", ButtonKind::OnDarkGhost, Some(Icon::Copy))
            .clicked()
        {
            ui.ctx().copy_text(endpoint.clone());
            app.toast = Some(("已复制本地 MCP 端点".into(), Instant::now()));
        }
        ui.add_space(10.0);
        ui.add(
            Label::new(
                RichText::new("每个 Agent 使用独立令牌；Hub 只监听回环地址，不暴露到网络。")
                    .font(font(10.7))
                    .color(HERO_MUTED),
            )
            .wrap()
            .selectable(false),
        );
    });
}

fn dark_pill(ui: &mut Ui, text: &str) {
    widgets::badge(ui, text, HERO_TEXT, alpha(CREAM, 20));
}
