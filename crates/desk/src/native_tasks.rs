//! One interpretation of task identity, manual flags and pause state for
//! the overview, the full list and all controls.
use super::*;
use egui::{pos2, vec2, Align2, Rect, Stroke, StrokeKind};
use std::borrow::Cow;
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
    flag: &'a str,
    status: &'a str,
    pause: &'a Value,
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
        Self {
            raw: t,
            agent: text(&t[if hub { "driver_agent" } else { "agent" }]),
            sid: text(&t[if hub { "session_ref" } else { "session" }]),
            hub,
            id,
            flag,
            pause,
            status: crate::local::task_status(t, flag),
        }
    }
    pub(in crate::window) fn state(&self) -> &'a str {
        if self.status == "hidden" {
            "hidden"
        } else if !self.pause.is_null() {
            "paused"
        } else if self.raw["blocked"] == true && !matches!(self.status, "done" | "hidden") {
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
        let keys = if self.state() == "blocked" {
            ["blocked_reason", "next_action", "summary"]
        } else {
            ["next_action", "summary", "source"]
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
    fn project<'b>(&'b self, h: &'b Value) -> &'b str {
        if !self.hub {
            return text(&self.raw["source"]);
        }
        items(&h["projects"])
            .iter()
            .find(|p| p["id"] == self.raw["project_id"])
            .map(|p| text(&p["name"]))
            .unwrap_or("")
    }
    fn matches(&self, filters: &TaskFilter, q: &str, h: &Value) -> bool {
        (filters.project.is_empty() || self.raw["project_id"] == filters.project)
            && (filters.task_agent.is_empty() || self.agent == filters.task_agent)
            && match filters.origin.as_str() {
                "hub" => self.hub,
                "local" => !self.hub,
                _ => true,
            }
            && match filters.status.as_str() {
                "" => self.status != "hidden",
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
                    label(self.state()),
                ],
            ) || self.hub && match_query(q, &[self.project(h)]))
    }
    pub(in crate::window) fn rank(&self) -> Option<(u8, std::cmp::Reverse<i64>)> {
        let priority = match self.state() {
            "blocked" => 0,
            "review" => 1,
            "doing" => 2,
            "todo" => 3,
            _ => return None,
        };
        Some((priority, std::cmp::Reverse(stamp(&self.raw["updated_at"]))))
    }
}

fn move_caption<'a>(task: &Task<'_>, next: &'a str) -> &'a str {
    match next {
        "done" if task.hub => "验收完成",
        "hidden" => "隐藏",
        "" => "跟随原端",
        _ => label(next),
    }
}
fn filter_states() -> impl Iterator<Item = &'static str> {
    TASK_STATES
        .iter()
        .map(|(state, _)| *state)
        .chain(["blocked", "paused", "unsure", "hidden"])
}

/// Count exactly the records supplied by the current view. Blocked and paused
/// work are separate categories, never counted again under the previous state.
pub(in crate::window) fn state_totals<'a>(
    tasks: impl Iterator<Item = Task<'a>>,
) -> Vec<(&'a str, usize)> {
    let mut counts = std::collections::BTreeMap::new();
    for t in tasks {
        *counts.entry(t.state()).or_default() += 1;
    }
    let mut totals: Vec<_> = counts.into_iter().collect();
    totals.sort_by_key(|(state, _)| {
        filter_states()
            .position(|s| s == *state)
            .unwrap_or(usize::MAX)
    });
    totals
}

pub(in crate::window) fn project_totals<'a>(
    d: &'a Value,
    project: &Value,
) -> Vec<(&'a str, usize)> {
    state_totals(
        items(&d["hub"]["tasks"])
            .iter()
            .filter(|raw| raw["project_id"] == *project)
            .map(|raw| Task::read(d, raw))
            .filter(|task| task.state() != "hidden"),
    )
}

pub(in crate::window) fn task_rows(d: &Value) -> impl Iterator<Item = Task<'_>> {
    items(&d["hub"]["tasks"])
        .iter()
        .chain(items(&d["extracted"]))
        .map(|t| Task::read(d, t))
}

pub(in crate::window) fn priorities(d: &Value) -> Vec<Task<'_>> {
    let mut tasks: Vec<_> = items(&d["hub"]["tasks"])
        .iter()
        .filter_map(|t| {
            let task = Task::read(d, t);
            Some((task.rank()?, task))
        })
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

    fn handoff(&mut self, task: &Task<'_>) {
        let draft = snippet(task.raw);
        self.edit(Form::new(
            "交接前核对公开范围",
            "handoff-copy",
            json!({"text":draft,"original":draft,"source":task.id.as_ref()}),
            vec![Body("text", "只复制选定正文，不发送或授予权限")],
        ));
    }
    fn pause_task(&mut self, task: &Task<'_>) {
        self.edit(Form::new("暂存并安排接续","pause",json!({"id":task.id.as_ref(),"title":task.title(),"agent":task.agent,"session":task.sid}),vec![Line("resume","接续日 YYYY-MM-DD，可留空"),Body("note","接续说明")]));
    }
    fn change_status(&mut self, task: &Task<'_>, next: &str) {
        if !task.pause.is_null() || next == task.status {
            return;
        }
        let id = task.id.as_ref();
        let op = if task.hub {
            if !TASK_STATES.iter().any(|(state, _)| *state == next) {
                return;
            }
            ("move", json!({"id":id,"status":next}))
        } else {
            (
                "classify",
                json!({"id":id,"expected":task.flag,"state":next}),
            )
        };
        self.confirm = Some((
            format!("{} · {}", move_caption(task, next), task.title()),
            op,
        ));
    }
    fn status_choices(&mut self, ui: &mut Ui, task: &Task<'_>) {
        for next in TASK_STATES
            .iter()
            .map(|v| v.0)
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
        ui.horizontal_wrapped(|ui|{
            if !pause.is_null() {
                ui.colored_label(colors(ui).warn,format!("接续 {}    {}",text(&pause["resume"]),text(&pause["note"])));
                if ui.button("恢复任务").clicked(){
                    *send=Some(("pause",json!({"id":id,"clear":true,"at":pause["at"],"keep":!text(&pause["note"]).is_empty(),"note":pause["note"]})));
                }
                return;
            }
            if status!="done"{self.dispatch(ui,t,agent,h)}
            if ui.button("交接草稿").clicked(){self.handoff(task);}
            ui.menu_button(if hub{"更新进度"}else{"本地标记"},|ui| self.status_choices(ui,task));
            ui.menu_button("更多",|ui|{
                if hub && ui.button("编辑").clicked(){self.edit(edit_task(t,h)); ui.close();}
                if status!="done" && ui.button("暂存").clicked(){
                    self.pause_task(task);
                    ui.close();
                }
                if ui.button("写笔记").clicked(){self.edit(note(&Value::Null,if agent.is_empty(){"本机"}else{agent},sid,id)); ui.close();}
                if hub && ui.button("授权移交").clicked(){
                    self.tools.results.remove("mcp-access");
                    *send=Some(("mcp-access",json!({"id":id,"action":"query"})));
                    ui.close();
                }
                if hub && !agent.is_empty() && ui.button("释放执行端").clicked(){
                    self.confirm=Some((format!("解除 {agent} 的执行权限，保留工作记录"),("release",json!({"id":id}))));
                    ui.close();
                }
            });
        });
        if hub {
            if self.tools.current_task == id {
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
                                        self.confirm=Some((format!("{name} · {} · {}",text(&a["name"]),text(&t["title"])),("mcp-access",json!({"action":op,"id":id,"agent":a["id"],"version":access["version"]}))));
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
