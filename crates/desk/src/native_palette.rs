//! Semantic colors for native controls and painted widgets. The active egui
//! style is the only source of theme state, including in secondary windows.
use super::*;

pub(in crate::window) struct Palette {
    pub ink: Color32,
    pub body: Color32,
    pub muted: Color32,
    pub soft: Color32,
    pub border: Color32,
    pub rule: Color32,
    pub canvas: Color32,
    pub surface: Color32,
    pub rail: Color32,
    pub inset: Color32,
    pub hover: Color32,
    pub edge: Color32,
    pub accent: Color32,
    pub primary: Color32,
    pub primary_hover: Color32,
    pub primary_down: Color32,
    pub tint: Color32,
    pub focus: Color32,
    pub success: Color32,
    pub success_bg: Color32,
    pub warn: Color32,
    pub warn_bg: Color32,
    pub danger: Color32,
    pub danger_bg: Color32,
    pub hero: Color32,
    pub hero_end: Color32,
    pub star: Color32,
}

const LIGHT: Palette = Palette {
    ink: rgb(0x1b1b29),
    body: rgb(0x37384b),
    muted: rgb(0x67697e),
    soft: rgb(0x797c91),
    border: rgb(0xe2e2ed),
    rule: rgb(0xedecf3),
    canvas: rgb(0xf8f9fc),
    surface: rgb(0xffffff),
    rail: rgb(0xf3f4f9),
    inset: rgb(0xf2f2f8),
    hover: rgb(0xf8f7fd),
    edge: rgb(0xd9d9e7),
    accent: rgb(0x6247ce),
    primary: rgb(0x684cd4),
    primary_hover: rgb(0x5a3bc6),
    primary_down: rgb(0x4d32b6),
    tint: rgb(0xe6e3ff),
    focus: rgb(0xb6a7f4),
    success: rgb(0x087356),
    success_bg: rgb(0xe1f6ee),
    warn: rgb(0x96520b),
    warn_bg: rgb(0xfff2de),
    danger: rgb(0xba3649),
    danger_bg: rgb(0xffecef),
    hero: rgb(0xf2efff),
    hero_end: rgb(0xf7f4ff),
    star: rgb(0xc27b11),
};

const DARK: Palette = Palette {
    ink: rgb(0xf4f3fa),
    body: rgb(0xd4d5e4),
    muted: rgb(0xb0b2c5),
    soft: rgb(0x9396ae),
    border: rgb(0x363746),
    rule: rgb(0x30313e),
    canvas: rgb(0x14151d),
    surface: rgb(0x1d1f2a),
    rail: rgb(0x191a24),
    inset: rgb(0x292b39),
    hover: rgb(0x262839),
    edge: rgb(0x424457),
    accent: rgb(0xb2a1ff),
    primary: rgb(0x7355dc),
    primary_hover: rgb(0x8062e6),
    primary_down: rgb(0x6141ca),
    tint: rgb(0x372d59),
    focus: rgb(0x7965bc),
    success: rgb(0x60dbad),
    success_bg: rgb(0x183d34),
    warn: rgb(0xf7bd67),
    warn_bg: rgb(0x413322),
    danger: rgb(0xff8795),
    danger_bg: rgb(0x462530),
    hero: rgb(0x252139),
    hero_end: rgb(0x30274d),
    star: rgb(0xf5bd64),
};

pub(in crate::window) fn colors(ui: &Ui) -> &'static Palette {
    palette(ui.visuals().dark_mode)
}
pub(in crate::window) fn palette(dark: bool) -> &'static Palette {
    if dark {
        &DARK
    } else {
        &LIGHT
    }
}

pub(super) fn visuals(dark: bool) -> egui::Visuals {
    let c = palette(dark);
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.hyperlink_color = c.accent;
    v.selection.bg_fill = c.tint;
    v.selection.stroke = Stroke::new(1.5, c.accent);
    v.panel_fill = c.canvas;
    v.window_fill = c.surface;
    v.window_corner_radius = 16.into();
    v.menu_corner_radius = 10.into();
    v.window_stroke = Stroke::new(1., c.border);
    v.faint_bg_color = c.hover;
    v.extreme_bg_color = c.surface;
    v.weak_text_color = Some(c.muted);
    v.warn_fg_color = c.warn;
    v.error_fg_color = c.danger;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1., c.rule);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1., c.body);
    for (s, fill, edge, fg) in [
        (&mut v.widgets.inactive, c.surface, c.edge, c.body),
        (&mut v.widgets.hovered, c.hover, c.focus, c.accent),
        (&mut v.widgets.active, c.tint, c.focus, c.accent),
        (&mut v.widgets.open, c.tint, c.focus, c.ink),
    ] {
        s.bg_fill = fill;
        s.weak_bg_fill = fill;
        s.bg_stroke = Stroke::new(1., edge);
        s.fg_stroke = Stroke::new(1.35, fg);
        s.corner_radius = 8.into();
        s.expansion = 0.;
    }
    v.popup_shadow = egui::epaint::Shadow {
        offset: [0, 5],
        blur: 22,
        spread: 1,
        color: Color32::from_black_alpha(if dark { 75 } else { 18 }),
    };
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    fn contrast(a: Color32, b: Color32) -> f32 {
        fn lum(col: Color32) -> f32 {
            let [r, g, b, _] = egui::Rgba::from(col).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b
        }
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
    #[test]
    fn readable_labels_on_both_palettes() {
        for c in [&LIGHT, &DARK] {
            for fg in [c.ink, c.body, c.muted, c.accent] {
                for bg in [c.surface, c.rail, c.canvas] {
                    assert!(contrast(fg, bg) >= 4.5, "{fg:?} against {bg:?}");
                }
            }
            for (fg, bg) in [
                (Color32::WHITE, c.primary),
                (c.accent, c.tint),
                (c.success, c.success_bg),
                (c.warn, c.warn_bg),
                (c.danger, c.danger_bg),
            ] {
                assert!(contrast(fg, bg) >= 4.5, "{fg:?} against {bg:?}");
            }
        }
    }
}
