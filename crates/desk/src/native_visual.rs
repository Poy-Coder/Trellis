//! Shared desktop typography, colors, surfaces and client marks.
use super::*;
use egui::{
    pos2, vec2, Align2, FontFamily, FontId, Pos2, Rect, Response, Sense, Stroke, StrokeKind,
};
#[path = "native_glyphs.rs"]
mod glyph;
pub(super) use glyph::{icon, Glyph};

pub(super) const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
pub(super) const INK: Color32 = rgb(0x1d2436);
pub(super) const BODY: Color32 = rgb(0x39445f);
pub(super) const MUTED: Color32 = rgb(0x687591);
pub(super) const SOFT: Color32 = rgb(0x8893ac);
pub(super) const BORDER: Color32 = rgb(0xe6e8ef);
pub(super) const RULE: Color32 = rgb(0xeef0f5);
pub(super) const BG: Color32 = rgb(0xf6f7fb);
pub(super) const PURPLE: Color32 = rgb(0x6154e7);
pub(super) const LILAC: Color32 = rgb(0xeeecff);
pub(super) const GREEN: Color32 = rgb(0x098362);
pub(super) const AMBER: Color32 = rgb(0xa95c08);
pub(super) const RED: Color32 = rgb(0xc6434d);
pub(super) const WHITE: Color32 = Color32::WHITE;

fn bold() -> FontFamily {
    FontFamily::Name("Trellis Semibold".into())
}
pub(super) fn weight(size: f32) -> FontId {
    FontId::new(size, bold())
}
pub(super) fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}
pub(super) fn strong(s: &str, size: f32) -> RichText {
    RichText::new(s).font(weight(size)).color(INK)
}

// Resolve TTC faces by name. Windows and macOS do not promise a stable order
// for Microsoft YaHei UI or the regional variants of PingFang.
fn face_index(bytes: &[u8], name: &str) -> Option<u32> {
    use skrifa::{raw::FileRef, string::StringId, MetadataProvider};
    FileRef::new(bytes)
        .ok()?
        .fonts()
        .position(|font| {
            let Ok(font) = font else { return false };
            name.is_empty()
                || font
                    .localized_strings(StringId::POSTSCRIPT_NAME)
                    .english_or_first()
                    .is_some_and(|value| value.chars().eq(name.chars()))
        })
        .map(|index| index as u32)
}

fn load_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    #[cfg(windows)]
    let root = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| r"C:\Windows".into())
        .join("Fonts");
    #[cfg(target_os = "macos")]
    let root = std::path::Path::new("/System/Library/Fonts");
    let normal = FontFamily::Proportional;
    let mut regular_faces = vec![];
    let mut heavy_faces = vec![];
    let mut cache = std::collections::HashMap::new();
    // Keep large font files shared between weights. Missing OS fonts fall
    // through to the next available system face without a network request.
    for (heavy, choices) in [
        (
            false,
            &[
                ("SegUIVar.ttf", ""),
                ("segoeui.ttf", ""),
                ("SFNS.ttf", ""),
                ("Helvetica.ttc", "Helvetica"),
            ][..],
        ),
        (
            true,
            &[
                ("SegUIVar.ttf", ""),
                ("seguisb.ttf", ""),
                ("segoeuib.ttf", ""),
                ("SFNS.ttf", ""),
                ("Helvetica.ttc", "Helvetica-Bold"),
            ][..],
        ),
        (
            false,
            &[
                ("msyh.ttc", "MicrosoftYaHeiUI"),
                ("msyh.ttc", ""),
                ("msyh.ttf", ""),
                ("PingFang.ttc", "PingFangSC-Regular"),
                ("STHeiti Light.ttc", ""),
                ("simhei.ttf", ""),
                ("simsun.ttc", ""),
                ("Supplemental/Songti.ttc", ""),
            ][..],
        ),
        (
            true,
            &[
                ("msyhbd.ttc", "MicrosoftYaHeiUI-Bold"),
                ("msyhbd.ttc", ""),
                ("msyhbd.ttf", ""),
                ("PingFang.ttc", "PingFangSC-Semibold"),
                ("STHeiti Medium.ttc", ""),
            ][..],
        ),
    ] {
        for &(file, face) in choices {
            let Some(data) = cache.entry(file).or_insert_with(|| {
                std::fs::read(root.join(file))
                    .ok()
                    .map(egui::FontData::from_owned)
            }) else {
                continue;
            };
            let Some(index) = face_index(data.bytes(), face) else {
                continue;
            };
            let mut data = data.clone();
            data.index = index;
            if file.starts_with("msyh") && heavy {
                data.tweak.hinting = Some(false);
            }
            if matches!(file, "SegUIVar.ttf" | "SFNS.ttf") {
                data.tweak
                    .coords
                    .push(b"wght", if heavy { 600. } else { 400. });
                if file == "SegUIVar.ttf" {
                    // Segoe UI Variable Text, the original 14px UI instance.
                    data.tweak.coords.push(b"opsz", 10.5);
                }
            }
            let key = format!("{file}:{index}:{heavy}");
            fonts.font_data.insert(key.clone(), Arc::new(data));
            if heavy {
                heavy_faces.push(key)
            } else {
                regular_faces.push(key)
            }
            break;
        }
    }
    if let Some(monospace) = fonts.families.get_mut(&FontFamily::Monospace) {
        monospace.extend(regular_faces.iter().cloned());
    }
    regular_faces.extend(fonts.families[&normal].iter().cloned());
    heavy_faces.extend(regular_faces.iter().cloned());
    fonts.families.insert(normal, regular_faces);
    fonts.families.insert(bold(), heavy_faces);
    ctx.set_fonts(fonts);
}
pub(super) fn theme(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Light);
    let mut v = egui::Visuals::light();
    v.hyperlink_color = PURPLE;
    v.selection.bg_fill = LILAC;
    v.selection.stroke = Stroke::new(1.5, PURPLE);
    v.panel_fill = WHITE;
    v.window_fill = WHITE;
    v.window_corner_radius = 14.into();
    v.menu_corner_radius = 10.into();
    v.window_stroke = Stroke::new(1., BORDER);
    v.faint_bg_color = BG;
    v.extreme_bg_color = WHITE;
    v.warn_fg_color = AMBER;
    v.error_fg_color = RED;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1., RULE);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1., BODY);
    for (s, fill, edge, fg) in [
        (&mut v.widgets.inactive, WHITE, rgb(0xd8dfee), BODY),
        (&mut v.widgets.hovered, rgb(0xf4f2ff), rgb(0xc0b9f9), PURPLE),
        (&mut v.widgets.active, LILAC, rgb(0x9789ff), PURPLE),
        (&mut v.widgets.open, LILAC, rgb(0xc2b9f9), PURPLE),
    ] {
        s.bg_fill = fill;
        s.weak_bg_fill = fill;
        s.bg_stroke = Stroke::new(1., edge);
        s.fg_stroke = Stroke::new(1.35, fg);
        s.corner_radius = 7.into();
        s.expansion = 0.;
    }
    v.popup_shadow = egui::epaint::Shadow {
        offset: [0, 5],
        blur: 22,
        spread: 1,
        color: Color32::from_black_alpha(22),
    };
    ctx.set_visuals(v);
    ctx.global_style_mut(|style| {
        use egui::TextStyle::*;
        for (role, font) in [
            (Body, regular(14.)),
            (Button, regular(13.5)),
            (Small, regular(12.)),
            (Heading, weight(17.)),
        ] {
            style.text_styles.insert(role, font);
        }
        style.spacing.button_padding = vec2(11., 7.);
        style.spacing.item_spacing = vec2(9., 10.);
        style.spacing.interact_size = vec2(32., 30.);
        style.spacing.menu_margin = egui::Margin::same(7);
        style.spacing.window_margin = egui::Margin::same(20);
    });
    load_fonts(ctx);
}

pub(super) fn panel() -> egui::Frame {
    egui::Frame::new()
        .fill(WHITE)
        .corner_radius(14)
        .stroke(Stroke::new(1., BORDER))
        .shadow(egui::epaint::Shadow {
            offset: [0, 2],
            blur: 6,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(52, 64, 106, 8),
        })
}

pub(super) fn card(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    panel().inner_margin(18).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 9.;
        content(ui)
    });
    ui.add_space(3.);
}

pub(super) fn rule(ui: &Ui, from: Pos2, to: Pos2) {
    ui.painter().line_segment([from, to], Stroke::new(1., RULE));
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
    let res = ui
        .interact(r, ui.scope_id().with(id), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    res.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    if res.has_focus() {
        ui.painter()
            .rect_stroke(r, 7, Stroke::new(1., PURPLE), StrokeKind::Inside);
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
        ui.painter().rect_filled(r, 7, LILAC);
    }
    icon(
        ui,
        r.center(),
        style,
        17.,
        if res.hovered() { PURPLE } else { MUTED },
    );
    res.on_hover_text(name)
}
pub(super) fn primary(ui: &mut Ui, caption: &str, g: Option<Glyph>) -> bool {
    let size = ui
        .painter()
        .layout_no_wrap(caption.into(), weight(13.5), WHITE)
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
        rgb(0xb0b0d8)
    } else if res.is_pointer_button_down_on() {
        rgb(0x4437b9)
    } else if res.hovered() {
        rgb(0x5040d4)
    } else {
        PURPLE
    };
    p.rect_filled(
        r.translate(vec2(0., 2.)),
        8,
        Color32::from_rgba_unmultiplied(84, 68, 217, 23),
    );
    p.rect_filled(r, 8, color);
    if let Some(g) = g {
        icon(ui, pos2(r.left() + 18., r.center().y), g, 15., WHITE);
    }
    p.text(
        r.center() + vec2(if g.is_some() { 10. } else { 0. }, 0.),
        Align2::CENTER_CENTER,
        caption,
        weight(13.5),
        WHITE,
    );
}
pub(super) fn action(ui: &mut Ui, s: &str) -> bool {
    primary(ui, s, None)
}
pub(super) fn title(ui: &mut Ui, s: &str) {
    ui.label(strong(s, 16.));
}
pub(super) fn meta(ui: &mut Ui, parts: &[&str]) {
    let line = parts
        .iter()
        .copied()
        .filter(|v| !v.trim().is_empty())
        .collect::<Vec<_>>()
        .join("    ·    ");
    if !line.is_empty() {
        ui.label(RichText::new(line).color(MUTED).size(12.5));
    }
}
pub(super) fn tint(state: &str) -> (Color32, Color32) {
    match state {
        "waiting" | "review" | "paused" | "unsure" => (AMBER, rgb(0xfff2db)),
        "doing" | "active" => (PURPLE, LILAC),
        "failed" | "blocked" => (RED, rgb(0xffedef)),
        "done" | "ready" => (GREEN, rgb(0xe1f6ee)),
        _ => (MUTED, rgb(0xf0f3f9)),
    }
}
pub(super) fn pill(ui: &Ui, center: Pos2, caption: &str, state: &str) {
    status_mark(ui, center, caption, state, false);
}
pub(super) fn status_mark(ui: &Ui, center: Pos2, caption: &str, state: &str, menu: bool) {
    let (ink, bg) = tint(state);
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
                Stroke::new(size * 0.20, rgb(0x242425)),
                StrokeKind::Inside,
            );
            p.rect_filled(
                Rect::from_min_size(
                    b.min + vec2(size * 0.20, size * 0.40),
                    vec2(size * 0.40, size * 0.40),
                ),
                0,
                rgb(0xd0d0d1),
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
            p.rect_filled(rect, 6, LILAC);
            icon(ui, at, Glyph::Bot, size * 0.75, PURPLE);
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
            WHITE,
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
        WHITE,
        Stroke::new(1., if hover { rgb(0xbdb7f7) } else { BORDER }),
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

pub(super) fn tabs(ui: &Ui, rect: Rect, id: &str, labels: &[&str], selected: &mut usize) {
    let p = ui.painter();
    p.rect_filled(rect, 8, rgb(0xf2f3f7));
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
            p.rect_filled(b, 6, WHITE);
            PURPLE
        } else if response.hovered() {
            PURPLE
        } else {
            MUTED
        };
        p.text(
            b.center(),
            Align2::CENTER_CENTER,
            *label,
            regular(12.5),
            color,
        );
    }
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
        ui.painter().rect_filled(r, 7, LILAC);
    }
    let galley = ui
        .painter()
        .layout_no_wrap(caption.to_owned(), regular(13.), PURPLE);
    let w = galley.size().x + if icon_id.is_some() { 21. } else { 0. };
    if let Some(g) = icon_id {
        icon(ui, r.center() + vec2(0.5 * w - 7., 0.), g, 15., PURPLE);
    }
    ui.painter()
        .galley(r.center() - vec2(w, galley.size().y) * 0.5, galley, PURPLE);
    res.clicked()
}

pub(super) fn back(ui: &mut Ui, label: &str) -> bool {
    let r = ui.allocate_space(vec2(124., 32.)).1;
    let res = hit(ui, r, ("back", label), label);
    let color = if res.hovered() { PURPLE } else { BODY };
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
