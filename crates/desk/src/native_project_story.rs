//! Local project detail. A roadmap is a view of work and decisions, not an
//! execution plan. Nothing on this page dispatches work, changes acceptance,
//! or grants access to a source conversation.
use super::*;
use crate::{project_outline as outline, projects::book};
#[path = "native_project_digest.rs"]
mod digest;
type Member<'a> = tasks::Task<'a>;
fn notes<'a>(d: &'a Value, p: &Value) -> &'a [Value] {
    items(&d["local"]["tracking"]["book"]["books"][text(&p["key"])])
}
fn active(n: &Value) -> bool {
    n["retired"].as_i64().unwrap_or(0) == 0
}
fn date(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .filter(|_| at > 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "日期未记录".to_owned())
}
fn source_task<'a>(d: &'a Value, t: &Member<'_>) -> Option<&'a Value> {
    if t.sid.is_empty() {
        return None;
    }
    items(&d["sessions"])
        .iter()
        .find(|s| s["agent"] == t.agent && s["id"] == t.sid)
}
fn reading(s: &Value) -> &Value {
    if s["view_reading"].is_object() {
        &s["view_reading"]
    } else {
        &s["view_outline"]
    }
}
fn lines(s: &Value) -> impl DoubleEndedIterator<Item = &str> {
    let story = items(&reading(s)["story"]);
    let records = if story.is_empty() {
        items(&reading(s)["lines"])
    } else {
        story
    };
    records
        .iter()
        .filter_map(|v| v.as_str().or_else(|| v["line"].as_str()))
}
fn primary<'a>(d: &'a Value, p: &'a Value) -> impl Iterator<Item = &'a Value> {
    sessions(d, p).filter(|s| s["view_project"] == p["id"] && s["view_issue"].is_null())
}

fn holds(s: &Value, title: Option<&str>) -> bool {
    let view = reading(s);
    let story = items(&view["story"]);
    let mut named = false;
    for (i, record) in story.iter().enumerate().rev() {
        let line = text(&record["line"]);
        if !outline::stop(line) || !outline::decision(line) {
            continue;
        }
        if story[i + 1..]
            .iter()
            .any(|p| outline::resumed(line, text(&p["line"])))
        {
            continue;
        }
        if let Some(object) = outline::stopped_object(line) {
            named = true;
            if title.is_some_and(|t| t.contains(object)) {
                return true;
            }
        } else if view["hold"] == true {
            return true;
        }
    }
    !named && view["hold"] == true
}

fn held(d: &Value, t: &Member<'_>) -> bool {
    source_task(d, t).is_some_and(|s| holds(s, Some(t.title())))
}
impl Screen {
    pub(in crate::window) fn request_held(s: &Value, title: &str) -> bool {
        holds(s, Some(title))
    }
}
fn dependency(d: &Value, t: &Member<'_>) -> Option<String> {
    for edge in items(&d["hub"]["task_dependencies"])
        .iter()
        .filter(|edge| edge["task_id"] == t.id.as_ref())
    {
        let Some(task) = items(&d["hub"]["tasks"])
            .iter()
            .find(|v| v["id"] == edge["depends_on_task_id"])
        else {
            return Some("有前置任务暂时不可见，请先核对关联".into());
        };
        if task["status"] != "done" {
            let source = Member::read(d, task);
            return Some(if source.state() == "hidden" {
                "有未完成的前置任务，请先核对关联".into()
            } else {
                format!(
                    "先核对前置任务「{}」 · {}",
                    source.title(),
                    label(source.state())
                )
            });
        }
    }
    None
}
fn phase(d: &Value, t: &Member<'_>) -> usize {
    match t.state() {
        "shelved" | "abandoned" | "hidden" => 4,
        "done" => 3,
        "blocked" | "review" | "unsure" => 0,
        _ if dependency(d, t).is_some() || held(d, t) => 0,
        "doing" => 1,
        _ => 2,
    }
}
fn reason(d: &Value, t: &Member<'_>) -> String {
    match t.state() {
        "shelved" => "已搁置，保留接续点".into(),
        "abandoned" => "已放弃，不再安排后续".into(),
        "done" if t.raw["id"].is_string() && t.raw["status"] == "done" => "中枢任务已完成".into(),
        "done" if d["local"]["flags"][t.id.as_ref()] == "done" => "你在本机标记完成".into(),
        "done" => "原端记录为完成，未据此推断验收".into(),
        _ if held(d, t) => "原请求有限制，先核对范围，勿直接执行".into(),
        _ if t.state() == "blocked" => joined(&[
            "先解决阻塞",
            text(&t.raw["blocked_reason"]),
            text(&t.raw["waiting_on"]),
        ]),
        _ if dependency(d, t).is_some() => dependency(d, t).unwrap(),
        "review" => "已有交付回报，核对成果后再验收".into(),
        "unsure" => "确认之前的请求是否已经交付".into(),
        _ if !text(&t.raw["next_action"]).is_empty() => {
            format!("记录的下一步 · {}", text(&t.raw["next_action"]))
        }
        "doing" => "先看最新进展，核对还缺什么".into(),
        _ => "从待办中确认交付范围".into(),
    }
}
struct Next<'a> {
    body: String,
    task: Option<String>,
    session: Option<&'a Value>,
}
fn recommend<'a>(d: &'a Value, p: &'a Value, ts: &[Member<'_>]) -> Next<'a> {
    let show = |s: &'a Value, body: String| Next {
        body,
        session: Some(s),
        task: None,
    };
    let latest = primary(d, p).max_by_key(|s| stamp(&s["updated_at"]));
    if let Some(s) = latest.filter(|s| holds(s, None)) {
        return show(s, "最近的请求包含暂停或范围限制，先回看原话。".into());
    }
    if let Some(s) = primary(d, p).find(|s| follow::needs_reply(s)) {
        return show(s, "先看原会话里还需要你答复的问题。".into());
    }
    if let Some(t) = ts
        .iter()
        .filter(|t| t.rank().is_some() && !held(d, t))
        .min_by_key(|t| (phase(d, t), t.rank()))
    {
        return Next {
            body: joined(&[&reason(d, t), t.title()]),
            task: Some(t.id.to_string()),
            session: None,
        };
    }
    if let Some(t) = ts.iter().find(|t| t.rank().is_some() && held(d, t)) {
        return Next {
            body: joined(&["这项工作有暂停要求，先保留现状", t.title()]),
            task: Some(t.id.to_string()),
            session: None,
        };
    }
    if let Some(n) = notes(d, p)
        .iter()
        .find(|n| active(n) && n["kind"] == "plan")
    {
        return Next {
            body: format!("你记录的下一步 · {}", text(&n["note"])),
            session: None,
            task: None,
        };
    }
    if let Some(s) = latest {
        if !ts.is_empty()
            && ts
                .iter()
                .all(|t| matches!(t.state(), "shelved" | "abandoned" | "done"))
        {
            return Next {
                body: "暂无待推进任务，已有记录保留在历程中。".into(),
                session: None,
                task: None,
            };
        }
        if let Some(line) = lines(s).rev().find(|v| outline::next(v)) {
            return show(s, format!("待核对的下一步 · {line}"));
        }
        if let Some((row, w)) = primary(d, p)
            .filter(|s| crate::project_history::eligible(s))
            .flat_map(|s| items(&s["view_work"]).iter().map(move |w| (s, w)))
            .filter(|(s, w)| {
                !text(&w["pending"]).is_empty()
                    && w["later"]["checked"] != true
                    && !holds(s, Some(text(&w["request"])))
            })
            .max_by_key(|(_, w)| w["reported"].as_i64())
        {
            if w["later"].is_object() {
                return show(
                    row,
                    joined(&["先对照两次回报，核实交付情况", text(&w["artifact"])]),
                );
            }
            return show(
                row,
                joined(&["先核对这一步后来是否已处理", text(&w["pending"])]),
            );
        }
        return show(s, "先回看最近的工作，核对交付与未决事项。".into());
    }
    Next {
        body: "尚无可核实的下一步。可在「决定与记忆」记录计划。".into(),
        session: None,
        task: None,
    }
}
fn entry_label(v: &Value) -> &'static str {
    match text(&v["kind"]) {
        "decision" => "决定",
        "plan" => "下一步",
        _ => "项目记忆",
    }
}
fn entry_form(d: &Value, p: &Value, old: &Value, kind: &str, line: &str, origin: &str) -> Form {
    let mut fields = vec![];
    if old.is_null() {
        fields.push(Choice(
            "kind",
            "记录类型",
            names(&[
                ("decision", "决定"),
                ("memo", "项目记忆"),
                ("plan", "下一步"),
            ]),
        ));
    }
    fields.extend([
        Body("note", "记录内容 · 仅保存在本机"),
        Body("reason", "为什么这样做，适用于什么情况（可选）"),
    ]);
    Form::new(
        if old.is_null() {
            "记到这个项目"
        } else {
            "更新记录 · 保留原决定和理由"
        },
        "project-book",
        json!({"revision":d["local"]["tracking"]["revision"],"action":"remember","project":p["key"],"entry":old["id"],
               "note":line,"source":origin,"kind":kind,"reason":text(&old["reason"])}),
        fields,
    )
}
fn jump(screen: &mut Screen, ui: &mut Ui, row: &Value, caption: &str, send: &mut Option<Action>) {
    if link_button(ui, caption) {
        screen.open_session(text(&row["agent"]), text(&row["id"]), send);
    }
}

enum Source<'a> {
    Session(&'a Value),
    Task(String),
    Note,
}
struct Event<'a> {
    at: i64,
    tag: String,
    title: String,
    detail: String,
    source: Source<'a>,
}
fn events<'a>(d: &'a Value, p: &'a Value, ts: &[Member<'_>]) -> Vec<Event<'a>> {
    let mut list = vec![];
    for n in notes(d, p) {
        let tag = if n["replaces"].is_string() && !text(&n["replaces"]).is_empty() {
            "更新"
        } else {
            "记录"
        };
        list.push(Event {
            at: n["created"].as_i64().unwrap_or(0),
            tag: format!("你{tag}的{}", entry_label(n)),
            title: text(&n["note"]).into(),
            detail: text(&n["reason"]).into(),
            source: Source::Note,
        });
        if !active(n) {
            list.push(Event {
                at: n["retired"].as_i64().unwrap_or(0),
                tag: format!("{}已归档", entry_label(n)),
                title: text(&n["note"]).into(),
                detail: String::new(),
                source: Source::Note,
            });
        }
    }
    for s in primary(d, p) {
        let title = lines(s).next_back().unwrap_or("未提取到可展示的用户请求");
        let source = client_name(&d["hub"], text(&s["agent"]));
        digest::work_events(&mut list, d, s);
        for record in items(&reading(s)["story"]) {
            let line = text(&record["line"]);
            let at = record["at"].as_i64().unwrap_or_default();
            if at <= 0
                || (line == title && at == stamp(&s["updated_at"]))
                || items(&s["view_work"])
                    .iter()
                    .any(|w| w["at"] == at && w["request"] == line)
            {
                continue;
            }
            let tag = if outline::goal(line) {
                "用户原话 · 项目目标"
            } else if outline::stop(line) {
                "用户提出限制"
            } else if outline::decision(line) {
                "用户原话 · 待核对的决定"
            } else if outline::next(line) {
                "用户原话 · 后续要求"
            } else {
                continue;
            };
            list.push(Event {
                at,
                tag: joined(&[source, tag]),
                title: line.into(),
                detail: String::new(),
                source: Source::Session(s),
            });
        }
        let state = if reading(s)["hold"] == true {
            "需核对限制"
        } else if !items(&s["view_user_previous"]).is_empty() {
            "你确认的接续"
        } else if !items(&s["view_previous"]).is_empty() {
            "核实到接续"
        } else {
            outline::topic(title).label()
        };
        let e = &s["project_evidence"];
        let detail = if e["writes"].as_u64().unwrap_or(0) > 0 {
            format!("核实到 {} 次写入或编辑", e["writes"])
        } else if e["reads"].as_u64().unwrap_or(0) > 0 {
            format!("核实到 {} 次读取", e["reads"])
        } else {
            String::new()
        };
        // A session update may postdate its last user message by hours.
        // Keep the file evidence, but don't timestamp that request twice.
        let repeated = items(&s["view_work"]).iter().any(|w| w["request"] == title);
        if !repeated
            || !detail.is_empty()
            || !items(&s["view_previous"]).is_empty()
            || !items(&s["view_user_previous"]).is_empty()
        {
            list.push(Event {
                at: stamp(&s["updated_at"]),
                tag: joined(&[source, "会话更新", state]),
                title: if repeated {
                    "会话记录更新".to_owned()
                } else {
                    title.to_string()
                },
                detail,
                source: Source::Session(s),
            });
        }
    }
    for t in ts {
        let mut last = 0;
        if t.raw["id"].is_string() {
            for e in items(&d["hub"]["task_events"])
                .iter()
                .filter(|e| e["subject"] == t.id.as_ref())
            {
                let tag = match text(&e["kind"]) {
                    "task.create" => "建立任务",
                    "mcp.claim_task" => "执行端认领",
                    "mcp.release_task" | "task.release" => "释放任务",
                    "mcp.report_progress" => "执行端回报",
                    "task.move" => "调整状态",
                    "task.update" => "调整任务",
                    "task.dependency.add" | "task.dependency.remove" | "task.dependency.update" => {
                        "前置关系变化"
                    }
                    _ => continue,
                };
                let at = stamp(&e["at"]);
                last = last.max(at);
                let detail = text(&e["detail"]);
                let detail =
                    if crate::extract::public_message(detail) && detail.chars().count() <= 240 {
                        detail.to_string()
                    } else {
                        String::new()
                    };
                list.push(Event {
                    at,
                    tag: tag.to_owned(),
                    title: t.title().into(),
                    detail,
                    source: Source::Task(t.id.to_string()),
                });
            }
        }
        if last == 0 || last < stamp(&t.raw["updated_at"]) || t.raw["task_decision"] == true {
            let tag = if t.raw["task_decision"] == true {
                "原会话决定"
            } else if t.raw["reviewed_item"] == true {
                "历史复盘"
            } else {
                "任务记录"
            };
            list.push(Event {
                at: stamp(&t.raw["updated_at"]),
                tag: joined(&[tag, label(t.state())]),
                title: t.title().into(),
                detail: if t.state() == "done" {
                    reason(d, t)
                } else {
                    t.note().into()
                },
                source: Source::Task(t.id.to_string()),
            });
        }
    }
    list.sort_by_key(|v| std::cmp::Reverse(v.at));
    list
}

impl Screen {
    pub(super) fn next_step(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        p: &Value,
        ts: &[Member<'_>],
        send: &mut Option<Action>,
    ) {
        let hint = recommend(d, p, ts);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("建议下一步")
                    .color(colors(ui).accent)
                    .strong(),
            );
            ui.label(&hint.body);
            if let Some(id) = &hint.task {
                if link_button(ui, "核对任务") {
                    self.open_task(id, send);
                }
            } else if let Some(s) = hint.session {
                jump(self, ui, s, "回看原话", send);
            }
        });
    }
    pub(super) fn project_story(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        p: &Value,
        ts: &[Member<'_>],
        send: &mut Option<Action>,
    ) -> bool {
        ui.horizontal_wrapped(|ui| {
            for (i, name) in ["会话与任务", "推进路线图", "演进历程", "决定与记忆"]
                .iter()
                .enumerate()
            {
                if ui
                    .selectable_label(self.route.project_tab == i, *name)
                    .clicked()
                {
                    self.route.project_tab = i;
                    self.route.limit = 0;
                }
            }
        });
        match self.route.project_tab {
            1 => self.roadmap(ui, d, p, ts, send),
            2 => self.chronicle(ui, d, p, ts, send),
            3 => self.notebook(ui, d, p, ts, send),
            _ => return false,
        }
        true
    }

    fn roadmap(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        p: &Value,
        ts: &[Member<'_>],
        send: &mut Option<Action>,
    ) {
        section(ui, Glyph::Map, "推进路线图", None, |ui| {
            if link_button(ui, "记下一步") {
                self.edit(entry_form(d, p, &Value::Null, "plan", "", ""));
            }
        });
        let plans = notes(d, p)
            .iter()
            .filter(|n| active(n) && n["kind"] == "plan")
            .collect::<Vec<_>>();
        if !plans.is_empty() {
            card(ui, |ui| {
                ui.label(strong(ui, "你安排的下一步", 15.));
                for n in plans.iter().rev() {
                    ui.label(text(&n["note"]));
                    meta(ui, &[text(&n["reason"])]);
                }
                if link_button(ui, "调整或归档计划") {
                    self.route.project_tab = 3;
                }
            });
        }
        let mut groups: [Vec<_>; 5] = Default::default();
        for t in ts {
            groups[phase(d, t)].push(t);
        }
        let c = colors(ui);
        let limit = self.route.limit.max(10);
        for (i, name) in ["先核对", "进行中", "接下来", "已有完成记录", "搁置与放弃"]
            .iter()
            .enumerate()
        {
            let g = &groups[i];
            if g.is_empty() {
                continue;
            }
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(strong(ui, name, 16.));
                    ui.weak(g.len().to_string());
                });
                for t in g.iter().take(limit) {
                    ui.push_id(t.id.as_ref(), |ui| {
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.colored_label(tint(ui, t.state()).0, label(t.state()));
                            if link_button(ui, t.title()) {
                                self.open_task(&t.id, send);
                            }
                        });
                        ui.colored_label(c.body, reason(d, t));
                        let note = t.note();
                        let show = if [text(&t.raw["next_action"]), text(&t.raw["blocked_reason"])]
                            .contains(&note)
                        {
                            ""
                        } else {
                            note
                        };
                        let due = stamp(&t.raw["due"]);
                        if due > 0 && i <= 2 {
                            ui.weak(format!("截止 · {}", date(due)));
                        }
                        meta(
                            ui,
                            &[
                                client_name(&d["hub"], t.agent),
                                &time(stamp(&t.raw["updated_at"])),
                                show,
                            ],
                        );
                    });
                }
            });
        }
        if groups.iter().any(|g| g.len() > limit) && ui.button("展开更多任务").clicked() {
            self.route.limit = limit + 20;
        }
        if ts.is_empty() {
            meta(
                ui,
                &["暂时没有可核对的任务。可从现有请求记录计划，不会派发给执行端。"],
            );
        }
        self.decision_candidates(ui, d, p, true, send);
    }
    fn chronicle(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        p: &Value,
        ts: &[Member<'_>],
        send: &mut Option<Action>,
    ) {
        let mut list = events(d, p, ts);
        section(ui, Glyph::History, "演进历程", Some(list.len()), |ui| {
            ui.checkbox(&mut self.route.project_oldest, "从最早开始");
        });
        if self.route.project_oldest {
            list.reverse();
        }
        meta(ui,&["用户原话按可核实的请求时间展示，整条会话按最后更新时间排列。执行端回报和你确认的记录分别显示。"]);
        let mut day = String::new();
        let limit = self.route.limit.max(24);
        for (i, event) in list.iter().take(limit).enumerate() {
            let when = date(event.at);
            let stamp = when.split_whitespace().next().unwrap_or("");
            if day != stamp {
                day = stamp.to_owned();
                ui.add_space(6.);
                ui.label(strong(ui, &day, 15.));
            }
            ui.push_id(i, |ui| {
                card(ui, |ui| {
                    meta(
                        ui,
                        &[when.split_whitespace().nth(1).unwrap_or(""), &event.tag],
                    );
                    ui.label(&event.title);
                    if !event.detail.is_empty() {
                        ui.weak(&event.detail);
                    }
                    match &event.source {
                        Source::Session(s) => {
                            jump(self, ui, s, "查看会话", send);
                            self.connection_row(ui, d, s, send);
                        }
                        Source::Task(id) => {
                            if link_button(ui, "查看任务与回报") {
                                self.open_task(id, send);
                            }
                        }
                        Source::Note => {
                            if link_button(ui, "查看项目记忆") {
                                self.route.project_tab = 3;
                            }
                        }
                    }
                })
            });
        }
        if list.is_empty() {
            empty(ui, Glyph::History, "暂无可核对的项目记录");
        }
        if list.len() > limit && ui.button("继续查看历程").clicked() {
            self.route.limit = limit + 30;
        }
    }
    fn connection_row(&mut self, ui: &mut Ui, d: &Value, s: &Value, send: &mut Option<Action>) {
        let peers = items(&d["sessions"]);
        let user = items(&s["view_user_previous"])
            .first()
            .and_then(Value::as_u64);
        let earlier = user.or_else(|| items(&s["view_previous"]).first()?.as_u64());
        if let Some(row) = earlier.and_then(|i| peers.get(i as usize)) {
            ui.horizontal_wrapped(|ui| {
                ui.weak(if user.is_some() {
                    "你确认接续自"
                } else {
                    "核实到接续自"
                });
                jump(self, ui, row, text(&row["title"]), send);
            });
        }
        self.review_link(ui, s, send);
        self.connect_project_session(ui, d, s, send);
        for v in items(&s["view_references"]) {
            if let Some(row) = v.as_u64().and_then(|i| peers.get(i as usize)) {
                ui.horizontal_wrapped(|ui| {
                    ui.weak("正文提及");
                    jump(self, ui, row, text(&row["title"]), send);
                });
            }
        }
    }
    fn decision_candidates(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        p: &Value,
        plan: bool,
        send: &mut Option<Action>,
    ) {
        let field = if plan { "next" } else { "decision" };
        let mut seen = BTreeSet::new();
        let mut candidates = vec![];
        for s in primary(d, p) {
            if plan && reading(s)["hold"] == true {
                continue;
            }
            let model = text(&s["view_suggestion"][field]);
            for l in lines(s).rev().chain((!model.is_empty()).then_some(model)) {
                let direct = if plan {
                    outline::next(l)
                } else {
                    outline::decision(l)
                };
                if (!direct && model != l)
                    || !seen.insert(l)
                    || notes(d, p).iter().any(|v| v["note"] == l)
                {
                    continue;
                }
                let hash =
                    crate::project_review::digest(&[text(&p["key"]), &book::key(s), field, l]);
                if !d["local"]["tracking"]["book"]["dismissed"][&hash].is_null() {
                    continue;
                }
                candidates.push((s, l, direct, hash));
            }
        }
        if candidates.is_empty() {
            return;
        }
        section(
            ui,
            Glyph::Idea,
            if plan {
                "可核对的下一步"
            } else {
                "可能的决定"
            },
            Some(candidates.len()),
            |_| {},
        );
        let limit = self.route.limit.max(6);
        for (s, l, direct, hash) in candidates.iter().take(limit) {
            ui.push_id(hash,|ui|card(ui,|ui|{
                ui.label(*l);
                meta(ui,&[if *direct {"用户请求 · 待核对"}else{"模型选出的用户原话 · 待核对"},client_name(&d["hub"],text(&s["agent"])),&time(stamp(&s["updated_at"]))]);
                ui.horizontal_wrapped(|ui|{
                    jump(self,ui,s,"看原会话",send);
                    if link_button(ui,"编辑后记下"){self.edit(entry_form(d,p,&Value::Null,if plan{"plan"}else{"decision"},l,&book::key(s)));}
                    if link_button(ui,"忽略这条"){*send=Some(("project-book",json!({"action":"dismiss","evidence":hash,"revision":d["local"]["tracking"]["revision"]})));}
                });
            }));
        }
        if candidates.len() > limit && ui.button("查看更多请求").clicked() {
            self.route.limit = limit + 12;
        }
    }
    fn notebook(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        p: &Value,
        ts: &[Member<'_>],
        send: &mut Option<Action>,
    ) {
        let all = notes(d, p);
        section(
            ui,
            Glyph::Book,
            "我的项目记录",
            Some(all.iter().filter(|n| active(n)).count()),
            |ui| {
                if link_button(ui, "新增记录") {
                    self.edit(entry_form(d, p, &Value::Null, "memo", "", ""));
                }
            },
        );
        meta(
            ui,
            &["项目记录保存在这台电脑上，不随模型更换而丢失。写下取舍时可以一并记录原因。"],
        );
        if all.iter().any(|n| !active(n)) {
            ui.checkbox(&mut self.route.project_archived, "显示已归档和已替换的记录");
        }
        let archived = self.route.project_archived;
        for n in all.iter().filter(|n| active(n) || archived) {
            ui.push_id(text(&n["id"]),|ui|card(ui,|ui|{
                meta(ui,&[entry_label(n),if active(n){"你已记录"}else{"已归档"},&date(n["created"].as_i64().unwrap_or(0))]);
                ui.label(text(&n["note"]));
                if !text(&n["reason"]).is_empty(){ui.weak(format!("理由与范围 · {}",text(&n["reason"])));}
                if let Some(old)=all.iter().find(|o| o["id"]==n["replaces"]){ui.weak(format!("之前 · {}",text(&old["note"])));}
                ui.horizontal_wrapped(|ui|{
                    if let Some(s)=primary(d,p).find(|s|book::key(s)==n["source"]){jump(self,ui,s,"来源会话",send);}
                    if active(n)&&link_button(ui,"更新"){self.edit(entry_form(d,p,n,text(&n["kind"]),text(&n["note"]),text(&n["source"])));}
                    for (op,caption,confirm) in [("retire","归档","归档这条项目记录？可以在历史中查看。"),("forget","删除","删除这条本机项目记录？原会话和任务会保留。")]{
                        if (op!="retire"||active(n)) && link_button(ui,caption){
                            self.confirm=Some((confirm.into(),("project-book",json!({"action":op,"entry":n["id"],"project":p["key"],"revision":d["local"]["tracking"]["revision"]}))));
                        }
                    }
                });
            }));
        }
        for t in ts.iter().filter(|t| t.raw["task_decision"] == true) {
            ui.push_id(t.id.as_ref(), |ui| {
                card(ui, |ui| {
                    meta(ui, &["原会话中的明确决定", text(&t.raw["review_note"])]);
                    if link_button(ui, t.title()) {
                        self.open_task(&t.id, send);
                    }
                })
            });
        }
        self.decision_candidates(ui, d, p, false, send);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn data() -> Value {
        json!({"sessions":[
            {"id":"a","agent":"codex","title":"标题不能当依据","view_project":"p","updated_at":"2026-10-04T10:00:00Z","view_outline":{"lines":["下一步先核对交付范围"]}},
            {"id":"b","agent":"dsh","view_project":"q","updated_at":"2026-10-06T10:00:00Z","view_outline":{"lines":["其他项目的句子"],"hold":true}}],
            "project_views":[{"id":"p","key":"p","sessions":[0,1]}],
            "local":{"tracking":{"book":{"books":{"p":[{"kind":"decision","note":"已确认的取舍","reason":"适用条件","created":5,"retired":10}],
            "q":[{"kind":"plan","note":"其他项目的计划","created":12}]}}}},
            "hub":{"tasks":[{"id":"t","title":"确认包装","status":"doing","driver_agent":"codex","session_ref":"a","updated_at":"2026-10-04T07:00:00Z"},
                {"id":"x","title":"确认尺寸","status":"review","updated_at":"2026-10-02T07:00:00Z"}],
                "task_events":[{"subject":"t","kind":"mcp.report_progress","at":"2026-10-04T06:00:00Z","detail":"已交付试用版本供核对"}]}
        })
    }
    #[test]
    fn request_only_and_missing_delivery_are_kept_separate() {
        let mut d = data();
        d["sessions"][0]["view_reading"] =
            json!({"story":[{"line":"把月报改成按周汇总。","at":310}]});
        d["sessions"][0]["view_work"] = json!([{"request":"把月报改成按周汇总。","at":310}]);
        let p = &d["project_views"][0];
        assert_eq!(events(&d, p, &[]).iter().filter(|e| e.at == 310).count(), 1);
        assert_eq!(
            events(&d, p, &[])
                .iter()
                .filter(|e| e.title.contains("按周汇总"))
                .count(),
            1
        );
        d["sessions"][0]["view_reading"] = json!({"story":[]});
        let answer = Screen::project_answer(&d, &d["project_views"][0]).unwrap();
        assert!(answer.contains("最近请求") && answer.contains("按周汇总"));
        assert!(!answer.contains("已完成"));
        d["sessions"][0]["view_work"][0]["pending"] = json!("尚未发给财务。");
        d["sessions"][0]["view_work"][0]["reported"] = json!(450);
        let answer = Screen::project_answer(&d, &d["project_views"][0]).unwrap();
        assert!(answer.contains("当时未完成") && answer.contains("先核对这一步"));
    }
    #[test]
    fn a_named_stop_in_one_session_does_not_suspend_unrelated_work() {
        let mut d = data();
        d["sessions"][0]["view_reading"] =
            json!({"hold":true,"story":[{"line":"暂停预算导出。","at":10}]});
        d["hub"]["tasks"] = json!([
            {"id":"a","driver_agent":"codex","session_ref":"a","title":"预算导出","status":"doing"},
            {"id":"b","driver_agent":"codex","session_ref":"a","title":"制作展览海报","status":"todo"}
        ]);
        let ts: Vec<_> = tasks::task_rows(&d).collect();
        assert!(held(&d, &ts[0]) && !held(&d, &ts[1]));
        assert_eq!(
            recommend(&d, &d["project_views"][0], &ts).task.as_deref(),
            Some("b")
        );
        assert!(recommend(&d, &d["project_views"][0], &ts[..1])
            .body
            .contains("暂停"));
        d["sessions"][0]["view_reading"] =
            json!({"hold":false,"story":[{"line":"暂停预算导出。"},{"line":"继续执行展览海报。"}]});
        assert!(holds(&d["sessions"][0], Some("预算导出")));
        d["sessions"][0]["view_reading"]["story"][1]["line"] = json!("恢复执行预算导出。");
        assert!(!holds(&d["sessions"][0], Some("预算导出")));
        assert!(!outline::stop("不要暂停预算导出。"));
        assert!(outline::stop("解除暂停，但不要发布。"));
    }
    #[test]
    fn chronology_and_plan_are_scoped_and_do_not_use_display_titles() {
        let d = data();
        let p = &d["project_views"][0];
        let ts = [Member::read(&d, &d["hub"]["tasks"][0])];
        let log = events(&d, p, &ts);
        assert!(log.windows(2).all(|pair| pair[0].at >= pair[1].at));
        assert!(log
            .iter()
            .all(|e| !e.title.contains("其他项目") && !e.title.contains("标题不能当依据")));
        assert!(log.iter().any(|e| e.tag == "执行端回报"));
        assert!(log
            .iter()
            .any(|e| e.title == "已确认的取舍" && e.detail == "适用条件"));
        assert!(log.iter().any(|e| e.tag == "决定已归档"));
        assert!(recommend(&d, p, &[]).body.contains("下一步先核对交付范围"));
        assert_eq!(recommend(&d, p, &ts).task.as_deref(), Some("t"));
    }
    #[test]
    fn source_holds_dependencies_and_unaccepted_delivery_override_execution() {
        let mut d = data();
        d["hub"]["task_dependencies"] = json!([{"task_id":"t","depends_on_task_id":"x"}]);
        {
            let ts = [
                Member::read(&d, &d["hub"]["tasks"][0]),
                Member::read(&d, &d["hub"]["tasks"][1]),
            ];
            assert_eq!(phase(&d, &ts[0]), 0);
            assert!(reason(&d, &ts[0]).contains("确认尺寸"));
            assert_eq!(
                recommend(&d, &d["project_views"][0], &ts).task.as_deref(),
                Some("x")
            );
        }
        d["sessions"][0]["view_outline"]["hold"] = json!(true);
        let t = Member::read(&d, &d["hub"]["tasks"][0]);
        assert!(recommend(&d, &d["project_views"][0], &[t])
            .body
            .contains("暂停"));
        d["sessions"][0]["view_outline"]["hold"] = json!(false);
        d["local"]["pauses"]["t"] = json!({"note":"稍后"});
        let t = Member::read(&d, &d["hub"]["tasks"][0]);
        assert_eq!(phase(&d, &t), 4);
        assert!(recommend(&d, &d["project_views"][0], &[t])
            .body
            .contains("暂无待推进"));
    }
}
