#![allow(dead_code)]

use crate::icons::{self, Icon};
use crate::theme::*;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Layout, Pos2, Rect, Response, RichText,
    Sense, Stroke, StrokeKind, Ui, Vec2,
};
use hub_core::{Agent, InboxKind, Priority, Task, TaskStatus};

pub const BUTTON_H: f32 = 36.0;
pub const BUTTON_SMALL_H: f32 = 28.0;

pub fn section_title(ui: &mut Ui, eyebrow: &str, title: &str) {
    ui.label(
        RichText::new(eyebrow)
            .font(font(10.5))
            .color(FAINT)
            .strong(),
    );
    ui.add_space(2.0);
    ui.label(RichText::new(title).font(font(19.0)).color(INK));
}

pub fn eyebrow(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .font(font(10.5))
            .color(FAINT)
            .strong(),
    );
}

pub fn hairline(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, alpha(BORDER_STRONG, 120));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Accent,
    Secondary,
    Ghost,
    OnDark,
    OnDarkGhost,
}

fn button_palette(kind: ButtonKind) -> (Color32, Color32, Color32, Option<Color32>) {
    // (fill, hover fill, text, border)
    match kind {
        ButtonKind::Primary => (INK, HERO_2, CREAM, None),
        ButtonKind::Accent => (TERRA, Color32::from_rgb(193, 87, 53), Color32::WHITE, None),
        ButtonKind::Secondary => (
            SURFACE,
            SURFACE_2,
            INK,
            Some(BORDER_STRONG),
        ),
        ButtonKind::Ghost => (
            Color32::TRANSPARENT,
            alpha(INK, 10),
            MUTED,
            None,
        ),
        ButtonKind::OnDark => (
            HERO_TEXT,
            Color32::WHITE,
            INK,
            None,
        ),
        ButtonKind::OnDarkGhost => (
            Color32::TRANSPARENT,
            alpha(CREAM, 26),
            HERO_MUTED,
            None,
        ),
    }
}

pub fn pill_button(ui: &mut Ui, label: &str, kind: ButtonKind, icon: Option<Icon>) -> Response {
    let font_id = font(13.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font_id.clone(), Color32::WHITE);
    let text_w = galley.size().x;
    let icon_w = if icon.is_some() { 18.0 + 7.0 } else { 0.0 };
    let width = 16.0 * 2.0 + text_w + icon_w;
    let height = BUTTON_H;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let hovered = ui.ctx().animate_bool_with_time(
        response.id.with("hover"),
        response.hovered(),
        0.12,
    );
    let (fill, hover_fill, text, border) = button_palette(kind);
    let bg = mix(fill, hover_fill, hovered);
    let fg = if kind == ButtonKind::Ghost {
        mix(text, INK, hovered)
    } else if kind == ButtonKind::OnDarkGhost {
        mix(text, HERO_TEXT, hovered)
    } else {
        text
    };
    let painter = ui.painter();
    if bg.a() > 0 {
        painter.rect_filled(rect, CornerRadius::same(18), bg);
    }
    if let Some(border) = border {
        painter.rect_stroke(
            rect,
            CornerRadius::same(18),
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
    }
    let mut x = rect.left() + 16.0;
    let cy = rect.center().y;
    if let Some(icon) = icon {
        let icon_rect = Rect::from_center_size(Pos2::new(x + 9.0, cy), Vec2::splat(16.0));
        icons::paint(painter, icon_rect, icon, fg);
        x += 25.0;
    }
    painter.text(Pos2::new(x, cy), Align2::LEFT_CENTER, label, font_id, fg);
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

pub fn small_button(ui: &mut Ui, label: &str, kind: ButtonKind) -> Response {
    let font_id = font(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font_id.clone(), Color32::WHITE);
    let width = galley.size().x + 22.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, BUTTON_SMALL_H), Sense::click());
    let hovered = ui.ctx().animate_bool_with_time(
        response.id.with("hover"),
        response.hovered(),
        0.12,
    );
    let (fill, hover_fill, text, border) = button_palette(kind);
    let bg = mix(fill, hover_fill, hovered);
    let fg = if kind == ButtonKind::Ghost {
        mix(text, INK, hovered)
    } else {
        text
    };
    let painter = ui.painter();
    if bg.a() > 0 {
        painter.rect_filled(rect, CornerRadius::same(14), bg);
    }
    if let Some(border) = border {
        painter.rect_stroke(
            rect,
            CornerRadius::same(14),
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
    }
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        font_id,
        fg,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

pub fn icon_button(
    ui: &mut Ui,
    icon: Icon,
    size: f32,
    fill: Color32,
    fg: Color32,
    tooltip: &str,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let hovered = ui.ctx().animate_bool_with_time(
        response.id.with("hover"),
        response.hovered(),
        0.12,
    );
    ui.painter().rect_filled(
        rect,
        CornerRadius::same((size / 2.0) as u8),
        mix(fill, alpha(fg, 28), hovered),
    );
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(size * 0.47));
    icons::paint(ui.painter(), icon_rect, icon, fg);
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response.on_hover_text(tooltip)
}

pub fn badge(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) -> Response {
    badge_with_dot(ui, text, fg, bg, None)
}

pub fn badge_with_dot(
    ui: &mut Ui,
    text: &str,
    fg: Color32,
    bg: Color32,
    dot: Option<Color32>,
) -> Response {
    let font_id = font(11.5);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font_id.clone(), fg);
    let dot_w = if dot.is_some() { 13.0 } else { 0.0 };
    let width = galley.size().x + 18.0 + dot_w;
    let height = 23.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(12), bg);
    let mut x = rect.left() + 9.0;
    if let Some(dot) = dot {
        ui.painter()
            .circle_filled(Pos2::new(x + 3.0, rect.center().y), 3.0, dot);
        x += 13.0;
    }
    ui.painter().text(
        Pos2::new(x, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        font_id,
        fg,
    );
    response
}

pub fn status_badge(ui: &mut Ui, status: TaskStatus) -> Response {
    let color = status_color(status);
    let fg = mix(color, INK, 0.28);
    badge_with_dot(ui, status.label(), fg, status_soft(status), Some(color))
}

pub fn branch_chip(ui: &mut Ui, name: &str, color_hex: &str) -> Response {
    let col = color(color_hex);
    badge_with_dot(
        ui,
        name,
        mix(col, INK, 0.35),
        alpha(col, 26),
        Some(col),
    )
}

pub fn progress_bar(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    value: f32,
    bar_color: Color32,
    height: f32,
) -> Response {
    let width = ui.available_width().max(24.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height.max(3.0)), Sense::hover());
    let target = value.clamp(0.0, 1.0);
    let animated = ui
        .ctx()
        .animate_value_with_time(response.id.with(id_salt), target, 0.32);
    let track = alpha(INK, 16);
    let radius = CornerRadius::same((rect.height() / 2.0).ceil().max(2.0) as u8);
    ui.painter().rect_filled(rect, radius, track);
    if animated > 0.001 {
        let fill_width = (rect.width() * animated).max(rect.height());
        let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_width.min(rect.width()), rect.height()));
        ui.painter().rect_filled(fill_rect, radius, bar_color);
    }
    response
}

pub fn paint_agent_avatar(painter: &egui::Painter, rect: Rect, accent: Color32, name: &str) {
    let c = rect.center();
    let radius = rect.width() * 0.5;
    painter.circle_filled(c, radius, accent);
    painter.circle_stroke(
        c,
        radius - 1.0,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 50)),
    );
    let initial = name.chars().next().unwrap_or('A').to_uppercase().collect::<String>();
    let luma = 0.299 * accent.r() as f32 + 0.587 * accent.g() as f32 + 0.114 * accent.b() as f32;
    let fg = if luma > 152.0 { INK } else { CREAM };
    painter.text(
        c,
        Align2::CENTER_CENTER,
        initial,
        display(rect.width() * 0.48),
        fg,
    );
}

pub fn agent_avatar(ui: &mut Ui, agent: &Agent, diameter: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::hover());
    paint_agent_avatar(ui.painter(), rect, color(&agent.accent), &agent.name);
    response
}

pub fn user_avatar(ui: &mut Ui, diameter: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::hover());
    let c = rect.center();
    ui.painter().circle_filled(c, diameter * 0.5, TERRA);
    ui.painter().text(
        c,
        Align2::CENTER_CENTER,
        "我",
        font(diameter * 0.4),
        CREAM,
    );
    response
}

pub fn agent_status_color(status: hub_core::AgentStatus) -> Color32 {
    match status {
        hub_core::AgentStatus::Online => MINT_DARK,
        hub_core::AgentStatus::Idle => GOLD,
        hub_core::AgentStatus::Offline | hub_core::AgentStatus::Pending => Color32::from_rgb(160, 155, 145),
    }
}

pub fn agent_status_label(status: hub_core::AgentStatus) -> &'static str {
    match status {
        hub_core::AgentStatus::Online => "在线",
        hub_core::AgentStatus::Idle => "待命",
        hub_core::AgentStatus::Offline => "离线",
        hub_core::AgentStatus::Pending => "待接入",
    }
}

pub fn priority_dot(painter: &egui::Painter, center: Pos2, priority: Priority, radius: f32) {
    let color = priority_color(priority);
    painter.circle_filled(center, radius, color);
}

pub fn inbox_kind_style(kind: InboxKind) -> (&'static str, Color32, Color32) {
    match kind {
        InboxKind::Memory => ("记忆", BLUE, BLUE_SOFT),
        InboxKind::Proposal => ("建议", TERRA, TERRA_SOFT),
        InboxKind::Progress => ("进展", MINT_DARK, MINT_SOFT),
    }
}

pub fn task_agent<'a>(agents: &'a [Agent], task: &Task) -> Option<&'a Agent> {
    task.driver_agent
        .as_deref()
        .and_then(|id| agents.iter().find(|agent| agent.id == id))
}

pub fn two_col<R1, R2>(
    ui: &mut Ui,
    left_w: f32,
    right_w: f32,
    gap: f32,
    left: impl FnOnce(&mut Ui) -> R1,
    right: impl FnOnce(&mut Ui) -> R2,
) -> (R1, R2) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let l = ui
            .allocate_ui_with_layout(
                Vec2::new(left_w, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(left_w);
                    left(ui)
                },
            )
            .inner;
        ui.add_space(gap);
        let r = ui
            .allocate_ui_with_layout(
                Vec2::new(right_w, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(right_w);
                    right(ui)
                },
            )
            .inner;
        (l, r)
    })
    .inner
}

pub fn three_col<R1, R2, R3>(
    ui: &mut Ui,
    widths: [f32; 3],
    gap: f32,
    a: impl FnOnce(&mut Ui) -> R1,
    b: impl FnOnce(&mut Ui) -> R2,
    c: impl FnOnce(&mut Ui) -> R3,
) -> (R1, R2, R3) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let ra = ui
            .allocate_ui_with_layout(
                Vec2::new(widths[0], 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(widths[0]);
                    a(ui)
                },
            )
            .inner;
        ui.add_space(gap);
        let rb = ui
            .allocate_ui_with_layout(
                Vec2::new(widths[1], 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(widths[1]);
                    b(ui)
                },
            )
            .inner;
        ui.add_space(gap);
        let rc = ui
            .allocate_ui_with_layout(
                Vec2::new(widths[2], 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(widths[2]);
                    c(ui)
                },
            )
            .inner;
        (ra, rb, rc)
    })
    .inner
}

/// Two columns that share one mutable application state.
///
/// The plain `two_col` helper is fine when only one side needs `&mut app`,
/// but two closures that both capture `&mut app` cannot coexist. This helper
/// takes a single closure so the two sides can be built sequentially without
/// aliasing mutable borrows.
pub fn split_two<R>(
    ui: &mut Ui,
    left_w: f32,
    right_w: f32,
    gap: f32,
    add: impl FnOnce(&mut Ui, &mut Ui) -> R,
) -> R {
    let start = ui.cursor().min;
    let height = ui.available_height().max(1.0);
    let left_rect = Rect::from_min_size(start, Vec2::new(left_w, height));
    let right_rect = Rect::from_min_size(
        Pos2::new(start.x + left_w + gap, start.y),
        Vec2::new(right_w, height),
    );
    let mut left = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(right_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    left.set_width(left_w);
    right.set_width(right_w);
    let result = add(&mut left, &mut right);
    let bottom = left.min_rect().bottom().max(right.min_rect().bottom());
    let used_h = (bottom - start.y).max(0.0);
    let _ = ui.allocate_exact_size(Vec2::new(left_w + gap + right_w, used_h), Sense::hover());
    result
}

pub fn split_three<R>(
    ui: &mut Ui,
    widths: [f32; 3],
    gap: f32,
    add: impl FnOnce(&mut Ui, &mut Ui, &mut Ui) -> R,
) -> R {
    let start = ui.cursor().min;
    let height = ui.available_height().max(1.0);
    let total_w = widths[0] + widths[1] + widths[2] + gap * 2.0;
    let mut rects = [Rect::from_min_size(start, Vec2::ZERO); 3];
    let mut x = start.x;
    for (index, width) in widths.iter().enumerate() {
        rects[index] = Rect::from_min_size(Pos2::new(x, start.y), Vec2::new(*width, height));
        x += *width + gap;
    }
    let mut first = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rects[0])
            .layout(Layout::top_down(Align::Min)),
    );
    let mut second = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rects[1])
            .layout(Layout::top_down(Align::Min)),
    );
    let mut third = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rects[2])
            .layout(Layout::top_down(Align::Min)),
    );
    first.set_width(widths[0]);
    second.set_width(widths[1]);
    third.set_width(widths[2]);
    let result = add(&mut first, &mut second, &mut third);
    let bottom = first
        .min_rect()
        .bottom()
        .max(second.min_rect().bottom())
        .max(third.min_rect().bottom());
    let used_h = (bottom - start.y).max(0.0);
    let _ = ui.allocate_exact_size(Vec2::new(total_w, used_h), Sense::hover());
    result
}

pub fn label_wrapped(ui: &mut Ui, text: &str, size: f32, color_: Color32) {
    ui.add(
        egui::Label::new(RichText::new(text).font(font(size)).color(color_))
            .wrap()
            .selectable(false),
    );
}

pub fn lead_icon(ui: &mut Ui, icon: Icon, fg: Color32, bg: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same((size * 0.34) as u8), bg);
    icons::paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(size * 0.5)),
        icon,
        fg,
    );
}
