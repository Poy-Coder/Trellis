//! The overview and the full session list render the same local records.
use super::*;
use follow::SessionRow;

fn linked<'a>(d: &'a Value, row: &'a SessionRow) -> impl Iterator<Item = Task<'a>> + 'a {
    row.linked
        .iter()
        .filter_map(|&index| items(&d["hub"]["tasks"]).get(index))
        .map(|t| Task::read(d, t))
        .filter(|t| t.status != "hidden")
}

pub(super) fn session_title(s: &Value) -> &str {
    s["title"]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or("未命名会话")
}

pub(super) fn home_rows(snapshot: &Snapshot, tab: usize) -> Vec<&SessionRow> {
    let sessions = items(&snapshot.data["sessions"]);
    let mut rows: Vec<_> = snapshot
        .report
        .recent
        .iter()
        .map(|&i| &snapshot.report.sessions[i])
        .filter(|r| match tab {
            1 => follow::is_active(&sessions[r.index]),
            2 => linked(&snapshot.data, r).next().is_some(),
            3 => r.pinned,
            _ => !r.background,
        })
        .take(5)
        .collect();
    if tab == 0 && rows.is_empty() {
        rows.extend(snapshot.report.sessions.iter().take(5));
    }
    rows
}

impl Screen {
    pub(super) fn session_line(
        &mut self,
        ui: &Ui,
        r: Rect,
        d: &Value,
        row: &SessionRow,
        send: &mut Option<Action>,
    ) {
        if !ui.is_rect_visible(r) {
            return;
        }
        let h = &d["hub"];
        let s = &d["sessions"][row.index];
        let (agent, id) = (text(&s["agent"]), text(&s["id"]));
        let task = linked(d, row).next();
        let title = session_title(s);
        let y = r.center().y;
        let pin = Rect::from_center_size(r.right_center() - vec2(25., 0.), vec2(28., 30.));
        let mut end = pin.left() - 6.;
        let action_task = task
            .as_ref()
            .filter(|t| t.rank().is_some() && t.raw["desk_ref"].is_string())
            .map(|t| t.raw)
            .or_else(|| row.candidates.first().map(|&i| &d["extracted"][i]));
        if let Some(t) = action_task.filter(|_| r.width() >= 625.) {
            let b = Rect::from_center_size(pos2(end - 31., y), vec2(62., 29.));
            let active = Self::dispatched(h, text(&t["desk_ref"]));
            let caption = if active { "工单" } else { "派单" };
            let action = hit(ui, b, ("send", agent, id), caption);
            ui.painter().rect_filled(
                b,
                7,
                if action.hovered() {
                    rgb(0xe1dcff)
                } else {
                    LILAC
                },
            );
            icon(
                ui,
                b.left_center() + vec2(16., 0.),
                Glyph::Send,
                14.,
                PURPLE,
            );
            at(
                ui,
                b.left_center() + vec2(28., 0.),
                caption,
                regular(12.),
                PURPLE,
            );
            if action.clicked() {
                self.prepare_dispatch(t, agent, h);
            }
            end = b.left() - 10.;
        }
        let touch = Rect::from_min_max(r.min + vec2(8., 4.), pos2(end + 3., r.bottom() - 4.));
        let res = hit(ui, touch, ("session", agent, id), title);
        if res.hovered() {
            ui.painter().rect_filled(touch, 8, rgb(0xf8f8fd));
        }
        if res.clicked() {
            self.open_session(agent, id, send);
        }
        let star = hit(
            ui,
            pin,
            ("pin", agent, id),
            if row.pinned { "取消关注" } else { "关注" },
        );
        icon(
            ui,
            pin.center(),
            Glyph::Star,
            17.,
            if row.pinned {
                rgb(0xe4a235)
            } else if star.hovered() {
                PURPLE
            } else {
                rgb(0xb5bcd0)
            },
        );
        if star.clicked() {
            *send = Some(pin_session(s, !row.pinned));
        }
        right(
            ui,
            pos2(end, y),
            &ago(&s["updated_at"]),
            regular(12.),
            MUTED,
        );
        end -= 80.;
        let status = task
            .as_ref()
            .map(|t| t.state())
            .unwrap_or_else(|| text(&s["state"]));
        if !matches!(status, "" | "unknown" | "idle") && r.width() >= 446. {
            pill(ui, pos2(end - 39., y), label(status), status);
            end -= 92.;
        }
        let x = r.left() + 69.;
        let max = end - x;
        logo(ui, pos2(x - 31., y), 31., agent);
        let linked = task.is_some();
        let width = max - if linked { 21. } else { 0. };
        line(ui, pos2(x, y - 11.), width, title, weight(14.), INK);
        if linked && width > 15. {
            let w = ui
                .painter()
                .layout_no_wrap(title.chars().take(100).collect(), weight(14.), INK)
                .size()
                .x
                .min(width);
            icon(ui, pos2(x + w + 13., y - 11.), Glyph::Link, 14., PURPLE);
        }
        let mut desc = client_name(h, agent).to_owned();
        let detail = if let Some(t) = &task {
            if let Some(n) = t.progress() {
                desc.push_str(&format!("  ·  {n}%"));
            }
            t.note()
        } else {
            crate::delegation::workspace_label(text(&s["workspace"]))
        };
        if !detail.is_empty() && detail != title {
            desc.push_str("  ·  ");
            desc.push_str(detail);
        }
        line(ui, pos2(x, y + 12.), max, &desc, regular(12.), MUTED);
    }

    pub(in crate::window) fn sessions(
        &mut self,
        ui: &mut Ui,
        snapshot: &Snapshot,
        q: &str,
        fits: &mut impl FnMut() -> bool,
        send: &mut Option<Action>,
    ) {
        let d = &snapshot.data;
        let h = &d["hub"];
        let sessions = items(&d["sessions"]);
        let rows = &snapshot.report.sessions;
        if self.session_focus.is_some() && self.leave_detail(ui) {
            fits();
            return;
        }
        if let Some((agent, id)) = &self.session_focus {
            fits();
            if let Some(row) = rows
                .iter()
                .find(|r| sessions[r.index]["agent"] == *agent && sessions[r.index]["id"] == *id)
            {
                self.session_detail(ui, d, row, send);
            } else {
                ui.label("会话暂不可用");
            }
            return;
        }
        let children = rows.iter().filter(|r| r.background).count();
        let fold =
            self.source_filter.is_empty() && q.is_empty() && children > 0 && children < rows.len();
        if fold
            && ui
                .link(format!(
                    "{}子会话 {children}",
                    if self.show_children {
                        "收起"
                    } else {
                        "展开"
                    }
                ))
                .clicked()
        {
            self.show_children = !self.show_children;
            self.limit = 0;
        }
        let matched: Vec<_> = rows
            .iter()
            .filter(|row| {
                if fold && !self.show_children && row.background {
                    return false;
                }
                let s = &sessions[row.index];
                let agent = text(&s["agent"]);
                (self.source_filter.is_empty() || agent == self.source_filter)
                    && match_query(
                        q,
                        &[
                            agent,
                            client_name(h, agent),
                            text(&s["workspace"]),
                            text(&s["title"]),
                        ],
                    )
                    && fits()
            })
            .collect();
        if matched.is_empty() {
            return;
        }
        if self.page == 0 {
            title(ui, "会话");
        }
        panel().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            for (i, row) in matched.iter().enumerate() {
                let r = ui.allocate_space(vec2(ui.available_width(), 75.)).1;
                if i > 0 {
                    rule(
                        ui,
                        r.left_top() + vec2(22., 0.),
                        r.right_top() - vec2(22., 0.),
                    );
                }
                self.session_line(ui, r, d, row, send);
            }
        });
    }
    fn session_detail(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        row: &SessionRow,
        send: &mut Option<Action>,
    ) {
        let h = &d["hub"];
        let s = &d["sessions"][row.index];
        let agent = text(&s["agent"]);
        let sid = text(&s["id"]);
        card(ui, |ui| {
            let r = ui.allocate_space(vec2(ui.available_width(), 30.)).1;
            logo(ui, r.left_center() + vec2(14., 0.), 26., agent);
            line(
                ui,
                r.left_center() + vec2(38., 0.),
                r.width() - 150.,
                client_name(h, agent),
                weight(14.),
                BODY,
            );
            let state = text(&s["state"]);
            if !matches!(state, "" | "unknown") {
                pill(ui, r.right_center() - vec2(49., 0.), label(state), state);
            }
            ui.label(strong(session_title(s), 20.));
            meta(
                ui,
                &[
                    &crate::delegation::workspace_label(text(&s["workspace"])),
                    &time(stamp(&s["updated_at"])),
                ],
            );
            if let Some(detail) = s["detail"]
                .as_str()
                .filter(|v| !v.is_empty() && *v != session_title(s))
            {
                ui.label(detail);
            }
            ui.horizontal_wrapped(|ui| {
                if h["server"]["demo"] != true && action(ui, "打开原端") {
                    *send = Some(("navigate", json!({"agent":agent,"session":sid})));
                }
                if ui.button("请求与上下文").clicked() {
                    *send = Some(("handoff-context", json!({"agent":agent,"session":sid})));
                }
                if ui
                    .button(if row.pinned { "取消关注" } else { "关注" })
                    .clicked()
                {
                    *send = Some(pin_session(s, !row.pinned));
                }
                ui.menu_button("更多", |ui| {
                    if ui.button("关联新任务").clicked() {
                        self.create(h, json!({"agent":agent,"session":sid}));
                        ui.close();
                    }
                    self.session_actions(ui, d, s, send);
                    if send.is_some() || self.tools.form.is_some() {
                        ui.close();
                    }
                });
            });
        });
        let mut tasks = linked(d, row).peekable();
        if tasks.peek().is_some() {
            title(ui, "关联任务");
        }
        for task in tasks {
            self.task_row(ui, h, &task, send);
        }
        for &i in &row.candidates {
            let t = &d["extracted"][i];
            ui.push_id(i, |ui| {
                ui.horizontal_wrapped(|ui| {
                    self.dispatch(ui, t, agent, h);
                    ui.label(text(&t["title"]));
                })
            });
        }
    }
}
fn pin_session(s: &Value, value: bool) -> Action {
    (
        "pin",
        json!({"agent":s["agent"],"session":s["id"],"value":value}),
    )
}
