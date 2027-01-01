//! Monochrome desktop symbols, drawn in points at the current screen scale.
use super::*;
#[derive(Copy, Clone)]
pub(in super::super) enum Glyph {
    Dashboard,
    Calendar,
    Link,
    Grip,
    Down,
    Tasks,
    Chat,
    Send,
    Book,
    Settings,
    Files,
    Idea,
    Blocks,
    Map,
    Spark,
    History,
    Search,
    Plus,
    Right,
    Arrow,
    Refresh,
    Person,
    Up,
    Check,
    Close,
    Clock,
    Bot,
    Alert,
    Folder,
    Star,
    Tray,
    Pause,
    More,
    Moon,
    Sun,
    Back,
}

pub(in super::super) fn icon(ui: &Ui, center: Pos2, g: Glyph, size: f32, color: Color32) {
    let p = ui.painter();
    let scale = size / 24.;
    let pt = |x: f32, y: f32| center + vec2((x - 12.) * scale, (y - 12.) * scale);
    let st = Stroke::new((scale * 1.9).max(1.2), color);
    let path = |vs: &[(i8, i8)]| {
        p.add(egui::Shape::line(
            vs.iter().map(|&(x, y)| pt(x as f32, y as f32)).collect(),
            st,
        ));
    };
    let circle = |x: i8, y: i8, r: f32| {
        p.circle_stroke(pt(x as f32, y as f32), scale * r, st);
    };
    let dot = |x: i8, y: i8| {
        p.circle_filled(pt(x as f32, y as f32), 1.65 * scale, color);
    };
    let box_at = |x: i8, y: i8, w: i8, h: i8, r: f32| {
        p.rect_stroke(
            Rect::from_min_max(pt(x as f32, y as f32), pt((x + w) as f32, (y + h) as f32)),
            (r * scale).round() as u8,
            st,
            StrokeKind::Middle,
        );
    };
    use Glyph::*;
    match g {
        Sun => {
            circle(12, 12, 4.);
            for i in 0..8 {
                let dir = egui::Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_4);
                p.line_segment([center + dir * scale * 7., center + dir * scale * 10.], st);
            }
        }
        Moon => {
            // Two intersecting arcs with shared endpoints avoid sharp miters.
            let arc = |cx, cy, r: f32, start: f32, span: f32| {
                (0..24).map(move |i| {
                    pt(cx, cy) + egui::Vec2::angled(start + i as f32 * span / 24.) * scale * r
                })
            };
            let outer = arc(12., 12., 9., -1.77, -4.31);
            let inner = arc(18., 6., 7.85, 1.2, 2.31);
            p.add(egui::Shape::closed_line(outer.chain(inner).collect(), st));
        }
        Calendar => {
            box_at(3, 5, 18, 16, 2.);
            path(&[(3, 10), (21, 10)]);
            for x in [8, 16] {
                path(&[(x, 3), (x, 7)]);
            }
            for x in [8, 12, 16] {
                for y in [14, 17] {
                    p.circle_filled(pt(x as f32, y as f32), scale, color);
                }
            }
        }
        Link => {
            path(&[(8, 7), (6, 7), (3, 9), (2, 12), (3, 15), (6, 17), (9, 17)]);
            path(&[
                (16, 7),
                (18, 7),
                (21, 9),
                (22, 12),
                (21, 15),
                (18, 17),
                (15, 17),
            ]);
            path(&[(8, 12), (16, 12)]);
        }
        Down => path(&[(6, 9), (12, 15), (18, 9)]),
        Grip => {
            for x in [8, 16] {
                for y in [5, 12, 19] {
                    dot(x, y);
                }
            }
        }
        Dashboard => {
            for (x, y) in [(3, 3), (14, 3), (3, 14), (14, 14)] {
                box_at(x, y, 7, 7, 1.8);
            }
        }
        Tasks => {
            box_at(3, 4, 18, 16, 2.4);
            for (x, y) in [(8, 12), (12, 16), (16, 10)] {
                path(&[(x, 8), (x, y)]);
            }
        }
        Chat => {
            box_at(3, 4, 15, 12, 3.);
            path(&[(7, 17), (7, 20), (11, 16)]);
            path(&[(21, 9), (21, 19), (16, 19)]);
        }
        Send => {
            path(&[(3, 10), (21, 3), (15, 21), (11, 14), (3, 10)]);
            path(&[(11, 14), (21, 3)]);
        }
        Book => {
            path(&[
                (12, 6),
                (9, 4),
                (3, 4),
                (3, 18),
                (9, 18),
                (12, 20),
                (15, 18),
                (21, 18),
                (21, 4),
                (15, 4),
                (12, 6),
                (12, 20),
            ]);
        }
        Settings => {
            let teeth = (0..32)
                .map(|i| {
                    let radius = if i % 4 == 0 || i % 4 == 3 { 7.7 } else { 10. };
                    center
                        + egui::Vec2::angled((i as f32 - 1.5) * std::f32::consts::TAU / 32.)
                            * scale
                            * radius
                })
                .collect();
            p.add(egui::Shape::closed_line(teeth, st));
            circle(12, 12, 3.1);
        }
        Files => {
            box_at(7, 7, 13, 14, 2.2);
            path(&[(4, 16), (3, 15), (3, 4), (4, 3), (15, 3), (16, 4)]);
            path(&[(10, 11), (17, 11)]);
            path(&[(10, 15), (15, 15)]);
        }
        Idea => {
            path(&[
                (9, 17),
                (8, 14),
                (6, 12),
                (5, 9),
                (6, 6),
                (8, 4),
                (12, 3),
                (16, 4),
                (18, 6),
                (19, 9),
                (18, 12),
                (16, 14),
                (15, 17),
                (9, 17),
            ]);
            path(&[(9, 21), (15, 21)]);
            path(&[(12, 17), (12, 11)]);
        }
        Blocks => {
            for (x, y) in [(3, 3), (3, 14), (14, 14)] {
                box_at(x, y, 7, 7, 1.5);
            }
            path(&[(13, 6), (17, 2), (22, 6), (17, 11), (13, 6)]);
        }
        Map => {
            box_at(3, 3, 7, 7, 1.5);
            box_at(14, 14, 7, 7, 1.5);
            path(&[(13, 6), (17, 6), (17, 10)]);
            path(&[(10, 18), (6, 18), (6, 14)]);
        }
        Spark => {
            path(&[
                (10, 4),
                (12, 10),
                (18, 13),
                (12, 15),
                (10, 21),
                (8, 15),
                (2, 13),
                (8, 10),
                (10, 4),
            ]);
            path(&[(18, 1), (18, 8)]);
            path(&[(15, 5), (22, 5)]);
            dot(19, 19);
        }
        History => {
            circle(12, 12, 8.8);
            path(&[(3, 3), (3, 9), (9, 9)]);
            path(&[(12, 7), (12, 12), (16, 14)]);
        }
        Search => {
            circle(10, 10, 7.);
            path(&[(15, 15), (21, 21)]);
        }
        Plus => {
            path(&[(12, 3), (12, 21)]);
            path(&[(3, 12), (21, 12)]);
        }
        Right => path(&[(9, 5), (16, 12), (9, 19)]),
        Back => path(&[(15, 5), (8, 12), (15, 19)]),
        Arrow => {
            path(&[(3, 12), (20, 12)]);
            path(&[(13, 5), (20, 12), (13, 19)]);
        }
        Refresh => {
            path(&[(3, 10), (5, 6), (9, 4), (13, 4), (17, 5), (21, 9), (21, 3)]);
            path(&[(15, 9), (21, 9)]);
            path(&[
                (21, 14),
                (19, 18),
                (15, 20),
                (11, 20),
                (7, 19),
                (3, 15),
                (3, 21),
            ]);
            path(&[(3, 15), (9, 15)]);
        }
        Person => {
            circle(12, 8, 3.6);
            path(&[
                (4, 21),
                (5, 18),
                (8, 16),
                (12, 15),
                (16, 16),
                (19, 18),
                (20, 21),
            ]);
        }
        Up => {
            path(&[(5, 11), (12, 4), (19, 11)]);
            path(&[(12, 4), (12, 20)]);
        }
        Check => path(&[(3, 12), (9, 18), (21, 6)]),
        Close => {
            path(&[(5, 5), (19, 19)]);
            path(&[(5, 19), (19, 5)]);
        }
        Clock => {
            circle(12, 12, 9.);
            path(&[(12, 6), (12, 12), (17, 14)]);
        }
        Bot => {
            box_at(3, 7, 18, 13, 3.);
            path(&[(9, 3), (12, 3), (12, 6)]);
            dot(9, 13);
            dot(15, 13);
        }
        Alert => {
            circle(12, 12, 9.);
            path(&[(12, 6), (12, 13)]);
            dot(12, 16);
        }
        Folder => path(&[
            (3, 19),
            (3, 5),
            (10, 5),
            (12, 8),
            (21, 8),
            (21, 19),
            (3, 19),
        ]),
        Star => path(&[
            (12, 2),
            (15, 8),
            (22, 9),
            (17, 14),
            (18, 21),
            (12, 18),
            (6, 21),
            (7, 14),
            (2, 9),
            (9, 8),
            (12, 2),
        ]),
        Tray => {
            path(&[
                (2, 14),
                (6, 4),
                (18, 4),
                (22, 14),
                (22, 20),
                (2, 20),
                (2, 14),
                (8, 14),
                (9, 16),
                (15, 16),
                (16, 14),
                (22, 14),
            ]);
        }
        Pause => {
            path(&[(8, 4), (8, 20)]);
            path(&[(16, 4), (16, 20)]);
        }
        More => {
            dot(4, 12);
            dot(12, 12);
            dot(20, 12);
        }
    }
}
