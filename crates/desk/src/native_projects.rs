//! Project browsing and local membership corrections. Project cards and the
//! board both use Task::state, including manual flags and pauses.
use super::*;
use crate::identity::hint;
#[path = "native_project_story.rs"]
mod story;
#[path = "native_project_model.rs"]
mod understanding;
use egui::vec2;
use std::collections::{BTreeMap, BTreeSet, HashMap};

fn kind(p: &Value) -> &'static str {
    match text(&p["kind"]) {
        "folder" => "工作目录",
        "maintained" => "维护项目",
        "custom" => "本机项目",
        "solo" => "单独跟进",
        "unassigned" => "待整理",
        _ => "中枢项目",
    }
}
fn sessions<'a>(d: &'a Value, p: &'a Value) -> impl Iterator<Item = &'a Value> {
    items(&p["sessions"])
        .iter()
        .filter_map(|n| items(&d["sessions"]).get(n.as_u64()? as usize))
}
fn project_members<'a>(d: &'a Value, id: &str) -> Vec<tasks::Task<'a>> {
    let mut members: Vec<_> = tasks::task_rows(d)
        .filter(|t| t.project_id() == id && t.state() != "hidden")
        .collect();
    members.sort_by_cached_key(|t| {
        t.rank()
            .unwrap_or((u8::MAX, std::cmp::Reverse(stamp(&t.raw["updated_at"]))))
    });
    members
}
fn summary(d: &Value, p: &Value, tasks: usize) -> String {
    let sources = sessions(d, p)
        .map(|s| text(&s["agent"]))
        .filter(|a| !a.is_empty())
        .collect::<BTreeSet<_>>();
    let count = items(&p["sessions"]).len();
    let clients = if sources.len() > 3 {
        format!("{} 个来源", sources.len())
    } else {
        sources
            .into_iter()
            .map(|id| client_name(&d["hub"], id))
            .collect::<Vec<_>>()
            .join("、")
    };
    joined(&[
        kind(p),
        &clients,
        &format!("{count} 个会话"),
        &format!("{tasks} 项任务"),
    ])
}
fn counts(ui: &mut Ui, stats: &[(&str, usize)]) {
    if stats.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 14.;
        for &(state, n) in stats {
            ui.label(
                RichText::new(format!("{} {n}", label(state)))
                    .size(13.)
                    .color(tint(ui, state).0),
            );
        }
    });
}
fn task_hint(t: &tasks::Task<'_>) -> String {
    let note = if !text(&t.raw["next_action"]).is_empty() && matches!(t.state(), "doing" | "todo") {
        text(&t.raw["next_action"])
    } else {
        t.note()
    };
    joined(&[
        label(t.state()),
        t.title(),
        if note == t.title() { "" } else { note },
    ])
}

// Only unresolved primary memberships need a decision. A session can also
// appear here as the source of a task with its own independent conflict.
const REASONS: [(&str, &str); 4] = [
    ("conflict", "冲突与多目标"),
    ("missing_source", "来源缺失"),
    ("temporary", "临时工作区"),
    ("insufficient", "线索不足"),
];
fn reason(row: &Value) -> usize {
    REASONS
        .iter()
        .position(|(key, _)| row["view_issue"] == *key)
        .unwrap_or(REASONS.len() - 1)
}
struct Pending<'a> {
    row: &'a Value,
    session: bool,
    tasks: Vec<tasks::Task<'a>>,
}
fn pending_records<'a>(d: &'a Value, p: &'a Value) -> Vec<Pending<'a>> {
    let mut pending = Vec::new();
    let mut by_session = HashMap::new();
    for row in sessions(d, p).filter(|s| s["view_project"] == p["id"]) {
        let key = (text(&row["agent"]), text(&row["id"]));
        if !key.0.is_empty() && !key.1.is_empty() {
            by_session.insert(key, pending.len());
        }
        pending.push(Pending {
            row,
            session: true,
            tasks: Vec::new(),
        });
    }
    let id = text(&p["id"]);
    for t in tasks::task_rows(d).filter(|t| t.project_id() == id && t.state() != "hidden") {
        if t.raw["view_inherited"] == true {
            if let Some(&i) = by_session.get(&(t.agent, t.sid)) {
                pending[i].tasks.push(t);
                continue;
            }
        }
        pending.push(Pending {
            row: t.raw,
            session: false,
            tasks: vec![t],
        });
    }
    pending
}
fn reason_counts(records: &[Pending<'_>]) -> [usize; REASONS.len()] {
    let mut counts = [0; REASONS.len()];
    for r in records {
        counts[reason(r.row)] += 1;
    }
    counts
}

impl Screen {
    pub(in crate::window) fn project_evidence(ui: &mut Ui, row: &Value) {
        let (key, caption) = REASONS[reason(row)];
        let c = colors(ui);
        let basis = text(&row["view_basis"]);
        let message = if basis.starts_with(caption) {
            basis.to_owned()
        } else {
            joined(&[caption, basis])
        };
        let ink = if key == "conflict" { c.warn } else { c.body };
        ui.add(egui::Label::new(RichText::new(message).size(14.).color(ink)).wrap());
        let evidence = &row["project_evidence"];
        if let (Some(reads), Some(writes)) =
            (evidence["reads"].as_u64(), evidence["writes"].as_u64())
        {
            if reads + writes > 0 {
                meta(
                    ui,
                    &[&format!(
                        "已核实的文件操作 · 读取 {reads} 次 · 写入或编辑 {writes} 次"
                    )],
                );
            }
        }
        if !items(&row["view_references"]).is_empty() {
            meta(ui, &["正文提到其他会话，可在会话详情中查看。"]);
        }
        let names = items(&row["view_candidates"])
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>();
        if !names.is_empty() {
            ui.add(
                egui::Label::new(format!("涉及项目    {}", names.join("、")))
                    .wrap()
                    .selectable(true),
            );
        }
    }

    pub(in crate::window) fn project_readable(&self) -> bool {
        self.route.page == 6
            && self.snapshot.data["hub"]["server"]["demo"] == false
            && crate::project_history::available(&self.snapshot.data, &self.route.project_focus)
    }

    pub(in crate::window) fn open_project(&mut self, id: &str, send: &mut Option<Action>) {
        self.enter_detail(6, send);
        self.route.project_focus = id.to_owned();
        self.route.project_tab = 0;
        self.route.query.clear();
        self.route.limit = 0;
        *send = self.page_read();
    }
    pub(in crate::window) fn check_project_focus(&mut self) {
        let exists = |r: &Route| {
            r.project_focus.is_empty()
                || items(&self.snapshot.data["project_views"])
                    .iter()
                    .any(|p| p["id"] == r.project_focus)
        };
        self.trail.retain(&exists);
        if !exists(&self.route) {
            self.route.project_focus.clear();
            self.route.project_issue = "";
            self.route.limit = 0;
            self.trail.clear();
        }
    }
    pub(super) fn projects(&mut self, ui: &mut Ui, d: &Value, q: &str, send: &mut Option<Action>) {
        if !self.route.project_focus.is_empty() {
            if self.leave_detail(ui) {
                return;
            }
            if let Some(p) = items(&d["project_views"])
                .iter()
                .find(|p| p["id"] == self.route.project_focus)
            {
                self.project_detail(ui, d, p, send);
            } else {
                ui.weak("当前读取范围内已找不到这个项目。");
            }
            return;
        }
        self.project_controls(ui, d, send);
        panes(ui, |ui, main| {
            if main {
                self.project_list(ui, d, q, send);
            } else {
                self.inbox(ui, &d["hub"], q);
                relation_hints(ui, d, q, "project");
                self.project_maintenance(ui, d, q, send);
            }
        });
    }
    fn project_list(&mut self, ui: &mut Ui, d: &Value, q: &str, send: &mut Option<Action>) {
        let (projects, pending) = project_listing(d, q);
        section(
            ui,
            Glyph::Folder,
            "项目进展",
            Some(projects.len()),
            |ui| {
                if primary(ui, "新建项目", Some(Glyph::Plus)) {
                    self.new_project();
                }
            },
        );
        let totals = tasks::project_totals(d);
        if let Some(p) = pending {
            let id = text(&p["id"]);
            let n = items(&p["sessions"]).len();
            let tasks: usize = totals.get(id).into_iter().flatten().map(|(_, n)| n).sum();
            let records = pending_records(d, p);
            let counts = reason_counts(&records);
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if counts[0] > 0 {
                        let c = colors(ui);
                        ui.label(
                            RichText::new("请核对项目归属")
                                .font(weight(15.))
                                .color(c.warn),
                        );
                    }
                    if link_button(ui, &format!("未归类 · {n} 个会话 · {tasks} 项任务"))
                    {
                        self.open_project(id, send);
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    for ((key, label), n) in REASONS.into_iter().zip(counts) {
                        if n == 0 {
                            continue;
                        }
                        let caption = format!("{label} {n}");
                        let clicked = if key == "conflict" {
                            let c = colors(ui);
                            ui.add(
                                egui::Button::new(
                                    RichText::new(caption).font(weight(13.)).color(c.warn),
                                )
                                .fill(c.warn_bg)
                                .corner_radius(8)
                                .min_size(vec2(56., 31.)),
                            )
                            .clicked()
                        } else {
                            link_button(ui, &caption)
                        };
                        if clicked {
                            self.open_project(id, send);
                            self.route.project_issue = key;
                        }
                    }
                });
                if records.iter().any(|r| r.session && !r.tasks.is_empty()) {
                    meta(ui, &["随会话归组的任务不重复计数"]);
                }
            });
        }
        if projects.is_empty() {
            if pending.is_some() {
                ui.weak("可以打开未归类记录，查看原因或调整归属。");
                return;
            }
            card(ui, |ui| {
                empty(
                    ui,
                    Glyph::Folder,
                    if q.is_empty() {
                        "暂无项目，可先查看接入来源"
                    } else {
                        "未找到匹配项目"
                    },
                )
            });
            return;
        }
        meta(ui, &["按最近更新排列", "目录归组仅在本机生效"]);
        let mut lead = HashMap::new();
        for t in tasks::task_rows(d) {
            if let Some(rank) = t.rank() {
                let group = lead
                    .entry(t.project_id())
                    .or_insert_with(|| (rank, task_hint(&t)));
                if rank < group.0 {
                    *group = (rank, task_hint(&t));
                }
            }
        }
        let limit = self.route.limit.max(12);
        let c = colors(ui);
        for &p in projects.iter().take(limit) {
            let id = text(&p["id"]);
            let name = project_label(p);
            let stats = totals.get(id).map(Vec::as_slice).unwrap_or_default();
            let total = stats.iter().map(|(_, n)| n).sum();
            ui.push_id(("project-card", id), |ui| {
                card(ui, |ui| {
                    let r = ui.allocate_space(vec2(ui.available_width(), 29.)).1;
                    let head = hit(ui, r, ("project", id), &name)
                        .on_hover_text(format!("打开项目 · {name}"));
                    icon(
                        ui,
                        r.left_center() + vec2(10., 0.),
                        Glyph::Folder,
                        19.,
                        c.accent,
                    );
                    let date = time(p["updated"].as_i64().unwrap_or_default());
                    let reserve = if date.is_empty() { 30. } else { 126. };
                    line(
                        ui,
                        r.left_center() + vec2(30., 0.),
                        r.width() - reserve - 32.,
                        &name,
                        weight(17.),
                        if head.hovered() { c.accent } else { c.ink },
                    );
                    right(
                        ui,
                        r.right_center() - vec2(28., 0.),
                        &date,
                        regular(12.5),
                        c.muted,
                    );
                    icon(
                        ui,
                        r.right_center() - vec2(9., 0.),
                        Glyph::Right,
                        16.,
                        c.accent,
                    );
                    if head.clicked() {
                        self.open_project(id, send);
                    }
                    ui.label(
                        RichText::new(summary(d, p, total))
                            .color(c.muted)
                            .size(12.5),
                    );
                    let recent = sessions(d, p)
                        .next()
                        .map(|s| text(&s["title"]))
                        .unwrap_or_default();
                    let note = if let Some((_, hint)) = lead.get(id) {
                        hint.to_owned()
                    } else if !recent.is_empty() {
                        format!("最近会话    {recent}")
                    } else {
                        text(&p["description"]).to_owned()
                    };
                    if !note.is_empty() {
                        ui.add(egui::Label::new(RichText::new(&note).color(c.body)).truncate())
                            .on_hover_text(&note);
                    }
                    counts(ui, stats);
                })
            });
        }
        if projects.len() > limit
            && ui
                .button(format!("继续查看剩余 {} 个项目", projects.len() - limit))
                .clicked()
        {
            self.route.limit = limit + 20;
        }
    }

    fn project_detail(&mut self, ui: &mut Ui, d: &Value, p: &Value, send: &mut Option<Action>) {
        if p["kind"] == "unassigned" {
            self.pending_detail(ui, d, p, send);
            return;
        }
        let id = text(&p["id"]);
        let members = project_members(d, id);
        let c = colors(ui);
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                title(ui, &project_label(p));
                if !members.is_empty() && link_button(ui, "打开看板") {
                    self.project_tasks(id, send);
                }
            });
            meta(
                ui,
                &[
                    &summary(d, p, members.len()),
                    &time(p["updated"].as_i64().unwrap_or_default()),
                ],
            );
            if self.route.project_tab == 0 {
                self.project_digest(ui, d, p, &members, send);
            }
            self.next_step(ui, d, p, &members, send);
            self.project_folders(ui, d, p);
        });
        if self.project_story(ui, d, p, &members, send) {
            return;
        }
        let narrow = ui.available_width() < 840.;
        panes(ui, |ui, main| {
            if main {
                let total = items(&p["sessions"]).len();
                section(ui, Glyph::Chat, "关联会话", Some(total), |_| {});
                if total == 0 {
                    ui.weak("当前读取范围内没有关联会话。");
                    return;
                }
                let limit = self.route.limit.max(if narrow { 4 } else { 20 });
                for s in sessions(d, p).take(limit) {
                    let (agent, sid) = (text(&s["agent"]), text(&s["id"]));
                    let name = text(&s["title"]);
                    ui.push_id((agent, sid), |ui| {
                        card(ui, |ui| {
                            let r = ui.allocate_space(vec2(ui.available_width(), 28.)).1;
                            let open = hit(ui, r, ("project-session", agent, sid), name)
                                .on_hover_text(name);
                            logo(ui, r.left_center() + vec2(12., 0.), 23., agent);
                            line(
                                ui,
                                r.left_center() + vec2(34., 0.),
                                r.width() - 58.,
                                if name.is_empty() {
                                    "查看会话"
                                } else {
                                    name
                                },
                                weight(14.),
                                if open.hovered() { c.accent } else { c.ink },
                            );
                            icon(
                                ui,
                                r.right_center() - vec2(9., 0.),
                                Glyph::Right,
                                15.,
                                c.muted,
                            );
                            if open.clicked() {
                                self.open_session(agent, sid, send);
                            }
                            let basis = if s["view_project"] == id {
                                text(&s["view_basis"])
                            } else {
                                "关联记录，主归属在其他项目"
                            };
                            meta(
                                ui,
                                &[
                                    client_name(&d["hub"], agent),
                                    &time(stamp(&s["updated_at"])),
                                    basis,
                                ],
                            );
                            self.review_link(ui, s, send);
                            if !agent.is_empty()
                                && !sid.is_empty()
                                && link_button(ui, "调整会话归属")
                            {
                                self.edit_session_project(d, s);
                            }
                        })
                    });
                }
                if total > limit
                    && ui
                        .button(format!("继续查看剩余 {} 个会话", total - limit))
                        .clicked()
                {
                    self.route.limit = limit + 40;
                }
            } else {
                section(ui, Glyph::Tasks, "项目任务", Some(members.len()), |_| {});
                if members.is_empty() {
                    ui.weak("暂无任务，保留原会话供回查。");
                }
                for t in members.iter().take(6) {
                    ui.push_id(t.id.as_ref(), |ui| {
                        card(ui, |ui| {
                            let r = ui.allocate_space(vec2(ui.available_width(), 25.)).1;
                            let open = hit(ui, r, ("project-task", t.id.as_ref()), t.title())
                                .on_hover_text(t.title());
                            line(
                                ui,
                                r.left_center(),
                                r.width() - 22.,
                                t.title(),
                                weight(14.),
                                if open.hovered() { c.accent } else { c.ink },
                            );
                            icon(
                                ui,
                                r.right_center() - vec2(9., 0.),
                                Glyph::Right,
                                15.,
                                c.muted,
                            );
                            if open.clicked() {
                                self.open_task(&t.id, send);
                            }
                            meta(
                                ui,
                                &[
                                    label(t.state()),
                                    client_name(&d["hub"], t.agent),
                                    text(&t.raw["view_basis"]),
                                ],
                            );
                            if !t.note().is_empty() {
                                ui.add(egui::Label::new(t.note()).truncate())
                                    .on_hover_text(t.note());
                            }
                        })
                    });
                }
                if members.len() > 6
                    && link_button(ui, &format!("查看全部 {} 项任务", members.len()))
                {
                    self.project_tasks(id, send);
                    self.route.list_mode = true;
                }
            }
        });
    }

    fn pending_detail(&mut self, ui: &mut Ui, d: &Value, p: &Value, send: &mut Option<Action>) {
        let mut records = pending_records(d, p);
        let counts = reason_counts(&records);
        // After a correction or Back from a detail, the selected category
        // may have disappeared. Never leave an empty, unreachable filter.
        if !REASONS
            .iter()
            .zip(counts)
            .any(|((k, _), n)| *k == self.route.project_issue && n > 0)
            && !self.route.project_issue.is_empty()
        {
            self.route.project_issue = "";
            self.filter_changed();
        }
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                title(ui, "未归类");
                if records.iter().any(|r| !r.tasks.is_empty())
                    && link_button(ui, "打开全部任务看板")
                {
                    self.project_tasks(text(&p["id"]), send);
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui
                    .selectable_label(
                        self.route.project_issue.is_empty(),
                        format!("全部 {}", records.len()),
                    )
                    .clicked()
                {
                    self.route.project_issue = "";
                    self.filter_changed();
                }
                for ((key, label), count) in REASONS.into_iter().zip(counts) {
                    if count > 0
                        && ui
                            .selectable_label(
                                self.route.project_issue == key,
                                format!("{label} {count}"),
                            )
                            .clicked()
                    {
                        self.route.project_issue = key;
                        self.filter_changed();
                    }
                }
            });
            if counts[0] > 0 && matches!(self.route.project_issue, "" | "conflict") {
                meta(
                    ui,
                    &["一段会话可以涉及多个项目。可单独调整任务，保留已有会话关联。"],
                );
            }
            if d["hub"]["server"]["demo"] != true {
                let batch = crate::project_scope::Audit::batch(d);
                if !batch.is_empty() && matches!(self.route.project_issue, "" | "insufficient") {
                    meta(ui, &["本次仅在本机核对这批 DSH 会话及匹配文件或编号的近期前序会话。退出后清除结果。"]);
                    if link_button(ui, &format!("核查 {} 条 DSH 原始记录", batch.len())) {
                        *send = Some(("state", json!({"inspect_dsh":batch})));
                    }
                }
                if let Some(done) = d["dsh_audit"]["loaded"].as_u64() {
                    let missing = d["dsh_audit"]["missing"].as_u64().unwrap_or(0);
                    ui.horizontal_wrapped(|ui| {
                        meta(
                            ui,
                            &[&format!(
                                "本次已核查 {done} 条 DSH 记录 · 未能核查 {missing} 条"
                            )],
                        );
                        if link_button(ui, "清除核查结果") {
                            *send = Some(("state", json!({"inspect_dsh":"clear"})));
                        }
                    });
                }
            }
            if records.iter().any(|r| r.session && !r.tasks.is_empty()) {
                meta(ui, &["随会话归组的任务在对应会话下展开，不重复计数。"]);
            }
            self.project_folders(ui, d, p);
        });
        let filter = self.route.project_issue;
        records.retain(|r| filter.is_empty() || filter == REASONS[reason(r.row)].0);
        records.sort_by_cached_key(|r| {
            (
                reason(r.row),
                std::cmp::Reverse(stamp(&r.row["updated_at"])),
            )
        });
        let limit = self.route.limit.max(12);
        for r in records.iter().take(limit) {
            let row = r.row;
            if r.session {
                let (agent, sid) = (text(&row["agent"]), text(&row["id"]));
                ui.push_id(("pending-session", agent, sid), |ui| {
                    card(ui, |ui| {
                        let name = text(&row["title"]);
                        let caption = if name.is_empty() {
                            "未命名会话"
                        } else {
                            name
                        };
                        ui.add(egui::Label::new(strong(ui, caption, 16.)).truncate())
                            .on_hover_text(caption);
                        meta(
                            ui,
                            &[
                                "会话",
                                client_name(&d["hub"], agent),
                                text(&row["view_folder_name"]),
                                &time(stamp(&row["updated_at"])),
                            ],
                        );
                        Self::project_evidence(ui, row);
                        self.review_link(ui, row, send);
                        if !agent.is_empty() && !sid.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                if link_button(ui, "查看会话") {
                                    self.open_session(agent, sid, send);
                                }
                                if link_button(ui, "调整会话归属") {
                                    self.edit_session_project(d, row);
                                }
                            });
                        }
                        if !r.tasks.is_empty() {
                            ui.collapsing(
                                format!("随会话归组的任务 · {} 项", r.tasks.len()),
                                |ui| {
                                    for t in &r.tasks {
                                        ui.push_id(t.id.as_ref(), |ui| {
                                            self.pending_task(ui, d, t, true, send)
                                        });
                                    }
                                },
                            );
                        }
                    });
                });
            } else {
                let t = &r.tasks[0];
                ui.push_id(("pending-task", t.id.as_ref()), |ui| {
                    card(ui, |ui| self.pending_task(ui, d, t, false, send));
                });
            }
        }
        if records.len() > limit
            && ui
                .button(format!("继续查看剩余 {} 条", records.len() - limit))
                .clicked()
        {
            self.route.limit = limit + 20;
        }
    }

    fn pending_task(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        t: &tasks::Task<'_>,
        inherited: bool,
        send: &mut Option<Action>,
    ) {
        ui.add(egui::Label::new(strong(ui, t.title(), 16.)).truncate())
            .on_hover_text(t.title());
        meta(
            ui,
            &[
                "任务",
                label(t.state()),
                client_name(&d["hub"], t.agent),
                &time(stamp(&t.raw["updated_at"])),
            ],
        );
        if !inherited {
            Self::project_evidence(ui, t.raw);
        }
        ui.horizontal_wrapped(|ui| {
            if link_button(ui, "查看任务") {
                self.open_task(&t.id, send);
            }
            if !inherited
                && !t.sid.is_empty()
                && items(&d["sessions"])
                    .iter()
                    .any(|s| s["agent"] == t.agent && s["id"] == t.sid)
                && link_button(ui, "查看来源会话")
            {
                self.open_session(t.agent, t.sid, send);
            }
            if !t.raw["id"].is_string() && link_button(ui, "调整任务归属") {
                self.edit_task_project(d, &t.id, t.raw);
            }
        });
    }

    fn project_folders(&mut self, ui: &mut Ui, d: &Value, p: &Value) {
        // Only offer folders where the primary session is visible in this
        // group. A reference to another project's task is not an ownership claim.
        let mut roots = BTreeMap::new();
        let filter = self.route.project_issue;
        for s in sessions(d, p).filter(|s| {
            s["view_project"] == p["id"] && (filter.is_empty() || s["view_issue"] == filter)
        }) {
            let key = text(&s["view_folder"]);
            if !key.is_empty() {
                roots.entry(key).or_insert(s);
            }
        }
        if roots.is_empty() {
            return;
        }
        let caption = format!("管理工作目录 · {} 个 · 合并或拆分", roots.len());
        ui.collapsing(caption, |ui| {
            for (key, s) in roots {
                ui.push_id(key, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if link_button(ui, "调整目录归属") {
                            self.project_assignment(
                                d, key, text(&s["view_folder_name"]), "调整整个工作目录",
                                "同目录的后续会话也会归入所选项目。手动调整的会话、任务和中枢任务保持原样。",
                            );
                        }
                        ui.label(text(&s["view_folder_name"])).on_hover_text(text(&s["workspace"]));
                    });
                });
            }
        });
    }

    pub(in crate::window) fn edit_task_project(&mut self, d: &Value, id: &str, t: &Value) {
        self.project_assignment(
            d,
            &hint(&["task", id]),
            text(&t["title"]),
            "调整任务归属",
            "只调整这项任务，原会话和其他任务保持原样。",
        );
    }
    pub(in crate::window) fn edit_session_project(&mut self, d: &Value, s: &Value) {
        self.project_assignment(
            d,
            &hint(&["session", text(&s["agent"]), text(&s["id"])]),
            text(&s["title"]),
            "调整会话归属",
            "会话及随它归组的本机任务一起移动。手动指定的任务归属和中枢关联保持原样。",
        );
    }
    fn project_assignment(
        &mut self,
        d: &Value,
        id: &str,
        subject: &str,
        caption: &str,
        scope: &str,
    ) {
        let saved = items(&d["local"]["tracking"]["rules"])
            .iter()
            .find(|r| r["id"] == id);
        let mut choices = names(&[
            ("auto", "恢复自动归组"),
            ("new", "拆分到新建的本机项目"),
            ("solo", "单独跟进"),
        ]);
        choices.extend(
            items(&d["project_views"])
                .iter()
                .filter(|p| p["key"] != id && !matches!(text(&p["kind"]), "unassigned" | "solo"))
                .map(|p| {
                    (
                        text(&p["key"]).to_owned(),
                        format!("{} · {}", project_label(p), kind(p)),
                    )
                }),
        );
        let target = saved
            .map(|r| text(&r["target"]))
            .filter(|v| !v.is_empty())
            .unwrap_or("auto");
        if !choices.iter().any(|(key, _)| key == target) {
            choices.push((target.to_owned(), "沿用已有归属".to_owned()));
        }
        self.edit(Form::new(
            caption,
            "project-sync",
            json!({"action":"assign","id":id,"revision":d["local"]["tracking"]["revision"],
            "subject":subject,"scope":scope,"name":"","target":target,"original":target}),
            vec![
                Choice("target", "本机项目归属", choices),
                Line("name", "新项目名称"),
            ],
        ));
    }
}
