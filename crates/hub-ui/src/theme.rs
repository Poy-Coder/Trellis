#![allow(dead_code)]

use chrono::{Datelike, Local, Utc, Weekday};
use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke,
};
use hub_core::{Branch, Task};
use std::sync::Arc;

// -------------------------------------------------------------------------
// Palette — warm paper, deep forest, terracotta and soft botanical accents.
// -------------------------------------------------------------------------

pub const BG: Color32 = Color32::from_rgb(244, 240, 232);
pub const BG_DEEP: Color32 = Color32::from_rgb(234, 228, 216);
pub const SURFACE: Color32 = Color32::from_rgb(255, 252, 247);
pub const SURFACE_2: Color32 = Color32::from_rgb(250, 246, 238);
pub const SURFACE_3: Color32 = Color32::from_rgb(246, 241, 232);
pub const INK: Color32 = Color32::from_rgb(27, 40, 34);
pub const TEXT: Color32 = Color32::from_rgb(47, 59, 53);
pub const MUTED: Color32 = Color32::from_rgb(122, 118, 108);
pub const FAINT: Color32 = Color32::from_rgb(160, 154, 142);
pub const BORDER: Color32 = Color32::from_rgb(231, 223, 211);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(214, 204, 189);

pub const SIDEBAR: Color32 = Color32::from_rgb(18, 37, 31);
pub const SIDEBAR_2: Color32 = Color32::from_rgb(27, 51, 42);
pub const SIDEBAR_3: Color32 = Color32::from_rgb(37, 66, 55);
pub const SIDEBAR_TEXT: Color32 = Color32::from_rgb(238, 233, 221);
pub const SIDEBAR_MUTED: Color32 = Color32::from_rgb(152, 172, 160);

pub const MINT: Color32 = Color32::from_rgb(160, 227, 198);
pub const MINT_DARK: Color32 = Color32::from_rgb(86, 147, 118);
pub const MINT_SOFT: Color32 = Color32::from_rgb(223, 241, 232);
pub const TERRA: Color32 = Color32::from_rgb(216, 106, 70);
pub const TERRA_SOFT: Color32 = Color32::from_rgb(248, 227, 217);
pub const GOLD: Color32 = Color32::from_rgb(196, 145, 53);
pub const GOLD_SOFT: Color32 = Color32::from_rgb(245, 235, 209);
pub const BLUE: Color32 = Color32::from_rgb(91, 124, 211);
pub const BLUE_SOFT: Color32 = Color32::from_rgb(224, 231, 249);
pub const SAGE: Color32 = Color32::from_rgb(111, 143, 119);
pub const SAGE_SOFT: Color32 = Color32::from_rgb(228, 236, 226);
pub const CREAM: Color32 = Color32::from_rgb(255, 250, 240);
pub const HERO: Color32 = Color32::from_rgb(18, 45, 36);
pub const HERO_2: Color32 = Color32::from_rgb(26, 58, 47);
pub const HERO_TEXT: Color32 = Color32::from_rgb(248, 241, 224);
pub const HERO_MUTED: Color32 = Color32::from_rgb(176, 197, 184);
pub const DANGER: Color32 = Color32::from_rgb(190, 79, 73);

pub fn alpha(color: Color32, a: u8) -> Color32 {
    let [r, g, b, _] = color.to_array();
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let lerp = |x: u8, y: u8| -> u8 { (x as f32 + (y as f32 - x as f32) * t).round() as u8 };
    Color32::from_rgba_unmultiplied(
        lerp(a.r(), b.r()),
        lerp(a.g(), b.g()),
        lerp(a.b(), b.b()),
        lerp(a.a(), b.a()),
    )
}

pub fn color(hex: &str) -> Color32 {
    let cleaned = hex.trim().trim_start_matches('#');
    if cleaned.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&cleaned[0..2], 16),
            u8::from_str_radix(&cleaned[2..4], 16),
            u8::from_str_radix(&cleaned[4..6], 16),
        ) {
            return Color32::from_rgb(r, g, b);
        }
    }
    SAGE
}

// -------------------------------------------------------------------------
// Fonts and style
// -------------------------------------------------------------------------

// Load a Chinese font already installed on this Windows machine. Keep egui's
// built-in families usable if the language pack or its bold face is absent.
fn system_font(names: &[&str]) -> Option<Arc<FontData>> {
    let dir = std::path::PathBuf::from(std::env::var_os("SystemRoot")?).join("Fonts");
    names
        .iter()
        .find_map(|name| {
            std::fs::read(dir.join(name))
                .ok()
                .filter(|data| !data.is_empty())
        })
        .map(|data| Arc::new(FontData::from_owned(data)))
}

pub fn setup(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    if let Some(regular) = system_font(&["msyh.ttc", "msyh.ttf", "simsun.ttc", "msjh.ttc"]) {
        let name = "SystemCJK".to_owned();
        fonts.font_data.insert(name.clone(), regular);
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, name.clone());
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .push(name);
    }
    let mut emphasis = fonts.families[&FontFamily::Proportional].clone();
    if let Some(bold) = system_font(&["msyhbd.ttc", "msyhbd.ttf", "simhei.ttf", "msjhbd.ttc"]) {
        let name = "SystemCJKBold".to_owned();
        fonts.font_data.insert(name.clone(), bold);
        emphasis.insert(0, name);
    }
    fonts
        .families
        .insert(FontFamily::Name("display".into()), emphasis.clone());
    fonts
        .families
        .insert(FontFamily::Name("strong".into()), emphasis);
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::ThemePreference::Light);
    ctx.style_mut_of(egui::Theme::Light, |style| {
        style.visuals = egui::Visuals::light();
        style.visuals.override_text_color = Some(TEXT);
        style.visuals.panel_fill = BG;
        style.visuals.window_fill = SURFACE;
        style.visuals.extreme_bg_color = SURFACE_2;
        style.visuals.faint_bg_color = SURFACE_2;
        style.visuals.window_stroke = Stroke::new(1.0, BORDER);
        style.visuals.window_corner_radius = CornerRadius::same(16);
        style.visuals.menu_corner_radius = CornerRadius::same(12);
        style.visuals.selection.bg_fill = TERRA_SOFT;
        style.visuals.selection.stroke = Stroke::new(1.0, TERRA);
        style.visuals.widgets.inactive.bg_fill = Color32::TRANSPARENT;
        style.visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        style.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
        style.visuals.widgets.hovered.bg_fill = SURFACE_2;
        style.visuals.widgets.hovered.weak_bg_fill = SURFACE_2;
        style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
        style.visuals.widgets.active.bg_fill = SURFACE_3;
        style.visuals.widgets.active.weak_bg_fill = SURFACE_3;
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.window_margin = Margin::same(18);
        // Keep page content clear of the floating scrollbar that egui draws
        // over the top layer. The scrollbar itself remains subtle, but no
        // longer covers text or card borders on the right edge.
        let mut scroll = egui::style::ScrollStyle::default();
        scroll.content_margin = Margin {
            left: 0,
            right: 10,
            top: 0,
            bottom: 0,
        };
        style.spacing.scroll = scroll;
    });
}

pub fn font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

/// Heavier variant (wght 650) for inline Markdown bold and small strong
/// labels. Existing fonts / `display` / `font` keep their behaviour.
pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("strong".into()))
}

pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("display".into()))
}

pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

// -------------------------------------------------------------------------
// Shared visual helpers
// -------------------------------------------------------------------------

pub fn soft_shadow() -> Shadow {
    Shadow {
        offset: [0, 6],
        blur: 20,
        spread: 0,
        color: Color32::from_rgba_unmultiplied(42, 34, 22, 19),
    }
}

pub fn tiny_shadow() -> Shadow {
    Shadow {
        offset: [0, 2],
        blur: 8,
        spread: 0,
        color: Color32::from_rgba_unmultiplied(42, 34, 22, 12),
    }
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(18))
        .inner_margin(Margin::same(20))
        .shadow(soft_shadow())
}

pub fn flat_card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::same(16))
}

pub fn status_color(status: hub_core::TaskStatus) -> Color32 {
    match status {
        hub_core::TaskStatus::Todo => Color32::from_rgb(133, 130, 120),
        hub_core::TaskStatus::Doing => TERRA,
        hub_core::TaskStatus::Review => GOLD,
        hub_core::TaskStatus::Done => MINT_DARK,
        hub_core::TaskStatus::Shelved => BLUE,
        hub_core::TaskStatus::Abandoned => MUTED,
    }
}

pub fn status_soft(status: hub_core::TaskStatus) -> Color32 {
    match status {
        hub_core::TaskStatus::Todo => Color32::from_rgb(239, 236, 229),
        hub_core::TaskStatus::Doing => TERRA_SOFT,
        hub_core::TaskStatus::Review => GOLD_SOFT,
        hub_core::TaskStatus::Done => MINT_SOFT,
        hub_core::TaskStatus::Shelved => BLUE_SOFT,
        hub_core::TaskStatus::Abandoned => Color32::from_rgb(238, 238, 235),
    }
}

pub fn priority_color(priority: hub_core::Priority) -> Color32 {
    match priority {
        hub_core::Priority::Low => Color32::from_rgb(165, 160, 148),
        hub_core::Priority::Medium => SAGE,
        hub_core::Priority::High => GOLD,
        hub_core::Priority::Urgent => TERRA,
    }
}

pub fn relative_time(iso: &str) -> String {
    let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(iso) else {
        return iso.to_string();
    };
    let then = parsed.with_timezone(&Utc);
    let now = Utc::now();
    let seconds = (now - then).num_seconds();
    if seconds < 60 {
        return "刚刚".to_string();
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{minutes} 分钟前");
    }
    let hours = minutes / 60;
    if hours < 24 {
        return format!("{hours} 小时前");
    }
    let days = hours / 24;
    if days == 1 {
        return "昨天".to_string();
    }
    if days < 7 {
        return format!("{days} 天前");
    }
    then.format("%m-%d").to_string()
}

pub fn today_label() -> String {
    let now = Local::now();
    let weekday = match now.weekday() {
        Weekday::Mon => "周一",
        Weekday::Tue => "周二",
        Weekday::Wed => "周三",
        Weekday::Thu => "周四",
        Weekday::Fri => "周五",
        Weekday::Sat => "周六",
        Weekday::Sun => "周日",
    };
    format!("{} 月 {} 日 · {}", now.month(), now.day(), weekday)
}

pub fn branch_progress(tasks: &[Task], branch_id: &str) -> f32 {
    let mut total = 0.0;
    let mut count = 0.0;
    for task in tasks.iter().filter(|task| task.branch_id == branch_id) {
        total += task.progress as f32;
        count += 1.0;
    }
    if count == 0.0 {
        0.0
    } else {
        total / count / 100.0
    }
}

pub fn active_count(tasks: &[Task], branch_id: Option<&str>) -> usize {
    tasks
        .iter()
        .filter(|task| task.status != hub_core::TaskStatus::Done)
        .filter(|task| branch_id.is_none_or(|id| task.branch_id == id))
        .count()
}

pub fn branch_by_id<'a>(branches: &'a [Branch], id: &str) -> Option<&'a Branch> {
    branches.iter().find(|branch| branch.id == id)
}

pub fn needs_attention(task: &Task) -> bool {
    task.status == hub_core::TaskStatus::Review
        || (task.blocked && task.waiting_on.as_deref().is_some_and(|w| w == "你" || w == "user"))
}

pub fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(max_chars).collect();
    cut.push('…');
    cut
}

pub fn bezier_points(p0: egui::Pos2, p1: egui::Pos2, p2: egui::Pos2, p3: egui::Pos2, steps: usize) -> Vec<egui::Pos2> {
    let mut points = Vec::with_capacity(steps + 1);
    for index in 0..=steps {
        let t = index as f32 / steps as f32;
        let u = 1.0 - t;
        let x = u * u * u * p0.x + 3.0 * u * u * t * p1.x + 3.0 * u * t * t * p2.x + t * t * t * p3.x;
        let y = u * u * u * p0.y + 3.0 * u * u * t * p1.y + 3.0 * u * t * t * p2.y + t * t * t * p3.y;
        points.push(egui::pos2(x, y));
    }
    points
}
