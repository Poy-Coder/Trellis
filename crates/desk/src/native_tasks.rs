//! One interpretation of task identity, manual flags and pause state for
//! the overview, the full list and all controls.
use super::*;
use std::borrow::Cow;

struct Task<'a> {
    raw: &'a Value,
    id: Cow<'a, str>,
    hub: bool,
    agent: &'a str,
    sid: &'a str,
    flag: &'a str,
    status: &'a str,
    pause: &'a Value,
}
impl<'a> Task<'a> {
    fn read(d: &'a Value, t: &'a Value) -> Self {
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
            status: if flag.is_empty() {
                text(&t["status"])
            } else {
                flag
            },
        }
    }
    fn matches(&self, filters: &Tools, q: &str, h: &Value) -> bool {
        (filters.project.is_empty() || self.raw["project_id"] == filters.project)
            && match filters.status.as_str() {
                "" => self.status != "hidden",
                "paused" => !self.pause.is_null(),
                filter => self.status == filter,
            }
            && match_query(
                q,
                &[
                    self.agent,
                    client_name(h, self.agent),
                    text(&self.raw["title"]),
                    text(&self.raw["summary"]),
                    text(&self.raw["next_action"]),
                    label(self.status),
                ],
            )
    }
    fn rank(&self) -> Option<(u8, std::cmp::Reverse<i64>)> {
        if !self.pause.is_null() {
            return None;
        }
        let priority = match self.status {
            "review" => 0,
            "blocked" => 1,
            "doing" => 2,
            "todo" => 3,
            _ => return None,
        };
        Some((priority, std::cmp::Reverse(stamp(&self.raw["updated_at"]))))
    }
}

fn priorities(d: &Value) -> Vec<Task<'_>> {
    let mut tasks: Vec<_> = items(&d["hub"]["tasks"])
        .iter()
        .filter_map(|t| {
            let task = Task::read(d, t);
            Some((task.rank()?, task))
        })
        .collect();
    tasks.sort_by_key(|(rank, _)| *rank);
    tasks.into_iter().take(3).map(|(_, t)| t).collect()
}

impl Screen {
    pub(in super::super) fn focus_tasks(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        send: &mut Option<Action>,
    ) -> bool {
        let tasks = priorities(d);
        if tasks.is_empty() {
            return false;
        }
        ui.horizontal(|ui| {
            ui.heading("当前任务");
            if ui.link("查看全部").clicked() {
                self.tools.project.clear();
                self.tools.status.clear();
                self.visit(1, send);
            }
        });
        for t in tasks {
            self.task_card(ui, d, &t, send, true);
        }
        true
    }
    pub(in super::super) fn tasks(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        q: &str,
        fits: &mut impl FnMut() -> bool,
        send: &mut Option<Action>,
    ) {
        let h = &d["hub"];
        if self.tools.project.is_empty() {
            relation_hints(ui, d, q, "follow");
        }
        for t in items(&h["tasks"]).iter().chain(items(&d["extracted"])) {
            let task = Task::read(d, t);
            if task.matches(&self.tools, q, h) && fits() {
                self.task_card(ui, d, &task, send, false);
            }
        }
    }
    fn task_card(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        task: &Task<'_>,
        send: &mut Option<Action>,
        compact: bool,
    ) {
        let t = task.raw;
        let h = &d["hub"];
        let state = if task.pause.is_null() {
            task.status
        } else {
            "paused"
        };
        let color = match state {
            "review" | "blocked" => AMBER,
            "doing" => GREEN,
            _ => MUTED,
        };
        ui.push_id(&task.id, |ui| {
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(color, label(state));
                    meta(
                        ui,
                        &[
                            client_name(h, task.agent),
                            text(&t["source"]),
                            &time(stamp(&t["updated_at"])),
                        ],
                    );
                });
                title(ui, text(&t["title"]));
                let summary = text(&t["summary"]).trim();
                let next = text(&t["next_action"]).trim();
                if !summary.is_empty()
                    && summary != next
                    && summary != text(&t["title"])
                    && (!compact || next.is_empty())
                {
                    ui.label(summary);
                }
                if !next.is_empty() && next != text(&t["title"]) {
                    ui.colored_label(GREEN, next);
                }
                self.task_actions(ui, d, task, send);
            });
        });
    }
    fn task_actions(&mut self, ui: &mut Ui, d: &Value, task: &Task<'_>, send: &mut Option<Action>) {
        let h = &d["hub"];
        let Task {
            raw: t,
            hub,
            agent,
            sid,
            flag,
            pause,
            status,
            ..
        } = *task;
        let id = task.id.as_ref();
        ui.horizontal_wrapped(|ui|{
            if !pause.is_null() {
                ui.colored_label(AMBER,format!("接续 {}    {}",text(&pause["resume"]),text(&pause["note"])));
                if ui.button("恢复任务").clicked(){
                    *send=Some(("pause",json!({"id":id,"clear":true,"at":pause["at"],"keep":!text(&pause["note"]).is_empty(),"note":pause["note"]})));
                }
                return;
            }
            if status!="done"{self.dispatch(ui,t,agent,h)}
            if ui.button("交接草稿").clicked(){
                let draft=snippet(t);
                self.edit(Form::new("交接前核对公开范围","handoff-copy",json!({"text":draft,"original":draft,"source":id}),vec![Body("text","只复制选定正文，不发送或授予权限")]));
            }
            ui.menu_button(if hub{"更新进度"}else{"本地标记"},|ui|{
                let mut choices=TASK_STATES.to_vec();
                if !hub {
                    choices.push(("hidden","隐藏"));
                    if !flag.is_empty(){choices.push(("","跟随原端"));}
                }
                for (next,caption) in choices {
                    if next==status {continue}
                    let caption=if hub && next=="done" {"验收完成"}else{caption};
                    if ui.button(caption).clicked(){
                        let a=if hub {("move",json!({"id":id,"status":next}))}else{
                            ("classify",json!({"id":id,"expected":flag,"state":next}))
                        };
                        self.confirm=Some((format!("{} · {}",caption,text(&t["title"])),a));
                        ui.close();
                    }
                }
            });
            ui.menu_button("更多",|ui|{
                if hub && ui.button("编辑").clicked(){self.edit(edit_task(t,h)); ui.close();}
                if status!="done" && ui.button("暂存").clicked(){
                    self.edit(Form::new("暂存并安排接续","pause",json!({"id":id,"title":t["title"],"agent":agent,"session":sid}),vec![Line("resume","接续日 YYYY-MM-DD，可留空"),Body("note","接续说明")]));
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
                        GREEN,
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
            ["r", "new", "old"]
        );
        assert!(tasks[0].matches(&Tools::default(), "汇率", &d["hub"]));
        let t = Task::read(&d, &d["hub"]["tasks"][2]);
        assert!(!t.matches(&Tools::default(), "", &d["hub"]));
        assert!(t.matches(
            &Tools {
                status: "hidden".into(),
                ..Default::default()
            },
            "",
            &d["hub"]
        ));
        assert!(priorities(&Value::Null).is_empty());
    }
}
