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

pub(in crate::window) fn record_header(ui: &mut Ui, agent: &str, name: &str, state: &str) {
    record_status(ui, agent, name, label(state), state);
}

pub(in crate::window) fn record_status(
    ui: &mut Ui,
    agent: &str,
    name: &str,
    caption: &str,
    state: &str,
) {
    let c = colors(ui);
    let r = ui.allocate_space(vec2(ui.available_width(), 32.)).1;
    logo(ui, r.left_center() + vec2(15., 0.), 28., agent);
    line(
        ui,
        r.left_center() + vec2(39., 0.),
        r.width() - 144.,
        name,
        weight(14.),
        c.body,
    );
    if !matches!(state, "" | "unknown") {
        pill(ui, r.right_center() - vec2(48., 0.), caption, state);
    }
}

pub(in crate::window) fn labeled_text(ui: &mut Ui, caption: &str, value: &str, color: Color32) {
    if value.trim().is_empty() {
        return;
    }
    ui.horizontal_top(|ui| {
        ui.add_sized(
            [74., 20.],
            egui::Label::new(
                RichText::new(caption)
                    .font(regular(13.))
                    .color(colors(ui).muted),
            )
            .halign(Align::Min),
        );
        ui.add(
            egui::Label::new(RichText::new(value).color(color))
                .wrap()
                .selectable(true),
        );
    });
}

/// Keep the reading pane first when the window is too narrow for a sidebar.
pub(in crate::window) fn panes(ui: &mut Ui, mut draw: impl FnMut(&mut Ui, bool)) {
    let width = ui.available_width();
    if width < 840. {
        draw(ui, true);
        ui.add_space(8.);
        draw(ui, false);
        return;
    }
    let side = (width * 0.375).clamp(335., 448.);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 20.;
        for (main, w) in [(true, width - side - 20.), (false, side)] {
            ui.allocate_ui_with_layout(vec2(w, 0.), Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = 9.;
                ui.set_width(w);
                draw(ui, main);
            });
        }
    });
}

pub(in crate::window) fn link_button(ui: &mut Ui, caption: &str) -> bool {
    let c = colors(ui);
    ui.add(
        egui::Button::new(RichText::new(caption).color(c.accent).font(weight(13.)))
            .fill(c.tint)
            .stroke(Stroke::NONE)
            .corner_radius(8)
            .min_size(vec2(56., 31.)),
    )
    .clicked()
}

pub(in crate::window) fn records(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    panel(ui)
        .inner_margin(egui::Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.;
            content(ui);
        });
}

// A single disclosure surface for long lists. Its open state is bound to the
// record identity, independent of sorting, repeated titles or search results.
pub(in crate::window) fn record(
    ui: &mut Ui,
    mark_kind: Mark<'_>,
    title: &str,
    summary: &str,
    aside: &str,
    flag: &str,
    body: impl FnOnce(&mut Ui),
) {
    let key = ui.scope_id().with("expanded");
    let mut expanded = ui.data(|d| d.get_temp::<bool>(key).unwrap_or(false));
    let c = colors(ui);
    let r = ui.allocate_space(vec2(ui.available_width(), 72.)).1;
    let res = hit(ui, r, "expand-record", title);
    if res.clicked() {
        expanded = !expanded;
        ui.data_mut(|d| d.insert_temp(key, expanded));
    }
    if res.hovered() || expanded {
        ui.painter()
            .rect_filled(r.shrink2(vec2(0., 3.)), 10, c.hover);
    }
    let mid = r.center().y;
    match mark_kind {
        Mark::Client(agent) => logo(ui, pos2(r.left() + 32., mid), 28., agent),
        other => mark(
            ui,
            Rect::from_center_size(pos2(r.left() + 32., mid), vec2(35., 35.)),
            other,
        ),
    }
    let x = r.left() + 63.;
    let end = r.right() - 47.;
    let reserved = if aside.is_empty() && flag.is_empty() {
        0.
    } else {
        r.width().min(860.) * 0.22
    };
    let max = end - x - reserved;
    let clipped = expanded
        && (title.contains('\n')
            || ui
                .painter()
                .layout_no_wrap(title.chars().take(160).collect(), weight(15.), c.ink)
                .size()
                .x
                > max);
    line(
        ui,
        pos2(x, mid - if summary.is_empty() { 0. } else { 11. }),
        max,
        title,
        weight(15.),
        if expanded || res.hovered() {
            c.accent
        } else {
            c.ink
        },
    );
    if !summary.is_empty() {
        line(ui, pos2(x, mid + 12.), max, summary, regular(12.5), c.muted);
    }
    if !flag.is_empty() {
        badge(ui, pos2(end - 49., mid), flag, c.warn, c.warn_bg);
    } else if !aside.is_empty() {
        let length = ui
            .painter()
            .layout_no_wrap(aside.chars().take(50).collect(), regular(12.5), c.muted)
            .size()
            .x
            .min(reserved - 10.);
        line(
            ui,
            pos2(end - length, mid),
            length.max(12.),
            aside,
            regular(12.5),
            c.muted,
        );
    }
    icon(
        ui,
        pos2(end + 26., mid),
        if expanded { Glyph::Down } else { Glyph::Right },
        16.,
        c.soft,
    );
    if expanded {
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(20, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 9.;
                if clipped {
                    ui.label(strong(ui, title, 16.));
                }
                body(ui);
            });
    }
}
pub(in crate::window) fn divider(ui: &mut Ui) {
    let r = ui.allocate_space(vec2(ui.available_width(), 1.)).1;
    rule(
        ui,
        r.left_center() + vec2(15., 0.),
        r.right_center() - vec2(15., 0.),
    );
}

pub(in crate::window) fn overview_widths(width: f32) -> (f32, f32) {
    if width < 755. {
        return (width, 0.);
    }
    let side = (width / 3.).clamp(269., 410.);
    (width - side - 20., side)
}

/// Keep the empty first frame visually stable while local records are read.
pub(in crate::window) fn startup(ui: &mut Ui) {
    let c = colors(ui);
    let width = ui.available_width();
    let hero = ui.allocate_space(vec2(width, 116.)).1;
    surface(ui, hero, 16, false);
    let bar = |r: Rect, x, y, w, h| {
        ui.painter().rect_filled(
            Rect::from_min_size(r.min + vec2(x, y), vec2(w, h)),
            6,
            c.inset,
        );
    };
    bar(hero, 24., 22., 96., 12.);
    bar(hero, 24., 48., width * 0.39, 18.);
    bar(hero, 24., 82., width * 0.24, 11.);
    bar(hero, width - 136., 41., 112., 34.);
    let (left, side) = overview_widths(width);
    for (x, w, rows) in [(0., left, 5), (left + 20., side, 3)] {
        if w <= 0. {
            continue;
        }
        let r = Rect::from_min_size(
            hero.left_bottom() + vec2(x, 18.),
            vec2(w, 78. + rows as f32 * 70.),
        );
        surface(ui, r, 15, false);
        bar(r, 22., 22., 100., 15.);
        for row in 0..rows {
            let y = 70. + row as f32 * 70.;
            bar(r, 22., y, 34., 34.);
            bar(r, 70., y, w * 0.52, 14.);
            bar(r, 70., y + 24., w * 0.28, 10.);
        }
    }
}
