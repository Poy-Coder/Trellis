//! Resident assistant. Local queries and navigation never enter the model
//! path. A model is opt-in and its outgoing prompt is reviewed in an editor.
use super::*;
use egui::{pos2, vec2, Align2, Rect, Stroke, StrokeKind};
use std::collections::VecDeque;
#[path = "native_intents.rs"]
mod intents;
#[path = "native_scope.rs"]
pub(super) mod scope;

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
    pub model: String,
    pub scope: Option<scope::Scope>,
    pub pending: String,
}

impl Assistant {
    pub(super) fn finish_model(&mut self) {
        self.scope = None;
        self.pending.clear();
    }
    pub(super) fn push(
        &mut self,
        question: &str,
        answer: &str,
        source: &str,
        result: Option<Route>,
    ) {
        self.history.truncate(11);
        self.history.push_front(Exchange {
            question: question.to_owned(),
            answer: answer.to_owned(),
            source: source.to_owned(),
            result,
        });
        self.peek = true;
    }
}

impl Screen {
    pub(super) fn ask_model(&mut self, m: &Value) {
        if self
            .tools
            .results
            .get("manager-ask")
            .is_some_and(|v| v["ticket"].is_string())
        {
            self.visit(11, &mut None);
            self.notice = "请先核对或取消上一次工具请求。".into();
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
        let h = &self.snapshot.data["hub"];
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
            1 => {
                let project = items(&h["projects"])
                    .iter()
                    .find(|p| p["id"] == r.board.project)
                    .map(|p| text(&p["name"]))
                    .unwrap_or_default();
                let agent = client_name(h, &r.board.task_agent);
                let scope = [project, agent]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .map(compact)
                    .collect::<Vec<_>>();
                if !scope.is_empty() {
                    format!("查看{}的进度…", scope.join(" · "))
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

    pub(super) fn assistant_dock(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        enabled: bool,
        busy: bool,
        send: &mut Option<Action>,
    ) {
        let c = colors(ui);
        let short = r.height() < 96.;
        let id = egui::Id::unique("assistant-draft");
        let focused = ui.memory(|mem| mem.has_focus(id));
        let p = ui.painter().clone();
        let mut shape = egui::epaint::RectShape::filled(r, 17, c.surface);
        shape.stroke = Stroke::new(1., if focused { c.focus } else { c.border });
        shape.stroke_kind = StrokeKind::Inside;
        p.add(
            egui::epaint::Shadow {
                offset: [0, 4],
                blur: 17,
                spread: 0,
                color: if ui.visuals().dark_mode {
                    Color32::from_black_alpha(42)
                } else {
                    Color32::from_rgba_unmultiplied(75, 58, 160, 21)
                },
            }
            .as_shape(r, 17),
        );
        p.add(shape);
        let y = r.top() + if short { 21. } else { 25. };
        let x = r.left() + 17.;
        let icon_pos = pos2(x + 9., y);
        icon(ui, icon_pos, Glyph::Spark, 20., c.accent);
        at(ui, pos2(x + 26., y), "管理助手", weight(14.5), c.ink);
        let history = Rect::from_center_size(pos2(r.right() - 27., y), vec2(29., 29.));
        let history_button = arrow(
            ui,
            history,
            "assistant-history",
            "对话与模型设置",
            Glyph::History,
        );
        if history_button.clicked()
            || hit(
                ui,
                Rect::from_center_size(pos2(x + 42., y), vec2(90., 28.)),
                "open-assistant",
                "管理助手",
            )
            .clicked()
        {
            self.visit(11, send);
        }
        let profiles = self
            .tools
            .results
            .get("manager-info")
            .map(|v| items(&v["profiles"]))
            .unwrap_or_default();
        let model = profiles
            .iter()
            .find(|m| {
                m["configured"] == true
                    && m["trusted"] == true
                    && m["id"] == self.assistant.model
                    && !self.assistant.model.is_empty()
            })
            .cloned();
        let target = model.as_ref().map(|m| text(&m["name"])).unwrap_or("本机");
        let select = Rect::from_min_size(
            pos2(x + 96., y - 12.),
            vec2(if model.is_some() { 104. } else { 62. }, 24.),
        );
        let menu = hit(ui, select, "assistant-mode", "选择助手");
        p.rect_filled(select, 7, if menu.hovered() { c.tint } else { c.inset });
        line(
            ui,
            select.left_center() + vec2(10., 0.),
            select.width() - 28.,
            target,
            regular(12.),
            c.body,
        );
        icon(
            ui,
            select.right_center() - vec2(12., 0.),
            Glyph::Down,
            12.,
            c.muted,
        );
        let mut settings = false;
        egui::Popup::menu(&menu).show(|ui| {
            ui.set_width(190.);
            if ui.selectable_label(model.is_none(), "本机").clicked() {
                self.assistant.model.clear();
                ui.close();
            }
            for m in profiles
                .iter()
                .filter(|m| m["configured"] == true && m["trusted"] == true)
            {
                if ui
                    .selectable_label(m["id"] == self.assistant.model, text(&m["name"]))
                    .clicked()
                {
                    self.assistant.model = text(&m["id"]).into();
                    ui.close();
                }
            }
            ui.separator();
            if ui.button("对话与模型设置").clicked() {
                settings = true;
                ui.close();
            }
        });
        if settings {
            self.visit(11, send);
        }
        let loaded = enabled && !self.snapshot.data.is_null();
        let mut next = None;
        let mut end = history.left() - 9.;
        for (caption, jump) in self.shortcuts().into_iter().rev() {
            let w = caption.chars().count() as f32 * 12.5 + 20.;
            if end - w < select.right() + 8. {
                continue;
            }
            let choice = Rect::from_min_size(pos2(end - w, y - 12.5), vec2(w, 25.));
            let res = hit(ui, choice, ("hint", caption), caption);
            p.rect_filled(choice, 8, if res.hovered() { c.tint } else { c.hover });
            p.text(
                choice.center(),
                Align2::CENTER_CENTER,
                caption,
                regular(12.5),
                c.accent,
            );
            if res.clicked() && loaded {
                next = Some((caption, jump));
            }
            end -= w + 6.;
        }
        if let Some((caption, jump)) = next {
            self.follow_local(caption, jump, send);
        }
        let input = Rect::from_min_max(
            r.left_bottom() + vec2(11., -if short { 42. } else { 50. }),
            r.right_bottom() - vec2(11., 10.),
        );
        if self.assistant.peek {
            if let Some(last) = self.assistant.history.front() {
                let answer =
                    Rect::from_min_max(pos2(x, y + 12.), pos2(r.right() - 17., input.top() + 3.));
                let close =
                    Rect::from_center_size(answer.right_center() - vec2(8., 0.), vec2(21., 21.));
                let message = last.answer.as_str();
                let res = hit(
                    ui,
                    Rect::from_min_max(answer.min, answer.max - vec2(26., 0.)),
                    "answer",
                    "查看完整回复",
                );
                line(
                    ui,
                    answer.left_center(),
                    answer.width() - 26.,
                    message,
                    regular(13.),
                    if res.hovered() { c.accent } else { c.body },
                );
                if res.on_hover_text(message).clicked() {
                    self.visit(11, send);
                }
                if arrow(ui, close, "dismiss-answer", "收起回复", Glyph::Close).clicked() {
                    self.assistant.peek = false;
                }
            }
        }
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
        if enabled && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::J)) {
            ui.memory_mut(|m| m.request_focus(id));
        }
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
                self.ask_model(&m);
            } else {
                let question = std::mem::take(&mut self.assistant.draft);
                self.ask_local(question.trim(), send);
                if enter && self.modal_free() {
                    ui.memory_mut(|m| m.request_focus(id));
                }
            }
        }
    }
}
