use super::*;
use egui::ViewportCommand as View;

impl Work {
    pub(super) fn titlebar(&mut self, ui: &mut Ui, r: Rect, page: &mut Page, m: &mut Messages) {
        let c = colors(ui);
        let p = ui.painter();
        let y = r.center().y;
        let x = if cfg!(windows) { 18. } else { 84. };
        rule(ui, r.left_bottom(), r.right_bottom());
        logo(ui, pos2(x + 10., y), 20., "trellis");
        at(ui, pos2(x + 27., y), "Trellis", weight(16.), c.ink);
        if self.app.demo {
            badge(ui, pos2(x + 102., y), "演示", c.muted, c.border);
        }
        let end = r.right() - if cfg!(windows) { 132. } else { 10. };
        let settings = Rect::from_center_size(pos2(end - 24., y), vec2(32., 30.));
        let theme_button = settings.translate(vec2(-34., 0.));
        let status = Rect::from_center_size(pos2(end - 129., y), vec2(92., 24.));
        let width = if r.width() < 1000. { 288. } else { 324. };
        let center = r.center().x.min(status.left() - width / 2. - 14.);
        let nav = Rect::from_center_size(pos2(center, y), vec2(width, 32.));
        p.rect_filled(nav, 16, c.canvas.lerp_to_gamma(c.edge, 0.55));
        let inner = nav.shrink(3.);
        let step = inner.width() / 3.;
        for (i, dest) in [Page::History, Page::Knowledge, Page::Cleanup]
            .into_iter()
            .enumerate()
        {
            let b = Rect::from_min_size(
                inner.min + vec2(step * i as f32, 0.),
                vec2(step, inner.height()),
            );
            let res = hit(ui, b, ("page", i), dest.title());
            if res.clicked() {
                *page = dest;
            }
            let active = *page == dest;
            if active {
                p.rect_filled(b.translate(vec2(0., 1.)), 14, Color32::from_black_alpha(13));
                p.rect_filled(
                    b,
                    14,
                    if ui.visuals().dark_mode {
                        c.tint
                    } else {
                        c.surface
                    },
                );
            } else if res.hovered() {
                p.rect_filled(b, 14, c.hover);
            }
            p.text(
                b.center(),
                egui::Align2::CENTER_CENTER,
                dest.title(),
                if active { weight(13.5) } else { regular(13.5) },
                if active { c.accent } else { c.body },
            );
        }
        let state = hit(ui, status, "state", "设备与同步");
        p.rect_filled(status, 12, if state.hovered() { c.tint } else { c.surface });
        let warning = !self.lib.issues.is_empty();
        let sync = if self.app.demo {
            "演示库 · 本机保存".into()
        } else if !self.settings.sync.is_empty() {
            self.settings
                .sync
                .lines()
                .next()
                .unwrap_or_default()
                .to_string()
        } else if field(&self.settings.git, "url").is_empty() {
            "仅本机".into()
        } else if let Some(last) = self.settings.git["last"].as_str() {
            format!("上次同步 {}", stamp(last))
        } else {
            "已连接 · 尚未同步".into()
        };
        let mut tip = format!(
            "设备与同步 · {sync}\n{} 条读取告警 · 点击查看设置",
            self.lib.issues.len()
        );
        if let Some(ctl) = &self.control {
            let s = ctl.state.lock().unwrap();
            tip = s.label.clone();
            let bar = Rect::from_center_size(status.left_center() + vec2(25., 0.), vec2(32., 4.));
            p.rect_filled(bar, 2, c.border);
            p.rect_filled(
                Rect::from_min_size(bar.min, vec2(32. * s.percent as f32 / 100., 4.)),
                2,
                c.accent,
            );
            right(
                ui,
                status.right_center() - vec2(9., 0.),
                &format!("{}%", s.percent),
                regular(12.),
                c.accent,
            );
        } else {
            let busy = self.job.is_some();
            p.circle_filled(
                status.left_center() + vec2(13., 0.),
                3.3,
                if busy {
                    c.accent
                } else if warning {
                    c.warn
                } else {
                    c.success
                },
            );
            let label = if busy {
                tip.clone_from(&self.busy);
                "处理中…".into()
            } else {
                format!("{} 台设备", self.lib.devices.len())
            };
            line(
                ui,
                status.left_center() + vec2(24., 0.),
                65.,
                &label,
                regular(12.),
                c.body,
            );
        }
        if state.on_hover_text(tip).clicked() {
            *page = Page::Settings;
        }
        let dark = ui.visuals().dark_mode;
        for (b, label, glyph) in [
            (
                theme_button,
                if dark { "切换浅色" } else { "切换深色" },
                if dark { Glyph::Sun } else { Glyph::Moon },
            ),
            (settings, "设置", Glyph::Settings),
        ] {
            let res = hit(ui, b, label, label).on_hover_text(label);
            let active = b == settings && *page == Page::Settings;
            if active || res.hovered() {
                p.rect_filled(b, 9, c.tint);
            }
            icon(
                ui,
                b.center(),
                glyph,
                18.,
                if active { c.accent } else { c.body },
            );
            if res.clicked() {
                if b == settings {
                    *page = Page::Settings;
                } else {
                    match crate::local::set_dark_mode(&self.app.local.lock().unwrap(), !dark) {
                        Ok(()) => ui.ctx().set_theme(if dark {
                            egui::Theme::Light
                        } else {
                            egui::Theme::Dark
                        }),
                        Err(e) => m.error(e.to_string()),
                    }
                }
            }
        }
        #[cfg(windows)]
        {
            let buttons = Rect::from_min_max(pos2(end, r.top()), r.max);
            lifecycle::set_controls(
                ui.ctx().pixels_per_point(),
                [nav, status, theme_button, settings, buttons],
            );
            p.line_segment(
                [pos2(end, y - 9.), pos2(end, y + 9.)],
                Stroke::new(1., c.border),
            );
            let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
            for (i, (label, command)) in [
                ("最小化", View::Minimized(true)),
                (if max { "还原" } else { "最大化" }, View::Maximized(!max)),
                ("关闭", View::Close),
            ]
            .into_iter()
            .enumerate()
            {
                let b = Rect::from_min_size(buttons.min + vec2(i as f32 * 44., 0.), vec2(44., 42.));
                let res = hit(ui, b, ("win", i), label).on_hover_text(label);
                if res.hovered() {
                    p.rect_filled(
                        b.shrink2(vec2(2., 5.)),
                        7,
                        if i == 2 { c.danger_bg } else { c.border },
                    );
                }
                let fg = if res.hovered() && i == 2 {
                    c.danger
                } else {
                    c.body
                };
                let st = Stroke::new(1.2, fg);
                let z = b.center();
                match i {
                    0 => {
                        p.line_segment([z - vec2(5., 0.), z + vec2(5., 0.)], st);
                    }
                    1 => {
                        let q = Rect::from_center_size(z, vec2(10., 10.));
                        if max {
                            p.rect_stroke(q.translate(vec2(1.5, -1.5)), 1, st, StrokeKind::Inside);
                            p.rect(
                                q.translate(vec2(-1.5, 1.5)),
                                1,
                                if res.hovered() { c.border } else { c.canvas },
                                st,
                                StrokeKind::Inside,
                            );
                        } else {
                            p.rect_stroke(q, 1, st, StrokeKind::Inside);
                        }
                    }
                    _ => icon(ui, z, Glyph::Close, 18., fg),
                }
                if res.clicked() {
                    ui.ctx().send_viewport_cmd(command);
                }
            }
        }
        #[cfg(target_os = "macos")]
        if let Some(pos) = ui.input(|i| i.pointer.press_origin()) {
            if r.contains(pos)
                && pos.x > 78.
                && ![nav, status, theme_button, settings]
                    .iter()
                    .any(|b| b.contains(pos))
                && ui.input(|i| i.pointer.primary_pressed())
            {
                ui.ctx().send_viewport_cmd(View::StartDrag);
            }
        }
    }
}
