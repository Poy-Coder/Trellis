//! Reusable sections, disclosures and modal controls for the desktop.
use super::*;
use egui::{Align, Layout};

pub(in crate::window) enum Mark<'a> {
    Client(&'a str),
    Symbol(Glyph),
}
fn mark(ui: &Ui, rect: Rect, kind: Mark<'_>) {
    let c = colors(ui);
    match kind {
        Mark::Client(agent) => {
            ui.painter().rect(
                rect,
                11,
                c.inset,
                Stroke::new(1., c.border),
                StrokeKind::Inside,
            );
            logo(ui, rect.center(), rect.width() * 0.69, agent);
        }
        Mark::Symbol(g) => {
            ui.painter().rect_filled(rect, 11, c.tint);
            icon(ui, rect.center(), g, rect.width() * 0.55, c.accent);
        }
    }
}

pub(in crate::window) fn dialog_header(ui: &mut Ui, caption: &str, symbol: Mark<'_>) -> bool {
    let c = colors(ui);
    let w = ui.available_width();
    let mut job = egui::text::LayoutJob::simple(caption.into(), weight(19.), c.ink, w - 91.);
    job.wrap.max_rows = 3;
    let heading = ui.painter().layout_job(job);
    let header = ui.allocate_space(vec2(w, heading.size().y.max(40.))).1;
    let tile = Rect::from_min_size(header.min, vec2(40., 40.));
    mark(ui, tile, symbol);
    let start = header.left_center() + vec2(54., -heading.size().y * 0.5);
    ui.painter().galley(start, heading, c.ink);
    let close = Rect::from_center_size(header.right_top() + vec2(-9., 10.), vec2(29., 29.));
    let clicked = arrow(ui, close, "dismiss", "关闭", Glyph::Close).clicked();
    ui.add_space(4.);
    clicked
}

// The primary choice stays on the right. Escape/backdrop handling belongs to
// the modal so a combo box or an unsaved editor can intercept it first.
pub(in crate::window) fn dialog_footer(
    ui: &mut Ui,
    back: &str,
    submit: Option<&str>,
    busy: bool,
) -> (bool, bool) {
    ui.add_space(8.);
    let mut cancel = false;
    let mut accept = false;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if busy {
            ui.disable();
        }
        if let Some(caption) = submit {
            accept = action(ui, caption);
        }
        cancel = ui.add_sized([72., 34.], egui::Button::new(back)).clicked();
    });
    (cancel, accept)
}

pub(in crate::window) fn section(
    ui: &mut Ui,
    g: Glyph,
    caption: &str,
    count: Option<usize>,
    controls: impl FnOnce(&mut Ui),
) {
    let c = colors(ui);
    ui.horizontal(|ui| {
        ui.set_min_height(36.);
        let r = ui.allocate_space(vec2(20., 20.)).1;
        icon(ui, r.center(), g, 19., c.accent);
        ui.label(strong(ui, caption, 16.));
        if let Some(n) = count {
            ui.label(
                RichText::new(n.to_string())
                    .font(regular(13.))
                    .color(c.muted),
            );
        }
        ui.with_layout(Layout::right_to_left(Align::Center), controls);
    });
}

pub(in crate::window) fn empty(ui: &mut Ui, g: Glyph, caption: &str) {
    let c = colors(ui);
    let rect = ui.allocate_space(vec2(ui.available_width(), 132.)).1;
    let center = rect.center() - vec2(0., 15.);
    ui.painter().circle_filled(center, 26., c.inset);
    icon(ui, center, g, 24., c.muted);
    ui.painter().text(
        center + vec2(0., 49.),
        Align2::CENTER_CENTER,
        caption,
        regular(14.),
        c.muted,
    );
}

pub(in crate::window) fn inset(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(colors(ui).hover)
        .inner_margin(14)
        .corner_radius(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 7.;
            content(ui);
        });
}
