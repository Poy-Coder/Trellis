use crate::api::HubCommand;
use crate::icons::{self, Icon};
use crate::theme::*;
use crate::widgets;
use crate::{Page, ToolTrace, TrellisApp};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Label, Layout, Margin,
    Pos2, Rect, RichText, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, Vec2,
};
use hub_core::{AppState, ChatMessage};
use std::time::Instant;

/// Collapsed dock height (a single ask bar).
pub(crate) const DOCK_COLLAPSED_H: f32 = 54.0;
/// Expanded dock height.
pub(crate) const DOCK_OPEN_H: f32 = 336.0;
/// Expanded dock height when the user enlarges it.
pub(crate) const DOCK_BIG_H: f32 = 560.0;

/// Tallest the dock can currently be. Shared with `dashboard.rs` so the
/// scrolling content reserves exactly the space the dock occupies.
pub(crate) fn dock_height(app: &TrellisApp) -> f32 {
    if !app.assistant_dock_open {
        DOCK_COLLAPSED_H
    } else if app.assistant_dock_big {
        DOCK_BIG_H
    } else {
        DOCK_OPEN_H
    }
}

const SUGGESTIONS: [(&str, &str); 3] = [
    (
        "提取所有任务",
        "提取所有任务：列出 Hub 里全部工作区的任务，按状态分组，并说明各自由谁推进。",
    ),
    (
        "按 Agent 梳理任务与待办",
        "按 Agent 梳理任务与待办：列出 MyAgents、DSH、Codex 在 Hub 里的任务（driver_agent 归属），以及各自记忆里值得跟进的事项。",
    ),
    (
        "把记忆里的待办提取成任务",
        "把记忆里的待办提取成任务：搜索记忆里明确提到、尚未完成的待办，去重后整理成任务放到当前工作区，并汇报创建了什么。",
    ),
];

/// 总览页底部的助手坞：收合时是一条提问栏，展开后是流式对话卡片。
pub fn dock(app: &mut TrellisApp, ui: &mut Ui, state: &AppState) {
    if app.assistant_dock_open {
        expanded(app, ui, state);
    } else {
        collapsed(app, ui);
    }
}

fn collapsed(app: &mut TrellisApp, ui: &mut Ui) {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), DOCK_COLLAPSED_H), Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    painter.add(soft_shadow().as_shape(rect, CornerRadius::same(17)));
    painter.rect_filled(
        rect,
        CornerRadius::same(17),
        if hovered {
            mix(SURFACE, SURFACE_2, 0.4)
        } else {
            SURFACE
        },
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(17),
        Stroke::new(1.0, BORDER),
        StrokeKind::Inside,
    );
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(18.0, 8.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    let (icon_rect, _) = child.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
    child
        .painter()
        .circle_filled(icon_rect.center(), 16.0, TERRA_SOFT);
    icons::paint(
        child.painter(),
        Rect::from_center_size(icon_rect.center(), Vec2::splat(16.0)),
        Icon::Sparkles,
        TERRA,
    );
    child.add_space(12.0);
    let hint = if app.assistant_busy {
        app.assistant_activity
            .clone()
            .unwrap_or_else(|| "正在回复…".to_string())
    } else if !app.assistant_messages.is_empty() {
        "继续和助手聊聊…".to_string()
    } else {
        "向助手提问…".to_string()
    };
    child.label(RichText::new(hint).font(font(13.0)).color(MUTED));
    child.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let (chev_rect, chev) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
        ui.painter().circle_filled(chev_rect.center(), 14.0, alpha(INK, 7));
        icons::paint(
            ui.painter(),
            Rect::from_center_size(chev_rect.center(), Vec2::splat(14.0)),
            Icon::ChevronUp,
            MUTED,
        );
        if chev.clicked() {
            app.assistant_dock_open = true;
            app.assistant_input_focus = true;
        }
    });
    if response.clicked() {
        app.assistant_dock_open = true;
        app.assistant_input_focus = true;
    }
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
}

fn expanded(app: &mut TrellisApp, ui: &mut Ui, state: &AppState) {
    let configured = model_ready(app);
    let height = dock_height(app);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let painter = ui.painter();
    painter.add(soft_shadow().as_shape(rect, CornerRadius::same(20)));
    painter.rect_filled(rect, CornerRadius::same(20), SURFACE);
    painter.rect_stroke(
        rect,
        CornerRadius::same(20),
        Stroke::new(1.0, BORDER),
        StrokeKind::Inside,
    );
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(22.0, 16.0)))
            .layout(Layout::top_down(Align::Min)),
    );
    // Explicit vertical rhythm: every gap below is spelled out with `add_space`
    // so the fixed dock height can be budgeted exactly.
    child.spacing_mut().item_spacing.y = 0.0;

    // ---- Header -----------------------------------------------------------
    let inner_w = child.available_width();
    child.allocate_ui_with_layout(
        Vec2::new(inner_w, 38.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
            ui.painter()
                .circle_filled(icon_rect.center(), 19.0, TERRA_SOFT);
            icons::paint(
                ui.painter(),
                Rect::from_center_size(icon_rect.center(), Vec2::splat(19.0)),
                Icon::Sparkles,
                TERRA,
            );
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(RichText::new("助手").font(font(15.5)).color(INK));
                ui.label(
                    RichText::new(if app.assistant_busy {
                        "正在回复…".to_string()
                    } else if configured {
                        app.model_name.clone()
                    } else {
                        "尚未配置模型".to_string()
                    })
                    .font(font(10.4))
                    .color(FAINT),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // Collapse.
                if header_round_button(ui, Icon::ChevronDown, "收合助手").clicked() {
                    app.assistant_dock_open = false;
                }
                ui.add_space(4.0);
                // Enlarge / shrink.
                let big_label = if app.assistant_dock_big { "收起" } else { "放大" };
                if widgets::small_button(ui, big_label, widgets::ButtonKind::Ghost)
                    .on_hover_text("切换对话区高度（约 336 / 560 px）")
                    .clicked()
                {
                    app.assistant_dock_big = !app.assistant_dock_big;
                }
                // Clear (only when idle and there is something to clear).
                if !app.assistant_messages.is_empty() && !app.assistant_busy {
                    ui.add_space(4.0);
                    if widgets::small_button(ui, "清空", widgets::ButtonKind::Ghost)
                        .on_hover_text("清除本地保存的对话历史")
                        .clicked()
                    {
                        app.send(HubCommand::ClearAssistantHistory);
                        app.toast = Some(("正在清空对话…".to_string(), Instant::now()));
                    }
                }
            });
        },
    );
    child.add_space(10.0);

    // Budget: header 38 + gap 10 + log + gap 8 + input area 70 = inner height.
    // The input area is bottom-anchored inside a 70px box (48px single-line
    // frame + one spare line), so a wrapping draft grows upward instead of
    // pushing the card out of shape.
    let inner_h = height - 32.0;
    let input_area_h = 70.0;
    let log_h = (inner_h - 38.0 - 10.0 - 8.0 - input_area_h).max(48.0);

    // ---- Message log / empty state ---------------------------------------
    let messages: &[ChatMessage] = &app.assistant_messages;
    let trace: &[ToolTrace] = &app.assistant_trace;
    let busy = app.assistant_busy;
    let activity: Option<String> = app.assistant_activity.clone();
    let error: Option<String> = app.assistant_error.clone();
    let mut go_settings = false;
    let mut picked: Option<&'static str> = None;

    egui::ScrollArea::vertical()
        .id_salt("assistant-dock-log")
        .max_height(log_h)
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(&mut child, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            if messages.is_empty() {
                empty_state(ui, configured, &mut go_settings, &mut picked);
                if let Some(error) = error.as_deref() {
                    ui.add_space(6.0);
                    error_row(ui, error);
                }
            } else {
                let mut trace_rendered = false;
                let last_index = messages.len().saturating_sub(1);
                for (index, message) in messages.iter().enumerate() {
                    let is_last = index == last_index;
                    if message.role == "user" {
                        user_bubble(ui, &message.content);
                    } else {
                        if is_last && !trace.is_empty() {
                            render_trace_rows(ui, trace);
                            trace_rendered = true;
                        }
                        let streaming = is_last && busy;
                        assistant_message(ui, message, streaming, activity.as_deref());
                    }
                }
                if !trace.is_empty() && !trace_rendered {
                    render_trace_rows(ui, trace);
                }
                if let Some(error) = error.as_deref() {
                    ui.add_space(4.0);
                    error_row(ui, error);
                    ui.add_space(4.0);
                }
            }
        });
    child.add_space(8.0);

    // ---- Input bar --------------------------------------------------------
    let input_id = Id::unique("trellis-assistant-dock-input");
    child.allocate_ui_with_layout(
        Vec2::new(inner_w, input_area_h),
        Layout::bottom_up(Align::Min),
        |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgb(247, 243, 235))
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(15))
                .inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let send_size = Vec2::new(30.0, 30.0);
                        let input_width = (ui.available_width() - send_size.x - 10.0).max(80.0);
                        // Enter sends; Shift+Enter inserts a newline. Plain Enter
                        // is consumed *before* the multiline TextEdit sees it,
                        // otherwise the editor inserts a `\n` at the caret and
                        // the sent message keeps a stray newline mid-text (for
                        // example after a suggestion chip fills the prompt).
                        // `consume_key` uses `matches_logically`, which ignores
                        // extra Shift, so check Shift explicitly to leave
                        // Shift+Enter for the editor. (egui-winit drops
                        // IME-processed Enter keys on Windows, so committing a
                        // Chinese IME candidate does not trigger a send.)
                        let input_focused = ui.memory(|memory| memory.has_focus(input_id));
                        let shift_held = ui.input(|input| input.modifiers.shift);
                        let enter_consumed = input_focused
                            && !shift_held
                            && !app.assistant_busy
                            && ui.input_mut(|input| {
                                input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                            });
                        let input_response = ui.add(
                            TextEdit::multiline(&mut app.assistant_input)
                                .id(input_id)
                                .hint_text(if configured {
                                    "描述你要推进的事…"
                                } else {
                                    "请先在设置页配置模型"
                                })
                                .desired_width(input_width)
                                .desired_rows(1)
                                .margin(Margin::symmetric(0, 3))
                                .font(font(12.6))
                                .text_color(TEXT)
                                .frame(Frame::NONE),
                        );
                        if app.assistant_input_focus {
                            input_response.request_focus();
                            app.assistant_input_focus = false;
                        }
                        if enter_consumed && input_response.has_focus() {
                            let can_send = configured
                                && !app.assistant_busy
                                && !app.assistant_input.trim().is_empty();
                            if can_send {
                                send_message(app, state);
                                app.assistant_input_focus = true;
                            }
                        }
                        let can_send = configured
                            && !app.assistant_input.trim().is_empty()
                            && !app.assistant_busy;
                        let (rect, response) = ui.allocate_exact_size(send_size, Sense::click());
                        let fill = if can_send { TERRA } else { alpha(INK, 30) };
                        ui.painter().circle_filled(rect.center(), 15.0, fill);
                        if app.assistant_busy {
                            egui::Spinner::new().size(15.0).color(alpha(CREAM, 230)).paint_at(
                                ui,
                                Rect::from_center_size(rect.center(), Vec2::splat(15.0)),
                            );
                        } else {
                            icons::paint(
                                ui.painter(),
                                Rect::from_center_size(rect.center(), Vec2::splat(15.0)),
                                Icon::Send,
                                if can_send { CREAM } else { alpha(CREAM, 160) },
                            );
                        }
                        if response.clicked() && can_send {
                            send_message(app, state);
                        }
                    });
                });
        },
    );

    // ---- Deferred actions (kept outside the borrowed message log) --------
    if let Some(key) = picked {
        if let Some((_, prompt)) = SUGGESTIONS.iter().find(|(label, _)| *label == key) {
            app.assistant_input = (*prompt).to_string();
            app.assistant_input_focus = true;
            // Put the caret at the end so a follow-up Enter sends the prompt
            // exactly as filled instead of splitting it at a stale caret.
            let char_count = app.assistant_input.chars().count();
            let ctx = ui.ctx();
            let mut state =
                egui::text_edit::TextEditState::load(ctx, input_id).unwrap_or_default();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(egui::text::CharIndex(char_count)),
            )));
            state.store(ctx, input_id);
        }
    }
    if go_settings {
        app.page = Page::Settings;
    }
}

fn header_round_button(ui: &mut Ui, icon: Icon, tooltip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let hovered = response.hovered();
    ui.painter().circle_filled(
        rect.center(),
        14.0,
        if hovered {
            alpha(INK, 12)
        } else {
            alpha(INK, 7)
        },
    );
    icons::paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(14.0)),
        icon,
        if hovered { INK } else { MUTED },
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response.on_hover_text(tooltip)
}

fn empty_state(
    ui: &mut Ui,
    configured: bool,
    go_settings: &mut bool,
    picked: &mut Option<&'static str>,
) {
    ui.add_space(2.0);
    ui.label(
        RichText::new("有什么需要我接上的？")
            .font(font(13.4))
            .color(MUTED),
    );
    ui.add_space(4.0);
    if !configured {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("先到设置页填入模型信息，就能开始对话。")
                    .font(font(11.6))
                    .color(FAINT),
            );
            ui.add_space(2.0);
            if widgets::small_button(ui, "前往设置", widgets::ButtonKind::Primary).clicked() {
                *go_settings = true;
            }
        });
        ui.add_space(4.0);
    }
    ui.label(
        RichText::new("试试这些")
            .font(font(10.4))
            .color(FAINT)
            .strong(),
    );
    ui.add_space(5.0);
    for (label, _) in SUGGESTIONS {
        if suggestion_chip(ui, label).clicked() {
            *picked = Some(label);
        }
        ui.add_space(6.0);
    }
}

fn suggestion_chip(ui: &mut Ui, label: &str) -> egui::Response {
    let font_id = font(11.8);
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_string(), font_id.clone(), TEXT)
        .size()
        .x;
    let width = (text_w + 30.0).min(ui.available_width());
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width.max(120.0), 30.0), Sense::click());
    let hovered = response.hovered();
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(15),
        if hovered {
            mix(SURFACE_2, TERRA_SOFT, 0.6)
        } else {
            SURFACE_2
        },
    );
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(15),
        Stroke::new(1.0, if hovered { alpha(TERRA, 130) } else { BORDER }),
        StrokeKind::Inside,
    );
    ui.painter().text(
        Pos2::new(rect.left() + 15.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font_id,
        if hovered { INK } else { TEXT },
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response.on_hover_text("点击填入输入框，可修改后再发送")
}

fn user_bubble(ui: &mut Ui, content: &str) {
    Frame::new()
        .fill(alpha(TERRA, 22))
        .stroke(Stroke::new(1.0, alpha(BORDER, 140)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(11))
        .show(ui, |ui| {
            ui.set_max_width(ui.available_width() * 0.88);
            ui.label(
                RichText::new("你")
                    .font(font(9.8))
                    .color(FAINT)
                    .strong(),
            );
            ui.add_space(3.0);
            ui.add(
                Label::new(RichText::new(content).font(font(12.2)).color(TEXT))
                    .wrap()
                    .selectable(true),
            );
        });
    ui.add_space(8.0);
}

fn assistant_message(
    ui: &mut Ui,
    message: &ChatMessage,
    streaming: bool,
    activity: Option<&str>,
) {
    let content = message.content.as_str();
    if content.trim().is_empty() {
        // Streaming placeholder: nothing has arrived yet.
        if streaming {
            ui.horizontal(|ui| {
                ui.add_space(2.0);
                ui.spinner();
                ui.add_space(4.0);
                ui.label(
                    RichText::new(activity.unwrap_or("正在思考…"))
                        .font(font(11.6))
                        .color(MUTED),
                );
            });
            ui.add_space(10.0);
        }
        return;
    }
    Frame::new()
        .fill(SURFACE_2)
        .stroke(Stroke::new(1.0, alpha(BORDER, 150)))
        .corner_radius(CornerRadius::same(13))
        .inner_margin(Margin::symmetric(12, 11))
        .show(ui, |ui| {
            // Fill ~96% of the dock width so long Markdown (tables, code)
            // has room to breathe. Setting both min and max keeps bubbles a
            // consistent width even when the renderer fills available space.
            let bubble_w = ui.available_width() * 0.96;
            ui.set_width(bubble_w);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Trellis")
                        .font(font(10.4))
                        .color(FAINT)
                        .strong(),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    copy_button(ui, content);
                });
            });
            ui.add_space(5.0);
            crate::views::markdown::render(ui, content);
            if streaming {
                ui.add_space(4.0);
                streaming_footer(ui, activity);
            }
        });
    ui.add_space(9.0);
}

fn streaming_footer(ui: &mut Ui, activity: Option<&str>) {
    let time = ui.input(|input| input.time) as f32;
    let pulse = (time * 2.4).sin() * 0.5 + 0.5;
    ui.horizontal(|ui| {
        // Small blinking caret drawn as a shape (never depends on font glyphs).
        let (caret_rect, _) = ui.allocate_exact_size(Vec2::new(6.0, 13.0), Sense::hover());
        ui.painter().rect_filled(
            caret_rect,
            CornerRadius::same(2),
            alpha(TERRA, 90 + (pulse * 150.0) as u8),
        );
        if let Some(activity) = activity {
            ui.add_space(3.0);
            ui.label(
                RichText::new(activity)
                    .font(font(10.8))
                    .color(MUTED),
            );
        }
    });
}

fn copy_button(ui: &mut Ui, content: &str) {
    const COPIED_AT: &str = "trellis-assistant-copied-at";
    let now = ui.input(|input| input.time);
    let copied_at = ui
        .ctx()
        .data(|data| data.get_temp::<f64>(Id::unique(COPIED_AT)));
    let just_copied = copied_at.is_some_and(|at| now - at < 1.8);
    let label = if just_copied { "已复制" } else { "复制" };
    let font_id = font(10.2);
    // Fixed width sized for the wider "已复制" label so the header doesn't jitter.
    let text_w = ui
        .painter()
        .layout_no_wrap("已复制".to_string(), font_id.clone(), MUTED)
        .size()
        .x;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(text_w + 18.0, 20.0), Sense::click());
    let hovered = response.hovered();
    if hovered || just_copied {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), alpha(INK, 9));
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        font_id,
        if hovered || just_copied { INK } else { FAINT },
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if response
        .on_hover_text("复制这条回复的 Markdown 原文")
        .clicked()
    {
        ui.ctx().copy_text(content.to_string());
        ui.ctx().data_mut(|data| {
            data.insert_temp(Id::unique(COPIED_AT), now);
        });
        ui.ctx().request_repaint();
    }
}

fn render_trace_rows(ui: &mut Ui, trace: &[ToolTrace]) {
    for entry in trace {
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            let (mark_rect, _) = ui.allocate_exact_size(Vec2::splat(11.0), Sense::hover());
            if entry.ok {
                icons::paint(ui.painter(), mark_rect, Icon::Check, MUTED);
            } else {
                ui.painter().text(
                    mark_rect.center(),
                    Align2::CENTER_CENTER,
                    "!",
                    font(11.0),
                    TERRA,
                );
            }
            ui.add_space(3.0);
            ui.add(
                Label::new(
                    RichText::new(&entry.summary)
                        .font(font(10.6))
                        .color(if entry.ok { MUTED } else { TERRA }),
                )
                .wrap()
                .selectable(false),
            )
            .on_hover_text(&entry.summary);
        });
        ui.add_space(3.0);
    }
    ui.add_space(2.0);
}

fn error_row(ui: &mut Ui, error: &str) {
    ui.add(
        Label::new(RichText::new(error).font(font(11.0)).color(TERRA))
            .wrap()
            .selectable(false),
    );
}

fn send_message(app: &mut TrellisApp, state: &AppState) {
    let text = app.assistant_input.trim().to_string();
    if text.is_empty() || app.assistant_busy {
        return;
    }
    if !model_ready(app) {
        app.assistant_error = Some("请先到设置页填写 Base URL 和模型名。".to_string());
        return;
    }
    app.assistant_error = None;
    app.assistant_trace.clear();
    app.assistant_activity = None;
    app.assistant_messages.push(ChatMessage {
        role: "user".to_string(),
        content: text,
    });
    // Empty assistant placeholder; streamed deltas append to it.
    app.assistant_messages.push(ChatMessage {
        role: "assistant".to_string(),
        content: String::new(),
    });
    app.assistant_input.clear();
    app.assistant_input_focus = true;

    // Conversation history only: the backend injects the system prompt and
    // Hub context. Exclude the empty assistant placeholder and cap at the last
    // 16 messages (including the user message just pushed).
    let end = app.assistant_messages.len().saturating_sub(1);
    let start = end.saturating_sub(16);
    let mut messages: Vec<ChatMessage> = app.assistant_messages[start..end].to_vec();
    messages.retain(|message| !(message.role == "assistant" && message.content.trim().is_empty()));

    app.assistant_busy = true;
    app.send(HubCommand::AssistantChat {
        config: app.model_config(),
        messages,
        enable_tools: true,
        allow_writes: app.assistant_allow_writes,
        // `state` is already scoped to the selected workspace in `main.rs`.
        project_id: state.projects.first().map(|project| project.id.clone()),
    });
}

pub(crate) fn model_ready(app: &TrellisApp) -> bool {
    !app.model_base_url.trim().is_empty() && !app.model_name.trim().is_empty()
}
