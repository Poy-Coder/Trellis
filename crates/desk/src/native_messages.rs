//! Short-lived, in-process feedback. These messages never become work items,
//! reminders, a notification history or a second copy of clipboard contents.
use super::*;
use egui::{vec2, Align2, Rect, Stroke, StrokeKind};
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Success,
    Info,
    Error,
    Sync,
}
impl Kind {
    fn seconds(self) -> f64 {
        match self {
            Self::Success => 2.8,
            Self::Info => 4.5,
            Self::Error | Self::Sync => 7.0,
        }
    }
}
struct Bubble {
    id: u64,
    kind: Kind,
    text: String,
    remaining: f64,
    last: Option<f64>,
    hovered: bool,
}

#[derive(Default)]
pub(super) struct Messages {
    next: u64,
    stack: VecDeque<Bubble>,
    sync_issue: String,
}
impl Messages {
    pub(super) fn success(&mut self, message: impl AsRef<str>) {
        self.push(Kind::Success, message.as_ref());
    }
    pub(super) fn info(&mut self, message: impl AsRef<str>) {
        self.push(Kind::Info, message.as_ref());
    }
    pub(super) fn error(&mut self, message: impl AsRef<str>) {
        self.push(Kind::Error, message.as_ref());
    }
    pub(super) fn copy(&mut self, ui: &Ui, content: String) {
        ui.ctx().copy_text(content);
        self.success("已复制");
    }
    pub(super) fn issue(&self) -> &str {
        &self.sync_issue
    }
    // An automatic refresh can report the same outage indefinitely. Signal it
    // once, and keep the retry control marked until a fresh snapshot arrives.
    pub(super) fn sync(&mut self, issue: &str) {
        if self.sync_issue == issue {
            return;
        }
        if issue.is_empty() {
            self.stack.retain(|b| b.kind != Kind::Sync);
        }
        let first = self.sync_issue.is_empty();
        self.sync_issue = issue.to_owned();
        if first && !issue.is_empty() {
            self.push(Kind::Sync, &format!("同步失败，可点刷新重试。{issue}"));
        }
    }
    fn push(&mut self, kind: Kind, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let text = if text.chars().nth(512).is_some() {
            format!("{}…", text.chars().take(512).collect::<String>())
        } else {
            text.to_owned()
        };
        let duration = kind
            .seconds()
            .max((text.chars().count() as f64 / 9.).min(10.));
        if let Some(i) = self
            .stack
            .iter()
            .position(|b| b.kind == kind && b.text == text)
        {
            let row = &mut self.stack[i];
            row.remaining = duration;
            row.last = None;
            return;
        }
        self.next = self.next.wrapping_add(1);
        if self.stack.len() == 3 {
            let index = self
                .stack
                .iter()
                .rposition(|v| !v.hovered && matches!(v.kind, Kind::Success | Kind::Info))
                .unwrap_or(2);
            self.stack.remove(index);
        }
        self.stack.push_front(Bubble {
            id: self.next,
            kind,
            text,
            remaining: duration,
            last: None,
            hovered: false,
        });
    }
    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }

    fn advance(&mut self, now: f64) {
        for b in &mut self.stack {
            if let Some(then) = b.last.replace(now) {
                if !b.hovered {
                    b.remaining -= (now - then).max(0.);
                }
            }
        }
        self.stack.retain(|b| b.remaining > 0.);
    }
    pub(super) fn show(&mut self, ctx: &egui::Context, top: f32, drawer: bool) {
        if self.stack.is_empty() {
            return;
        }
        self.advance(ctx.input(|i| i.time));
        let width = ctx.content_rect().width();
        let reserved = if drawer { assistant::width(width) } else { 0. };
        let mut y = top.max(12.);
        let mut close = None;
        for b in &mut self.stack {
            let id = egui::Id::unique(("message", b.id));
            let c = palette(ctx.theme() == egui::Theme::Dark);
            let (fg, bg, glyph) = match b.kind {
                Kind::Success => (c.success, c.success_bg, Glyph::Check),
                Kind::Info => (c.accent, c.tint, Glyph::Spark),
                Kind::Error | Kind::Sync => (c.danger, c.danger_bg, Glyph::Alert),
            };
            let max = (width - reserved - 128.).clamp(130., 440.);
            let mut job = egui::text::LayoutJob::simple(b.text.clone(), regular(14.), c.ink, max);
            job.wrap.max_rows = 3;
            job.wrap.break_anywhere = true;
            let galley = ctx.fonts_mut(|f| f.layout_job(job));
            let size = vec2(
                galley.size().x.max(58.) + 84.,
                (galley.size().y + 22.).max(44.),
            );
            egui::Area::new(id)
                .order(egui::Order::Tooltip)
                .movable(false)
                .anchor(Align2::CENTER_TOP, vec2(-reserved * 0.5, y))
                .default_size(size)
                .show(ctx, |ui| {
                    let r = ui.allocate_space(size).1;
                    b.hovered = ui.rect_contains_pointer(r);
                    let opacity = if b.hovered {
                        1.
                    } else {
                        (b.remaining / 0.22).min(1.) as f32
                    };
                    ui.multiply_opacity(opacity);
                    let p = ui.painter();
                    p.add(
                        egui::epaint::Shadow {
                            offset: [0, 4],
                            blur: 16,
                            spread: 0,
                            color: Color32::from_black_alpha(33),
                        }
                        .as_shape(r, 13),
                    );
                    p.rect(
                        r,
                        13,
                        c.surface,
                        Stroke::new(1., c.border),
                        StrokeKind::Inside,
                    );
                    let pos = r.left_center() + vec2(23., 0.);
                    p.circle_filled(pos, 11., bg);
                    icon(ui, pos, glyph, 15., fg);
                    p.galley(
                        r.left_center() + vec2(44., -galley.size().y * 0.5),
                        galley.clone(),
                        c.ink,
                    );
                    let hitbox =
                        Rect::from_center_size(r.right_center() - vec2(21., 0.), vec2(26., 26.));
                    let label = ui.interact(
                        Rect::from_min_max(r.min, r.max - vec2(36., 0.)),
                        id.with("text"),
                        egui::Sense::hover(),
                    );
                    label.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Label, true, &b.text)
                    });
                    if galley.elided {
                        label.on_hover_text(&b.text);
                    }
                    if arrow(
                        ui,
                        hitbox,
                        ("dismiss-message", b.id),
                        "关闭消息",
                        Glyph::Close,
                    )
                    .clicked()
                    {
                        close = Some(b.id);
                    }
                });
            y += size.y + 8.;
            if !b.hovered {
                if b.remaining < 0.23 {
                    ctx.request_repaint();
                } else {
                    ctx.request_repaint_after(Duration::from_secs_f64(b.remaining - 0.22));
                }
            }
        }
        if let Some(id) = close {
            self.stack.retain(|b| b.id != id);
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_success_and_longer_errors_pause_only_when_hovered() {
        let mut q = Messages::default();
        q.success("已复制");
        q.advance(10.);
        q.advance(12.);
        q.success("已复制");
        assert_eq!(q.stack.len(), 1);
        q.error("无法更新");
        q.advance(12.);
        q.stack[0].hovered = true;
        q.advance(14.);
        assert_eq!(q.stack.len(), 2);
        q.advance(19.);
        assert_eq!(q.stack.len(), 1);
        assert_eq!(q.stack[0].text, "无法更新");
        q.stack[0].hovered = false;
        q.advance(25.);
        assert!(!q.is_empty());
        q.advance(27.);
        assert!(q.is_empty());
    }

    #[test]
    fn sync_retry_stays_available_without_repeating_toasts() {
        let mut q = Messages::default();
        q.sync("网络连接断开");
        q.advance(0.);
        q.advance(20.);
        q.sync("网络连接断开");
        q.sync("连接断开，请重试");
        assert!(q.is_empty() && !q.issue().is_empty());
        q.sync("");
        assert!(q.issue().is_empty());
        q.sync("网络连接断开");
        assert_eq!(q.stack.len(), 1);
        q.sync("");
        assert!(q.is_empty());
    }
    #[test]
    fn burst_is_bounded_and_blank_messages_stay_silent() {
        let mut q = Messages::default();
        q.success(" ");
        assert!(q.is_empty());
        q.error("保留这条失败提示");
        for n in 0..20 {
            q.success(format!("完成 {n}"));
        }
        assert_eq!(q.stack.len(), 3);
        assert_eq!(q.stack[0].text, "完成 19");
        assert!(q.stack.iter().any(|b| b.kind == Kind::Error));
    }
}
