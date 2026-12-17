use crate::api::HubCommand;
use crate::icons::{self, Icon};
use crate::theme::*;
use crate::widgets::{self, ButtonKind};
use crate::TrellisApp;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Label, Layout, Margin, Pos2, Rect,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};
use hub_core::{AppState, MemoryDoc, MemorySource, Profile};
use std::time::Instant;

pub fn show(app: &mut TrellisApp, ui: &mut Ui, state: &AppState) {
    if app.selected_memory_doc.is_none() {
        app.selected_memory_doc = state.memory_docs.first().map(|doc| doc.id.clone());
    }
    if let Some(selected) = &app.selected_memory_doc {
        if !state.memory_docs.iter().any(|doc| &doc.id == selected) {
            app.selected_memory_doc = state.memory_docs.first().map(|doc| doc.id.clone());
        }
    }

    ScrollArea::vertical()
        .id_salt("memory-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_space(10.0);

            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("MEMORY VAULT")
                            .font(font(10.5))
                            .color(FAINT)
                            .strong(),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("记忆仓库")
                            .font(display(30.0))
                            .color(INK),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    if widgets::small_button(ui, "写回工作区", ButtonKind::Secondary)
                        .on_hover_text(
                            "把当前 MyAgents 记忆写回一个已存在的工作区目录；冲突文件会先备份",
                        )
                        .clicked()
                    {
                        app.open_restore_modal(state);
                    }
                    ui.add_space(6.0);
                    if widgets::small_button(ui, "导出记忆包", ButtonKind::Secondary)
                        .on_hover_text(
                            "保存到 data/exports；把导出的 memory-pack-*.json 拖入 Trellis 窗口即可导入",
                        )
                        .clicked()
                    {
                        app.send(HubCommand::ExportMemoryPack);
                    }
                    ui.add_space(6.0);
                    if !state.server.demo {
                        if widgets::small_button(ui, "采集快照", ButtonKind::Secondary)
                            .on_hover_text(
                                "只读扫描 MyAgents 与 Codex 的本地记忆来源，追加新快照",
                            )
                            .clicked()
                        {
                            app.send(HubCommand::ScanMemory);
                        }
                        ui.add_space(6.0);
                    }
                    widgets::badge_with_dot(
                        ui,
                        "原文只读",
                        mix(MINT_DARK, INK, 0.25),
                        MINT_SOFT,
                        Some(MINT_DARK),
                    );
                });
            });
            ui.add_space(5.0);
            widgets::label_wrapped(
                ui,
                "原文不改，理解常新。所有 Agent 的记忆文件都以只读快照保存，整理、标签与画像都是派生层。",
                13.0,
                MUTED,
            );
            ui.add_space(14.0);

            if let Some(profile) = &state.profile {
                profile_card(app, ui, profile);
                ui.add_space(18.0);
            } else {
                egui::Frame::new()
                    .fill(alpha(SURFACE, 170))
                    .stroke(Stroke::new(1.0, alpha(BORDER_STRONG, 120)))
                    .corner_radius(CornerRadius::same(18))
                    .inner_margin(Margin::symmetric(22, 15))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let total = ui.available_width();
                        widgets::two_col(
                            ui,
                            total - 128.0,
                            128.0,
                            16.0,
                            |ui| {
                                ui.label(
                                    RichText::new("还没有用户画像")
                                        .font(display(18.0))
                                        .color(INK),
                                );
                                ui.add_space(3.0);
                                widgets::label_wrapped(
                                    ui,
                                    "当记忆仓库里有了一些内容，助手可以把它们聚合成带引用的长期画像。在「助手」页配置模型后，即可从当前记忆生成。",
                                    11.2,
                                    MUTED,
                                );
                            },
                            |ui| {
                                ui.with_layout(Layout::top_down(Align::Max), |ui| {
                                    profile_button(app, ui, "生成画像");
                                });
                            },
                        );
                    });
                ui.add_space(14.0);
            }

            if state.memory_docs.is_empty() {
                empty_card(
                    ui,
                    "还没有采集记忆",
                    "把 MyAgents、DSH 与 Codex 的记忆来源接入后，它们的原文快照会出现在这里。",
                );
                ui.add_space(28.0);
                return;
            }

            let query = app.search.trim().to_lowercase();
            let visible_docs: Vec<&MemoryDoc> = state
                .memory_docs
                .iter()
                .filter(|doc| {
                    app.selected_memory_source
                        .as_deref()
                        .is_none_or(|id| doc.source_id == id)
                })
                .filter(|doc| {
                    query.is_empty()
                        || doc.title.to_lowercase().contains(&query)
                        || doc.excerpt.to_lowercase().contains(&query)
                        || doc.layer.to_lowercase().contains(&query)
                        || doc.topic.to_lowercase().contains(&query)
                        || doc.rel_path.to_lowercase().contains(&query)
                        || doc.tags.iter().any(|tag| tag.to_lowercase().contains(&query))
                })
                .collect();
            let selected_doc = app
                .selected_memory_doc
                .as_deref()
                .and_then(|id| visible_docs.iter().find(|doc| doc.id == id).copied())
                .or_else(|| visible_docs.first().copied());

            let total = ui.available_width();
            let left_w = 190.0;
            let right_w = (total * 0.31).clamp(324.0, 364.0);
            let gap = 16.0;
            let mid_w = total - left_w - right_w - gap * 2.0;
            widgets::split_three(
                ui,
                [left_w, mid_w, right_w],
                gap,
                |sources_ui, docs_ui, preview_ui| {
                    sources_card(app, sources_ui, state);
                    docs_card(app, docs_ui, state, &visible_docs);
                    preview_card(app, preview_ui, state, selected_doc);
                },
            );
            ui.add_space(28.0);
        });
}

fn empty_card(ui: &mut Ui, title: &str, body: &str) {
    egui::Frame::new()
        .fill(alpha(SURFACE, 170))
        .stroke(Stroke::new(1.0, alpha(BORDER_STRONG, 120)))
        .corner_radius(CornerRadius::same(18))
        .inner_margin(Margin::same(22))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).font(display(20.0)).color(INK));
            ui.add_space(5.0);
            widgets::label_wrapped(ui, body, 12.5, MUTED);
        });
}

fn profile_card(app: &mut TrellisApp, ui: &mut Ui, profile: &Profile) {
    let frame = egui::Frame::new()
        .fill(Color32::from_rgb(241, 236, 225))
        .stroke(Stroke::new(1.0, alpha(BORDER_STRONG, 150)))
        .corner_radius(CornerRadius::same(22))
        .inner_margin(Margin::same(22));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (avatar_rect, _) =
                ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
            ui.painter()
                .circle_filled(avatar_rect.center(), 23.0, TERRA);
            ui.painter().circle_stroke(
                avatar_rect.center(),
                22.0,
                Stroke::new(1.0, alpha(CREAM, 70)),
            );
            ui.painter().text(
                avatar_rect.center(),
                Align2::CENTER_CENTER,
                "我",
                display(19.0),
                CREAM,
            );
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(format!("USER PROFILE  ·  {}", profile.version.to_uppercase()))
                        .font(font(10.2))
                        .color(mix(GOLD, INK, 0.25))
                        .strong(),
                );
                ui.add_space(3.0);
                ui.label(RichText::new("用户画像").font(font(17.0)).color(INK));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!(
                        "来自 {} 条记忆  ·  生成于 {}",
                        profile.source_count,
                        relative_time(&profile.generated_at)
                    ))
                    .font(font(10.6))
                    .color(FAINT),
                );
            });
        });
        ui.add_space(12.0);
        ui.add(
            Label::new(
                RichText::new(&profile.summary)
                    .font(display(19.5))
                    .color(INK),
            )
            .wrap()
            .selectable(false),
        );
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            for tag in &profile.tags {
                widgets::badge(ui, tag, mix(SAGE, INK, 0.3), alpha(SURFACE, 190));
            }
        });
        if !profile.sections.is_empty() {
            ui.add_space(16.0);
            widgets::hairline(ui);
            ui.add_space(12.0);
            let gap = 28.0;
            let column_w = ((ui.available_width() - gap) / 2.0).max(100.0);
            widgets::two_col(
                ui,
                column_w,
                column_w,
                gap,
                |ui| {
                    for section in profile.sections.iter().step_by(2) {
                        profile_section(ui, section);
                    }
                },
                |ui| {
                    for section in profile.sections.iter().skip(1).step_by(2) {
                        profile_section(ui, section);
                    }
                },
            );
        }
        ui.add_space(12.0);
        widgets::hairline(ui);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if let Some(model) = &profile.model {
                icons::paint(
                    ui.painter(),
                    Rect::from_center_size(
                        Pos2::new(ui.cursor().left() + 6.0, ui.cursor().top() + 8.0),
                        Vec2::splat(11.0),
                    ),
                    Icon::Sparkles,
                    FAINT,
                );
                ui.add_space(14.0);
                ui.label(RichText::new(model).font(font(10.5)).color(FAINT));
            } else {
                ui.label(
                    RichText::new("由全部记忆生成")
                        .font(font(10.5))
                        .color(FAINT),
                );
            }
        });
        ui.add_space(6.0);
        profile_button(app, ui, "重新生成画像");
    });
}

fn profile_button(app: &mut TrellisApp, ui: &mut Ui, label: &str) {
    if app.profile_busy {
        ui.add(
            Label::new(
                RichText::new("生成中…")
                    .font(font(11.0))
                    .color(FAINT),
            )
            .selectable(false),
        );
        return;
    }
    if widgets::small_button(ui, label, ButtonKind::Secondary)
        .on_hover_text("使用「助手」页配置的模型，基于当前记忆快照生成新的画像版本")
        .clicked()
    {
        if app.model_base_url.trim().is_empty() || app.model_name.trim().is_empty() {
            app.toast = Some((
                "请先在「助手」页填写模型 Base URL 与模型名".to_string(),
                Instant::now(),
            ));
            return;
        }
        app.profile_busy = true;
        app.send(HubCommand::GenerateProfile {
            config: app.model_config(),
            instructions: None,
        });
    }
}

fn profile_section(ui: &mut Ui, section: &hub_core::ProfileSection) {
    ui.label(
        RichText::new(&section.title)
            .font(font(11.0))
            .color(MUTED)
            .strong(),
    );
    ui.add_space(4.0);
    ui.add(
        Label::new(
            RichText::new(&section.body)
                .font(font(12.4))
                .color(TEXT),
        )
        .wrap()
        .selectable(false),
    );
    ui.add_space(12.0);
}

fn sources_card(app: &mut TrellisApp, ui: &mut Ui, state: &AppState) {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(18))
        .inner_margin(Margin::same(14))
        .shadow(tiny_shadow())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("SOURCES")
                    .font(font(10.2))
                    .color(FAINT)
                    .strong(),
            );
            ui.add_space(3.0);
            ui.label(RichText::new("记忆来源").font(font(15.5)).color(INK));
            ui.add_space(10.0);
            let all_count = state.memory_docs.len();
            let selected_all = app.selected_memory_source.is_none();
            if source_all_row(ui, all_count, selected_all).clicked() {
                app.selected_memory_source = None;
                app.selected_memory_doc = state.memory_docs.first().map(|doc| doc.id.clone());
            }
            ui.add_space(6.0);
            for source in &state.memory_sources {
                let selected = app.selected_memory_source.as_deref() == Some(source.id.as_str());
                let agent = state.agents.iter().find(|agent| agent.id == source.id);
                if source_row(ui, source, agent, selected).clicked() {
                    app.selected_memory_source = Some(source.id.clone());
                    app.selected_memory_doc = state
                        .memory_docs
                        .iter()
                        .find(|doc| doc.source_id == source.id)
                        .map(|doc| doc.id.clone());
                }
                ui.add_space(4.0);
            }
            ui.add_space(8.0);
            widgets::hairline(ui);
            ui.add_space(10.0);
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
                ui.add_space(16.0);
                ui.label(
                    RichText::new("快照只追加，不覆盖\n原文不重写，不归一化")
                        .font(font(10.4))
                        .color(FAINT),
                );
            });
        });
}

fn source_all_row(ui: &mut Ui, count: usize, selected: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::click());
    if selected {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(12), SURFACE_2);
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(12), alpha(INK, 5));
    }
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(10.0, 5.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    icons::paint(
        child.painter(),
        Rect::from_center_size(
            Pos2::new(child.cursor().left() + 8.0, rect.center().y),
            Vec2::splat(15.0),
        ),
        Icon::Layers,
        if selected { INK } else { MUTED },
    );
    child.add_space(22.0);
    child.label(
        RichText::new("全部来源")
            .font(font(12.3))
            .color(if selected { INK } else { TEXT }),
    );
    child.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.label(RichText::new(count.to_string()).font(font(10.8)).color(FAINT));
    });
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

fn source_row(
    ui: &mut Ui,
    source: &MemorySource,
    agent: Option<&hub_core::Agent>,
    selected: bool,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 62.0), Sense::click());
    if selected {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(12), SURFACE_2);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(12),
            Stroke::new(1.0, alpha(BORDER_STRONG, 140)),
            StrokeKind::Inside,
        );
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(12), alpha(INK, 5));
    }
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(10.0, 7.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    if let Some(agent) = agent {
        widgets::agent_avatar(&mut child, agent, 30.0);
    } else {
        let (dot, _) = child.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
        child
            .painter()
            .circle_filled(dot.center(), 15.0, color(&source.accent));
    }
    child.add_space(9.0);
    let width = (child.available_width() - 32.0).max(70.0);
    child.vertical(|ui| {
        ui.set_width(width);
        ui.label(
            RichText::new(&source.name)
                .font(font(12.3))
                .color(if selected { INK } else { TEXT }),
        );
        ui.add_space(1.0);
        ui.label(
            RichText::new(truncate(&source.kind, 12))
                .font(font(10.0))
                .color(FAINT),
        );
    });
    child.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.label(
            RichText::new(source.snapshot_count.to_string())
                .font(font(10.5))
                .color(FAINT),
        );
    });
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response.on_hover_text(&source.note)
}

fn docs_card(app: &mut TrellisApp, ui: &mut Ui, state: &AppState, docs: &[&MemoryDoc]) {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(18))
        .inner_margin(Margin::same(12))
        .shadow(tiny_shadow())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("ALL MEMORIES")
                            .font(font(10.2))
                            .color(FAINT)
                            .strong(),
                    );
                    ui.add_space(2.0);
                    ui.label(RichText::new("全部记忆").font(font(15.5)).color(INK));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(4.0);
                    widgets::badge(
                        ui,
                        &format!("{} 条", docs.len()),
                        MUTED,
                        alpha(INK, 7),
                    );
                });
            });
            ui.add_space(9.0);
            if docs.is_empty() {
                let (rect, _) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 120.0),
                    Sense::hover(),
                );
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    "没有匹配的记忆",
                    font(12.0),
                    FAINT,
                );
                return;
            }
            let selected = app
                .selected_memory_doc
                .as_deref()
                .map(str::to_string);
            for (index, doc) in docs.iter().enumerate() {
                let is_selected = selected.as_deref() == Some(doc.id.as_str())
                    || (selected.is_none()
                        && index == 0
                        && docs.first().map(|first| first.id.as_str()) == Some(doc.id.as_str()));
                let agent = state.agents.iter().find(|agent| agent.id == doc.source_id);
                if doc_row(ui, doc, agent, is_selected).clicked() {
                    app.selected_memory_doc = Some(doc.id.clone());
                }
                if index + 1 < docs.len() {
                    ui.add_space(3.0);
                }
            }
        });
}

fn doc_row(
    ui: &mut Ui,
    doc: &MemoryDoc,
    agent: Option<&hub_core::Agent>,
    selected: bool,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 94.0), Sense::click());
    if selected {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(13),
            Color32::from_rgb(244, 238, 228),
        );
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(13),
            Stroke::new(1.0, alpha(BORDER_STRONG, 150)),
            StrokeKind::Inside,
        );
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(13), alpha(INK, 4));
    }
    let (fg, bg) = layer_style(&doc.layer);
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(12.0, 9.0)))
            .layout(Layout::top_down(Align::Min)),
    );
    child.horizontal(|ui| {
        widgets::badge(ui, &doc.layer, fg, bg);
        ui.add_space(4.0);
        if let Some(agent) = agent {
            widgets::agent_avatar(ui, agent, 17.0);
            ui.label(
                RichText::new(&agent.name)
                    .font(font(10.2))
                    .color(MUTED),
            );
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(relative_time(&doc.captured_at))
                    .font(font(10.0))
                    .color(FAINT),
            );
        });
    });
    child.add_space(5.0);
    child.label(
        RichText::new(truncate(&doc.title, 28))
            .font(font(13.6))
            .color(INK),
    );
    child.add_space(2.0);
    child.add(
        Label::new(
            RichText::new(truncate(&doc.excerpt, 48))
                .font(font(11.2))
                .color(MUTED),
        )
        .wrap()
        .selectable(false),
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

fn layer_style(layer: &str) -> (Color32, Color32) {
    match layer {
        "用户" => (mix(BLUE, INK, 0.25), BLUE_SOFT),
        "身份" => (mix(SAGE, INK, 0.3), SAGE_SOFT),
        "长期记忆" => (mix(MINT_DARK, INK, 0.3), MINT_SOFT),
        "主题" => (mix(GOLD, INK, 0.3), GOLD_SOFT),
        "会话" => (mix(TERRA, INK, 0.25), TERRA_SOFT),
        "画像" => (mix(TERRA, INK, 0.25), TERRA_SOFT),
        _ => (MUTED, alpha(INK, 7)),
    }
}

fn preview_card(app: &mut TrellisApp, ui: &mut Ui, state: &AppState, doc: Option<&MemoryDoc>) {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(18))
        .inner_margin(Margin::same(18))
        .shadow(tiny_shadow())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let Some(doc) = doc else {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
                    ui.painter()
                        .circle_filled(rect.center(), 24.0, SURFACE_2);
                    icons::paint(
                        ui.painter(),
                        Rect::from_center_size(rect.center(), Vec2::splat(21.0)),
                        Icon::Bookmark,
                        FAINT,
                    );
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("选择一条记忆")
                            .font(display(19.0))
                            .color(INK),
                    );
                    ui.add_space(3.0);
                    ui.label(
                        RichText::new("在这里阅读只读原文")
                            .font(font(11.8))
                            .color(MUTED),
                    );
                });
                ui.add_space(40.0);
                return;
            };
            let source = state
                .memory_sources
                .iter()
                .find(|source| source.id == doc.source_id);
            ui.horizontal(|ui| {
                widgets::badge_with_dot(
                    ui,
                    "只读快照",
                    mix(MINT_DARK, INK, 0.25),
                    MINT_SOFT,
                    Some(MINT_DARK),
                );
                ui.add_space(8.0);
                if widgets::small_button(ui, "版本历史", ButtonKind::Secondary)
                    .on_hover_text("查看这条记忆的全部不可变快照")
                    .clicked()
                {
                    app.open_memory_history(&doc.id, &doc.title);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(&doc.snapshot_label)
                            .font(font(10.2))
                            .color(FAINT),
                    );
                });
            });
            ui.add_space(9.0);
            ui.add(
                Label::new(
                    RichText::new(&doc.rel_path)
                        .font(mono(10.2))
                        .color(FAINT),
                )
                .wrap()
                .selectable(false),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(&doc.title)
                    .font(display(22.0))
                    .color(INK),
            );
            ui.add_space(6.0);
            let (layer_fg, layer_bg) = layer_style(&doc.layer);
            ui.horizontal_wrapped(|ui| {
                widgets::badge(ui, &doc.layer, layer_fg, layer_bg);
                widgets::badge(ui, &doc.topic, MUTED, alpha(INK, 6));
                if let Some(source) = source {
                    widgets::badge(ui, &source.name, MUTED, alpha(INK, 6));
                }
                ui.label(
                    RichText::new(relative_time(&doc.captured_at))
                        .font(font(10.2))
                        .color(FAINT),
                );
            });
            ui.add_space(12.0);
            widgets::hairline(ui);
            ui.add_space(12.0);
            markdown_light(ui, &doc.content);
            ui.add_space(12.0);
            widgets::hairline(ui);
            ui.add_space(10.0);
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
                ui.add_space(16.0);
                ui.label(
                    RichText::new(format!(
                        "原文按字节保存  ·  {}  ·  SHA-256 {}",
                        format_bytes(doc.size_bytes),
                        &doc.sha256.chars().take(10).collect::<String>()
                    ))
                    .font(font(10.0))
                    .color(FAINT),
                );
            });
            if !doc.tags.is_empty() {
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    for tag in &doc.tags {
                        widgets::badge(ui, &format!("#{tag}"), MUTED, alpha(INK, 6));
                    }
                });
            }
        });
}

pub(crate) fn markdown_light(ui: &mut Ui, content: &str) {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            ui.add_space(5.0);
            continue;
        }
        let cleaned = trimmed.replace("**", "");
        if let Some(rest) = cleaned.strip_prefix("## ") {
            ui.add_space(4.0);
            ui.label(
                RichText::new(rest)
                    .font(font(14.0))
                    .color(INK),
            );
            ui.add_space(4.0);
        } else if let Some(rest) = cleaned.strip_prefix("# ") {
            ui.add_space(4.0);
            ui.label(
                RichText::new(rest)
                    .font(display(18.0))
                    .color(INK),
            );
            ui.add_space(4.0);
        } else if let Some(rest) = cleaned.strip_prefix("- ") {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(11.0), Sense::hover());
                ui.painter().circle_filled(
                    Pos2::new(rect.left() + 4.0, rect.center().y),
                    1.9,
                    MINT_DARK,
                );
                ui.add_space(2.0);
                ui.add(
                    Label::new(
                        RichText::new(rest)
                            .font(font(12.8))
                            .color(TEXT),
                    )
                    .wrap()
                    .selectable(false),
                );
            });
            ui.add_space(3.0);
        } else {
            ui.add(
                Label::new(
                    RichText::new(&cleaned)
                        .font(font(12.8))
                        .color(TEXT),
                )
                .wrap()
                .selectable(false),
            );
            ui.add_space(4.0);
        }
    }
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    }
}
