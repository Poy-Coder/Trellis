//! One interpretation of task identity, manual flags and pause state for
//! the overview, the full list and all controls.
use super::*;
use egui::{pos2, vec2, Align2, Rect, Stroke, StrokeKind};
use std::borrow::Cow;
use std::collections::HashMap;
#[path = "native_board.rs"]
mod board;
#[path = "native_overview.rs"]
mod overview;
#[path = "native_sessions.rs"]
pub(in crate::window) mod sessions;

pub(in crate::window) struct Task<'a> {
    pub(in crate::window) raw: &'a Value,
    pub(in crate::window) id: Cow<'a, str>,
    hub: bool,
    pub(in crate::window) agent: &'a str,
    pub(in crate::window) sid: &'a str,
    project: &'a str,
    flag: &'a str,
    status: &'a str,
    pause: &'a Value,
    idle: Option<u64>,
    maintenance: Option<&'a str>,
}
impl<'a> Task<'a> {
    pub(in crate::window) fn read(d: &'a Value, t: &'a Value) -> Self {
        let id = t["id"]
            .as_str()
            .map(Cow::Borrowed)
            .unwrap_or_else(|| Cow::Owned(crate::identity::auto_id(t)));
        let hub = t["id"].is_string();
        let flag = text(&d["local"]["flags"][id.as_ref()]);
        let pause = &d["local"]["pauses"][id.as_ref()];
        let agent = text(&t[if hub { "driver_agent" } else { "agent" }]);
        let sid = text(&t[if hub { "session_ref" } else { "session" }]);
        let mut project = text(&t["view_project"]);
        let hub_id = text(&t["project_id"]);
        // A newly added Hub project may predate the next index refresh. An
        // obsolete Hub reference, however, belongs in the projected fallback.
        if hub
            && !hub_id.is_empty()
            && hub_id != project
            && (project.is_empty()
                || items(&d["hub"]["projects"])
                    .iter()
                    .any(|p| p["id"] == hub_id))
        {
            project = hub_id;
        }
        Self {
            raw: t,
            agent,
            sid,
            project,
            idle: d["idle_days"][id.as_ref()].as_u64(),
            maintenance: crate::local::maintenance_name(&d["local"], agent, sid, &id),
            hub,
            id,
            flag,
            pause,
            status: crate::local::task_status(t, flag),
        }
    }
    pub(in crate::window) fn state(&self) -> &'a str {
        if self.status == "hidden" || stopped(self.status) {
            self.status
        } else if !self.pause.is_null() {
            "shelved"
        } else if self.raw["blocked"] == true && self.status != "done" {
            "blocked"
        } else {
            self.status
        }
    }
    pub(in crate::window) fn title(&self) -> &str {
        self.raw["title"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("未命名任务")
    }
    pub(in crate::window) fn note(&self) -> &str {
        if self.state() == "shelved" && !text(&self.pause["note"]).is_empty() {
            return text(&self.pause["note"]);
        }
        let keys = if self.state() == "blocked"
            || (stopped(self.state()) && self.raw["blocked"] == true)
        {
            ["blocked_reason", "next_action", "summary", "review_note"]
        } else {
            ["review_note", "next_action", "summary", "source"]
        };
        keys.iter()
            .map(|k| text(&self.raw[*k]).trim())
            .find(|s| !s.is_empty() && *s != self.title())
            .unwrap_or_default()
    }
    pub(in crate::window) fn progress(&self) -> Option<u64> {
        self.raw["progress"].as_u64().filter(|v| *v <= 100)
    }
    fn agent_name<'b>(&'b self, h: &'b Value) -> &'b str {
        if self.agent.is_empty() {
            "未分配"
        } else {
            client_name(h, self.agent)
        }
    }
    pub(in crate::window) fn project_id(&self) -> &'a str {
        self.project
    }
    fn project<'b>(&'b self, h: &'b Value) -> &'b str {
        let name = text(&self.raw["view_name"]);
        if !name.is_empty() && self.raw["view_project"] == self.project_id() {
            return name;
        }
        if !self.hub {
            if let Some(name) = self.maintenance.filter(|n| !n.is_empty()) {
                return name;
            }
            if self.raw["reviewed_item"] == true && !text(&self.raw["workspace"]).is_empty() {
                return crate::delegation::workspace_label(text(&self.raw["workspace"]));
            }
            return text(&self.raw["source"]);
        }
        items(&h["projects"])
            .iter()
            .find(|p| p["id"] == self.project_id())
            .map(|p| text(&p["name"]))
            .unwrap_or("")
    }
    fn matches(&self, filters: &TaskFilter, q: &str, h: &Value) -> bool {
        (filters.project.is_empty() || self.project_id() == filters.project)
            && (filters.task_agent.is_empty() || self.agent == filters.task_agent)
            && match filters.origin.as_str() {
                "hub" => self.hub,
                "local" => !self.hub,
                _ => true,
            }
            && match filters.status.as_str() {
                "" => self.status != "hidden",
                "quiet" => self.idle.is_some(),
                filter => self.state() == filter,
            }
            && (match_query(
                q,
                &[
                    self.agent,
                    client_name(h, self.agent),
                    text(&self.raw["title"]),
                    text(&self.raw["summary"]),
                    text(&self.raw["blocked_reason"]),
                    text(&self.raw["source"]),
                    text(&self.raw["next_action"]),
                    text(&self.raw["review_note"]),
                    text(&self.pause["note"]),
                    text(&self.pause["resume"]),
                    self.maintenance.unwrap_or(""),
                    label(self.state()),
                ],
            ) || match_query(q, &[self.project(h)]))
    }
    pub(in crate::window) fn rank(&self) -> Option<(u8, std::cmp::Reverse<i64>)> {
        let priority = match self.state() {
            "blocked" => 0,
            "review" => 1,
            "unsure" if self.raw["reviewed_item"] == true => 2,
            "doing" => 3,
            "todo" => 4,
            _ => return None,
        };
        Some((priority, std::cmp::Reverse(stamp(&self.raw["updated_at"]))))
    }
}

use crate::lifecycle::stopped;

fn move_caption<'a>(task: &Task<'_>, next: &'a str) -> &'a str {
    match next {
        "done" if task.hub => "验收完成",
        "shelved" => "搁置",
        "abandoned" => "放弃",
        "hidden" => "隐藏",
        "" => "跟随原端",
        _ => label(next),
    }
}
fn filter_states() -> impl Iterator<Item = &'static str> {
    TaskStatus::ALL
        .into_iter()
        .map(TaskStatus::as_str)
        .chain(["blocked", "unsure", "hidden"])
}

/// Count exactly the records supplied by the current view. Blocked and paused
/// work are separate categories, never counted again under the previous state.
pub(in crate::window) fn state_totals<'a>(
    tasks: impl Iterator<Item = Task<'a>>,
) -> Vec<(&'a str, usize)> {
    let mut counts = BTreeMap::new();
    for t in tasks {
        *counts.entry(t.state()).or_default() += 1;
    }
    ordered_totals(counts)
}

fn ordered_totals(counts: BTreeMap<&str, usize>) -> Vec<(&str, usize)> {
    let mut totals: Vec<_> = counts.into_iter().collect();
    totals.sort_by_key(|(state, _)| {
        filter_states()
            .position(|s| s == *state)
            .unwrap_or(usize::MAX)
    });
    totals
}

pub(in crate::window) fn project_totals(d: &Value) -> HashMap<&str, Vec<(&str, usize)>> {
    let mut projects = HashMap::new();
    for task in task_rows(d) {
        let id = task.project_id();
        let state = task.state();
        if !id.is_empty() && state != "hidden" {
            let counts = projects.entry(id).or_insert_with(BTreeMap::new);
            *counts.entry(state).or_default() += 1;
        }
    }
    projects
        .into_iter()
        .map(|(id, counts)| (id, ordered_totals(counts)))
        .collect()
}

pub(in crate::window) fn task_rows(d: &Value) -> impl Iterator<Item = Task<'_>> {
    items(&d["hub"]["tasks"])
        .iter()
        .chain(items(&d["extracted"]))
        .map(|t| Task::read(d, t))
}

/// A shortcut for review, never an automatic transition. Prefer the newer
/// activity across the task and its linked conversations. Protected tasks and
/// uncertain session-only suggestions are not candidates.
pub(in crate::window) fn idle_days(d: &Value, report: &Report, now: i64) -> Value {
    const DAY: i64 = 86_400_000;
    let mut sessions = HashMap::new();
    let mut linked = HashMap::new();
    let hub = items(&d["hub"]["tasks"]);
    for row in &report.sessions {
        let s = &d["sessions"][row.index];
        let latest = if row.pinned
            || row.routine
            || follow::needs_reply(s)
            || follow::is_active(s)
            || s["state"] == "failed"
        {
            now
        } else {
            row.updated
        };
        sessions.insert((text(&s["agent"]), text(&s["id"])), latest);
        for &k in &row.linked {
            if let Some(t) = hub.get(k) {
                let at = linked.entry(text(&t["id"])).or_insert(0i64);
                *at = (*at).max(latest);
            }
        }
    }
    let mut days = serde_json::Map::new();
    for t in task_rows(d) {
        if !matches!(t.state(), "todo" | "doing" | "unsure")
            || (t.state() == "unsure" && t.raw["reviewed_item"] != true)
            || !t.flag.is_empty()
            || t.maintenance.is_some()
            || !text(&t.raw["due"]).is_empty()
            || t.raw["task_decision"] == true
            || t.raw["missing"] == true
            || t.raw["conflict"] == true
            || t.raw["hold"] == true
            || !t.raw["continuation"].is_null()
            || crate::recognition::tracking_state_override(d, &t.id)
            || crate::local::upkeep_reference(&d["local"], t.agent, t.sid, &t.id)
        {
            continue;
        }
        let at = stamp(&t.raw["updated_at"])
            .max(*sessions.get(&(t.agent, t.sid)).unwrap_or(&0))
            .max(*linked.get(t.id.as_ref()).unwrap_or(&0));
        if at > 0 && now.saturating_sub(at) >= 30 * DAY {
            days.insert(t.id.into_owned(), json!((now - at) / DAY));
        }
    }
    Value::Object(days)
}

pub(in crate::window) fn priorities(d: &Value) -> Vec<Task<'_>> {
    let mut tasks: Vec<_> = task_rows(d)
        .filter(|task| {
            task.hub
                || task.raw["reviewed_item"] == true
                || matches!(task.state(), "review" | "blocked")
        })
        .filter_map(|task| Some((task.rank()?, task)))
        .collect();
    tasks.sort_by_key(|(rank, _)| *rank);
    tasks.into_iter().map(|(_, t)| t).collect()
}

impl Route {
    /// Search, board counters and scoped assistant reads share this predicate.
    pub(in crate::window) fn tasks<'a, 'b>(
        &'b self,
        d: &'a Value,
        q: &'b str,
    ) -> impl Iterator<Item = Task<'a>> + 'b
    where
        'a: 'b,
    {
        let global = TaskFilter::default();
        task_rows(d).filter(move |t| {
            if !self.task_focus.is_empty() {
                return t.id == self.task_focus;
            }
            t.matches(
                if self.page == 0 { &global } else { &self.board },
                q,
                &d["hub"],
            )
        })
    }
    fn show_status(&mut self) {
        self.list_mode = !self.board.status.is_empty();
    }
}

impl Screen {
    pub(in crate::window) fn project_tasks(&mut self, project: &str, send: &mut Option<Action>) {
        self.filter_tasks("", false, send);
        self.route.board.project = project.to_owned();
    }
    pub(in crate::window) fn filter_tasks(
        &mut self,
        state: &str,
        keep_scope: bool,
        send: &mut Option<Action>,
    ) {
        if !keep_scope {
            self.visit(1, send);
            self.route.board = TaskFilter::default();
        } else {
            self.clear_details();
            self.route.limit = 0;
        }
        self.route.board.status = state.to_owned();
        self.route.show_status();
    }

    fn handoff(&mut self, task: &Task<'_>, send: &mut Option<Action>) {
        let d = &self.snapshot.data;
        let draft = handoff::draft(d, task.raw);
        if let Some(action) = self.read_task_context(&task.id) {
            *send = Some(action);
        }
        self.edit(Form::new(
            "交接前核对公开范围",
            "handoff-copy",
            json!({"text":draft,"original":draft,"source":task.id.as_ref()}),
            vec![Body("text", "只复制选定正文，不发送或授予权限")],
        ));
    }
    fn pause_task(&mut self, task: &Task<'_>) {
        let mut p = json!({"id":task.id.as_ref(),"title":task.title(),"agent":task.agent,"session":task.sid});
        if task.hub {
            p["hub_before"] = json!(task.status);
        } else {
            p["card"] = crate::local::card(task.raw);
            p["expected"] = json!(task.flag);
        }
        self.edit(Form::new(
            "搁置并安排接续",
            "pause",
            p,
            vec![
                Line("resume", "接续日 YYYY-MM-DD，可留空"),
                Body("note", "接续说明"),
            ],
        ));
    }
    fn change_status(&mut self, task: &Task<'_>, next: &str) {
        if !task.pause.is_null() || next == task.status || (next.is_empty() && task.flag.is_empty())
        {
            return;
        }
        let id = task.id.as_ref();
        let op = if task.hub {
            if TaskStatus::canonical(next).is_none() {
                return;
            }
            (
                "move",
                json!({"id":id,"status":next,"expected":task.status}),
            )
        } else {
            let mut p = json!({"id":id,"expected":task.flag,"state":next});
            if stopped(next) {
                p["card"] = crate::local::card(task.raw);
            }
            ("classify", p)
        };
        let mut caption = format!("{} · {}", move_caption(task, next), task.title());
        if stopped(next) {
            caption.push_str(if next == "abandoned" {
                "\n移出待办，保留记录和进度。需要时可以恢复。"
            } else {
                "\n先停在当前进度，稍后可从「已搁置」继续。"
            });
            if task.hub {
                caption
                    .push_str("\n暂停接收进度回报，撤销临时授权。原端已启动的操作需在原端停止。");
            } else {
                caption.push_str("\n只更新本机标记，不会中止原端工作。");
            }
        } else if task.hub
            && stopped(task.status)
            && !task.agent.is_empty()
            && matches!(next, "doing" | "review")
        {
            caption.push_str("\n恢复原执行端对此任务的访问。");
        }
        self.confirm = Some((caption, op));
    }
    fn finish_pause(task: &Task<'_>) -> Value {
        let pause = task.pause;
        json!({"id":task.id.as_ref(),"clear":true,"at":pause["at"],"keep":!text(&pause["note"]).is_empty(),"note":pause["note"]})
    }
    fn resume_task(&mut self, task: &Task<'_>, send: &mut Option<Action>) {
        if task.pause.is_null() {
            self.change_status(task, "doing");
        } else {
            let pause = task.pause;
            let op = ("pause", Self::finish_pause(task));
            if pause["hub_before"].is_string() && !task.agent.is_empty() {
                self.confirm = Some((
                    format!("恢复「{}」及原执行端对此任务的访问。", task.title()),
                    op,
                ));
            } else {
                *send = Some(op);
            }
        }
    }
    fn status_choices(&mut self, ui: &mut Ui, task: &Task<'_>) {
        for next in TaskStatus::ALL
            .into_iter()
            .map(TaskStatus::as_str)
            .chain((!task.hub).then_some("hidden"))
            .chain((!task.hub && !task.flag.is_empty()).then_some(""))
        {
            if next != task.status && ui.button(move_caption(task, next)).clicked() {
                self.change_status(task, next);
                ui.close();
            }
        }
    }
    fn task_actions(&mut self, ui: &mut Ui, d: &Value, task: &Task<'_>, send: &mut Option<Action>) {
        let h = &d["hub"];
        let Task {
            raw: t,
            hub,
            agent,
            sid,
            pause,
            status,
            ..
        } = *task;
        let id = task.id.as_ref();
        ui.horizontal_wrapped(|ui| {
            if !pause.is_null() {
                ui.colored_label(
                    colors(ui).warn,
                    format!(
                        "接续 {}    {}",
                        text(&pause["resume"]),
                        text(&pause["note"])
                    ),
                );
                if ui.button("恢复任务").clicked() {
                    self.resume_task(task, send);
                }
                if (!hub
                    || status == "shelved"
                    || TaskStatus::canonical(status).is_some_and(TaskStatus::is_open))
                    && ui.button("转为放弃").clicked()
                {
                    let mut p = Self::finish_pause(task);
                    p["abandon"] = json!(true);
                    p["expected"] = json!(if hub { task.status } else { task.flag });
                    if !hub && !pause["card"].is_object() {
                        p["card"] = crate::local::card(task.raw);
                    }
                    let mut caption = format!(
                        "放弃「{}」，保留进度。接续说明将转为本机笔记。",
                        task.title()
                    );
                    if hub && pause["hub_before"].is_null() {
                        caption.push_str(
                            "\n撤销临时授权，停止接收进度回报。原端已启动的操作需在原端停止。",
                        );
                    }
                    self.confirm = Some((caption, ("pause", p)));
                }
                return;
            }
            if !matches!(status, "done" | "hidden") && !stopped(status) {
                self.dispatch(ui, t, agent, h)
            }
            if stopped(status) && ui.button("恢复到进行中").clicked() {
                self.resume_task(task, send);
            }
            if ui.button("交接草稿").clicked() {
                self.handoff(task, send);
            }
            ui.menu_button(if hub { "更新进度" } else { "本地标记" }, |ui| {
                self.status_choices(ui, task)
            });
            ui.menu_button("更多", |ui| {
                if hub && ui.button("编辑").clicked() {
                    self.edit(edit_task(t, h));
                    ui.close();
                }
                if !stopped(status)
                    && !matches!(status, "done" | "hidden")
                    && ui.button("搁置并记下接续点").clicked()
                {
                    self.pause_task(task);
                    ui.close();
                }
                if ui.button("写笔记").clicked() {
                    self.edit(note(
                        &Value::Null,
                        if agent.is_empty() { "本机" } else { agent },
                        sid,
                        id,
                    ));
                    ui.close();
                }
                if hub && !stopped(status) && status != "done" && ui.button("授权移交").clicked()
                {
                    self.tools.results.remove("mcp-access");
                    *send = Some(("mcp-access", json!({"id":id,"action":"query"})));
                    ui.close();
                }
                if hub && !agent.is_empty() && ui.button("释放执行端").clicked() {
                    self.confirm = Some((
                        format!("解除 {agent} 的执行权限，保留工作记录"),
                        ("release", json!({"id":id})),
                    ));
                    ui.close();
                }
            });
        });
        if hub {
            if !stopped(task.state()) && self.tools.current_task == id {
                if let Some(access) = self.tools.results.get("mcp-access") {
                    ui.colored_label(
                        colors(ui).success,
                        format!(
                            "当前授权   {}   {}",
                            text(&access["agent"]),
                            if access["claim"] == true {
                                "可认领"
                            } else {
                                "只读或尚未授权"
                            }
                        ),
                    );
                    ui.horizontal_wrapped(|ui|{
                        for a in items(&h["agents"]).iter().filter(|a|trellis_local::supports_mcp(text(&a["id"]))){
                            ui.menu_button(text(&a["name"]),|ui|{
                                for (op,name) in [("read","只读"),("claim","允许认领")]{
                                    if ui.button(name).clicked(){
                                        let mut grant=json!({"action":op,"id":id,"agent":a["id"],"version":access["version"]});
                                        let brief=handoff::supplement(d,t);
                                        if access["supports_brief"]==true && brief.valid() {
                                            grant["brief"]=json!(brief);
                                            grant["include_brief"]=json!(true);
                                        }
                                        self.confirm=Some((format!("{name} · {} · {}",text(&a["name"]),text(&t["title"])),("mcp-access",grant)));
                                        ui.close();
                                    }
                                }
                            });
                        }
                        if access["agent"].is_string()&&ui.button("撤销授权").clicked(){self.confirm=Some(("撤销该任务的待接手授权".into(),("mcp-access",json!({"id":id,"agent":access["agent"],"action":"revoke","version":access["version"]}))))}
                    });
                }
            }
            ui.collapsing("关联与回报", |ui| {
                let mut has_details = false;
                for dep in items(&h["task_dependencies"])
                    .iter()
                    .filter(|x| x["task_id"] == id)
                {
                    if let Some(other) = items(&h["tasks"])
                        .iter()
                        .find(|x| x["id"] == dep["depends_on_task_id"])
                    {
                        has_details = true;
                        ui.label(format!(
                            "前置  {}  ·  {}",
                            text(&other["title"]),
                            label(text(&other["status"]))
                        ));
                    }
                }
                for l in items(&d["local"]["links"])
                    .iter()
                    .filter(|l| l["task"] == id)
                {
                    has_details = true;
                    ui.horizontal(|ui| {
                        ui.label(format!("{}   {}", text(&l["agent"]), text(&l["session"])));
                        if ui.button("解除关联").clicked() {
                            self.confirm =
                                Some(("解除会话关联，不删除原始内容".into(), ("unlink", l.clone())))
                        }
                    });
                }
                for e in items(&h["task_events"])
                    .iter()
                    .filter(|e| e["subject"] == id)
                {
                    has_details = true;
                    describe(ui, e);
                }
                if !has_details {
                    ui.weak("暂无关联或回报");
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_counts_and_board_use_the_same_visible_task_membership() {
        let d = json!({
            "hub":{"projects":[{"id":"p","name":"发票"}],"tasks":[
                {"id":"one","project_id":"p","view_project":"hint:unknown","status":"doing"},
                {"id":"lost","project_id":"deleted","view_project":"hint:unknown","status":"doing"},
                {"id":"hidden","project_id":"p","status":"hidden"}
            ]},
            "local":{"pauses":{"one":{"resume":"2026-12-28"}}},
            "extracted":[
                {"key":"a","view_project":"p","view_name":"发票","status":"todo"},
                {"key":"b","view_project":"hint:other","view_name":"发票 · 分部","blocked":true},
                {"key":"c","view_project":"hint:other","view_name":"发票 · 分部"}
            ]
        });
        let totals = project_totals(&d);
        assert_eq!(totals["p"], [("todo", 1), ("shelved", 1)]);
        assert_eq!(totals["hint:unknown"], [("doing", 1)]);
        assert_eq!(totals["hint:other"], [("blocked", 1), ("unsure", 1)]);
        let mut route = Route {
            page: 1,
            ..Default::default()
        };
        for (project, counts) in totals {
            route.board.project = project.into();
            assert_eq!(state_totals(route.tasks(&d, "")), counts);
        }
        route.board.project = "hint:other".into();
        assert_eq!(route.tasks(&d, "分部").count(), 2);
        route.board.origin = "hub".into();
        assert_eq!(route.tasks(&d, "").count(), 0);
    }

    #[test]
    fn overview_honors_flags_and_pauses_and_never_treats_a_title_as_a_status() {
        let d = json!({
            "hub":{"tasks":[
                {"id":"p","status":"review"},
                {"id":"todo","status":"todo","title":"已验收"},
                {"id":"hide","status":"review"},
                {"id":"old","status":"doing","updated_at":"2026-10-01T10:00:00Z"},
                {"id":"new","status":"doing","updated_at":"2026-11-01T10:00:00Z"},
                {"id":"r","status":"review","next_action":"核对汇率"},
                {"id":"done","status":"done"}]},
            "local":{"flags":{"hide":"hidden"},"pauses":{"p":{"at":2}}}
        });
        let tasks = priorities(&d);
        assert_eq!(
            tasks.iter().map(|t| t.id.as_ref()).collect::<Vec<_>>(),
            ["r", "new", "old", "todo"]
        );
        assert!(tasks[0].matches(&TaskFilter::default(), "汇率", &d["hub"]));
        let t = Task::read(&d, &d["hub"]["tasks"][2]);
        assert!(!t.matches(&TaskFilter::default(), "", &d["hub"]));
        assert!(t.matches(
            &TaskFilter {
                status: "hidden".into(),
                ..Default::default()
            },
            "",
            &d["hub"]
        ));
        assert!(priorities(&Value::Null).is_empty());
    }
}
