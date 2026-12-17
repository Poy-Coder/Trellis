use crate::api::HubCommand;
use crate::icons::{self, Icon};
use crate::theme::*;
use crate::views::assistant::model_ready;
use crate::widgets;
use crate::widgets::ButtonKind;
use crate::TrellisApp;
use eframe::egui::{
    Align, CornerRadius, Frame, Id, Layout, Margin, Pos2, Rect, RichText, ScrollArea, Sense,
    Stroke, StrokeKind, TextEdit, Ui, UiBuilder, Vec2,
};
use hub_core::AppState;
use std::time::Instant;

pub fn show(app: &mut TrellisApp, ui: &mut Ui, _state: &AppState) {
    ScrollArea::vertical()
        .id_salt("settings-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_space(10.0);
            crate::views::page_heading(ui, "设置", "模型与助手偏好。");
            ui.add_space(16.0);
            model_group(app, ui);
            ui.add_space(14.0);
            assistant_group(app, ui);
            ui.add_space(30.0);
        });
}

fn model_group(app: &mut TrellisApp, ui: &mut Ui) {
    Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::same(20))
        .shadow(soft_shadow())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("模型").font(font(17.5)).color(INK));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if model_ready(app) {
                        widgets::badge_with_dot(
                            ui,
                            "已配置",
                            mix(MINT_DARK, INK, 0.25),
                            MINT_SOFT,
                            Some(MINT_DARK),
                        );
                    } else {
                        widgets::badge_with_dot(
                            ui,
                            "待配置",
                            mix(GOLD, INK, 0.25),
                            GOLD_SOFT,
                            Some(GOLD),
                        );
                    }
                });
            });
            ui.add_space(14.0);
            config_input(
                ui,
                "Base URL",
                &mut app.model_base_url,
                "https://api.openai.com/v1",
                false,
            );
            ui.add_space(10.0);
            config_input(
                ui,
                "模型",
                &mut app.model_name,
                "例如 deepseek-chat / gpt-4o-mini",
                false,
            );
            ui.add_space(10.0);
            config_input(
                ui,
                "API Key",
                &mut app.model_api_key,
                if app.model_has_key {
                    "已保存到系统凭据管理器（留空沿用）"
                } else {
                    "可留空，仅本次会话使用"
                },
                true,
            );
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if widgets::pill_button(ui, "保存", ButtonKind::Primary, None).clicked() {
                    if app.model_base_url.trim().is_empty() || app.model_name.trim().is_empty() {
                        app.toast = Some((
                            "请先填写 Base URL 与模型名".to_string(),
                            Instant::now(),
                        ));
                    } else {
                        app.send(HubCommand::SaveModelSettings {
                            config: app.model_config(),
                        });
                    }
                }
                if app.model_has_key {
                    ui.add_space(8.0);
                    if widgets::small_button(ui, "清除密钥", ButtonKind::Ghost)
                        .on_hover_text("删除系统凭据管理器中的 API Key")
                        .clicked()
                    {
                        app.send(HubCommand::ClearModelKey);
                        app.toast = Some((
                            "正在清除已保存的 API Key…".to_string(),
                            Instant::now(),
                        ));
                    }
                }
            });
            ui.add_space(16.0);
            widgets::hairline(ui);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                icons::paint(
                    ui.painter(),
                    Rect::from_center_size(
                        Pos2::new(ui.cursor().left() + 6.0, ui.cursor().top() + 8.0),
                        Vec2::splat(12.0),
                    ),
                    Icon::Lock,
                    FAINT,
                );
                ui.add_space(14.0);
                ui.label(
                    RichText::new("密钥由系统凭据管理器加密保存，不写入文件或日志。")
                        .font(font(10.6))
                        .color(FAINT),
                );
            });
        });
}

fn assistant_group(app: &mut TrellisApp, ui: &mut Ui) {
    Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::same(20))
        .shadow(soft_shadow())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("助手").font(font(17.5)).color(INK));
            ui.add_space(12.0);
            ui.checkbox(
                &mut app.assistant_allow_writes,
                RichText::new("允许助手直接创建和修改任务").font(font(12.8)).color(TEXT),
            );
            ui.add_space(6.0);
            widgets::label_wrapped(
                ui,
                "开启后，你在对话里明确要求时，助手会直接创建或调整任务，并在任务进展里记录；关闭后助手只读取信息，把建议放进收件箱等你采纳。记忆写入始终先进入收件箱。",
                11.5,
                MUTED,
            );
        });
}

fn config_input(ui: &mut Ui, label: &str, value: &mut String, hint: &str, password: bool) {
    ui.label(RichText::new(label).font(font(11.2)).color(MUTED));
    ui.add_space(5.0);
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 40.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(10), SURFACE_2);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0, alpha(BORDER_STRONG, 130)),
        StrokeKind::Inside,
    );
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(12.0, 6.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    let _ = child.add(
        TextEdit::singleline(value)
            .id(Id::unique("trellis-settings").with(label))
            .hint_text(hint)
            .desired_width(child.available_width())
            .font(font(12.6))
            .text_color(TEXT)
            .password(password)
            .frame(Frame::NONE),
    );
}
