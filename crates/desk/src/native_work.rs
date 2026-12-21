//! Native editors. Commands are fixed by the view. Fields from agents are
//! untrusted display values and cannot supply an operation or change a target.
use super::*;
#[path = "native_inbox.rs"]
pub(super) mod inbox;
#[path = "native_methods.rs"]
pub(super) mod methods;
#[path = "native_pages.rs"]
mod pages;
#[path = "native_tasks.rs"]
pub(super) mod tasks;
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
fn field_value<'a>(v: &'a mut Value, key: &str) -> &'a mut Value {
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
impl Field {
    pub(super) fn draw(&self, ui: &mut Ui, p: &mut Value) {
        ui.spacing_mut().item_spacing.y = 5.;
        ui.spacing_mut().interact_size.y = 33.;
        match self {
            Line(k, caption) | Body(k, caption) => {
                let dst = field_value(p, k);
                let mut s = text(dst).to_string();
                ui.label(
                    RichText::new(*caption)
                        .font(weight(13.))
                        .color(colors(ui).body),
                );
                let edit = if matches!(self, Body(..)) {
                    egui::TextEdit::multiline(&mut s).desired_rows(if *k == "summary" {
                        2
                    } else {
                        4
                    })
                } else {
                    egui::TextEdit::singleline(&mut s)
                        .password(*k == "api_key")
                        .hint_text(match *k {
                            "due" => "YYYY-MM-DD",
                            _ => "",
                        })
                };
                if ui
                    .add(
                        edit.margin(egui::Margin::symmetric(10, 7))
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                    || !dst.is_string()
                {
                    *dst = Value::String(s)
                }
            }
            Choice(k, caption, list) => {
                let dst = field_value(p, k);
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
                ui.label(
                    RichText::new(*caption)
                        .font(weight(13.))
                        .color(colors(ui).body),
                );
                egui::ComboBox::from_id_salt(k)
                    .width(ui.available_width())
                    .truncate()
                    .selected_text(title.to_owned())
                    .show_ui(ui, |ui| {
                        for (id, name) in list {
                            ui.selectable_value(dst, json!(id), name);
                        }
                    });
            }
            Multi(k, caption, list) => {
                if list.is_empty() {
                    return;
                }
                ui.label(
                    RichText::new(*caption)
                        .font(weight(13.))
                        .color(colors(ui).body),
                );
                let dst = field_value(p, k);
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
                let dst = field_value(p, k);
                let mut on = dst.as_bool().unwrap_or(false);
                if ui.checkbox(&mut on, *caption).changed() || !dst.is_boolean() {
                    *dst = json!(on)
                }
            }
            Number(k, caption) => {
                let dst = field_value(p, k);
                let mut n = dst.as_i64().unwrap_or(0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(*caption)
                            .font(weight(13.))
                            .color(colors(ui).body),
                    );
                    if ui.add(egui::DragValue::new(&mut n)).changed() {
                        *dst = json!(n)
                    }
                });
            }
        }
    }
}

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
    pub fn draw(&mut self, ui: &mut Ui, busy: bool, d: &Value) -> (bool, Option<Action>) {
        let mut cancel = false;
        let mut submit = None;
        let stale = self.refresh_handoff(d);
        let mut ready = stale.is_none();
        let mut dismiss = false;
        let response = modal(ui.ctx(), "editor").show(ui.ctx(), |ui| {
            ui.set_width((ui.ctx().content_rect().width() - 96.).clamp(310., 548.));
            let icon = match self.op {
                "new-task" | "edit-task" => Glyph::Tasks,
                "new-project" | "project-sync" => Glyph::Folder,
                "display-name" => Glyph::Person,
                "note" | "handoff-copy" => Glyph::Book,
                "pause" => Glyph::Clock,
                "manager-ask" | "dispatch" => Glyph::Send,
                "source-preview" => Glyph::Map,
                "work-methods" => Glyph::Idea,
                _ => Glyph::Settings,
            };
            dismiss = dialog_header(ui, &self.title, Mark::Symbol(icon));
            let height = ui.ctx().content_rect().height();
            egui::ScrollArea::vertical()
                .id_salt(self.op)
                .max_height((height - 235.).clamp(180., 610.))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if busy {
                        ui.disable();
                    }
                    if self.source_changed {
                        ui.colored_label(colors(ui).warn, "原方法已有变化，已保留本次编辑。");
                    }
                    if let Some(next) = &stale {
                        if next.is_empty() {
                            ui.colored_label(colors(ui).warn, "原任务已不可见，请关闭后重新核对。");
                        } else {
                            ui.colored_label(
                                colors(ui).warn,
                                "原任务已更新。已保留你的改动，核对后再复制。",
                            );
                            ui.label(next);
                            if ui.button("已对照最新内容，继续编辑").clicked() {
                                self.p["original"] = json!(next);
                            }
                        }
                    }
                    if self.op == "experience" {
                        ready = experience::grant_fields(ui, &d["hub"], &mut self.p);
                    }
                    if self.op == "pause" {
                        ui.label(strong(ui, text(&self.p["title"]), 15.));
                        if self.p["hub_before"].is_string() {
                            meta(
                                ui,
                                &["暂停接收进度回报，撤销临时授权。原端已运行的操作需另行停止。"],
                            );
                        }
                        meta(ui, &["接续日期与说明只保存在本机，恢复后说明转存为笔记。"]);
                    }
                    if self.op == "project-sync" {
                        ui.label(strong(ui, text(&self.p["subject"]), 15.));
                        meta(ui, &[text(&self.p["scope"])]);
                    }
                    let mut i = 0;
                    while i < self.fields.len() {
                        if self.op == "project-sync"
                            && matches!(&self.fields[i], Line("name", _))
                            && self.p["target"] != "new"
                        {
                            i += 1;
                            continue;
                        }
                        let pair = matches!(
                            self.fields.get(i..i + 2),
                            Some([Choice(..), Choice(..) | Line("due", _)])
                        );
                        if pair {
                            ui.columns(2, |columns| {
                                for (column, ui) in columns.iter_mut().enumerate() {
                                    ui.push_id(i + column, |ui| {
                                        self.fields[i + column].draw(ui, &mut self.p)
                                    });
                                }
                            });
                            i += 2;
                        } else {
                            ui.push_id(i, |ui| self.fields[i].draw(ui, &mut self.p));
                            i += 1;
                        }
                    }
                    if self.op == "project-sync" {
                        let target = text(&self.p["target"]);
                        ready = self.p["revision"] == d["local"]["tracking"]["revision"]
                            && self.p["original"] != target
                            && match target {
                                "new" => !text(&self.p["name"]).trim().is_empty(),
                                "auto" | "solo" => true,
                                _ => items(&d["project_views"])
                                    .iter()
                                    .any(|p| p["key"] == target),
                            };
                        if self.p["revision"] != d["local"]["tracking"]["revision"] {
                            ui.weak("项目归属已有变化，请关闭后重新打开。");
                        }
                    }
                    if self.op == "project-book" {
                        ready = self.p["revision"] == d["local"]["tracking"]["revision"];
                        if !ready {
                            ui.weak("项目记录已有变化，请重新打开。");
                        }
                        if self.p["action"] == "edge" {
                            ready &= items(&d["sessions"])
                                .iter()
                                .any(|s| crate::projects::book::key(s) == self.p["earlier"]);
                        } else {
                            ready &= !text(&self.p["note"]).trim().is_empty()
                                && items(&d["project_views"])
                                    .iter()
                                    .any(|p| p["key"] == self.p["project"]);
                        }
                    }
                    if self.op == "new-task" && !hub_project(&d["hub"], text(&self.p["project_id"]))
                    {
                        ready = false;
                        ui.weak(if items(&d["hub"]["projects"]).is_empty() {
                            "请先新建一个中枢项目。"
                        } else {
                            "请选择新任务所属的中枢项目。"
                        });
                    }
                    ui.add_space(2.);
                });
            if let Some(error) = self.error() {
                ui.colored_label(colors(ui).warn, error);
            }
            let changed = self.baseline.get_or_insert_with(|| self.p.clone()) != &self.p;
            if self.discard && changed {
                ui.colored_label(colors(ui).warn, "有未保存的修改，要放弃吗？");
                let (back, keep) = dialog_footer(ui, "放弃修改", Some("继续编辑"), busy);
                if keep {
                    self.discard = false;
                }
                cancel = back;
                return;
            }
            let caption = match self.op {
                "source-preview" => "预览映射",
                "manager-ask" => "确认发送",
                "experience" => "允许 24 小时",
                "new-task" | "new-project" => "创建",
                "handoff-copy" => "复制草稿",
                "pause" => "确认搁置",
                "resolve" => "采纳为任务",
                _ => "保存",
            };
            let (back, save) = dialog_footer(ui, "取消", ready.then_some(caption), busy);
            dismiss |= back;
            if save {
                self.failed = None;
                let mut payload = self.p.clone();
                if self.op == "project-sync" {
                    if let Some(project) = items(&d["project_views"])
                        .iter()
                        .find(|p| p["key"] == payload["target"])
                    {
                        payload["name"] = project["name"].clone();
                    }
                    payload
                        .as_object_mut()
                        .unwrap()
                        .retain(|key, _| !matches!(key.as_str(), "subject" | "scope" | "original"));
                }
                submit = Some((self.op, payload));
            }
        });
        if !busy && (dismiss || response.should_close()) {
            if self.discard {
                self.discard = false;
            } else {
                self.discard = self.baseline.as_ref().is_some_and(|p| p != &self.p);
                cancel = !self.discard;
            }
            submit = None;
        }
        (cancel, submit)
    }
}
#[derive(Default)]
pub(super) struct Tools {
    pub form: Option<Form>,
    pub results: BTreeMap<&'static str, Value>,
    pub files: Vec<Value>,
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
use hub_core::TaskStatus;
fn task_fields() -> Vec<Field> {
    vec![
        Line("title", "任务标题"),
        priority(),
        Line("due", "截止日期"),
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
fn hub_project(h: &Value, id: &str) -> bool {
    !id.is_empty() && items(&h["projects"]).iter().any(|p| p["id"] == id)
}
fn new_task(h: &Value, link: Value, project: &str) -> Form {
    let mut fields = task_fields();
    fields.insert(
        1,
        Choice(
            "project_id",
            "所属中枢项目",
            options(&h["projects"], "name"),
        ),
    );
    fields.insert(2, Choice("status", "状态", names(&TaskStatus::choices())));
    let mut p = json!({"link":link});
    if !project.is_empty() {
        // A local directory is a view, not a Hub destination. Leave the
        // picker unselected instead of assigning an unrelated first project.
        p["project_id"] = json!(if hub_project(h, project) { project } else { "" });
    }
    Form::new("新建任务", "new-task", p, fields)
}
#[cfg(test)]
#[test]
fn draft_never_uses_a_local_project_as_a_hub_destination() {
    let h = json!({"projects":[{"id":"p","name":"方案"}]});
    let local = new_task(&h, Value::Null, "hint:123");
    assert_eq!(local.p["project_id"], "");
    assert!(!hub_project(&h, text(&local.p["project_id"])));
    assert_eq!(new_task(&h, Value::Null, "p").p["project_id"], "p");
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
                        || x.as_str().is_some_and(|s| s.trim().is_empty())
                        || x.as_array().is_some_and(Vec::is_empty)
                        || x.as_object().is_some_and(|v| v.is_empty())
                    {
                        continue;
                    }
                    let name = match k.as_str() {
                        "title" => "标题",
                        "content" => "正文",
                        "summary" => "摘要",
                        "status" | "state" => "状态",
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
                        "version" => "版本",
                        "source" => "来源",
                        "instruction" => "说明",
                        "changes" => "变更",
                        "history" => "历史",
                        "owner" => "负责人",
                        "kind" | "type" => "类型",
                        "goal" | "objective" => "目标",
                        "scope" => "范围",
                        "outcome" => "结果",
                        "day" | "date" => "日期",
                        "action" => "操作",
                        "decision" | "decisions" => "决定",
                        "open_questions" => "待确认",
                        "text" | "message" => "内容",
                        "context" => "上下文",
                        "due" => "截止日期",
                        "last" | "last_at" => "最近记录",
                        "blocked_reason" => "阻塞原因",
                        "rules" => "规则",
                        "created_at" => "创建时间",
                        "completed_at" => "完成时间",
                        "count" => "数量",
                        "items" | "entries" => "记录",
                        "files" => "文件",
                        "note" | "notes" => "备注",
                        "role" => "角色",
                        "duration" => "用时",
                        "request" | "prompt" => "请求",
                        "workspace" => "工作目录",
                        "events" => "记录",
                        "constraints" => "约束",
                        "proposal" => "方法建议",
                        "keyword" => "关键词",
                        "response" => "回报",
                        "progress" => "进度",
                        "boundary" => "适用边界",
                        "principle" => "原则",
                        "when" => "适用场景",
                        "next" => "下一步",
                        "warning" | "error" => "提醒",
                        "project" => "项目",
                        "schedule" => "计划",
                        "conflict" => "存在冲突",
                        "times" => "次数",
                        "mode" => "方式",
                        "changed" => "有变化",
                        "areas" => "变更区域",
                        "left" => "仅第一份",
                        "right" => "仅第二份",
                        "shared" => "共有",
                        "details" => "详情",
                        "before" => "变更前",
                        "after" => "变更后",
                        "added" => "新增",
                        "removed" => "移除",
                        _ => continue,
                    };
                    ui.push_id(k, |ui| {
                        if x.is_array() || x.is_object() {
                            ui.collapsing(name, |ui| line(ui, x, depth + 1));
                        } else {
                            let formatted = match x {
                                Value::String(v)
                                    if matches!(k.as_str(), "kind" | "state" | "status") =>
                                {
                                    label(v).to_string()
                                }
                                Value::String(v) => v.clone(),
                                Value::Bool(true) => "是".into(),
                                Value::Bool(false) => "否".into(),
                                _ => x.to_string(),
                            };
                            labeled_text(ui, name, &formatted, colors(ui).body);
                        }
                    });
                }
            }
            Value::String(s) if !s.trim().is_empty() => {
                ui.add(egui::Label::new(s).wrap().selectable(true));
            }
            Value::String(_) | Value::Null => (),
            _ => {
                ui.label(v.to_string());
            }
        }
    }
    line(ui, v, 0);
}
impl Screen {
    pub(super) fn edit(&mut self, form: Form) {
        self.tools.form = Some(form)
    }
    fn new_project(&mut self) {
        self.edit(Form::new(
            "新建项目",
            "new-project",
            json!({}),
            vec![Line("name", "名称"), Body("description", "说明")],
        ))
    }
    pub(super) fn create(&mut self, h: &Value, link: Value) {
        self.draft_task(h, link, "")
    }
    pub(super) fn draft_task(&mut self, h: &Value, link: Value, title: &str) {
        let project = match self.route.page {
            1 if self.route.task_focus.is_empty() => self.route.board.project.as_str(),
            6 => self.route.project_focus.as_str(),
            _ => "",
        };
        let mut form = new_task(h, link, project);
        if !title.is_empty() {
            form.p["title"] = json!(title);
        }
        self.edit(form)
    }
    pub(super) fn failed(&mut self, op: &str, message: String) {
        if let Some(form) = self.tools.form.as_mut().filter(|f| f.op == op) {
            form.failed = Some((form.p.clone(), message));
        } else {
            if op == "manager-ask" && self.assistant.preview_until.is_some() {
                // A continuation ticket is single-use even when the provider fails.
                self.discard_preview();
            }
            self.messages.error(message);
        }
    }
    pub(super) fn display(&mut self, op: &'static str, p: Value, mut v: Value) {
        if op == "inventory" {
            self.tools.files.clear();
            if v["policy"].is_object() {
                self.tools
                    .results
                    .insert("memory-policy", v["policy"].take());
            } else {
                self.tools.results.remove("memory-policy");
            }
            self.tools.results.insert("artifacts", v["files"].take());
            return;
        }
        if op == "work-methods" && p["action"] == "view" {
            self.refresh_methods(&v);
            self.tools.results.insert(op, v);
            return;
        }
        if matches!(op, "discovery" | "manager-info") {
            self.tools.results.insert(op, v);
            return;
        }
        self.tools.form = None;
        match op {
            "manager-profile-save" | "manager-profile-remove" | "manager-trust" => {
                self.messages.success(match op {
                    "manager-profile-save" => "模型配置已保存",
                    "manager-profile-remove" => "已移除模型配置",
                    _ => "模型授权已更新",
                });
                self.tools.results.remove("manager-ask");
                self.assistant.finish_model();
                self.assistant.model.clear();
                self.tools.results.insert("manager-info", v);
                return;
            }
            "manager-ask" => {
                if let Some(question) = p["question"].as_str() {
                    self.assistant.pending = question.to_owned();
                    self.assistant.draft.clear();
                }
                if v["ticket"].is_string() {
                    self.assistant.preview_until =
                        Some(Instant::now() + crate::manager::PREVIEW_LIFETIME);
                    let scope = self.assistant.scope.as_ref();
                    let previews = items(&v["calls"])
                        .iter()
                        .map(|c| assistant::scope::preview(&self.snapshot.data, scope, c))
                        .collect::<Vec<_>>();
                    v["previews"] = json!(previews);
                    v["continuation"] = json!({"model":p["model"],"identity":p["identity"],"profile_id":p["profile_id"],"ticket":v["ticket"]});
                    if self.assistant.open && self.assistant.tab == 2 {
                        self.assistant.open_chat(false);
                    }
                } else {
                    let question = std::mem::take(&mut self.assistant.pending);
                    self.assistant
                        .push(&question, text(&v["reply"]), text(&p["model"]), None);
                    self.assistant.finish_model();
                }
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
    }
    pub(super) fn snapshot_policy(&mut self, ui: &mut Ui) {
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
                if v["eligible"].as_u64().unwrap_or(0) > 0 && ui.button("清理旧快照").clicked()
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
    pub(super) fn toolbar(&mut self, ui: &mut Ui, d: &Value, send: &mut Option<Action>) {
        let h = &d["hub"];
        match self.route.page {
            1 if self.route.task_focus.is_empty() => self.board_filters(ui, d),
            2 if self.route.session_focus.is_none() && self.route.forward_group.is_none() => {
                self.session_controls(ui, d)
            }
            3 => {
                ui.horizontal(|ui| {
                    let r = ui.allocate_space(egui::vec2(394., 35.)).1;
                    if tabs(
                        ui,
                        r,
                        "order-type",
                        &["全部工单", "进行中", "已结束", "经验问答"],
                        &mut self.route.orders_tab,
                    ) {
                        self.filter_changed();
                    }
                    if self.route.orders_tab == 3
                        && h["server"]["demo"] == false
                        && items(&h["experience"]["clients"]).len() >= 2
                    {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary(ui, "预先授权", Some(Glyph::Link)) {
                                self.edit(experience::grant_form(h));
                            }
                        });
                    }
                });
            }
            4 => {
                ui.horizontal(|ui| {
                    let r = ui.allocate_space(egui::vec2(282., 35.)).1;
                    if tabs(
                        ui,
                        r,
                        "document-type",
                        &["全部", "本机笔记", "规则文件"],
                        &mut self.route.docs_tab,
                    ) {
                        self.filter_changed();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if primary(ui, "新建笔记", Some(Glyph::Plus)) {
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
                });
                self.snapshot_policy(ui);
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
