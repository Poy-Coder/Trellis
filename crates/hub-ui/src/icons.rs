#![allow(dead_code)]

use eframe::egui::{self, Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Dashboard,
    Tasks,
    Memory,
    Agents,
    Assistant,
    Search,
    Plus,
    ArrowRight,
    ArrowUpRight,
    Close,
    Check,
    Copy,
    Lock,
    Bookmark,
    Clock,
    Inbox,
    Branch,
    Sparkles,
    Layers,
    Settings,
    ChevronDown,
    ChevronUp,
    Send,
    User,
    Folder,
    Filter,
}

pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let size = rect.width().min(rect.height());
    let sw = (size / 18.0 * 1.55).max(1.05);
    let stroke = Stroke::new(sw, color);
    let center = rect.center();
    let s = size * 0.5;
    let p = |x: f32, y: f32| Pos2::new(center.x + x * s, center.y + y * s);
    let line = |a: Pos2, b: Pos2| {
        painter.line_segment([a, b], stroke);
    };
    let circle = |x: f32, y: f32, r: f32| {
        painter.circle_stroke(p(x, y), r * s, stroke);
    };
    let dot = |x: f32, y: f32, r: f32| {
        painter.circle_filled(p(x, y), r * s, color);
    };
    let rounded = |x0: f32, y0: f32, x1: f32, y1: f32, r: f32, filled: bool| {
        let pixel_radius = (r * s).max(1.0) as u8;
        let rect = Rect::from_min_max(p(x0, y0), p(x1, y1));
        let radius = CornerRadius::same(pixel_radius);
        if filled {
            painter.rect_filled(rect, radius, color);
        } else {
            painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);
        }
    };
    match icon {
        Icon::Dashboard => {
            rounded(-0.78, -0.78, -0.12, -0.12, 0.2, true);
            rounded(0.12, -0.78, 0.78, -0.12, 0.2, false);
            rounded(-0.78, 0.12, -0.12, 0.78, 0.2, false);
            rounded(0.12, 0.12, 0.78, 0.78, 0.2, false);
        }
        Icon::Tasks => {
            for y in [-0.56, 0.0, 0.56] {
                dot(-0.62, y, 0.11);
                line(p(-0.32, y), p(0.74, y));
            }
        }
        Icon::Memory => {
            rounded(-0.56, -0.72, 0.6, 0.74, 0.18, false);
            line(p(-0.24, -0.72), p(-0.24, 0.74));
            line(p(0.02, -0.32), p(0.38, -0.32));
            line(p(0.02, 0.02), p(0.38, 0.02));
        }
        Icon::Agents => {
            dot(0.0, -0.56, 0.22);
            circle(-0.56, 0.48, 0.2);
            circle(0.56, 0.48, 0.2);
            line(p(-0.08, -0.36), p(-0.48, 0.28));
            line(p(0.08, -0.36), p(0.48, 0.28));
        }
        Icon::Assistant => {
            rounded(-0.76, -0.67, 0.68, 0.38, 0.28, false);
            painter.add(Shape::line(
                vec![p(-0.42, 0.34), p(-0.58, 0.7), p(-0.12, 0.35)],
                stroke,
            ));
            dot(-0.32, -0.14, 0.1);
            dot(0.0, -0.14, 0.1);
            dot(0.32, -0.14, 0.1);
        }
        Icon::Search => {
            circle(-0.14, -0.14, 0.46);
            line(p(0.22, 0.22), p(0.74, 0.74));
        }
        Icon::Plus => {
            line(p(-0.65, 0.0), p(0.65, 0.0));
            line(p(0.0, -0.65), p(0.0, 0.65));
        }
        Icon::ArrowRight => {
            line(p(-0.7, 0.0), p(0.68, 0.0));
            line(p(0.24, -0.4), p(0.68, 0.0));
            line(p(0.24, 0.4), p(0.68, 0.0));
        }
        Icon::ArrowUpRight => {
            line(p(-0.58, 0.58), p(0.62, -0.58));
            line(p(0.08, -0.58), p(0.62, -0.58));
            line(p(0.62, -0.04), p(0.62, -0.58));
        }
        Icon::Close => {
            line(p(-0.58, -0.58), p(0.58, 0.58));
            line(p(-0.58, 0.58), p(0.58, -0.58));
        }
        Icon::Check => {
            line(p(-0.64, 0.04), p(-0.16, 0.5));
            line(p(-0.16, 0.5), p(0.7, -0.48));
        }
        Icon::Copy => {
            rounded(-0.72, -0.32, 0.36, 0.72, 0.18, false);
            rounded(-0.34, -0.72, 0.72, 0.32, 0.18, false);
        }
        Icon::Lock => {
            rounded(-0.56, -0.06, 0.56, 0.72, 0.18, false);
            let points = vec![
                p(-0.32, -0.04),
                p(-0.32, -0.36),
                p(-0.2, -0.62),
                p(0.0, -0.72),
                p(0.2, -0.62),
                p(0.32, -0.36),
                p(0.32, -0.04),
            ];
            painter.add(Shape::line(points, stroke));
            dot(0.0, 0.26, 0.11);
        }
        Icon::Bookmark => {
            let points = vec![
                p(-0.48, -0.72),
                p(0.48, -0.72),
                p(0.48, 0.72),
                p(0.0, 0.34),
                p(-0.48, 0.72),
                p(-0.48, -0.72),
            ];
            painter.add(Shape::line(points, stroke));
        }
        Icon::Clock => {
            circle(0.0, 0.0, 0.7);
            line(p(0.0, 0.0), p(0.0, -0.42));
            line(p(0.0, 0.0), p(0.34, 0.16));
        }
        Icon::Inbox => {
            let points = vec![
                p(-0.7, -0.54),
                p(-0.48, 0.58),
                p(0.48, 0.58),
                p(0.7, -0.54),
                p(-0.7, -0.54),
            ];
            painter.add(Shape::line(points, stroke));
            painter.add(Shape::line(
                vec![p(-0.7, -0.1), p(-0.3, -0.1), p(-0.16, 0.18), p(0.16, 0.18), p(0.3, -0.1), p(0.7, -0.1)],
                stroke,
            ));
        }
        Icon::Branch => {
            line(p(0.0, -0.62), p(0.0, 0.64));
            dot(0.0, -0.46, 0.2);
            circle(-0.5, 0.42, 0.2);
            circle(0.5, 0.42, 0.2);
            line(p(0.0, 0.1), p(-0.42, 0.36));
            line(p(0.0, 0.1), p(0.42, 0.36));
        }
        Icon::Sparkles => {
            dot(0.0, 0.0, 0.32);
            line(p(0.0, -0.84), p(0.0, -0.46));
            line(p(0.0, 0.46), p(0.0, 0.84));
            line(p(-0.84, 0.0), p(-0.46, 0.0));
            line(p(0.46, 0.0), p(0.84, 0.0));
            dot(0.62, -0.58, 0.11);
        }
        Icon::Layers => {
            for y in [-0.5, 0.0, 0.5] {
                dot(-0.62, y, 0.11);
                line(p(-0.3, y), p(0.7, y));
            }
        }
        Icon::Settings => {
            circle(0.0, 0.0, 0.3);
            for index in 0..8 {
                let angle = index as f32 * std::f32::consts::TAU / 8.0;
                let (sin, cos) = angle.sin_cos();
                line(p(0.48 * cos, 0.48 * sin), p(0.76 * cos, 0.76 * sin));
            }
        }
        Icon::ChevronDown => {
            line(p(-0.46, -0.18), p(0.0, 0.28));
            line(p(0.46, -0.18), p(0.0, 0.28));
        }
        Icon::ChevronUp => {
            line(p(-0.46, 0.18), p(0.0, -0.28));
            line(p(0.46, 0.18), p(0.0, -0.28));
        }
        Icon::Send => {
            let points = vec![p(-0.72, -0.1), p(0.76, -0.74), p(0.32, 0.72), p(0.04, 0.12), p(-0.72, -0.1)];
            painter.add(Shape::line(points, stroke));
            line(p(0.04, 0.12), p(0.76, -0.74));
        }
        Icon::User => {
            circle(0.0, -0.34, 0.32);
            let points = vec![
                p(-0.64, 0.72),
                p(-0.56, 0.34),
                p(-0.28, 0.12),
                p(0.28, 0.12),
                p(0.56, 0.34),
                p(0.64, 0.72),
            ];
            painter.add(Shape::line(points, stroke));
        }
        Icon::Folder => {
            let points = vec![
                p(-0.72, -0.55),
                p(-0.12, -0.55),
                p(0.06, -0.32),
                p(0.72, -0.32),
                p(0.72, 0.56),
                p(-0.72, 0.56),
                p(-0.72, -0.55),
            ];
            painter.add(Shape::line(points, stroke));
        }
        Icon::Filter => {
            line(p(-0.7, -0.5), p(0.7, -0.5));
            line(p(-0.45, 0.0), p(0.45, 0.0));
            line(p(-0.2, 0.5), p(0.2, 0.5));
        }
    }
}

/// Trellis mark: a small constellation of linked nodes on a deep forest tile.
pub fn paint_brand_mark(painter: &Painter, rect: Rect) {
    let radius = CornerRadius::same((rect.width() * 0.3).min(14.0) as u8);
    painter.rect_filled(rect, radius, Color32::from_rgb(29, 62, 50));
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(160, 227, 198, 42)),
        StrokeKind::Inside,
    );
    let c = rect.center();
    let s = rect.width() * 0.5;
    let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
    let trunk = Stroke::new((s * 0.085).max(1.0), Color32::from_rgb(207, 232, 218));
    painter.line_segment([p(0.0, 0.48), p(0.0, -0.06)], trunk);
    painter.line_segment([p(0.0, -0.06), p(-0.34, -0.38)], trunk);
    painter.line_segment([p(0.0, -0.06), p(0.36, -0.38)], trunk);
    painter.circle_filled(p(-0.34, -0.38), s * 0.14, Color32::from_rgb(160, 227, 198));
    painter.circle_filled(p(0.36, -0.38), s * 0.14, Color32::from_rgb(236, 190, 100));
    painter.circle_filled(p(0.0, 0.48), s * 0.15, Color32::from_rgb(224, 122, 86));
    painter.circle_filled(p(0.0, -0.06), s * 0.09, Color32::from_rgb(248, 241, 224));
}

pub fn paint_brand_mark_large(painter: &Painter, rect: Rect) {
    paint_brand_mark(painter, rect);
    let glow_center = rect.right_top() + egui::vec2(-rect.width() * 0.15, rect.height() * 0.15);
    painter.circle_filled(glow_center, rect.width() * 0.1, Color32::from_rgba_unmultiplied(255, 250, 240, 110));
}
