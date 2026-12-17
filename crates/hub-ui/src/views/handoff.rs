use crate::icons::{self, Icon};
use crate::theme::*;
use crate::widgets;
use crate::{Page, TrellisApp};
use eframe::egui::{
    self, Align, CornerRadius, CursorIcon, Label, Layout, Margin, Rect, Response,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2,
};
use hub_core::{AppState, InboxItem, Priority, Task, TaskEvent, TaskStatus};
use serde_json::Value;
use std::time::Instant;

pub fn show(app: &mut TrellisApp, ui: &mut Ui, state: &AppState) {
    let query = app.search.trim().to_lowercase();
    let mut active: Vec<&Task> = state
        .tasks
        .iter()
        .filter(|task| task.status != TaskStatus::Done)
        .filter(|task| {
            if query.is_empty() {
                return true;
            }
            let haystack = format!(
                "{} {} {}",
                task.title,
                task.summary,
                task.next_action.as_deref().unwrap_or_default()
            )
            .to_lowercase();
            haystack.contains(&query)
        })
        .collect();
    active.sort_by(|a, b| {
        needs_attention(b)
            .cmp(&needs_attention(a))
            .then_with(|| priority_rank(a).cmp(&priority_rank(b)))
            .then_with(|| a.lane_order.cmp(&b.lane_order))
    });
    let selection_valid = app
        .selected_handoff_task
        .as_ref()
        .is_some_and(|id| active.iter().any(|task| &task.id == id));
    if !selection_valid {
        app.selected_handoff_task = active.first().map(|task| task.id.clone());
    }

    ScrollArea::vertical()
        .id_salt("handoff-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_space(10.0);
            let total = ui.available_width();
            let right_w = 196.0;
            widgets::two_col(
                ui,
                total - right_w - 16.0,
                right_w,
                16.0,
                |ui| {
                    crate::views::page_heading(
                        ui,
                        "交接包",
                        "把正在推进的任务整理成一份可复制、可追溯的交接摘要。Agent 可以替换，任务上下文不用重讲。",
                    );
                },
                |ui| {
                    ui.with_layout(Layout::top_down(Align::Max), |ui| {
                        widgets::badge_with_dot(
                            ui,
                            "本地生成",
                            mix(GOLD, INK, 0.25),
                            GOLD_SOFT,
                            Some(GOLD),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("不调用模型 · 可直接复制")
                                .font(font(10.4))
                                .color(FAINT),
                        );
                    });
                },
            );
            ui.add_space(14.0);

            if active.is_empty() {
                egui::Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(20))
                    .inner_margin(Margin::same(24))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(if query.is_empty() {
                                "现在没有需要交接的任务"
                            } else {
                                "没有匹配的交接任务"
                            })
                            .font(display(22.0))
                            .color(INK),
                        );
                        ui.add_space(6.0);
                        widgets::label_wrapped(
                            ui,
                            if query.is_empty() {
                                "当任务进入待办、进行中或待验收时，这里会生成给下一位执行者的交接包。"
                            } else {
                                "试试更短的关键词，或到任务看板查看已完成任务。"
                            },
                            12.0,
                            MUTED,
                        );
                        ui.add_space(14.0);
                        if widgets::pill_button(
                            ui,
                            "打开任务看板",
                            widgets::ButtonKind::Secondary,
                            Some(Icon::ArrowRight),
                        )
                        .clicked()
                        {
                            app.page = Page::Tasks;
                        }
                    });
                ui.add_space(28.0);
                return;
            }

            let total = ui.available_width();
            let left_w = (total * 0.33).clamp(286.0, 360.0);
            let right_w = total - left_w - 18.0;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(left_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(left_w);
                        task_list(app, ui, state, &active);
                    },
                );
                ui.add_space(18.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(right_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(right_w);
                        packet_panel(app, ui, state, &active);
                    },
                );
            });
            ui.add_space(28.0);
        });
}

fn task_list(app: &mut TrellisApp, ui: &mut Ui, state: &AppState, active: &[&Task]) {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("交接任务")
                        .font(font(15.0))
                        .color(INK),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    widgets::badge(ui, &active.len().to_string(), MUTED, alpha(INK, 7));
                });
            });
            ui.add_space(4.0);
            widgets::label_wrapped(
                ui,
                "选择一个任务，右侧会生成可直接发给下一位 Agent 的交接摘要。",
                11.0,
                MUTED,
            );
            ui.add_space(10.0);
            for task in active {
                let selected = app
                    .selected_handoff_task
                    .as_deref()
                    .is_some_and(|id| id == task.id);
                let response = task_row(ui, state, task, selected);
                if response.clicked() {
                    app.selected_handoff_task = Some(task.id.clone());
                }
                ui.add_space(4.0);
            }
        });
}

fn task_row(ui: &mut Ui, state: &AppState, task: &Task, selected: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), 70.0),
        Sense::click(),
    );
    let hovered = response.hovered();
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, CornerRadius::same(13), alpha(TERRA, 18));
        painter.rect_stroke(
            rect,
            CornerRadius::same(13),
            Stroke::new(1.0, alpha(TERRA, 115)),
            StrokeKind::Inside,
        );
    } else if hovered {
        painter.rect_filled(rect, CornerRadius::same(13), alpha(INK, 5));
    }
    let branch = branch_by_id(&state.branches, &task.branch_id);
    let accent = branch
        .map(|branch| color(&branch.color))
        .unwrap_or(MINT_DARK);
    painter.circle_filled(
        egui::Pos2::new(rect.left() + 19.0, rect.top() + 26.0),
        4.5,
        accent,
    );
    painter.text(
        egui::Pos2::new(rect.left() + 31.0, rect.top() + 21.0),
        egui::Align2::LEFT_CENTER,
        truncate(&task.title, 19),
        font(12.6),
        INK,
    );
    let subtitle = format!(
        "{} · {}",
        task.status.label(),
        branch.map(|branch| branch.name.as_str()).unwrap_or("未归属")
    );
    painter.text(
        egui::Pos2::new(rect.left() + 31.0, rect.top() + 43.0),
        egui::Align2::LEFT_CENTER,
        truncate(&subtitle, 27),
        font(10.2),
        MUTED,
    );
    painter.text(
        egui::Pos2::new(rect.right() - 12.0, rect.top() + 21.0),
        egui::Align2::RIGHT_CENTER,
        task.status.label(),
        font(10.2),
        status_color(task.status),
    );
    painter.text(
        egui::Pos2::new(rect.right() - 12.0, rect.top() + 43.0),
        egui::Align2::RIGHT_CENTER,
        format!("{}%", task.progress),
        font(10.2),
        FAINT,
    );
    if selected || hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

fn packet_panel(
    app: &mut TrellisApp,
    ui: &mut Ui,
    state: &AppState,
    active: &[&Task],
) {
    let selected = app
        .selected_handoff_task
        .as_ref()
        .and_then(|id| active.iter().find(|task| &task.id == id))
        .copied();
    let Some(task) = selected else {
        return;
    };
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(22))
        .inner_margin(Margin::same(22))
        .shadow(soft_shadow())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                ui.painter()
                    .circle_filled(rect.center(), 20.0, alpha(TERRA, 22));
                icons::paint(
                    ui.painter(),
                    Rect::from_center_size(rect.center(), Vec2::splat(18.0)),
                    Icon::Branch,
                    TERRA,
                );
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    widgets::eyebrow(ui, "HANDOFF PACKET");
                    ui.label(RichText::new(&task.title).font(font(18.0)).color(INK));
                });
            });
            ui.add_space(12.0);
            let branch = branch_by_id(&state.branches, &task.branch_id);
            ui.horizontal_wrapped(|ui| {
                widgets::badge(ui, task.status.label(), INK, status_soft(task.status));
                if let Some(branch) = branch {
                    widgets::badge(ui, &branch.name, mix(SAGE, INK, 0.3), alpha(SURFACE_2, 230));
                }
                let driver = task
                    .driver_agent
                    .as_deref()
                    .and_then(|id| state.agents.iter().find(|agent| agent.id == id));
                widgets::badge(
                    ui,
                    &match driver {
                        Some(agent) => format!("执行者 · {}", agent.name),
                        None => "未认领".to_string(),
                    },
                    MUTED,
                    alpha(INK, 6),
                );
            });
            ui.add_space(16.0);
            section_label(ui, "任务摘要");
            ui.add(
                Label::new(RichText::new(&task.summary).font(font(12.8)).color(TEXT))
                    .wrap()
                    .selectable(true),
            );
            ui.add_space(14.0);
            egui::Frame::new()
                .fill(alpha(TERRA, 12))
                .stroke(Stroke::new(1.0, alpha(TERRA, 42)))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(13))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    section_label(ui, "下一步");
                    ui.add(
                        Label::new(
                            RichText::new(task.next_action.as_deref().unwrap_or("还没有写明下一步；交接前建议补充。"))
                                .font(font(13.2))
                                .color(INK),
                        )
                        .wrap()
                        .selectable(true),
                    );
                });
            let dependencies: Vec<&Task> = state
                .task_dependencies
                .iter()
                .filter(|dependency| dependency.task_id == task.id)
                .filter_map(|dependency| {
                    state
                        .tasks
                        .iter()
                        .find(|candidate| candidate.id == dependency.depends_on_task_id)
                })
                .collect();
            if !dependencies.is_empty() {
                ui.add_space(14.0);
                section_label(ui, "前置依赖");
                for dependency in dependencies {
                    let done = dependency.status == TaskStatus::Done;
                    let (label, fg, bg, dot) = if done {
                        ("已完成", MINT_DARK, MINT_SOFT, Some(MINT_DARK))
                    } else {
                        ("等待中", mix(TERRA, INK, 0.2), TERRA_SOFT, Some(TERRA))
                    };
                    ui.horizontal(|ui| {
                        widgets::badge_with_dot(ui, label, fg, bg, dot);
                        ui.add(
                            Label::new(
                                RichText::new(&dependency.title)
                                    .font(font(11.4))
                                    .color(TEXT),
                            )
                            .wrap()
                            .selectable(true),
                        );
                    });
                    ui.add_space(3.0);
                }
                widgets::label_wrapped(
                    ui,
                    "前置任务未完成时，Agent 认领本任务会被拒绝。",
                    10.2,
                    FAINT,
                );
            }
            let updates = task_updates(state, task);
            if !updates.is_empty() {
                ui.add_space(16.0);
                section_label(ui, "最近进展");
                for event in updates.iter().take(4) {
                    let (meta, body) = update_text(state, event);
                    ui.label(
                        RichText::new(format!("{} · {}", meta, relative_time(&event.at)))
                            .font(font(10.0))
                            .color(FAINT),
                    );
                    ui.add(
                        Label::new(RichText::new(body).font(font(11.4)).color(TEXT))
                            .wrap()
                            .selectable(true),
                    );
                    ui.add_space(5.0);
                }
            }
            if task.blocked || task.blocked_reason.is_some() || task.waiting_on.is_some() {
                ui.add_space(14.0);
                egui::Frame::new()
                    .fill(alpha(DANGER, 10))
                    .stroke(Stroke::new(1.0, alpha(DANGER, 35)))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(Margin::same(13))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        section_label(ui, "卡点");
                        if let Some(reason) = &task.blocked_reason {
                            ui.add(
                                Label::new(RichText::new(reason).font(font(12.4)).color(TEXT))
                                    .wrap()
                                    .selectable(true),
                            );
                        } else {
                            ui.label(RichText::new("任务被标记为阻塞。").font(font(12.4)).color(TEXT));
                        }
                        if let Some(waiting_on) = &task.waiting_on {
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(format!("等待：{waiting_on}"))
                                    .font(font(11.4))
                                    .color(MUTED),
                            );
                        }
                    });
            }

            let inbox: Vec<&InboxItem> = state
                .inbox
                .iter()
                .filter(|item| item.task_id.as_deref() == Some(task.id.as_str()))
                .collect();
            if !inbox.is_empty() {
                ui.add_space(16.0);
                section_label(ui, "收件箱待确认");
                for item in inbox.iter().take(4) {
                    ui.horizontal_wrapped(|ui| {
                        widgets::badge(ui, item.kind.label(), MUTED, alpha(INK, 6));
                        ui.add(
                            Label::new(
                                RichText::new(&item.title)
                                    .font(font(11.6))
                                    .color(TEXT),
                            )
                            .wrap()
                            .selectable(true),
                        );
                    });
                    ui.add_space(3.0);
                }
            }
            ui.add_space(16.0);
            section_label(ui, "交接约定");
            for line in [
                "先阅读摘要、下一步、阻塞原因和收件箱建议。",
                "确认用户没有锁定结论后，再认领任务。",
                "关键节点回传进度，不要只依赖旧会话中的记忆。",
                "新的决策、未决问题与证据交给收件箱。",
            ] {
                ui.horizontal(|ui| {
                    icons::paint(
                        ui.painter(),
                        Rect::from_center_size(
                            egui::Pos2::new(ui.cursor().left() + 5.0, ui.cursor().top() + 8.0),
                            Vec2::splat(11.0),
                        ),
                        Icon::Check,
                        MINT_DARK,
                    );
                    ui.add_space(14.0);
                    ui.label(RichText::new(line).font(font(11.2)).color(MUTED));
                });
                ui.add_space(2.0);
            }
            ui.add_space(10.0);
            egui::Frame::new()
                .fill(SURFACE_2)
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(11))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        Label::new(
                            RichText::new("连续性规则：不要依赖上一位 Agent 的对话记录。如果这里缺少继续工作所需的事实，请通过收件箱或直接向用户询问补齐，而不是猜测。")
                                .font(font(10.8))
                                .color(MUTED),
                        )
                        .wrap()
                        .selectable(false),
                    );
                });
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                if widgets::pill_button(
                    ui,
                    "复制交接包",
                    widgets::ButtonKind::Primary,
                    Some(Icon::Copy),
                )
                .clicked()
                {
                    ui.ctx().copy_text(packet_text(state, task));
                    app.toast = Some((
                        "交接包已复制，可以直接发给下一位执行者".to_string(),
                        Instant::now(),
                    ));
                }
                ui.add_space(8.0);
                if widgets::pill_button(
                    ui,
                    "打开任务看板",
                    widgets::ButtonKind::Secondary,
                    Some(Icon::ArrowUpRight),
                )
                .clicked()
                {
                    app.selected_branch = Some(task.branch_id.clone());
                    app.page = Page::Tasks;
                }
            });
            ui.add_space(8.0);
            ui.label(
                RichText::new(format!(
                    "本地生成 · 更新于 {} · 来源：{}",
                    relative_time(&task.updated_at),
                    task.provenance.as_deref().unwrap_or("Hub")
                ))
                .font(font(10.0))
                .color(FAINT),
            );
        });
}

fn section_label(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .font(font(10.6))
            .color(FAINT)
            .strong(),
    );
    ui.add_space(4.0);
}

fn task_updates<'a>(state: &'a AppState, task: &Task) -> Vec<&'a TaskEvent> {
    state
        .task_events
        .iter()
        .filter(|event| event.subject == task.id)
        .take(4)
        .collect()
}

fn actor_name(state: &AppState, actor: &str) -> String {
    match actor {
        "user" => "你".to_string(),
        "hub" => "Hub".to_string(),
        "assistant" => "内嵌助手".to_string(),
        other => state
            .agents
            .iter()
            .find(|agent| agent.id == other)
            .map(|agent| agent.name.clone())
            .unwrap_or_else(|| other.to_string()),
    }
}

fn update_text(state: &AppState, event: &TaskEvent) -> (String, String) {
    let actor = actor_name(state, &event.actor);
    match event.kind.as_str() {
        "mcp.report_progress" => {
            let detail = event
                .detail
                .as_deref()
                .and_then(|text| serde_json::from_str::<Value>(text).ok());
            let status = detail
                .as_ref()
                .and_then(|value| value.get("status"))
                .and_then(Value::as_str)
                .map(|status| match status {
                    "todo" => "待办",
                    "doing" => "进行中",
                    "review" => "待验收",
                    "blocked" => "阻塞",
                    "done" => "已完成",
                    other => other,
                })
                .unwrap_or("进度更新");
            let progress = detail
                .as_ref()
                .and_then(|value| value.get("progress"))
                .and_then(Value::as_u64)
                .map(|progress| format!("{progress}%"))
                .unwrap_or_default();
            let body = detail
                .as_ref()
                .and_then(|value| value.get("summary"))
                .and_then(Value::as_str)
                .filter(|summary| !summary.trim().is_empty())
                .map(str::to_string)
                .or_else(|| event.detail.clone())
                .unwrap_or_else(|| "回传了任务进度".to_string());
            let meta = if progress.is_empty() {
                format!("{actor} · {status}")
            } else {
                format!("{actor} · {status} · {progress}")
            };
            (meta, body)
        }
        other => {
            let kind = match other {
                "task.create" => "创建任务",
                "task.move" => "移动任务",
                "task.update" => "编辑任务",
                "task.release" => "释放执行者",
                "task.dependency.add" | "task.dependency.remove" | "task.dependency.update" => {
                    "任务依赖"
                }
                "mcp.claim_task" => "认领任务",
                "mcp.release_task" => "释放任务",
                _ => "任务更新",
            };
            (
                format!("{actor} · {kind}"),
                event
                    .detail
                    .clone()
                    .unwrap_or_else(|| format!("{kind}")),
            )
        }
    }
}

fn packet_text(state: &AppState, task: &Task) -> String {
    let branch = branch_by_id(&state.branches, &task.branch_id);
    let driver = task
        .driver_agent
        .as_deref()
        .and_then(|id| state.agents.iter().find(|agent| agent.id == id));
    let mut out = String::new();
    out.push_str(&format!("# 交接包 · {}\n\n", task.title));
    out.push_str(&format!(
        "状态：{} ｜ 进度：{}% ｜ 优先级：{}\n",
        task.status.label(),
        task.progress,
        task.priority.label()
    ));
    if let Some(branch) = branch {
        out.push_str(&format!("工作线：{}\n", branch.name));
    }
    out.push_str(&format!(
        "执行者：{}\n",
        driver
            .map(|agent| agent.name.as_str())
            .unwrap_or("未认领")
    ));
    out.push_str(&format!("摘要：{}\n", task.summary));
    if let Some(next) = &task.next_action {
        out.push_str(&format!("下一步：{next}\n"));
    }
    if let Some(due) = &task.due {
        out.push_str(&format!("截止：{due}\n"));
    }
    if task.blocked || task.blocked_reason.is_some() {
        out.push_str(&format!(
            "阻塞：{}\n",
            task.blocked_reason.as_deref().unwrap_or("有阻塞，原因未填写")
        ));
    }
    if let Some(waiting_on) = &task.waiting_on {
        out.push_str(&format!("等待：{waiting_on}\n"));
    }
    let dependencies: Vec<&Task> = state
        .task_dependencies
        .iter()
        .filter(|dependency| dependency.task_id == task.id)
        .filter_map(|dependency| {
            state
                .tasks
                .iter()
                .find(|candidate| candidate.id == dependency.depends_on_task_id)
        })
        .collect();
    if !dependencies.is_empty() {
        out.push_str("\n## 前置依赖\n");
        for dependency in dependencies {
            out.push_str(&format!("- {}（{}）\n", dependency.title, dependency.status.label()));
        }
    }
    let updates = task_updates(state, task);
    if !updates.is_empty() {
        out.push_str("\n## 最近进展\n");
        for event in updates {
            let (meta, body) = update_text(state, event);
            out.push_str(&format!("- {}（{}）：{}\n", meta, relative_time(&event.at), body));
        }
    }
    let inbox: Vec<&InboxItem> = state
        .inbox
        .iter()
        .filter(|item| item.task_id.as_deref() == Some(task.id.as_str()))
        .collect();
    if !inbox.is_empty() {
        out.push_str("\n## 收件箱待确认\n");
        for item in inbox {
            out.push_str(&format!("- [{}] {}：{}\n", item.kind.label(), item.title, item.summary));
        }
    }
    out.push_str(
        "\n## 交接约定\n- 先阅读摘要、下一步、阻塞原因和收件箱建议。\n- 确认用户没有锁定结论后，再认领任务。\n- 关键节点回传进度，不要只依赖旧会话中的记忆。\n- 新的决策、未决问题与证据交给 Hub 收件箱。\n\n连续性规则：不要依赖上一位 Agent 的对话记录。如果这里缺少继续工作所需的事实，请通过 `submit_memory` 或直接向用户询问补齐，而不是猜测。\n",
    );
    out
}

fn priority_rank(task: &Task) -> i32 {
    match task.priority {
        Priority::Urgent => 0,
        Priority::High => 1,
        Priority::Medium => 2,
        Priority::Low => 3,
    }
}
