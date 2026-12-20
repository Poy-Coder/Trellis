//! A single cached texture per theme. Layers cross along the same path, like
//! different strands of work picking up where the previous one left off.
use super::*;

fn ramp(value: f32) -> f32 {
    let t = value.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn weave(ui: &Ui) -> egui::ColorImage {
    const W: usize = 1360;
    const H: usize = 360;
    let c = colors(ui);
    let dark = ui.visuals().dark_mode;
    let mut pixels = vec![c.hero; W * H];
    let base = if dark { rgb(0x211e35) } else { rgb(0xf7f5ff) };
    let sky = if dark { rgb(0x263359) } else { rgb(0xd5e9ff) };
    let lilac = if dark { rgb(0x49357c) } else { rgb(0xdcd0ff) };
    for x in 0..W {
        let u = x as f32 / W as f32;
        let t = (u - 0.52) / 0.48;
        let haze = ramp((u - 0.26) / 0.7);
        let ground = base
            .lerp_to_gamma(c.hero, u)
            .lerp_to_gamma(c.hero_end, haze);
        for y in 0..H {
            let v = y as f32 / H as f32;
            let glow = lilac.lerp_to_gamma(sky, ramp(v + 0.38 * t - 0.16));
            pixels[y * W + x] = ground.lerp_to_gamma(glow, haze * 0.82);
        }
        if t <= 0. {
            continue;
        }
        // Each pair of edges changes order at a fold. Sample the fill across
        // the width of the strand, with a fine highlight along each edge.
        let wave = |phase: f32| (std::f32::consts::TAU * phase).sin();
        let blue = rgb(0x629afc);
        let violet = rgb(0x7851eb);
        let ice = rgb(0xacdeff);
        let pearl = rgb(0xede6ff);
        let layers = [
            (
                0.68 - 0.42 * wave(0.95 * t - 0.25) - 0.25 * t,
                0.72 - 0.24 * wave(1.1 * t - 0.07),
                blue,
                ice,
                0.49,
            ),
            (
                0.81 - 0.28 * wave(0.96 * t - 0.37) - 0.48 * t,
                0.96 - 0.38 * wave(0.78 * t - 0.29) - 0.48 * t,
                rgb(0x9c84f5),
                pearl,
                0.66,
            ),
            (
                0.82 - 0.36 * wave(0.98 * t - 0.17) - 0.31 * t,
                0.88 - 0.22 * wave(t + 0.025) - 0.39 * t,
                violet,
                rgb(0xb492fd),
                0.81,
            ),
            (
                0.83 - 0.26 * wave(0.88 * t - 0.64) - 0.18 * t,
                0.95 - 0.4 * wave(0.82 * t - 0.56) - 0.46 * t,
                blue,
                ice,
                0.70,
            ),
        ];
        let fade = ramp(t / 0.46) * if dark { 0.80 } else { 1. };
        for (a, b, ink, glint, strength) in layers {
            let span = (b - a).abs() * H as f32;
            if span < 1. {
                continue;
            }
            let start = (a.min(b) * H as f32).max(0.) as usize;
            let end = (a.max(b) * H as f32).min(H as f32) as usize;
            for y in start..end {
                let v = ((y as f32 / H as f32 - a) / (b - a)).clamp(0., 1.);
                let dist = v.min(1. - v) * span;
                let edge = ramp(1. - dist / 3.5);
                let thread = ramp((v * 15.).fract() * 6. - 5.) * ramp(span / 90.);
                let sheen = ramp(1. - (v - 0.56).abs() * 2.4);
                let tone = ink
                    .lerp_to_gamma(glint, 0.6 * v + 0.38 * sheen)
                    .lerp_to_gamma(Color32::WHITE, 0.58 * edge + 0.24 * thread);
                let pixel = &mut pixels[y * W + x];
                *pixel = pixel.lerp_to_gamma(tone, fade * strength * (1. - v * 0.54));
            }
        }
    }
    egui::ColorImage::new([W, H], pixels)
}

pub(in crate::window) fn banner(ui: &Ui, r: Rect) {
    let c = colors(ui);
    let name = if ui.visuals().dark_mode {
        "continuity-dark"
    } else {
        "continuity-light"
    };
    let mut shape = egui::epaint::RectShape::filled(r, 0, c.hero);
    if let Some(gradient) = texture(ui, name, || Some(weave(ui))) {
        shape = egui::epaint::RectShape::filled(r, 0, Color32::WHITE).with_texture(
            gradient.id(),
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
        );
    }
    ui.painter().add(shape);
}
