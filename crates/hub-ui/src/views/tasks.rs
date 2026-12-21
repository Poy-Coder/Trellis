use crate::api::HubCommand;
use crate::icons::{self, Icon};
use crate::theme::*;
use crate::widgets;
use crate::TrellisApp;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Id, Label, LayerId, Layout, Margin,
    Order, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};
use hub_core::{AppState, Branch, Priority, Task, TaskStatus};

pub fn show(app: &mut TrellisApp, ui: &mut Ui, state: &AppState) {
    if let Some(selected) = &app.selected_branch {
        if !state.branches.iter().any(|branch| &branch.id == selected) {
            app.selected_branch = None;
        }
    }
    ScrollArea::vertical()
        .id_salt("tasks-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_space(10.0);
            let header_width = ui.available_width();
            let action_width = 140.0;
            widgets::two_col(
                ui,
                header_width - action_width - 16.0,
                action_width,
                16.0,
                |ui| {
                    crate::views::page_heading(
                        ui,
                        "任务看板",
                        "拖动卡片改变状态，工作线的进度会跟着更新。Agent 可以更换，任务和上下文留在这里。",
                    );
                },
                |ui| {
                    ui.with_layout(Layout::top_down(Align::Max), |ui| {
                        if widgets::small_button(ui, "新建任务", widgets::ButtonKind::Primary)
                            .on_hover_text("创建一条本地任务，之后可以认领或交给 Agent 推进")
                            .clicked()
                        {
                            app.open_new_task(state);
                        }
                    });
                },
            );
            ui.add_space(14.0);
            let total = ui.available_width();
            let rail_w = if total >= 980.0 { 196.0 } else { 174.0 };
            let gap = 18.0;
            let board_w = total - rail_w - gap;
            widgets::split_two(
                ui,
                rail_w,
                board_w,
                gap,
                |rail_ui, board_ui| {
                    rail(app, rail_ui, state);
                    board(app, board_ui, state, board_w);
                },
            );
            ui.add_space(30.0);
        });
}

fn rail(app: &mut TrellisApp, ui: &mut Ui, state: &AppState) {
    ui.horizontal(|ui| {
        if widgets::small_button(ui, "新建工作线", widgets::ButtonKind::Secondary)
            .on_hover_text("为当前项目增加一条新的任务轨道")
            .clicked()
        {
            app.open_new_branch(state);
        }
        if app.selected_branch.is_some() {
            ui.add_space(4.0);
            if widgets::small_button(ui, "编辑", widgets::ButtonKind::Secondary)
                .on_hover_text("编辑或删除当前选中的工作线")
                .clicked()
            {
                app.open_edit_branch(state);
            }
        }
    });
    ui.add_space(8.0);
    let active_all = state
        .tasks
        .iter()
        .filter(|task| task.status != TaskStatus::Done)
        .count();
    let selected_all = app.selected_branch.is_none();
    let response = rail_all_row(ui, active_all, selected_all);
    if response.clicked() {
        app.selected_branch = None;
    }
    ui.add_space(8.0);
    for branch in &state.branches {
        let selected = app.selected_branch.as_deref() == Some(branch.id.as_str());
        let response = rail_branch_row(ui, state, branch, selected);
        if response.clicked() {
            app.selected_branch = Some(branch.id.clone());
        }
        ui.add_space(8.0);
    }
    ui.add_space(6.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 88.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(16), alpha(SURFACE_2, 180));
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(16),
        Stroke::new(1.0, alpha(BORDER, 160)),
        StrokeKind::Inside,
    );
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink(14.0))
            .layout(Layout::top_down(Align::Min)),
    );
    icons::paint(
        child.painter(),
        Rect::from_min_size(child.cursor().left_top(), Vec2::splat(15.0)),
        Icon::Branch,
        SAGE,
    );
    child.add_space(22.0);
    child.label(
        RichText::new("拖动卡片")
            .font(font(12.0))
            .color(TEXT),
    );
    child.add_space(3.0);
    child.add(
        Label::new(
            RichText::new("把任务拖到另一列，状态与工作线进度会立即联动。")
                .font(font(10.7))
                .color(MUTED),
        )
        .wrap()
        .selectable(false),
    );
}

fn rail_all_row(ui: &mut Ui, count: usize, selected: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 42.0), Sense::click());
    let hovered =
        ui.ctx()
            .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.12);
    let painter = ui.painter();
    if selected {
        painter.add(tiny_shadow().as_shape(rect, CornerRadius::same(13)));
        painter.rect_filled(rect, CornerRadius::same(13), SURFACE);
        painter.rect_stroke(
            rect,
            CornerRadius::same(13),
            Stroke::new(1.0, alpha(BORDER_STRONG, 160)),
            StrokeKind::Inside,
        );
    } else if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(13), alpha(INK, 5));
    }
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(12.0, 6.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    icons::paint(
        child.painter(),
        Rect::from_center_size(Pos2::new(child.cursor().left() + 8.0, rect.center().y), Vec2::splat(16.0)),
        Icon::Folder,
        if selected { INK } else { MUTED },
    );
    child.add_space(22.0);
    child.label(
        RichText::new("全部任务")
            .font(font(12.8))
            .color(if selected { INK } else { TEXT }),
    );
    child.with_layout(Layout::right_to_left(Align::Center), |ui| {
        widgets::badge(
            ui,
            &count.to_string(),
            if selected { mix(SAGE, INK, 0.25) } else { MUTED },
            if selected { MINT_SOFT } else { alpha(INK, 7) },
        );
    });
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let _ = hovered;
    response
}

fn rail_branch_row(ui: &mut Ui, state: &AppState, branch: &Branch, selected: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 56.0), Sense::click());
    let hovered =
        ui.ctx()
            .animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.12);
    let painter = ui.painter();
    if selected {
        painter.add(tiny_shadow().as_shape(rect, CornerRadius::same(14)));
        painter.rect_filled(rect, CornerRadius::same(14), SURFACE);
        painter.rect_stroke(
            rect,
            CornerRadius::same(14),
            Stroke::new(1.0, alpha(BORDER_STRONG, 160)),
            StrokeKind::Inside,
        );
    } else if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(14), alpha(INK, 5));
    }
    let branch_color = color(&branch.color);
    let progress = branch_progress(&state.tasks, &branch.id);
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(13.0, 9.0)))
            .layout(Layout::top_down(Align::Min)),
    );
    child.horizontal(|ui| {
        let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
        ui.painter().circle_filled(dot.center(), 3.4, branch_color);
        ui.label(
            RichText::new(&branch.name)
                .font(font(12.6))
                .color(if selected { INK } else { TEXT }),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{}%", (progress * 100.0).round() as i32))
                    .font(font(10.3))
                    .color(mix(branch_color, INK, 0.35)),
            );
        });
    });
    child.add_space(6.0);
    widgets::progress_bar(&mut child, ("rail", &branch.id), progress, branch_color, 5.0);
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let _ = hovered;
    response
}

fn lane_fill(status: TaskStatus) -> Color32 {
    match status {
        TaskStatus::Todo => Color32::from_rgb(246, 242, 234),
        TaskStatus::Doing => Color32::from_rgb(248, 242, 233),
        TaskStatus::Review => Color32::from_rgb(246, 241, 230),
        TaskStatus::Done => Color32::from_rgb(241, 243, 235),
        TaskStatus::Shelved => Color32::from_rgb(239, 242, 249),
        TaskStatus::Abandoned => Color32::from_rgb(241, 241, 240),
    }
}

fn board(app: &mut TrellisApp, ui: &mut Ui, state: &AppState, board_w: f32) {
    let col_gap = 12.0;
    let col_w = ((board_w - col_gap * 3.0) / 4.0).max(150.0);
    let lane_min_height = (ui.ctx().content_rect().height() - 252.0).clamp(380.0, 760.0);
    let query = app.search.trim().to_lowercase();
    let mut lane_rects: Vec<(TaskStatus, Rect)> = Vec::new();

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (index, status) in TaskStatus::ALL.into_iter().enumerate() {
            if index > 0 {
                ui.add_space(col_gap);
            }
            ui.allocate_ui_with_layout(
                Vec2::new(col_w, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(col_w);
                    let lane_tasks: Vec<&Task> = state
                        .tasks
                        .iter()
                        .filter(|task| task.status == status)
                        .filter(|task| {
                            app.selected_branch
                                .as_deref()
                                .is_none_or(|id| task.branch_id == id)
                        })
                        .filter(|task| {
                            query.is_empty()
                                || task.title.to_lowercase().contains(&query)
                                || task.summary.to_lowercase().contains(&query)
                                || task
                                    .next_action
                                    .as_deref()
                                    .is_some_and(|text| text.to_lowercase().contains(&query))
                                || task.labels.iter().any(|label| label.to_lowercase().contains(&query))
                        })
                        .collect();
                    let frame_response = egui::Frame::new()
                        .fill(lane_fill(status))
                        .stroke(Stroke::new(1.0, alpha(BORDER_STRONG, 110)))
                        .corner_radius(CornerRadius::same(20))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_min_width((col_w - 22.0).max(90.0));
                            ui.set_min_height(lane_min_height);
                            lane_header(ui, status, lane_tasks.len());
                            ui.add_space(9.0);
                            if lane_tasks.is_empty() {
                                empty_lane(ui);
                            } else {
                                for (task_index, task) in lane_tasks.iter().enumerate() {
                                    let response = task_card(app, ui, state, task);
                                    if response.clicked() {
                                        app.open_task_edit(state, task);
                                    }
                                    if task_index + 1 < lane_tasks.len() {
                                        ui.add_space(8.0);
                                    }
                                }
                            }
                        });
                    lane_rects.push((status, frame_response.response.rect));
                },
            );
        }
    });

    let pointer = ui.ctx().input(|i| i.pointer.interact_pos());
    let released = ui.ctx().input(|i| i.pointer.any_released());
    if released {
        if let Some(task_id) = app.drag_task.take() {
            if let Some(position) = pointer {
                if let Some((status, _)) = lane_rects
                    .iter()
                    .find(|(_, rect)| rect.contains(position))
                {
                    if let Some(task) = state.tasks.iter().find(|task| task.id == task_id) {
                        if task.status != *status {
                            app.send(HubCommand::MoveTask {
                                task_id,
                                status: *status,
                            });
                        }
                    }
                }
            }
        }
        return;
    }

    let Some(task_id) = app.drag_task.clone() else {
        return;
    };
    let Some(position) = pointer else {
        return;
    };
    let Some(task) = state.tasks.iter().find(|task| task.id == task_id) else {
        return;
    };
    let target = lane_rects
        .iter()
        .find(|(_, rect)| rect.contains(position))
        .map(|(status, rect)| (*status, *rect));
    let painter = ui
        .ctx()
        .layer_painter(LayerId::new(
            Order::Foreground,
            Id::unique("trellis-drag-overlay"),
        ));
    if let Some((status, rect)) = target {
        let accent = status_color(status);
        painter.rect_filled(rect, CornerRadius::same(20), alpha(accent, 10));
        painter.rect_stroke(
            rect,
            CornerRadius::same(20),
            Stroke::new(1.6, alpha(accent, 190)),
            StrokeKind::Inside,
        );
    }
    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    paint_drag_ghost(&painter, ui.ctx().content_rect(), position, state, task);
}

fn lane_header(ui: &mut Ui, status: TaskStatus, count: usize) {
    let accent = status_color(status);
    ui.horizontal(|ui| {
        let (dot, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
        ui.painter().circle_filled(dot.center(), 3.5, accent);
        ui.add_space(1.0);
        ui.label(
            RichText::new(status.label())
                .font(font(13.0))
                .color(INK),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            widgets::badge(
                ui,
                &count.to_string(),
                if count == 0 { FAINT } else { mix(accent, INK, 0.25) },
                if count == 0 { alpha(INK, 6) } else { alpha(accent, 24) },
            );
        });
    });
}

fn empty_lane(ui: &mut Ui) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 76.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(14), alpha(SURFACE, 65));
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(14),
        Stroke::new(1.0, alpha(BORDER_STRONG, 90)),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        "这一列暂时是空的",
        font(11.2),
        FAINT,
    );
}

fn task_card(
    app: &mut TrellisApp,
    ui: &mut Ui,
    state: &AppState,
    task: &Task,
) -> egui::Response {
    let branch = branch_by_id(&state.branches, &task.branch_id);
    let branch_color = branch.map(|b| color(&b.color)).unwrap_or(SAGE);
    let agent = task
        .driver_agent
        .as_deref()
        .and_then(|id| state.agents.iter().find(|agent| agent.id == id));
    let done = task.status == TaskStatus::Done;
    let waiting = task.blocked && task.waiting_on.as_deref().is_some_and(|w| w == "你" || w == "user");
    let waiting_dependencies: Vec<&Task> = state
        .task_dependencies
        .iter()
        .filter(|dependency| dependency.task_id == task.id)
        .filter_map(|dependency| {
            state
                .tasks
                .iter()
                .find(|candidate| candidate.id == dependency.depends_on_task_id)
        })
        .filter(|dependency| dependency.status != TaskStatus::Done)
        .collect();

    let id = ui.scope_id().with(("task", &task.id));
    let drag_response = ui
        .push_id(id, |ui| {
            let frame_response = egui::Frame::new()
                .fill(if done { SURFACE_2 } else { SURFACE })
                .stroke(Stroke::new(1.0, alpha(BORDER_STRONG, 125)))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(12))
                .shadow(tiny_shadow())
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if let Some(branch) = branch {
                            widgets::branch_chip(ui, &branch.name, &branch.color);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let pcol = priority_color(task.priority);
                            if task.priority != Priority::Medium {
                                ui.label(
                                    RichText::new(task.priority.label())
                                        .font(font(10.0))
                                        .color(mix(pcol, INK, 0.2)),
                                );
                            }
                            let (dot, _) =
                                ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                            ui.painter().circle_filled(dot.center(), 2.4, pcol);
                        });
                    });
                    ui.add_space(5.0);
                    let title_color = if done { mix(INK, MUTED, 0.35) } else { INK };
                    ui.add(
                        Label::new(
                            RichText::new(&task.title)
                                .font(font(14.0))
                                .color(title_color),
                        )
                        .wrap()
                        .selectable(false),
                    );
                    if task.blocked {
                        ui.add_space(6.0);
                        let (rect, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 22.0),
                            Sense::hover(),
                        );
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(8), GOLD_SOFT);
                        let mut child = ui.new_child(
                            UiBuilder::new()
                                .max_rect(rect.shrink2(Vec2::new(8.0, 3.0)))
                                .layout(Layout::left_to_right(Align::Center)),
                        );
                        icons::paint(
                            child.painter(),
                            Rect::from_center_size(
                                Pos2::new(child.cursor().left() + 6.0, rect.center().y),
                                Vec2::splat(11.0),
                            ),
                            Icon::Lock,
                            mix(GOLD, INK, 0.25),
                        );
                        child.add_space(16.0);
                        child.label(
                            RichText::new(if waiting {
                                task.blocked_reason
                                    .as_deref()
                                    .map(|reason| truncate(reason, 20))
                                    .unwrap_or_else(|| "等你拍板".into())
                            } else {
                                task.blocked_reason
                                    .as_deref()
                                    .map(|reason| truncate(reason, 20))
                                    .unwrap_or_else(|| "暂时阻塞".into())
                            })
                            .font(font(10.5))
                            .color(mix(GOLD, INK, 0.35)),
                        );
                    }
                    if let Some(next) = task.next_action.as_deref().filter(|_| !done) {
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            icons::paint(
                                ui.painter(),
                                Rect::from_center_size(
                                    Pos2::new(ui.cursor().left() + 6.0, ui.cursor().top() + 9.0),
                                    Vec2::splat(11.0),
                                ),
                                Icon::ArrowRight,
                                FAINT,
                            );
                            ui.add_space(15.0);
                            ui.add(
                                Label::new(
                                    RichText::new(truncate(next, 42))
                                        .font(font(11.2))
                                        .color(MUTED),
                                )
                                .wrap()
                                .selectable(false),
                            );
                        });
                    }
                    if !done && !waiting_dependencies.is_empty() {
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            icons::paint(
                                ui.painter(),
                                Rect::from_center_size(
                                    Pos2::new(ui.cursor().left() + 6.0, ui.cursor().top() + 9.0),
                                    Vec2::splat(11.0),
                                ),
                                Icon::Branch,
                                TERRA,
                            );
                            ui.add_space(15.0);
                            let names = waiting_dependencies
                                .iter()
                                .map(|dependency| dependency.title.as_str())
                                .collect::<Vec<_>>()
                                .join("、");
                            ui.add(
                                Label::new(
                                    RichText::new(format!("等待前置：{}", truncate(&names, 32)))
                                        .font(font(10.6))
                                        .color(mix(TERRA, INK, 0.2)),
                                )
                                .wrap()
                                .selectable(false),
                            );
                        });
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if let Some(agent) = agent {
                            widgets::agent_avatar(ui, agent, 18.0);
                            ui.label(
                                RichText::new(&agent.name)
                                    .font(font(10.5))
                                    .color(MUTED),
                            );
                        } else {
                            icons::paint(
                                ui.painter(),
                                Rect::from_center_size(
                                    Pos2::new(ui.cursor().left() + 7.0, ui.cursor().top() + 8.0),
                                    Vec2::splat(14.0),
                                ),
                                Icon::User,
                                FAINT,
                            );
                            ui.add_space(18.0);
                            ui.label(RichText::new("未分配").font(font(10.5)).color(FAINT));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if let Some(due) = &task.due {
                                if !done {
                                    ui.label(
                                        RichText::new(due)
                                            .font(font(10.2))
                                            .color(if waiting { TERRA } else { MUTED }),
                                    );
                                }
                            }
                        });
                    });
                    ui.add_space(7.0);
                    widgets::progress_bar(
                        ui,
                        ("card-progress", &task.id),
                        task.progress as f32 / 100.0,
                        if done { MINT_DARK } else { branch_color },
                        4.0,
                    );
                });
            let rect = frame_response.response.rect;
            let response = ui.interact(
                rect,
                ui.scope_id().with(("task-drag", &task.id)),
                Sense::click_and_drag(),
            );
            if response.hovered() && app.drag_task.is_none() {
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::same(14),
                    Stroke::new(1.0, alpha(branch_color, 140)),
                    StrokeKind::Inside,
                );
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            }
            if response.dragged() {
                app.drag_task = Some(task.id.clone());
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            }
            response
        })
        .inner;
    drag_response
}

fn paint_drag_ghost(
    painter: &egui::Painter,
    content_rect: Rect,
    pointer: Pos2,
    state: &AppState,
    task: &Task,
) {
    let width = 212.0;
    let height = 86.0;
    let mut x = pointer.x + 16.0;
    let mut y = pointer.y + 14.0;
    if x + width > content_rect.right() - 14.0 {
        x = pointer.x - width - 12.0;
    }
    if y + height > content_rect.bottom() - 14.0 {
        y = pointer.y - height - 12.0;
    }
    let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(width, height));
    let branch = branch_by_id(&state.branches, &task.branch_id);
    let accent = branch.map(|b| color(&b.color)).unwrap_or(TERRA);
    painter.add(soft_shadow().as_shape(rect, CornerRadius::same(15)));
    painter.rect_filled(rect, CornerRadius::same(15), SURFACE);
    painter.rect_stroke(
        rect,
        CornerRadius::same(15),
        Stroke::new(1.4, alpha(accent, 190)),
        StrokeKind::Inside,
    );
    let mut child = Rect::from_min_max(
        Pos2::new(rect.left() + 14.0, rect.top() + 12.0),
        Pos2::new(rect.right() - 14.0, rect.bottom() - 12.0),
    );
    if let Some(branch) = branch {
        painter.circle_filled(Pos2::new(child.left() + 4.0, child.top() + 7.0), 3.0, accent);
        painter.text(
            Pos2::new(child.left() + 12.0, child.top() + 7.0),
            Align2::LEFT_CENTER,
            &branch.name,
            font(10.5),
            MUTED,
        );
        child = child.translate(Vec2::new(0.0, 22.0));
    }
    painter.text(
        Pos2::new(child.left(), child.top() + 4.0),
        Align2::LEFT_TOP,
        truncate(&task.title, 24),
        font(13.2),
        INK,
    );
    painter.text(
        Pos2::new(child.left(), rect.bottom() - 20.0),
        Align2::LEFT_CENTER,
        format!("{}% · 拖到另一列更新状态", task.progress),
        font(10.0),
        FAINT,
    );
}
