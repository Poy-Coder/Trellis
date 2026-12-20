//! Native editors. Commands are fixed by the view. Fields from agents are
//! untrusted display values and cannot supply an operation or change a target.
use super::*;
#[path = "native_pages.rs"]
mod pages;
#[path = "native_methods.rs"]
pub(super) mod methods;
use std::collections::BTreeMap;
type Options = Vec<(String, String)>;
fn options(v: &Value, name: &str) -> Options {
    items(v)
        .iter()
        .map(|x| (text(&x["id"]).into(), text(&x[name]).into()))
        .collect()
}
fn names(rows: &[(&str, &str)]) -> Options {
    rows.iter()
        .map(|(v, k)| (v.to_string(), k.to_string()))
        .collect()
}
fn at<'a>(v: &'a mut Value, key: &str) -> &'a mut Value {
    key.split('.').fold(v, |v, k| &mut v[k])
}
pub(super) enum Field {
    Line(&'static str, &'static str),
    Body(&'static str, &'static str),
    Choice(&'static str, &'static str, Options),
    Multi(&'static str, &'static str, Options),
    Bool(&'static str, &'static str),
    Number(&'static str, &'static str),
}
use Field::*;
pub(super) struct Form {
    pub title: String,
    pub op: &'static str,
    pub p: Value,
    pub fields: Vec<Field>,
    baseline: Option<Value>,
    discard: bool,
    failed: Option<(Value, String)>,
    source_method: Option<(String, String)>,
    source_changed: bool,
}
impl Form {
    pub fn new(title: impl Into<String>, op: &'static str, p: Value, fields: Vec<Field>) -> Self {
        Self {
            title: title.into(),
            op,
            p,
            fields,
            baseline: None,
            discard: false,
            failed: None,
            source_method: None,
            source_changed: false,
        }
    }
    fn error(&mut self) -> Option<&str> {
        if self.failed.as_ref().is_some_and(|(p, _)| *p != self.p) {
            self.failed = None;
        }
        self.failed.as_ref().map(|(_, error)| error.as_str())
    }
    fn refresh_handoff(&mut self, d: &Value) -> Option<String> {
        if self.op != "handoff-copy" {
            return None;
        }
        let id = text(&self.p["source"]);
        let Some(t) = items(&d["hub"]["tasks"])
            .iter()
            .find(|t| t["id"] == id)
            .or_else(|| {
                items(&d["extracted"])
                    .iter()
                    .find(|t| crate::identity::auto_id(t) == id)
            })
        else {
            return Some(String::new());
        };
        let next = snippet(t);
        if self.p["original"] == next {
            return None;
        }
        if self.p["original"] != self.p["text"] {
            return Some(next);
        }
        self.p["text"] = json!(next);
        self.p["original"] = json!(next);
        self.baseline = Some(self.p.clone());
        None
    }
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        busy: bool,
        d: &Value,
    ) -> (bool, Option<Action>) {
        let mut cancel = false;
        let mut submit = None;
        let stale = self.refresh_handoff(d);
        egui::Modal::new(egui::Id::unique("editor")).show(ui.ctx(), |ui| {
            ui.set_width(490.);
            ui.heading(&self.title);
            if self.source_changed {
                ui.colored_label(AMBER, "原方法已有变化，已保留本次编辑。");
            }
            if let Some(next) = &stale {
                if next.is_empty() {
                    ui.colored_label(AMBER, "原任务已不可见，请关闭后重新核对。");
                } else {
                    ui.colored_label(AMBER, "原任务已更新。已保留你的改动，核对后再复制。");
                    ui.label(next);
                    if ui.button("已对照最新内容，继续编辑").clicked() {
                        self.p["original"] = json!(next);
                    }
                }
            }
            egui::ScrollArea::vertical()
                .id_salt(self.op)
                .max_height(ui.ctx().content_rect().height() * 0.57)
                .show(ui, |ui| {
                    if busy {
                        ui.disable();
                    }
                    for (i, field) in self.fields.iter().enumerate() {
                        ui.push_id(i, |ui| match field {
                            Line(k, caption) | Body(k, caption) => {
                                let dst = at(&mut self.p, k);
                                let mut s = text(dst).to_string();
                                ui.label(*caption);
                                let edit = if matches!(field, Body(..)) {
                                    egui::TextEdit::multiline(&mut s).desired_rows(4)
                                } else {
                                    egui::TextEdit::singleline(&mut s).password(*k == "api_key")
                                };
                                if ui.add(edit.desired_width(f32::INFINITY)).changed()
                                    || !dst.is_string()
                                {
                                    *dst = Value::String(s)
                                }
                            }
                            Choice(k, caption, list) => {
                                let dst = at(&mut self.p, k);
                                if dst.is_null() {
                                    if let Some((id, _)) = list.first() {
                                        *dst = json!(id)
                                    }
                                }
                                let title = list
                                    .iter()
                                    .find(|(id, _)| dst.as_str() == Some(id))
                                    .map(|(_, n)| n.as_str())
                                    .unwrap_or("请选择");
                                ui.label(*caption);
                                egui::ComboBox::from_id_salt(k)
                                    .width(410.)
                                    .selected_text(title.to_owned())
                                    .show_ui(ui, |ui| {
                                        for (id, name) in list {
                                            ui.selectable_value(dst, json!(id), name);
                                        }
                                    });
                            }
                            Multi(k, caption, list) => {
                                ui.label(*caption);
                                let dst = at(&mut self.p, k);
                                if !dst.is_array() {
                                    *dst = json!([])
                                }
                                let values = dst.as_array_mut().unwrap();
                                for (id, name) in list {
                                    let mut pick = values.iter().any(|v| v.as_str() == Some(id));
                                    if ui.checkbox(&mut pick, name).changed() {
                                        if pick {
                                            values.push(json!(id))
                                        } else {
                                            values.retain(|v| v.as_str() != Some(id))
                                        }
                                    }
                                }
                            }
                            Bool(k, caption) => {
                                let dst = at(&mut self.p, k);
                                let mut on = dst.as_bool().unwrap_or(false);
                                if ui.checkbox(&mut on, *caption).changed() || !dst.is_boolean() {
                                    *dst = json!(on)
                                }
                            }
                            Number(k, caption) => {
                                let dst = at(&mut self.p, k);
                                let mut n = dst.as_i64().unwrap_or(0);
                                ui.horizontal(|ui| {
                                    ui.label(*caption);
                                    if ui.add(egui::DragValue::new(&mut n)).changed() {
                                        *dst = json!(n)
                                    }
                                });
                            }
                        });
                    }
                });
            if let Some(error) = self.error() {
                ui.colored_label(AMBER, error);
            }
            let changed = self.baseline.get_or_insert_with(|| self.p.clone()) != &self.p;
            if self.discard && changed {
                ui.colored_label(AMBER, "有未保存的修改，要放弃吗？");
                ui.horizontal(|ui| {
                    if ui.button("继续编辑").clicked() {
                        self.discard = false;
                    }
                    cancel = ui.button("放弃修改").clicked();
                });
                return;
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(!busy, egui::Button::new("取消")).clicked()
                    || (!busy && ui.input(|i| i.key_pressed(egui::Key::Escape)))
                {
                    self.discard = changed;
                    cancel = !changed;
                }
                if !busy
                    && stale.is_none()
                    && action(
                        ui,
                        match self.op {
                            "source-preview" => "预览映射",
                            "manager-ask" => "确认发送",
                            "new-task" => "创建",
                            "handoff-copy" => "复制草稿",
                            _ => "确认保存",
                        },
                    )
                {
                    self.failed = None;
                    submit = Some((self.op, self.p.clone()));
                }
            });
        });
        (cancel, submit)
    }
}
#[derive(Default)]
pub(super) struct Tools {
    pub form: Option<Form>,
    pub results: BTreeMap<&'static str, Value>,
    pub files: Vec<Value>,
    pub project: String,
    pub status: String,
    pub source: String,
    pub path: String,
    pub history: Option<(&'static str, Value)>,
    pub current_task: String,
}
pub(super) fn query(op: &str, p: &Value) -> bool {
    match op {
        "mcp-access" => p["action"] == "query",
        "discovery" => p["action"] == "audit",
        "history"
        | "handoff-context"
        | "artifacts"
        | "artifact-compare"
        | "artifact-diff"
        | "review-evidence"
        | "memory-policy"
        | "work-methods"
        | "source-search"
        | "source-inspect"
        | "source-preview"
        | "manager-info"
        | "manager-ask"
        | "manager-profile-save"
        | "manager-profile-remove"
        | "manager-trust" => true,
        _ => false,
    }
}
fn priority() -> Field {
    Choice(
        "priority",
        "优先级",
        names(&[
            ("medium", "普通"),
            ("high", "高"),
            ("urgent", "紧急"),
            ("low", "低"),
        ]),
    )
}
fn states() -> Options {
    names(&[
        ("todo", "待办"),
        ("doing", "执行中"),
        ("review", "待验收"),
        ("done", "已完成"),
    ])
}
fn task_fields() -> Vec<Field> {
    vec![
        Line("title", "任务标题"),
        priority(),
        Line("due", "截止日期 YYYY-MM-DD"),
        Body("summary", "工作摘要"),
        Line("next_action", "下一步"),
    ]
}
fn note(doc: &Value, agent: &str, sid: &str, task: &str) -> Form {
    Form::new(
        "本地笔记",
        "note",
        json!({"title":doc["title"],"content":doc["content"],"id":doc["id"],"agent":agent,"session":sid,"task":task}),
        vec![Line("title", "标题"), Body("content", "正文")],
    )
}
fn new_task(h: &Value, link: Value, project: &str) -> Form {
    let mut fields = task_fields();
    fields.insert(
        1,
        Choice("project_id", "所属项目", options(&h["projects"], "name")),
    );
    fields.insert(2, Choice("status", "状态", states()));
    let mut p = json!({"link":link});
    if !project.is_empty() {
        p["project_id"] = json!(project)
    }
    Form::new("新建任务", "new-task", p, fields)
}
fn edit_task(t: &Value, h: &Value) -> Form {
    let mut p = json!({"id":t["id"],"title":t["title"],"summary":t["summary"],"priority":t["priority"],"due":t["due"],"next_action":t["next_action"]});
    let deps: Vec<_> = items(&h["task_dependencies"])
        .iter()
        .filter(|d| d["task_id"] == t["id"])
        .map(|d| &d["depends_on_task_id"])
        .collect();
    p["depends_on"] = json!(deps);
    p["original_due"] = t["due"].clone();
    let opts = items(&h["tasks"])
        .iter()
        .filter(|row| row["project_id"] == t["project_id"] && row["id"] != t["id"])
        .map(|x| (text(&x["id"]).into(), text(&x["title"]).into()))
        .collect();
    let mut fields = task_fields();
    fields.push(Multi("depends_on", "前置任务", opts));
    Form::new("编辑任务与依赖", "edit-task", p, fields)
}
#[cfg(test)]
#[test]
fn handoff_keeps_user_edits_when_task_changes() {
    let old = snippet(&json!({"title":"写清单"}));
    let mut f = Form::new(
        "交接",
        "handoff-copy",
        json!({"text":old,"original":old,"source":"t"}),
        vec![],
    );
    let mut d = json!({"hub":{"tasks":[{"id":"t","title":"核对清单"}]}});
    assert!(f.refresh_handoff(&d).is_none());
    assert!(text(&f.p["text"]).contains("核对清单"));
    f.p["text"] = json!("用户改写");
    d["hub"]["tasks"][0]["title"] = json!("完成核对");
    assert!(f.refresh_handoff(&d).unwrap().contains("完成核对"));
    assert_eq!(f.p["text"], "用户改写");
    assert_eq!(f.refresh_handoff(&Value::Null), Some(String::new()));
}
fn snippet(t: &Value) -> String {
    let mut result = String::new();
    for (k, caption) in [
        ("title", "任务"),
        ("summary", "目标与现状"),
        ("next_action", "下一步"),
        ("blocked_reason", "阻塞"),
        ("due", "截止日期"),
    ] {
        if let Some(s) = t[k]
            .as_str()
            .filter(|s| crate::delegation::shareable(s, 300))
        {
            result.push_str(&format!("{caption} · {s}\n"));
        }
    }
    result.push_str("先核查已有交付和后续记录，说明依据、差异及仍需决定的事项。未获授权请勿发布、删除或代为验收。");
    result
}
pub(super) fn describe(ui: &mut Ui, v: &Value) {
    fn line(ui: &mut Ui, v: &Value, depth: usize) {
        if depth > 8 {
            return;
        }
        match v {
            Value::Array(a) => {
                for (i, x) in a.iter().enumerate().take(200) {
                    ui.push_id(i, |ui| line(ui, x, depth + 1));
                    if depth == 0 {
                        ui.separator();
                    }
                }
                if a.len() > 200 {
                    ui.label(format!("另有 {} 条", a.len() - 200));
                }
            }
            Value::Object(obj) => {
                for (k, x) in obj {
                    if x.is_null()
                        || x == ""
                        || matches!(
                            k.as_str(),
                            "token"
                                | "secret"
                                | "api_key"
                                | "apiKey"
                                | "key"
                                | "authorization"
                                | "snippet"
                                | "password"
                        )
                    {
                        continue;
                    }
                    let name = match k.as_str() {
                        "title" => "标题",
                        "content" => "正文",
                        "summary" => "摘要",
                        "status" => "状态",
                        "at" | "updated_at" => "时间",
                        "reply" => "回复",
                        "messages" => "请求记录",
                        "agent" => "执行端",
                        "name" => "名称",
                        "detail" => "详情",
                        "path" => "文件",
                        "steps" => "步骤",
                        "verify" => "验证",
                        "avoid" => "不适用情形",
                        "evidence" => "依据",
                        "reason" => "原因",
                        "next_action" => "下一步",
                        "result" => "结果",
                        "revision" => "版本",
                        "source" => "来源",
                        "instruction" => "说明",
                        "changes" => "变更",
                        "history" => "历史",
                        "owner" => "负责人",
                        _ => k,
                    };
                    ui.push_id(k, |ui| {
                        if x.is_array() || x.is_object() {
                            ui.collapsing(name, |ui| line(ui, x, depth + 1));
                        } else {
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(MUTED, name);
                                line(ui, x, depth + 1);
                            });
                        }
                    });
                }
            }
            Value::String(s) => {
                ui.label(s);
            }
            _ => {
                ui.label(v.to_string());
            }
        }
    }
    line(ui, v, 0);
}
impl Screen {
    pub(super) fn edit(&mut self, form: Form) {
        self.notice.clear();
        self.tools.form = Some(form)
    }
    pub(super) fn create(&mut self, h: &Value, link: Value) {
        self.edit(new_task(h, link, &self.tools.project))
    }
    pub(super) fn failed(&mut self, op: &str, message: String) {
        if let Some(form) = self.tools.form.as_mut().filter(|f| f.op == op) {
            form.failed = Some((form.p.clone(), message));
        } else {
            self.notice = message;
        }
    }
    pub(super) fn display(&mut self, op: &'static str, p: Value, mut v: Value) {
        if op == "work-methods" && p["action"] == "view" {
            self.refresh_methods(&v);
            self.tools.results.insert(op, v);
            return;
        }
        if op == "discovery" {
            self.tools.results.insert(op, v);
            return;
        }
        self.tools.form = None;
        self.notice.clear();
        match op {
            "manager-profile-save" | "manager-profile-remove" | "manager-trust" => {
                self.tools.results.remove("manager-ask");
                self.tools.results.insert("manager-info", v);
                return;
            }
            "manager-ask" if v["ticket"].is_string() => {
                v["continuation"] = json!({"model":p["model"],"identity":p["identity"],"profile_id":p["profile_id"],"ticket":v["ticket"]});
            }
            "source-search" | "source-inspect" => {
                self.tools.results.remove("source-preview");
            }
            "mcp-access" => {
                v["id"] = p["id"].clone();
                self.tools.current_task = text(&p["id"]).to_owned();
            }
            "artifacts" => self.tools.files.clear(),
            "source-preview" => v["profile"] = p["profile"].clone(),
            "history" | "handoff-context" | "artifact-compare" | "artifact-diff"
            | "review-evidence" => {
                self.tools.history = Some((op, v));
                return;
            }
            _ => (),
        }
        self.tools.results.insert(op, v);
    }
    pub(super) fn task_actions(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        t: &Value,
        send: &mut Option<Action>,
    ) {
        let h = &d["hub"];
        let hub = t["id"].is_string();
        let auto = crate::identity::auto_id(t);
        let id = t["id"].as_str().unwrap_or(&auto);
        let agent = text(&t[if hub { "driver_agent" } else { "agent" }]);
        let sid = text(&t[if hub { "session_ref" } else { "session" }]);
        let flag = text(&d["local"]["flags"][id]);
        let pause = &d["local"]["pauses"][id];
        let status = if flag.is_empty() {
            text(&t["status"])
        } else {
            flag
        };
        ui.horizontal_wrapped(|ui|{
            if !pause.is_null(){
                ui.colored_label(AMBER,format!("接续 {}    {}",text(&pause["resume"]),text(&pause["note"])));
                if ui.button("恢复任务").clicked(){*send=Some(("pause",json!({"id":id,"clear":true,"at":pause["at"],"keep":!text(&pause["note"]).is_empty(),"note":pause["note"]})))}
            }else{
                if status!="done"{self.dispatch(ui,t,agent,h)}
                if hub && ui.button("编辑").clicked(){self.edit(edit_task(t,h))}
                if status!="done" && ui.button("暂存").clicked(){self.edit(Form::new("暂存并安排接续","pause",
                    json!({"id":id,"title":t["title"],"agent":agent,"session":sid}),vec![Line("resume","接续日 YYYY-MM-DD，可留空"),Body("note","接续说明")]))}
                if ui.button("写笔记").clicked(){self.edit(note(&Value::Null,if agent.is_empty(){"本机"}else{agent},sid,id))}
                if ui.button("交接草稿").clicked(){let draft=snippet(t);self.edit(Form::new("交接前核对公开范围","handoff-copy",json!({"text":draft,"original":draft,"source":id}),vec![Body("text","只复制选定正文，不发送或授予权限")]))}
                if hub && ui.button("授权移交").clicked(){
                    self.tools.results.remove("mcp-access");
                    *send=Some(("mcp-access",json!({"id":id,"action":"query"})))
                }
                if hub && !agent.is_empty()&&ui.button("释放执行端").clicked(){
                    self.confirm=Some((format!("解除 {agent} 的执行权限，保留工作记录"),("release",json!({"id":id}))))
                }
            }
        });
        if pause.is_null() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(MUTED, if hub { "进度" } else { "本地标记" });
                let mut choices = states();
                if !hub {
                    choices.push(("hidden".into(), "隐藏".into()));
                    if !flag.is_empty() {
                        choices.push(("".into(), "跟随原端".into()))
                    }
                }
                for (next, caption) in choices {
                    if next == status {
                        continue;
                    }
                    if ui
                        .small_button(if hub && next == "done" {
                            "验收完成"
                        } else {
                            &caption
                        })
                        .clicked()
                    {
                        let a = if hub {
                            ("move", json!({"id":id,"status":next}))
                        } else {
                            ("classify", json!({"id":id,"expected":flag,"state":next}))
                        };
                        self.confirm = Some((format!("{} · {}", caption, text(&t["title"])), a));
                    }
                }
            });
        }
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
            ui.collapsing("依赖、关联会话与回报", |ui| {
                for dep in items(&h["task_dependencies"])
                    .iter()
                    .filter(|x| x["task_id"] == id)
                {
                    if let Some(other) = items(&h["tasks"])
                        .iter()
                        .find(|x| x["id"] == dep["depends_on_task_id"])
                    {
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
                    describe(ui, e);
                }
            });
        }
    }
    pub(super) fn document_actions(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        doc: &Value,
        send: &mut Option<Action>,
    ) {
        let agent = text(&doc["source_id"]);
        let sid = text(&doc["session"]);
        if items(&d["local"]["notes"])
            .iter()
            .any(|n| std::ptr::eq(n, doc))
        {
            if ui.button("编辑笔记").clicked() {
                self.edit(note(doc, agent, sid, text(&doc["task"])))
            }
            if ui.button("删除笔记").clicked() {
                self.confirm = Some((
                    format!("删除本地笔记「{}」", text(&doc["title"])),
                    (
                        "remove-note",
                        json!({"agent":agent,"session":sid,"id":doc["id"]}),
                    ),
                ))
            }
        } else if doc["snapshot_id"].is_string() && ui.button("查看历史快照").clicked() {
            *send = Some(("history", json!({"id":doc["id"]})))
        }
    }
    pub(super) fn session_actions(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        s: &Value,
        send: &mut Option<Action>,
    ) {
        let agent = text(&s["agent"]);
        let id = text(&s["id"]);
        let marker = seen_key(s);
        let read = items(&d["local"]["marks"])
            .iter()
            .any(|m| m["agent"] == agent && m["session"] == id && m["seen"] == marker);
        if ui
            .button(if read { "标为未读" } else { "标为已读" })
            .clicked()
        {
            *send = Some((
                "seen",
                json!({"agent":agent,"session":id,"stamp":if read{""}else{&marker}}),
            ))
        }
        if ui.button("会话笔记").clicked() {
            self.edit(note(&Value::Null, agent, id, ""))
        }
        if ui.button("关联已有任务").clicked() {
            self.edit(Form::new(
                "关联进度，不授予读取权限",
                "link",
                json!({"agent":agent,"session":id}),
                vec![Choice(
                    "task",
                    "工作任务",
                    options(&d["hub"]["tasks"], "title"),
                )],
            ))
        }
        if ui.button("查看请求与上下文").clicked() {
            *send = Some(("handoff-context", json!({"agent":agent,"session":id})))
        }
    }
    pub(super) fn toolbar(&mut self, ui: &mut Ui, d: &Value, send: &mut Option<Action>) {
        let h = &d["hub"];
        match self.page {
            1 => {
                ui.horizontal_wrapped(|ui| {
                    egui::ComboBox::from_id_salt("project")
                        .selected_text(
                            items(&h["projects"])
                                .iter()
                                .find(|p| p["id"] == self.tools.project)
                                .map(|p| text(&p["name"]))
                                .unwrap_or("全部项目"),
                        )
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.tools.project, String::new(), "全部项目");
                            for (id, n) in options(&h["projects"], "name") {
                                ui.selectable_value(&mut self.tools.project, id, n);
                            }
                        });
                    for (k, n) in [
                        ("", "全部"),
                        ("todo", "待办"),
                        ("doing", "执行中"),
                        ("review", "待验收"),
                        ("done", "已完成"),
                        ("hidden", "已隐藏"),
                        ("paused", "暂存"),
                    ] {
                        ui.selectable_value(&mut self.tools.status, k.into(), n);
                    }
                    if ui.button("新建项目").clicked() {
                        self.edit(Form::new(
                            "新建项目",
                            "new-project",
                            json!({}),
                            vec![Line("name", "名称"), Body("description", "说明")],
                        ))
                    }
                });
            }
            4 => {
                ui.horizontal(|ui| {
                    if action(ui, "新建笔记") {
                        self.edit(note(&Value::Null, "本机", "", ""))
                    }
                    if h["server"]["demo"] == false {
                        if ui.button("扫描记忆").clicked() {
                            *send = Some(("scan", json!({})))
                        }
                        if ui.button("快照策略").clicked() {
                            *send = Some(("memory-policy", json!({"action":"query"})))
                        }
                    }
                });
                if let Some(v) = self.tools.results.get("memory-policy").cloned() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!(
                            "保留 {} 天   ·   可清理 {} 份旧快照",
                            v["policy"]["days"], v["eligible"]
                        ));
                        if ui.button("修改策略").clicked() {
                            let mut p = v["policy"].clone();
                            p["action"] = json!("save");
                            self.edit(Form::new(
                                "本机快照策略",
                                "memory-policy",
                                p,
                                vec![
                                    Number("days", "保留天数"),
                                    Bool("auto_scan", "自动扫描"),
                                    Bool("auto_prune", "自动清理旧快照"),
                                    Bool("auto_dedup", "自动去重"),
                                ],
                            ))
                        }
                        if v["eligible"].as_u64().unwrap_or(0) > 0
                            && ui.button("清理旧快照").clicked()
                        {
                            let mut p = v["policy"].clone();
                            p["action"] = json!("purge");
                            p["selection"] = v["selection"].clone();
                            p["confirmed"] = json!(true);
                            self.confirm = Some((
                                format!("永久清理 {} 份旧快照，保留最新版", v["eligible"]),
                                ("memory-policy", p),
                            ))
                        }
                    });
                }
            }
            5 => {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("打开接入目录").clicked() {
                        *send = Some(("open-feeds", json!({})))
                    }
                    #[cfg(windows)]
                    if h["server"]["demo"] == false {
                        for (k, n) in [("desktop", "桌面快捷方式"), ("start", "添加到开始菜单")]
                        {
                            if ui.button(n).clicked() {
                                *send = Some(("shortcut", json!({"target":k})))
                            }
                        }
                        if ui.button("运行记录").clicked() {
                            *send = Some(("open-diagnostics", json!({})))
                        }
                    }
                });
            }
            _ => (),
        }
    }
}
fn seen_key(s: &Value) -> String {
    if s["state"] == "waiting" {
        format!(
            "native-question:{}",
            crate::delegation::hash(json!([
                s["agent"],
                s["id"],
                s["question_id"],
                s["messages"],
                s["detail"],
                s["updated_at"]
            ]))
        )
    } else {
        format!("{}|{}", text(&s["updated_at"]), text(&s["state"]))
    }
}
