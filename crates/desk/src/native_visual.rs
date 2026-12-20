//! Shared desktop typography, colors, surfaces and client marks.
use super::*;
use egui::{
    pos2, vec2, Align2, FontFamily, FontId, Pos2, Rect, Response, Sense, Stroke, StrokeKind,
};
#[path = "native_glyphs.rs"]
mod glyph;
pub(super) use glyph::{icon, Glyph};
#[path = "native_components.rs"]
mod components;
pub(super) use components::*;

pub(super) const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
#[path = "native_palette.rs"]
mod palette;
pub(super) use palette::{colors, palette};
fn bold() -> FontFamily {
    FontFamily::Name("Trellis Semibold".into())
}
pub(super) fn weight(size: f32) -> FontId {
    FontId::new(size, bold())
}
pub(super) fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}
pub(super) fn strong(ui: &Ui, s: &str, size: f32) -> RichText {
    RichText::new(s).font(weight(size)).color(colors(ui).ink)
}

// Both weights reference the same two static byte slices. No system font
// lookup, font installation or network access is needed at startup.
fn load_fonts(ctx: &egui::Context) {
    const LATIN: &[u8] = include_bytes!("../fonts/Inter.ttf");
    const CJK: &[u8] = include_bytes!("../fonts/NotoSansSC.ttf");
    let mut fonts = egui::FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for (family, latin, chinese) in [(FontFamily::Proportional, 435., 420.), (bold(), 655., 625.)] {
        let mut faces = Vec::new();
        for (name, bytes, wght) in [("Inter", LATIN, latin), ("Noto Sans SC", CJK, chinese)] {
            let mut data = egui::FontData::from_static(bytes);
            data.tweak.coords.push(b"wght", wght);
            data.tweak.hinting = Some(false);
            let key = format!("{name} {wght}");
            fonts.font_data.insert(key.clone(), Arc::new(data));
            faces.push(key);
        }
        if family == FontFamily::Proportional {
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .extend(faces.iter().cloned());
        }
        faces.extend(fallback.iter().cloned());
        fonts.families.insert(family, faces);
    }
    ctx.set_fonts(fonts);
}
pub(super) fn theme(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Light);
    ctx.set_visuals_of(egui::Theme::Light, palette::visuals(false));
    ctx.set_visuals_of(egui::Theme::Dark, palette::visuals(true));
    ctx.all_styles_mut(|style| {
        use egui::TextStyle::*;
        for (role, font) in [
            (Body, regular(14.)),
            (Button, regular(14.)),
            (Small, regular(12.5)),
            (Heading, weight(18.)),
        ] {
            style.text_styles.insert(role, font);
        }
        style.spacing.button_padding = vec2(12., 7.);
        style.spacing.item_spacing = vec2(9., 10.);
        style.spacing.interact_size = vec2(32., 30.);
        style.spacing.menu_margin = egui::Margin::same(7);
        style.spacing.window_margin = egui::Margin::same(22);
    });
    load_fonts(ctx);
}

pub(super) fn panel(ui: &Ui) -> egui::Frame {
    egui::Frame::new()
        .fill(colors(ui).surface)
        .corner_radius(14)
        .stroke(Stroke::new(1., colors(ui).border))
        .shadow(egui::epaint::Shadow {
            offset: [0, 2],
            blur: 6,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(52, 64, 106, 8),
        })
}

pub(super) fn modal(ctx: &egui::Context, id: &'static str) -> egui::Modal {
    let dark = ctx.theme() == egui::Theme::Dark;
    let c = palette::palette(dark);
    egui::Modal::new(egui::Id::unique(id))
        .backdrop_color(Color32::from_rgba_unmultiplied(
            14,
            14,
            29,
            if dark { 138 } else { 77 },
        ))
        .frame(
            egui::Frame::new()
                .inner_margin(24)
                .corner_radius(17)
                .fill(c.surface)
                .stroke(Stroke::new(1., c.edge))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 12],
                    blur: 38,
                    spread: 0,
                    color: Color32::from_black_alpha(if dark { 95 } else { 36 }),
                }),
        )
}
pub(super) fn card(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    panel(ui).inner_margin(18).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 9.;
        content(ui)
    });
    ui.add_space(3.);
}

pub(super) fn rule(ui: &Ui, from: Pos2, to: Pos2) {
    ui.painter()
        .line_segment([from, to], Stroke::new(1., colors(ui).rule));
}
pub(super) fn at(ui: &Ui, pos: Pos2, s: &str, font: FontId, color: Color32) {
    ui.painter().text(pos, Align2::LEFT_CENTER, s, font, color);
}
pub(super) fn line(ui: &Ui, pos: Pos2, width: f32, s: &str, font: FontId, color: Color32) {
    if width < 12. {
        return;
    }
    let mut job = egui::text::LayoutJob::simple(
        s.lines().next().unwrap_or_default().trim().to_owned(),
        font,
        color,
        width,
    );
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(job);
    ui.painter()
        .galley(pos - vec2(0., galley.size().y / 2.), galley, color);
}
pub(super) fn right(ui: &Ui, pos: Pos2, s: &str, font: FontId, color: Color32) {
    ui.painter().text(pos, Align2::RIGHT_CENTER, s, font, color);
}
pub(super) fn hit(
    ui: &Ui,
    r: Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    name: &str,
) -> Response {
    #[cfg(test)]
    super::interactions::track(ui, &id, r);
    let res = ui
        .interact(r, ui.scope_id().with(id), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    res.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    if res.has_focus() {
        ui.painter()
            .rect_stroke(r, 7, Stroke::new(1., colors(ui).accent), StrokeKind::Inside);
    }
    res
}
pub(super) fn arrow(
    ui: &Ui,
    r: Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    name: &str,
    style: Glyph,
) -> Response {
    let res = hit(ui, r, id, name);
    if res.hovered() {
        ui.painter().rect_filled(r, 7, colors(ui).tint);
    }
    icon(
        ui,
        r.center(),
        style,
        17.,
        if res.hovered() {
            colors(ui).accent
        } else {
            colors(ui).muted
        },
    );
    res.on_hover_text(name)
}
pub(super) fn primary(ui: &mut Ui, caption: &str, g: Option<Glyph>) -> bool {
    let size = ui
        .painter()
        .layout_no_wrap(caption.into(), weight(13.5), Color32::WHITE)
        .size()
        .x;
    let (r, res) = ui.allocate_exact_size(
        vec2((size + if g.is_some() { 49. } else { 26. }).max(68.), 34.),
        Sense::click(),
    );
    let res = res.on_hover_cursor(egui::CursorIcon::PointingHand);
    res.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, caption));
    solid(ui, r, &res, caption, g);
    res.clicked()
}
pub(super) fn solid(ui: &Ui, r: Rect, res: &Response, caption: &str, g: Option<Glyph>) {
    let p = ui.painter();
    let color = if !ui.is_enabled() {
        colors(ui).soft
    } else if res.is_pointer_button_down_on() {
        colors(ui).primary_down
    } else if res.hovered() {
        colors(ui).primary_hover
    } else {
        colors(ui).primary
    };
    p.rect_filled(
        r.translate(vec2(0., 2.)),
        8,
        Color32::from_rgba_unmultiplied(84, 68, 217, 23),
    );
    p.rect_filled(r, 8, color);
    if let Some(g) = g {
        icon(
            ui,
            pos2(r.left() + 18., r.center().y),
            g,
            15.,
            Color32::WHITE,
        );
    }
    p.text(
        r.center() + vec2(if g.is_some() { 10. } else { 0. }, 0.),
        Align2::CENTER_CENTER,
        caption,
        weight(13.5),
        Color32::WHITE,
    );
}
pub(super) fn secondary(
    ui: &Ui,
    r: Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    caption: &str,
    g: Glyph,
) -> bool {
    let c = colors(ui);
    let res = hit(ui, r, id, caption);
    let fg = if res.hovered() { c.accent } else { c.body };
    ui.painter().rect(
        r,
        9,
        c.surface,
        Stroke::new(1., if res.hovered() { c.focus } else { c.border }),
        StrokeKind::Inside,
    );
    icon(ui, r.left_center() + vec2(19., 0.), g, 16., fg);
    ui.painter().text(
        r.center() + vec2(10., 0.),
        Align2::CENTER_CENTER,
        caption,
        weight(13.5),
        fg,
    );
    res.clicked()
}

pub(super) fn action(ui: &mut Ui, s: &str) -> bool {
    primary(ui, s, None)
}
pub(super) fn title(ui: &mut Ui, s: &str) {
    ui.label(strong(ui, s, 16.5));
}
pub(super) fn joined(parts: &[&str]) -> String {
    parts
        .iter()
        .copied()
        .filter(|v| !v.trim().is_empty())
        .collect::<Vec<_>>()
        .join("    ·    ")
}
pub(super) fn meta(ui: &mut Ui, parts: &[&str]) {
    let line = joined(parts);
    if !line.is_empty() {
        ui.label(RichText::new(line).color(colors(ui).muted).size(12.5));
    }
}
pub(super) fn tint(ui: &Ui, state: &str) -> (Color32, Color32) {
    match state {
        "waiting" | "review" | "paused" | "shelved" | "unsure" => {
            (colors(ui).warn, colors(ui).warn_bg)
        }
        "doing" | "active" => (colors(ui).accent, colors(ui).tint),
        "failed" | "blocked" => (colors(ui).danger, colors(ui).danger_bg),
        "done" | "ready" => (colors(ui).success, colors(ui).success_bg),
        _ => (colors(ui).muted, colors(ui).inset),
    }
}
pub(super) fn pill(ui: &Ui, center: Pos2, caption: &str, state: &str) {
    status_mark(ui, center, caption, state, false);
}
pub(super) fn status_mark(ui: &Ui, center: Pos2, caption: &str, state: &str, menu: bool) {
    let (ink, bg) = tint(ui, state);
    let caption = if caption.is_empty() || caption.chars().count() > 5 {
        "待确认"
    } else {
        caption
    };
    let galley = ui
        .painter()
        .layout_no_wrap(caption.to_owned(), regular(12.5), ink);
    let w = galley.size().x + if menu { 45. } else { 28. };
    let r = Rect::from_center_size(center, vec2(w, if menu { 28. } else { 24. }));
    ui.painter().rect_filled(r, 7, bg);
    if menu {
        icon(ui, r.right_center() - vec2(12., 0.), Glyph::Down, 12., ink);
    }
    ui.painter()
        .circle_filled(pos2(r.left() + 10., center.y), 2.6, ink);
    ui.painter().galley(
        pos2(r.left() + 17., center.y - galley.size().y * 0.5),
        galley,
        ink,
    );
}
pub(super) fn ago(stamp: &Value) -> String {
    let when = super::stamp(stamp);
    if when <= 0 {
        return String::new();
    }
    let delta = (chrono::Utc::now().timestamp_millis() - when) / 60000;
    match delta {
        0 => "刚刚".into(),
        1..=59 => format!("{delta} 分钟前"),
        60..=1439 => format!("{} 小时前", delta / 60),
        1440..=10079 => format!("{} 天前", delta / 1440),
        _ => time(when).chars().take(5).collect(),
    }
}

pub(super) fn texture(
    ui: &Ui,
    name: &str,
    image: impl FnOnce() -> Option<egui::ColorImage>,
) -> Option<egui::TextureHandle> {
    let key = egui::Id::unique(("trellis-decoration", name));
    ui.ctx()
        .data(|d| d.get_temp::<egui::TextureHandle>(key))
        .or_else(|| {
            let tex = ui
                .ctx()
                .load_texture(name, image()?, egui::TextureOptions::LINEAR);
            ui.ctx().data_mut(|d| d.insert_temp(key, tex.clone()));
            Some(tex)
        })
}
pub(super) fn logo(ui: &Ui, at: Pos2, size: f32, id: &str) {
    let p = ui.painter();
    let rect = Rect::from_center_size(at, vec2(size, size));
    let bytes: &[u8] = match id {
        "trellis" => include_bytes!("../icon.png"),
        "myagents" => include_bytes!("../agents/myagents.png"),
        "dsh" => include_bytes!("../agents/dsh.png"),
        "codex" => include_bytes!("../agents/codex.png"),
        "claude-code" => include_bytes!("../agents/claude-code.png"),
        "doubao" => include_bytes!("../agents/doubao.png"),
        "workbuddy" => include_bytes!("../agents/workbuddy.png"),
        "opencode" => {
            let b = Rect::from_center_size(at, vec2(size * 0.80, size));
            p.rect_stroke(
                b,
                0,
                Stroke::new(size * 0.20, colors(ui).ink),
                StrokeKind::Inside,
            );
            p.rect_filled(
                Rect::from_min_size(
                    b.min + vec2(size * 0.20, size * 0.40),
                    vec2(size * 0.40, size * 0.40),
                ),
                0,
                colors(ui).soft,
            );
            return;
        }
        "gemini-cli" => {
            p.rect_filled(rect, (size * 0.2) as u8, rgb(0x454653));
            let v = size * 0.20;
            let stroke = (size * 0.093).max(1.3);
            p.line_segment(
                [at + vec2(-v, -v), at + vec2(v, 0.)],
                Stroke::new(stroke, rgb(0xee809f)),
            );
            p.line_segment(
                [at + vec2(-v, v), at + vec2(v, 0.)],
                Stroke::new(stroke, rgb(0x55a0ff)),
            );
            return;
        }
        _ => {
            p.rect_filled(rect, 6, colors(ui).tint);
            icon(ui, at, Glyph::Bot, size * 0.75, colors(ui).accent);
            return;
        }
    };
    let texture = texture(ui, id, || {
        let img = eframe::icon_data::from_png_bytes(bytes).ok()?;
        Some(egui::ColorImage::from_rgba_unmultiplied(
            [img.width as usize, img.height as usize],
            &img.rgba,
        ))
    });
    if let Some(tex) = texture {
        p.image(
            tex.id(),
            rect,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            Color32::WHITE,
        );
    }
}

pub(super) fn surface(ui: &Ui, rect: Rect, corner: u8, hover: bool) {
    let p = ui.painter();
    p.rect_filled(
        rect.translate(vec2(0., 2.)),
        corner,
        Color32::from_rgba_unmultiplied(31, 45, 82, 7),
    );
    p.rect(
        rect,
        corner,
        colors(ui).surface,
        Stroke::new(
            1.,
            if hover {
                colors(ui).focus
            } else {
                colors(ui).border
            },
        ),
        StrokeKind::Inside,
    );
}

pub(super) fn badge(ui: &Ui, center: Pos2, text: &str, color: Color32, bg: Color32) {
    let glyphs = ui
        .painter()
        .layout_no_wrap(text.into(), regular(11.5), color);
    let r = Rect::from_center_size(center, vec2((glyphs.size().x + 12.).max(20.), 20.));
    ui.painter().rect_filled(r, 6, bg);
    ui.painter()
        .galley(center - glyphs.size() * 0.5, glyphs, color);
}

pub(super) fn tabs(ui: &Ui, rect: Rect, id: &str, labels: &[&str], selected: &mut usize) -> bool {
    let old = *selected;
    let p = ui.painter();
    p.rect_filled(rect, 8, colors(ui).inset);
    let inner = rect.shrink(3.);
    let w = inner.width() / labels.len() as f32;
    for (i, label) in labels.iter().enumerate() {
        let b = Rect::from_min_size(inner.min + vec2(i as f32 * w, 0.), vec2(w, inner.height()));
        let response = hit(ui, b, (id, i), label);
        if response.clicked() {
            *selected = i;
        }
        let color = if i == *selected {
            p.rect_filled(b.translate(vec2(0., 1.)), 6, Color32::from_black_alpha(14));
            p.rect_filled(b, 6, colors(ui).surface);
            colors(ui).accent
        } else if response.hovered() {
            colors(ui).accent
        } else {
            colors(ui).muted
        };
        p.text(
            b.center(),
            Align2::CENTER_CENTER,
            *label,
            regular(12.5),
            color,
        );
    }
    old != *selected
}

pub(super) fn text_link(
    ui: &Ui,
    r: Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    caption: &str,
    icon_id: Option<Glyph>,
) -> bool {
    let res = hit(ui, r, id, caption);
    if res.hovered() {
        ui.painter().rect_filled(r, 7, colors(ui).tint);
    }
    let galley = ui
        .painter()
        .layout_no_wrap(caption.to_owned(), regular(13.), colors(ui).accent);
    let w = galley.size().x + if icon_id.is_some() { 21. } else { 0. };
    if let Some(g) = icon_id {
        icon(
            ui,
            r.center() + vec2(0.5 * w - 7., 0.),
            g,
            15.,
            colors(ui).accent,
        );
    }
    ui.painter().galley(
        r.center() - vec2(w, galley.size().y) * 0.5,
        galley,
        colors(ui).accent,
    );
    res.clicked()
}

pub(super) fn back(ui: &mut Ui, label: &str) -> bool {
    let r = ui.allocate_space(vec2(124., 32.)).1;
    let res = hit(ui, r, ("back", label), label);
    let color = if res.hovered() {
        colors(ui).accent
    } else {
        colors(ui).body
    };
    icon(ui, r.left_center() + vec2(9., 0.), Glyph::Back, 16., color);
    at(
        ui,
        r.left_center() + vec2(25., 0.),
        label,
        regular(14.),
        color,
    );
    res.clicked()
}
