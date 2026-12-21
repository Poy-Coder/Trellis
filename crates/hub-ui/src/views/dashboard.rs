use crate::api::HubCommand;
use crate::icons::{self, Icon};
use crate::theme::*;
use crate::widgets::{self, ButtonKind};
use crate::{Page, TrellisApp};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Label, Layout, Margin, Pos2, Rect,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};
use hub_core::{Agent, AgentStatus, AppState, InboxItem, InboxKind, Priority, Task, TaskStatus};

pub fn show(app: &mut TrellisApp, ui: &mut Ui, state: &AppState) {
    // 底部留出助手坞的空间，滚动内容只填充其余部分。
    let dock_h = crate::views::assistant::dock_height(app);
    let content_bottom = ui.max_rect().bottom() - dock_h - 12.0;
    ScrollArea::vertical()
        .id_salt("dashboard-scroll")
        .max_height((content_bottom - ui.max_rect().top()).max(80.0))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_space(10.0);
            page_header(app, ui, state);
            ui.add_space(18.0);
            stats(ui, state);
            ui.add_space(18.0);

            let total = ui.available_width();
            let right_w = (total * 0.31).clamp(304.0, 362.0);
            let gap = 22.0;
            let left_w = total - right_w - gap;
            widgets::split_two(
                ui,
                left_w,
                right_w,
                gap,
                |left, right| {
                    continue_work(app, left, state);
                    right.add_space(16.0);
                    agents_card(app, right, state);
                    right.add_space(18.0);
                    inbox_card(app, right, state);
                },
            );
            ui.add_space(22.0);
        });

    let dock_rect = Rect::from_min_max(
        Pos2::new(ui.max_rect().left(), content_bottom),
        ui.max_rect().right_bottom(),
    );
    let mut dock_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(dock_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    crate::views::assistant::dock(app, &mut dock_ui, state);
}

fn page_header(app: &mut TrellisApp, ui: &mut Ui, state: &AppState) {
    let total = ui.available_width();
    let action_w = 218.0;
    widgets::two_col(
        ui,
        total - action_w - 16.0,
        action_w,
        16.0,
        |ui| {
            ui.label(RichText::new("总览").font(display(30.0)).color(INK));
            ui.add_space(4.0);
            let online = state
                .agents
                .iter()
                .filter(|agent| agent.status == AgentStatus::Online)
                .count();
            let waiting = state.tasks.iter().filter(|task| needs_attention(task)).count();
            let subtitle = if state.tasks.is_empty() {
                "任务、决策与记忆都留在本地 Hub，Agent 只是可替换的执行者。".to_string()
            } else {
                format!("{online} 个 Agent 在线 · {waiting} 项任务等你拍板")
            };
            widgets::label_wrapped(ui, &subtitle, 13.0, MUTED);
        },
        |ui| {
            ui.with_layout(Layout::top_down(Align::Max), |ui| {
                ui.horizontal(|ui| {
                    if widgets::small_button(ui, "任务看板", ButtonKind::Ghost).clicked() {
                        app.page = Page::Tasks;
                    }
                    ui.add_space(6.0);
                    if widgets::small_button(ui, "新建任务", ButtonKind::Primary)
                        .on_hover_text("创建一条本地任务，之后可以认领或交给 Agent 推进")
                        .clicked()
                    {
                        app.open_new_task(state);
                    }
                });
            });
        },
    );
}
fn stat_card(
    ui: &mut Ui,
    width: f32,
    label: &str,
    value: String,
    caption: String,
    accent: Color32,
    icon: Icon,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 112.0), Sense::hover());
    let painter = ui.painter();
    painter.add(soft_shadow().as_shape(rect, CornerRadius::same(20)));
    painter.rect_filled(rect, CornerRadius::same(20), SURFACE);
    painter.rect_stroke(
        rect,
        CornerRadius::same(20),
        Stroke::new(1.0, BORDER),
        StrokeKind::Inside,
    );
    painter.text(
        Pos2::new(rect.left() + 20.0, rect.top() + 18.0),
        Align2::LEFT_CENTER,
        label,
        font(12.3),
        MUTED,
    );
    let badge_center = Pos2::new(rect.right() - 34.0, rect.top() + 24.0);
    painter.circle_filled(badge_center, 17.0, alpha(accent, 28));
    icons::paint(
        painter,
        Rect::from_center_size(badge_center, Vec2::splat(17.0)),
        icon,
        accent,
    );
    painter.text(
        Pos2::new(rect.left() + 20.0, rect.top() + 40.0),
        Align2::LEFT_TOP,
        value,
        display(33.0),
        INK,
    );
    painter.text(
        Pos2::new(rect.left() + 20.0, rect.bottom() - 18.0),
        Align2::LEFT_CENTER,
        caption,
        font(11.2),
        FAINT,
    );
    // A tiny decorative progress dial on the right.
    let dial_center = Pos2::new(rect.right() - 34.0, rect.bottom() - 26.0);
    painter.circle_stroke(
        dial_center,
        10.0,
        Stroke::new(2.0, alpha(accent, 34)),
    );
    painter.circle_filled(dial_center, 3.0, alpha(accent, 200));
}

fn stats(ui: &mut Ui, state: &AppState) {
    let active = state
        .tasks
        .iter()
        .filter(|task| task.status == TaskStatus::Doing)
        .count();
    let waiting = state.tasks.iter().filter(|task| needs_attention(task)).count();
    let online = state
        .agents
        .iter()
        .filter(|agent| agent.status == AgentStatus::Online)
        .count();
    let idle = state
        .agents
        .iter()
        .filter(|agent| agent.status == AgentStatus::Idle)
        .count();
    let memory_count = state.memory_docs.len();
    let source_count = state
        .memory_sources
        .iter()
        .filter(|source| state.memory_docs.iter().any(|doc| doc.source_id == source.id))
        .count();

    let gap = 16.0;
    let total = ui.available_width();
    let card_w = (total - gap * 3.0) / 4.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let cards = [
            (
                "进行中",
                active.to_string(),
                "正在被 Agent 推进".to_string(),
                TERRA,
                Icon::Branch,
            ),
            (
                "等你拍板",
                waiting.to_string(),
                "待验收或等待你的决定".to_string(),
                GOLD,
                Icon::Bookmark,
            ),
            (
                "在线 Agent",
                online.to_string(),
                if online == 0 && idle == 0 {
                    "等待 Agent 首次接入".to_string()
                } else if idle > 0 {
                    format!("{idle} 个 Agent 正在待命")
                } else {
                    "全部 Agent 保持连接".to_string()
                },
                BLUE,
                Icon::Agents,
            ),
            (
                "记忆快照",
                memory_count.to_string(),
                format!("来自 {source_count} 个只读来源"),
                MINT_DARK,
                Icon::Memory,
            ),
        ];
        for (index, (label, value, caption, accent, icon)) in cards.into_iter().enumerate() {
            ui.allocate_ui_with_layout(
                Vec2::new(card_w, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(card_w);
                    stat_card(ui, card_w, label, value, caption, accent, icon);
                },
            );
            if index < 3 {
                ui.add_space(gap);
            }
        }
    });
}

fn continue_work(app: &mut TrellisApp, ui: &mut Ui, state: &AppState) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new("继续工作").font(font(18.5)).color(INK));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::pill_button(ui, "全部任务", ButtonKind::Ghost, Some(Icon::ArrowRight))
                .clicked()
            {
                app.page = Page::Tasks;
            }
        });
    });
    ui.add_space(8.0);

    let mut focus: Vec<&Task> = state
        .tasks
        .iter()
        .filter(|task| task.status != TaskStatus::Done)
        .collect();
    focus.sort_by(|a, b| {
        let attention = needs_attention(b).cmp(&needs_attention(a));
        attention
            .then_with(|| priority_rank(a).cmp(&priority_rank(b)))
            .then_with(|| a.lane_order.cmp(&b.lane_order))
    });

    egui::Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::same(8))
        .shadow(soft_shadow())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if focus.is_empty() {
                empty_focus(ui, app);
            } else {
                for (index, task) in focus.iter().take(5).enumerate() {
                    let row = focus_row(ui, state, task);
                    if row.clicked() {
                        app.page = Page::Tasks;
                    }
                    if index + 1 < focus.len().min(5) {
                        let (rect, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 1.0),
                            Sense::hover(),
                        );
                        ui.painter().rect_filled(
                            Rect::from_min_max(
                                Pos2::new(rect.left() + 16.0, rect.top()),
                                Pos2::new(rect.right() - 16.0, rect.bottom()),
                            ),
                            CornerRadius::ZERO,
                            alpha(BORDER, 120),
                        );
                    }
                }
            }
        });
}

fn priority_rank(task: &Task) -> i32 {
    match task.priority {
        Priority::Urgent => 0,
        Priority::High => 1,
        Priority::Medium => 2,
        Priority::Low => 3,
    }
}

fn empty_focus(ui: &mut Ui, app: &mut TrellisApp) {
    ui.add_space(26.0);
    ui.vertical_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(58.0), Sense::hover());
        ui.painter()
            .circle_filled(rect.center(), 29.0, MINT_SOFT);
        icons::paint(
            ui.painter(),
            Rect::from_center_size(rect.center(), Vec2::splat(24.0)),
            Icon::Assistant,
            MINT_DARK,
        );
        ui.add_space(8.0);
        ui.label(
            RichText::new("还没有任务等你推进")
                .font(display(21.0))
                .color(INK),
        );
        ui.add_space(4.0);
        widgets::label_wrapped(
            ui,
            "在 MyAgents、DSH 或 Codex 里接通 Hub 的 MCP，任务与记忆会出现在这里。",
            12.8,
            MUTED,
        );
        ui.add_space(12.0);
        if widgets::pill_button(ui, "查看接入方式", ButtonKind::Primary, Some(Icon::Agents)).clicked()
        {
            app.page = Page::Agents;
        }
    });
    ui.add_space(18.0);
}

fn focus_row(ui: &mut Ui, state: &AppState, task: &Task) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 88.0), Sense::click());
    let hovered = ui
        .ctx()
        .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.12);
    let branch = branch_by_id(&state.branches, &task.branch_id);
    let agent = task_agent(state, task);
    let waiting = task.blocked && task.waiting_on.as_deref().is_some_and(|w| w == "你" || w == "user");
    let (status_label, status_col, status_soft_col, status_icon) = if waiting {
        ("等你拍板", GOLD, GOLD_SOFT, Icon::Lock)
    } else {
        (
            task.status.label(),
            status_color(task.status),
            status_soft(task.status),
            match task.status {
                TaskStatus::Todo => Icon::Clock,
                TaskStatus::Doing => Icon::Branch,
                TaskStatus::Review => Icon::Bookmark,
                TaskStatus::Done => Icon::Check,
                TaskStatus::Shelved => Icon::Clock,
                TaskStatus::Abandoned => Icon::Close,
            },
        )
    };
    let painter = ui.painter();
    let bg = if response.hovered() {
        mix(SURFACE, SURFACE_2, hovered)
    } else {
        Color32::TRANSPARENT
    };
    painter.rect_filled(rect, CornerRadius::same(15), bg);
    if response.hovered() {
        painter.rect_stroke(
            rect,
            CornerRadius::same(15),
            Stroke::new(1.0, alpha(BORDER_STRONG, 150)),
            StrokeKind::Inside,
        );
    }

    let inner = rect.shrink2(Vec2::new(10.0, 10.0));
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
    );
    // Status tile
    let (tile_rect, _) = child.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
    child.painter().rect_filled(
        tile_rect,
        CornerRadius::same(13),
        status_soft_col,
    );
    icons::paint(
        child.painter(),
        Rect::from_center_size(tile_rect.center(), Vec2::splat(19.0)),
        status_icon,
        mix(status_col, INK, 0.15),
    );
    child.add_space(12.0);

    let right_reserve = 92.0;
    let text_width = (child.available_width() - right_reserve).max(120.0);
    let (text_rect, _) =
        child.allocate_exact_size(Vec2::new(text_width, inner.height()), Sense::hover());
    let mut text_ui = child.new_child(
        UiBuilder::new()
            .max_rect(text_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    text_ui.add_space(1.0);
    text_ui.horizontal(|ui| {
        ui.label(
            RichText::new(truncate(&task.title, 34))
                .font(font(14.5))
                .color(INK),
        );
        ui.add_space(2.0);
        widgets::badge_with_dot(
            ui,
            status_label,
            mix(status_col, INK, 0.25),
            status_soft_col,
            Some(status_col),
        );
    });
    text_ui.add_space(4.0);
    let next = task
        .next_action
        .clone()
        .unwrap_or_else(|| "还没有明确的下一步".into());
    text_ui.horizontal(|ui| {
        icons::paint(
            ui.painter(),
            Rect::from_center_size(Pos2::new(ui.cursor().left() + 7.0, ui.cursor().top() + 9.0), Vec2::splat(12.0)),
            Icon::ArrowRight,
            FAINT,
        );
        ui.add_space(17.0);
        ui.add(
            Label::new(
                RichText::new(truncate(&next, 46))
                    .font(font(12.2))
                    .color(MUTED),
            )
            .wrap()
            .selectable(false),
        );
    });
    text_ui.add_space(6.0);

    let meta = text_ui.horizontal(|ui| {
        if let Some(branch) = branch {
            let col = color(&branch.color);
            let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
            ui.painter().circle_filled(dot_rect.center(), 3.0, col);
            ui.label(RichText::new(&branch.name).font(font(11.0)).color(MUTED));
        }
        if let Some(agent) = agent {
            ui.add_space(6.0);
            widgets::agent_avatar(ui, agent, 17.0);
            ui.label(RichText::new(&agent.name).font(font(11.0)).color(MUTED));
        }
        if let Some(due) = &task.due {
            ui.add_space(6.0);
            ui.label(RichText::new("·").font(font(11.0)).color(FAINT));
            ui.label(RichText::new(due).font(font(11.0)).color(if waiting { TERRA } else { MUTED }));
        }
    });
    meta.response.on_hover_text(task.summary.clone());

    // Right-side meta (branch progress / due date / chevron)
    let (right_rect, _) = child.allocate_exact_size(
        Vec2::new(right_reserve, inner.height()),
        Sense::hover(),
    );
    let mut right_ui = child.new_child(
        UiBuilder::new()
            .max_rect(right_rect)
            .layout(Layout::top_down(Align::Max)),
    );
    right_ui.add_space(6.0);
    right_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let (arrow_rect, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
        ui.painter().circle_filled(
            arrow_rect.center(),
            12.0,
            if response.hovered() {
                mix(alpha(INK, 10), alpha(INK, 20), hovered)
            } else {
                alpha(INK, 7)
            },
        );
        icons::paint(
            ui.painter(),
            Rect::from_center_size(arrow_rect.center(), Vec2::splat(13.0)),
            Icon::ArrowUpRight,
            if response.hovered() { INK } else { MUTED },
        );
        ui.add_space(3.0);
        if let Some(due) = &task.due {
            ui.vertical(|ui| {
                ui.label(RichText::new("截止").font(font(9.5)).color(FAINT));
                ui.label(RichText::new(due).font(font(11.0)).color(if waiting { TERRA } else { TEXT }));
            });
        }
    });
    right_ui.add_space(16.0);
    let accent = branch.map(|b| color(&b.color)).unwrap_or(TERRA);
    right_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if task.status == TaskStatus::Review {
            ui.label(
                RichText::new(format!("{}%", task.progress))
                    .font(font(11.0))
                    .color(mix(accent, INK, 0.3)),
            );
        } else if let Some(branch) = branch {
            ui.label(
                RichText::new(format!(
                    "{}%",
                    (branch_progress(&state.tasks, &branch.id) * 100.0).round() as i32
                ))
                .font(font(11.0))
                .color(mix(accent, INK, 0.3)),
            );
        }
        let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(66.0, 5.0), Sense::hover());
        let value = if task.status == TaskStatus::Review {
            task.progress as f32 / 100.0
        } else if let Some(branch) = branch {
            branch_progress(&state.tasks, &branch.id)
        } else {
            task.progress as f32 / 100.0
        };
        let track_radius = CornerRadius::same(3);
        ui.painter().rect_filled(bar_rect, track_radius, alpha(INK, 16));
        let mut fill_rect = bar_rect;
        fill_rect.set_width((bar_rect.width() * value.clamp(0.0, 1.0)).max(3.0));
        ui.painter().rect_filled(fill_rect, track_radius, accent);
    });

    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

fn task_agent<'a>(state: &'a AppState, task: &Task) -> Option<&'a Agent> {
    task.driver_agent
        .as_deref()
        .and_then(|id| state.agents.iter().find(|agent| agent.id == id))
}

fn agents_card(app: &mut TrellisApp, ui: &mut Ui, state: &AppState) {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::same(18))
        .shadow(soft_shadow())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Agent 在线").font(font(17.5)).color(INK));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::pill_button(ui, "管理", ButtonKind::Ghost, None).clicked() {
                        app.page = Page::Agents;
                    }
                });
            });
            ui.add_space(10.0);
            for (index, agent) in state.agents.iter().enumerate() {
                let (rect, response) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 52.0),
                    Sense::click(),
                );
                let hovered = ui.ctx().animate_bool_with_time(
                    response.id.with("hover"),
                    response.hovered(),
                    0.12,
                );
                if response.hovered() {
                    ui.painter().rect_filled(rect, CornerRadius::same(12), alpha(INK, 5));
                }
                let mut child = ui.new_child(
                    UiBuilder::new()
                        .max_rect(rect.shrink2(Vec2::new(6.0, 6.0)))
                        .layout(Layout::left_to_right(Align::Center)),
                );
                widgets::agent_avatar(&mut child, agent, 36.0);
                child.add_space(10.0);
                let right_w = 78.0;
                let text_w = (child.available_width() - right_w).max(80.0);
                child.vertical(|ui| {
                    ui.set_width(text_w);
                    ui.label(
                        RichText::new(&agent.name)
                            .font(font(13.8))
                            .color(INK),
                    );
                    ui.label(
                        RichText::new(truncate(&agent.tagline, 22))
                            .font(font(11.0))
                            .color(FAINT),
                    );
                });
                child.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let status_color = widgets::agent_status_color(agent.status);
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            let (dot_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                            ui.painter().circle_filled(dot_rect.center(), 3.2, status_color);
                            ui.label(
                                RichText::new(widgets::agent_status_label(agent.status))
                                    .font(font(11.2))
                                    .color(mix(status_color, INK, 0.2)),
                            );
                        });
                        let seen = agent
                            .last_seen
                            .as_deref()
                            .map(relative_time)
                            .unwrap_or_else(|| "尚未连接".into());
                        ui.label(RichText::new(seen).font(font(10.2)).color(FAINT));
                    });
                });
                if response.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if response.clicked() {
                    app.page = Page::Agents;
                }
                if index + 1 < state.agents.len() {
                    ui.add_space(4.0);
                }
                let _ = hovered;
            }
        });
}

fn inbox_card(app: &mut TrellisApp, ui: &mut Ui, state: &AppState) {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::same(18))
        .shadow(soft_shadow())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("记忆收件箱").font(font(17.5)).color(INK));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    widgets::badge(
                        ui,
                        &format!("{} 条待确认", state.inbox.len()),
                        if state.inbox.is_empty() { MUTED } else { mix(TERRA, INK, 0.2) },
                        if state.inbox.is_empty() { SURFACE_2 } else { TERRA_SOFT },
                    );
                });
            });
            ui.add_space(10.0);
            if state.inbox.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("收件箱已经清空。")
                        .font(display(18.0))
                        .color(INK),
                );
                ui.add_space(3.0);
                ui.label(
                    RichText::new("Agent 新回传的偏好、决策或任务建议会安静地出现在这里。")
                        .font(font(12.0))
                        .color(MUTED),
                );
                ui.add_space(10.0);
            } else {
                for (index, item) in state.inbox.iter().take(3).enumerate() {
                    inbox_row(app, ui, state, item);
                    if index + 1 < state.inbox.len().min(3) {
                        ui.add_space(2.0);
                        widgets::hairline(ui);
                        ui.add_space(8.0);
                    }
                }
            }
        });
}

fn inbox_row(app: &mut TrellisApp, ui: &mut Ui, state: &AppState, item: &InboxItem) {
    let agent = state.agents.iter().find(|agent| agent.id == item.agent_id);
    let (kind_label, kind_fg, kind_bg) = widgets::inbox_kind_style(item.kind);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        widgets::badge_with_dot(ui, kind_label, kind_fg, kind_bg, None);
        if let Some(agent) = agent {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(17.0), Sense::hover());
            widgets::paint_agent_avatar(
                ui.painter(),
                rect,
                color(&agent.accent),
                &agent.name,
            );
            ui.label(RichText::new(&agent.name).font(font(10.8)).color(MUTED));
        } else if item.agent_id == "assistant" {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(17.0), Sense::hover());
            widgets::paint_agent_avatar(ui.painter(), rect, TERRA, "内");
            ui.label(RichText::new("内嵌助手").font(font(10.8)).color(MUTED));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(relative_time(&item.created_at))
                    .font(font(10.2))
                    .color(FAINT),
            );
        });
    });
    ui.add_space(4.0);
    ui.add(
        Label::new(RichText::new(&item.title).font(font(13.5)).color(INK))
            .wrap()
            .selectable(false),
    );
    ui.add_space(2.0);
    widgets::label_wrapped(ui, &item.summary, 11.6, MUTED);
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let accept_label = match item.kind {
            InboxKind::Memory => "保留",
            InboxKind::Proposal => "采纳",
            InboxKind::Progress => "确认",
        };
        if widgets::small_button(ui, accept_label, ButtonKind::Primary).clicked() {
            app.send(HubCommand::ResolveInbox {
                inbox_id: item.id.clone(),
                accepted: true,
                project_id: state.projects.first().map(|project| project.id.clone()),
            });
        }
        if widgets::small_button(
            ui,
            if item.kind == InboxKind::Proposal { "略过" } else { "忽略" },
            ButtonKind::Ghost,
        )
        .clicked()
        {
            app.send(HubCommand::ResolveInbox {
                inbox_id: item.id.clone(),
                accepted: false,
                project_id: state.projects.first().map(|project| project.id.clone()),
            });
        }
        if let Some(task_id) = &item.task_id {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(format!("关联 {task_id}")).font(font(10.0)).color(FAINT));
            });
        }
    });
    ui.add_space(6.0);
}
