//! On-demand assistant. Local queries and navigation never enter the model
//! path. A model is opt-in and its outgoing prompt is reviewed in an editor.
use super::*;
use egui::{pos2, vec2, Align2, Rect, Stroke, StrokeKind};
use std::collections::VecDeque;
#[path = "native_briefing.rs"]
mod briefing;
#[path = "native_intents.rs"]
mod intents;
#[path = "native_scope.rs"]
pub(super) mod scope;

pub(super) fn width(available: f32) -> f32 {
    (available * 0.35).clamp(412., 476.).min(available)
}

pub(super) struct Exchange {
    pub question: String,
    pub answer: String,
    pub source: String,
    pub result: Option<Route>,
}

#[derive(Default)]
pub(super) struct Assistant {
    pub draft: String,
    pub history: VecDeque<Exchange>,
    pub peek: bool,
    pub open: bool,
    pub tab: usize,
    focus: bool,
    scroll_to_reply: bool,
    pub unread: bool,
    pub model: String,
    pub scope: Option<scope::Scope>,
    pub pending: String,
    pub preview_until: Option<Instant>,
    // Refresh only the question which triggered the local history read.
    reading_project: Option<String>,
}

impl Assistant {
    pub(super) fn show(&mut self, tab: usize) {
        self.open = true;
        self.tab = tab;
        self.peek = false;
    }
    pub(super) fn open_needs(&mut self) {
        self.show(0);
    }
    pub(super) fn open_chat(&mut self, focus: bool) {
        self.show(2);
        self.focus = focus;
        self.scroll_to_reply = true;
    }
    pub(super) fn hide(&mut self) {
        self.open = false;
        self.focus = false;
    }
    pub(super) fn finish_model(&mut self) {
        self.scope = None;
        self.preview_until = None;
        self.pending.clear();
    }
    pub(super) fn push(
        &mut self,
        question: &str,
        answer: &str,
        source: &str,
        result: Option<Route>,
    ) {
        let result_local = result.is_some();
        self.reading_project = None;
        self.history.truncate(11);
        self.history.push_front(Exchange {
            question: question.to_owned(),
            answer: answer.to_owned(),
            source: source.to_owned(),
            result,
        });
        self.peek = result_local;
        self.scroll_to_reply = true;
        self.unread = !result_local && (!self.open || self.tab != 2);
    }
}

impl Route {
    // A missing or filtered-out focus must not turn into an all-project query.
    fn selected_projects<'a, 'q>(
        &'q self,
        d: &'a Value,
        q: &'q str,
    ) -> impl Iterator<Item = &'a Value> + 'q
    where
        'a: 'q,
    {
        matching_projects(d, q).filter(move |p| {
            !text(&p["id"]).is_empty()
                && (self.project_focus.is_empty() || p["id"] == self.project_focus)
        })
    }
}

impl Screen {
    pub(super) fn ask_model(&mut self, m: &Value) {
        if self.has_preview() {
            self.assistant.open_chat(false);
            return;
        }
        self.assistant.scope = scope::Scope::capture(self);
        let scope = self
            .assistant
            .scope
            .as_ref()
            .map(|s| s.caption())
            .unwrap_or("本机工作记录");
        let p = json!({"model":m["model"],"profile_id":m["id"],"identity":m["identity"],
            "question":self.assistant.draft,"scope":scope});
        self.edit(work::Form::new(
            format!("发送到 {}", text(&m["base_url"])),
            "manager-ask",
            p,
            vec![work::Field::Body("question", scope)],
        ));
    }

    fn local_hint(&self) -> String {
        let d = &self.snapshot.data;
        let h = &d["hub"];
        let r = &self.route;
        let compact = |name: &str| {
            let mut chars = name.chars();
            let mut part: String = chars.by_ref().take(12).collect();
            if chars.next().is_some() {
                part.push('…');
            }
            part
        };
        match r.page {
            0 => "想从哪件事接着做？".into(),
            1 if !r.task_focus.is_empty() => "问问当前任务的下一步…".into(),
            1 | 6 => {
                let (project, agent) = if r.page == 1 {
                    (&r.board.project, client_name(h, &r.board.task_agent))
                } else {
                    (&r.project_focus, "")
                };
                let project = matching_projects(d, "")
                    .find(|p| p["id"] == project.as_str())
                    .map(project_label)
                    .unwrap_or_default();
                let scope = [project.as_str(), agent]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .map(compact)
                    .collect::<Vec<_>>();
                if !scope.is_empty() {
                    format!("查看{}的进度…", scope.join(" · "))
                } else if r.page == 6 {
                    "查找项目，或查看项目进度…".into()
                } else {
                    "问问当前进度、阻塞或下一步…".into()
                }
            }
            2 if r.session_focus.is_some() => "问问下一步，或查看关联任务…".into(),
            2 if !r.source_filter.is_empty() => format!(
                "在 {} 的会话中查找…",
                compact(client_name(h, &r.source_filter))
            ),
            2 => "想找回哪段对话？".into(),
            4 if r.docs_tab != 0 => format!(
                "在{}中查找…",
                if r.docs_tab == 1 {
                    "本机笔记"
                } else {
                    "规则文件"
                }
            ),
            10 | 11 => "查找本机任务或会话…".into(),
            _ => format!("在{}中查找…", PAGES[r.page]),
        }
    }

    pub(super) fn selected_model(&self) -> Option<&Value> {
        let profiles = self
            .tools
            .results
            .get("manager-info")
            .map(|v| items(&v["profiles"]))
            .unwrap_or_default();
        profiles.iter().find(|m| {
            m["configured"] == true
                && m["trusted"] == true
                && m["id"] == self.assistant.model
                && !self.assistant.model.is_empty()
        })
    }
    pub(super) fn discard_preview(&mut self) {
        self.tools.results.remove("manager-ask");
        if self.assistant.draft.is_empty() {
            self.assistant.draft = std::mem::take(&mut self.assistant.pending);
        }
        self.assistant.finish_model();
    }
    pub(super) fn expire_preview(&mut self, now: Instant) {
        if self
            .assistant
            .preview_until
            .is_some_and(|deadline| deadline <= now)
        {
            self.discard_preview();
            if self.assistant.open {
                self.messages.info("本轮预览已过期，需重新提问");
            }
        }
    }
    fn has_preview(&self) -> bool {
        self.tools
            .results
            .get("manager-ask")
            .is_some_and(|v| v["ticket"].is_string())
    }

    pub(super) fn pending_count(&self) -> usize {
        self.snapshot
            .brief
            .count(chrono::Utc::now().timestamp_millis())
            + usize::from(self.has_preview())
    }

    pub(super) fn assistant_button(&mut self, ui: &Ui, r: Rect, n: usize) {
        let c = colors(ui);
        let res = hit(ui, r, "open-assistant", "助手");
        let on = self.assistant.open || res.hovered();
        ui.painter().rect(
            r,
            10,
            if on { c.tint } else { c.surface },
            Stroke::new(1., if on { c.accent } else { c.rule }),
            StrokeKind::Inside,
        );
        let x = r.left_center() + vec2(if n == 0 { 29. } else { 17. }, 0.);
        icon(ui, x, Glyph::Spark, 18., c.accent);
        at(
            ui,
            x + vec2(14., 0.),
            "助手",
            weight(14.),
            if on { c.accent } else { c.ink },
        );
        if n > 0 {
            let count = if n > 99 { "99+".into() } else { n.to_string() };
            badge(
                ui,
                r.right_center() - vec2(21., 0.),
                &count,
                Color32::WHITE,
                c.primary,
            );
        } else if self.assistant.unread {
            ui.painter()
                .circle_filled(r.right_center() - vec2(13., 7.), 3., c.accent);
        }
        if res.clicked() && self.modal_free() {
            if self.assistant.unread && n == 0 {
                self.assistant.open_chat(false);
            } else if n > 0 || !self.snapshot.brief.needs.is_empty() {
                self.assistant.open_needs();
            } else {
                self.assistant.show(1);
            }
        }
        res.on_hover_text(if cfg!(target_os = "macos") {
            "助手 · ⌘ J 提问"
        } else {
            "助手 · Ctrl+J 提问"
        });
    }

    pub(super) fn assistant_peek(&mut self, ui: &mut Ui) {
        if self.assistant.open || !self.assistant.peek {
            return;
        }
        let Some(turn) = self.assistant.history.front() else {
            return;
        };
        let c = colors(ui);
        let r = ui.allocate_space(vec2(ui.available_width(), 36.)).1;
        ui.painter().rect_filled(r, 9, c.tint);
        icon(
            ui,
            r.left_center() + vec2(18., 0.),
            Glyph::Spark,
            16.,
            c.accent,
        );
        line(
            ui,
            r.left_center() + vec2(35., 0.),
            r.width() - 88.,
            &turn.answer,
            regular(13.5),
            c.ink,
        );
        let open = hit(
            ui,
            Rect::from_min_max(r.min, r.max - vec2(42., 0.)),
            "assistant-history",
            "查看回复",
        );
        if open.clicked() {
            self.assistant.open_chat(false);
        }
        let close = Rect::from_center_size(r.right_center() - vec2(20., 0.), vec2(26., 26.));
        if arrow(ui, close, "dismiss-answer", "收起回复", Glyph::Close).clicked() {
            self.assistant.peek = false;
        }
    }

    pub(super) fn assistant_drawer(
        &mut self,
        ctx: &egui::Context,
        busy: bool,
        send: &mut Option<Action>,
    ) {
        let bounds = ctx.content_rect();
        let w = width(bounds.width());
        let h = bounds.height();
        let id = egui::Id::unique("assistant-drawer");
        let c = palette(ctx.theme() == egui::Theme::Dark);
        let response = egui::Modal::new(id)
            .area(
                egui::Modal::default_area(id)
                    .anchor(Align2::RIGHT_TOP, vec2(0., 0.))
                    .default_size(vec2(w, h)),
            )
            .backdrop_color(Color32::from_rgba_unmultiplied(14, 14, 29, 46))
            .frame(
                egui::Frame::NONE
                    .fill(c.canvas)
                    .shadow(egui::epaint::Shadow {
                        offset: [-5, 0],
                        blur: 24,
                        spread: 0,
                        color: Color32::from_black_alpha(20),
                    }),
            )
            .show(ctx, |ui| {
                let r = ui.allocate_space(vec2(w, h)).1;
                let head = Rect::from_min_size(r.min, vec2(w, 62.));
                shell::continuity::banner(ui, head);
                icon(
                    ui,
                    head.left_center() + vec2(32., 0.),
                    Glyph::Spark,
                    23.,
                    c.accent,
                );
                at(
                    ui,
                    head.left_center() + vec2(52., 0.),
                    "助手",
                    weight(19.),
                    c.ink,
                );
                let button = |dx: f32| {
                    Rect::from_center_size(head.right_center() - vec2(dx, 0.), vec2(31., 31.))
                };
                if arrow(
                    ui,
                    button(70.),
                    "assistant-settings",
                    "助手设置",
                    Glyph::Settings,
                )
                .clicked()
                {
                    self.assistant.hide();
                    self.visit(11, send);
                    return;
                }
                if arrow(ui, button(30.), "close-assistant", "关闭助手", Glyph::Close).clicked()
                {
                    self.assistant.hide();
                    return;
                }
                let n = self.pending_count();
                let top =
                    Rect::from_min_size(head.left_bottom() + vec2(18., 13.), vec2(w - 36., 37.));
                let title = if n == 0 {
                    "待处理".to_owned()
                } else {
                    format!("待处理 {n}")
                };
                let chat = if self.assistant.unread {
                    "对话 · 新"
                } else {
                    "对话"
                };
                tabs(
                    ui,
                    top,
                    "assistant-tabs",
                    &[&title, "已整理", chat],
                    &mut self.assistant.tab,
                );
                let foot = Rect::from_min_max(r.left_bottom() - vec2(0., 129.), r.max);
                let body = Rect::from_min_max(
                    top.left_bottom() + vec2(0., 11.),
                    foot.right_top() - vec2(18., 6.),
                );
                let mut list = ui.new_child(egui::UiBuilder::new().max_rect(body));
                list.set_clip_rect(body.intersect(ui.clip_rect()).expand(1.));
                let tab = self.assistant.tab;
                let mut scroll = egui::ScrollArea::vertical()
                    .id_salt(("assistant-list", tab))
                    .auto_shrink([false, false]);
                if tab == 2 && self.assistant.scroll_to_reply {
                    scroll = scroll.vertical_scroll_offset(0.);
                    self.assistant.scroll_to_reply = false;
                }
                scroll.show(&mut list, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 7.;
                    match tab {
                        0 => self.decisions(ui, busy, send),
                        1 => self.organized(ui, send),
                        _ => {
                            self.assistant.unread = false;
                            self.chat(ui, busy, send);
                        }
                    }
                    ui.add_space(7.);
                });
                if self.assistant.open {
                    self.composer(ui, foot, busy, send);
                }
            });
        if response.should_close() {
            self.assistant.hide();
        }
    }

    fn composer(&mut self, ui: &mut Ui, r: Rect, busy: bool, send: &mut Option<Action>) {
        let c = colors(ui);
        let id = egui::Id::unique("assistant-draft");
        if self.assistant.focus {
            ui.memory_mut(|m| m.request_focus(id));
            self.assistant.focus = ui.is_sizing_pass();
        }
        let p = ui.painter().clone();
        p.rect_filled(r, 0, c.surface);
        rule(ui, r.left_top(), r.right_top());
        let loaded = !self.snapshot.data.is_null();
        let model = self.selected_model().cloned();
        let y = r.top() + 26.;
        let mut left = r.left() + 18.;
        for (caption, jump) in self.shortcuts() {
            let w = caption.chars().count() as f32 * 13. + 23.;
            let choice = Rect::from_min_size(pos2(left, y - 13.), vec2(w, 26.));
            let res = hit(ui, choice, ("hint", caption), caption);
            p.rect_filled(choice, 8, if res.hovered() { c.tint } else { c.rail });
            p.text(
                choice.center(),
                Align2::CENTER_CENTER,
                caption,
                regular(12.5),
                c.accent,
            );
            if res.clicked() && loaded {
                self.follow_local(caption, jump, send);
            }
            left += w + 7.;
        }
        let hint = if cfg!(target_os = "macos") {
            "⌘ J 提问"
        } else {
            "Ctrl+J 提问"
        };
        right(ui, pos2(r.right() - 20., y), hint, regular(12.), c.muted);
        let input = Rect::from_min_max(r.min + vec2(18., 48.), r.max - vec2(18., 37.));
        let focused = ui.memory(|m| m.has_focus(id));
        p.rect(
            input,
            10,
            c.surface,
            Stroke::new(1., if focused { c.accent } else { c.rule }),
            StrokeKind::Inside,
        );
        let source = if let Some(m) = &model {
            format!("{} · 发送前核对", text(&m["name"]))
        } else {
            "本机查询".to_owned()
        };
        let area = if !self.route.task_focus.is_empty() {
            "当前任务"
        } else if self.route.session_focus.is_some() {
            "当前会话"
        } else if !self.route.project_focus.is_empty() {
            "当前项目"
        } else if !self.route.query.is_empty() {
            "当前筛选"
        } else {
            PAGES[self.route.page]
        };
        line(
            ui,
            r.left_bottom() + vec2(21., -19.),
            r.width() - 144.,
            &source,
            regular(12.),
            c.muted,
        );
        right(
            ui,
            r.right_bottom() - vec2(21., 19.),
            area,
            regular(12.),
            c.muted,
        );
        let submit = Rect::from_center_size(input.right_center() - vec2(18., 0.), vec2(30., 30.));
        let can_ask = loaded && (!busy || model.is_none());
        let ready = !self.assistant.draft.trim().is_empty() && can_ask;
        let response = hit(
            ui,
            submit,
            "ask",
            if model.is_some() {
                "预览问题"
            } else {
                "查询本机"
            },
        );
        p.rect_filled(
            submit,
            10,
            if ready {
                if response.hovered() {
                    c.primary_hover
                } else {
                    c.primary
                }
            } else {
                c.tint
            },
        );
        icon(
            ui,
            submit.center(),
            Glyph::Up,
            17.,
            if ready { Color32::WHITE } else { c.accent },
        );
        let hint = if model.is_some() {
            "输入问题，发送前核对内容".into()
        } else {
            self.local_hint()
        };
        let field = Rect::from_min_max(
            input.min + vec2(5., 0.),
            pos2(submit.left() - 8., input.bottom()),
        );
        let editor = egui::TextEdit::singleline(&mut self.assistant.draft)
            .id(id)
            .char_limit(3000)
            .font(regular(14.5))
            .hint_text(RichText::new(hint).color(c.muted))
            .frame(egui::Frame::NONE)
            .desired_width(field.width())
            .align(Align2::LEFT_CENTER);
        let edit = ui.place(field, editor);
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ready && (response.clicked() || enter) {
            if let Some(m) = model {
                self.assistant.open_chat(false);
                self.ask_model(&m);
            } else {
                let question = std::mem::take(&mut self.assistant.draft);
                self.ask_local(question.trim(), send);
                if enter && self.assistant.open && self.modal_free() {
                    ui.memory_mut(|m| m.request_focus(id));
                }
            }
        }
    }
    fn chat(&mut self, ui: &mut Ui, busy: bool, send: &mut Option<Action>) {
        if let Some(reply) = self
            .tools
            .results
            .get("manager-ask")
            .filter(|v| v["ticket"].is_string())
        {
            section(ui, Glyph::Send, "发送前核对", None, |_| {});
            card(ui, |ui| {
                title(ui, &self.assistant.pending);
                meta(ui, &["仅发送以下摘录，预览 10 分钟内有效"]);
                meta(ui, &[text(&reply["continuation"]["model"])]);
                for (call, result) in items(&reply["calls"]).iter().zip(items(&reply["previews"])) {
                    let title = match text(&call["name"]) {
                        "list_sessions" => "会话状态",
                        "search_memory" => "记忆摘录",
                        "propose_task_change" => "变更建议所需记录",
                        "analyze_progress" => "进度记录",
                        _ => "任务记录",
                    };
                    inset(ui, |ui| {
                        ui.label(strong(ui, title, 14.));
                        ui.add(egui::Label::new(text(result)).wrap().selectable(true));
                    });
                }
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if action(ui, "发送以上结果") {
                            let mut p = reply["continuation"].clone();
                            p["results"] = reply["previews"].clone();
                            *send = Some(("manager-ask", p));
                        }
                        if ui.button("取消本轮").clicked() {
                            *send = Some(("manager-cancel", json!({"ticket":reply["ticket"]})))
                        }
                    })
                });
            });
        }
        section(ui, Glyph::Chat, "本次对话", None, |ui| {
            if !self.assistant.history.is_empty() && ui.link("清空对话").clicked() {
                self.assistant.history.clear();
                self.assistant.peek = false;
            }
        });
        if self.assistant.history.is_empty() && !self.has_preview() {
            card(ui, |ui| {
                title(ui, "可以这样问");
                for query in [
                    "上次做到哪了",
                    "查看项目进度",
                    "待我验收",
                    "有哪些阻塞",
                    "我关注的会话",
                    "打开收件箱",
                ] {
                    if ui.link(query).clicked() {
                        self.ask_local(query, send);
                    }
                }
                meta(ui, &["以上快捷查询只在本机执行"]);
            });
        }
        let mut reopen = None;
        for turn in &self.assistant.history {
            card(ui, |ui| {
                ui.label(strong(ui, &turn.question, 16.));
                inset(ui, |ui| {
                    ui.add(egui::Label::new(&turn.answer).wrap().selectable(true));
                });
                ui.horizontal(|ui| {
                    meta(ui, &[&turn.source]);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(target) = &turn.result {
                            if target.page != 11 && ui.link("查看结果").clicked() {
                                reopen = Some(target.clone());
                            }
                        }
                        if ui.link("复制回复").clicked() {
                            self.messages.copy(ui, turn.answer.clone());
                        }
                    });
                });
            });
        }
        if let Some(route) = reopen {
            self.assistant.hide();
            if self.route == route {
                return;
            }
            let origin = self.route.clone();
            self.visit(route.page, send);
            if !route.task_focus.is_empty() || route.session_focus.is_some() {
                self.trail.push(origin);
            }
            self.route = route;
            if self.project_readable() {
                *send = self.page_read();
            }
        }
    }
}
