//! Local work method drafts, evidence and version-bound decisions.
use super::{pages::agents, *};
fn recipe(h: &Value, r: Option<&Value>) -> Form {
    let mut fields = vec![
        Choice("owner", "试用端", agents(h)),
        Line("recipe.title", "方法名称"),
        Line("recipe.keyword", "适用关键词"),
        Choice(
            "recipe.metric",
            "效果指标",
            names(&[("seconds", "耗时秒数"), ("rework", "返工次数")]),
        ),
        Body("recipe.steps", "实施步骤"),
        Body("recipe.verify", "验证方法"),
        Body("recipe.avoid", "不适用情形"),
    ];
    let p = if let Some(r) = r {
        json!({"action":"adopt","id":r["id"],"version":r["version"],"recipe":r["response"]["proposal"]})
    } else {
        fields.insert(
            0,
            Choice("project", "项目", options(&h["projects"], "name")),
        );
        json!({"action":"create"})
    };
    Form::new(
        "保存工作方法 · 仅供选定执行端试用",
        "work-methods",
        p,
        fields,
    )
}

fn copy_trial(h: &Value, source: &Value) -> Option<Form> {
    let mut form = recipe(h, None);
    let Choice(_, _, projects) = &mut form.fields[0] else {
        unreachable!()
    };
    projects.retain(|(id, _)| source["project"] != *id);
    if projects.is_empty() {
        return None;
    }
    form.title = "在其他项目试用".into();
    // Only fields visible in the editor may cross project boundaries.
    for key in ["title", "keyword", "steps", "verify", "avoid", "metric"] {
        form.p["recipe"][key] = source["recipe"][key].clone();
    }
    form.source_method = Some((text(&source["id"]).into(), text(&source["version"]).into()));
    Some(form)
}
fn current<'a>(view: &'a Value, id: &str, version: &str) -> Option<&'a Value> {
    items(&view["items"])
        .iter()
        .find(|m| m["id"] == id && m["version"] == version)
}
fn task_for<'a>(h: &'a Value, sample: &Value) -> Option<&'a Value> {
    let id = sample["task"].as_str()?;
    items(&h["tasks"])
        .iter()
        .find(|t| t["id"] == id && !text(&t["title"]).trim().is_empty())
}
fn complete(m: &Value, h: &Value) -> bool {
    items(&m["samples"])
        .iter()
        .all(|s| task_for(h, s).is_some())
}
fn outcome(s: &Value) -> &'static str {
    match text(&s["outcome"]) {
        "invalid" => "任务已变更",
        "failed" => "核验未通过",
        "missed" => "改善未达标",
        "pending" => "等待验收",
        "verified" => "已核验，未提供对照",
        "improved" => "验收通过",
        _ => "待同步",
    }
}
fn evidence(ui: &mut Ui, m: &Value, h: &Value) {
    let unit = if m["recipe"]["metric"] == "rework" {
        "次"
    } else {
        "秒"
    };
    for sample in items(&m["samples"]) {
        ui.push_id(text(&sample["task"]), |ui| {
            if let Some(t) = task_for(h, sample) {
                ui.collapsing(text(&t["title"]), |ui| {
                    ui.weak(format!(
                        "{} · {}",
                        label(text(&t["status"])),
                        text(&sample["actor"])
                    ));
                    for key in ["summary", "next_action"] {
                        if let Some(s) = t[key].as_str().filter(|s| !s.is_empty()) {
                            ui.label(s);
                        }
                    }
                });
            } else {
                ui.colored_label(colors(ui).warn, "任务信息待同步");
            }
            ui.horizontal_wrapped(|ui| {
                if let (Some(a), Some(b)) = (sample["baseline"].as_u64(), sample["actual"].as_u64())
                {
                    ui.label(format!("{a} → {b} {unit}"));
                }
                ui.label(outcome(sample));
            });
        });
    }
}
impl Screen {
    pub(in crate::window) fn missing_method_tasks(&self) -> bool {
        self.tools.results.get("work-methods").is_some_and(|view| {
            items(&view["items"])
                .iter()
                .any(|m| !complete(m, &self.snapshot.data["hub"]))
        })
    }
    pub(super) fn refresh_methods(&mut self, view: &Value) {
        if let Some(form) = &mut self.tools.form {
            if let Some((id, version)) = &form.source_method {
                form.source_changed = current(view, id, version).is_none();
            }
        }
        if let Some((_, ("work-methods", p))) = &self.confirm {
            if matches!(text(&p["action"]), "share" | "remove" | "retry" | "pause")
                && current(view, text(&p["id"]), text(&p["version"])).is_none()
            {
                self.confirm = None;
                self.messages.info("记录已变化，请重新核对。");
            }
        }
    }
    pub(in crate::window) fn share_review(
        &self,
        ui: &mut Ui,
        p: &Value,
        h: &Value,
        busy: bool,
        send: &mut Option<Action>,
    ) -> bool {
        let Some(m) = self
            .tools
            .results
            .get("work-methods")
            .and_then(|view| current(view, text(&p["id"]), text(&p["version"])))
            .filter(|m| {
                m["mode"] == "trial" && m["ready"] == true && !items(&m["samples"]).is_empty()
            })
        else {
            ui.colored_label(colors(ui).warn, "记录已变化，请重新核对。");
            return false;
        };
        egui::ScrollArea::vertical()
            .max_height(ui.ctx().content_rect().height() * 0.55)
            .show(ui, |ui| evidence(ui, m, h));
        if complete(m, h) {
            return true;
        }
        if ui
            .add_enabled(!busy, egui::Button::new("重新同步任务"))
            .clicked()
        {
            *send = Some(("state", json!({})));
        }
        false
    }
    pub(super) fn methods(&mut self, ui: &mut Ui, h: &Value, q: &str, send: &mut Option<Action>) {
        let Some(view) = self.tools.results.get("work-methods").cloned() else {
            section(ui, Glyph::Idea, "工作方法", None, |ui| {
                if ui.button("刷新").clicked() {
                    *send = Some(self.refresh(false));
                }
            });
            return;
        };
        let on = view["enabled"] == true;
        let active = view["learning"]["enabled"] == true;
        section(
            ui,
            Glyph::Idea,
            "工作方法",
            Some(items(&view["items"]).len()),
            |ui| {
                if on {
                    if primary(ui, "新增方法", Some(Glyph::Plus)) {
                        self.edit(recipe(h, None));
                    }
                    if ui.button("发起复盘").clicked() {
                        self.edit(Form::new(
                            "复盘 · 只填写允许交给复盘端的摘录",
                            "work-methods",
                            json!({"action":"review"}),
                            vec![
                                Choice("project", "项目", options(&h["projects"], "name")),
                                Choice("reviewer", "复盘端", agents(h)),
                                Body("excerpt_lines", "工作摘录，每行一条"),
                                Bool("dispatch", "派给指定端，下次查询时可见"),
                            ],
                        ));
                    }
                    if !active
                        && ui
                            .button(if view["automatic"] == true {
                                "关闭执行端复盘"
                            } else {
                                "开启执行端复盘"
                            })
                            .clicked()
                    {
                        self.confirm=Some(("切换执行端复盘。允许按摘要匹配已授权的摘录，执行端随交付提炼。验收后仅同项目原端试用。".into(),("work-methods",json!({"action":"toggle","enabled":true,"automatic":view["automatic"]!=true}))));
                    }
                }
                if ui
                    .button(if on {
                        "关闭方法试用"
                    } else {
                        "开启方法试用"
                    })
                    .clicked()
                {
                    self.confirm = Some((
                        if on {
                            "关闭方法试用"
                        } else {
                            "开启方法试用"
                        }
                        .into(),
                        ("work-methods", json!({"action":"toggle","enabled":!on})),
                    ));
                }
            },
        );
        if view["choices"].is_array() {
            card(ui, |ui| {
                record_header(
                    ui,
                    "trellis",
                    "工作经验助手",
                    if active { "ready" } else { "inactive" },
                );
                let current = &view["learning"]["profile"];
                if active {
                    if current.is_object() {
                        ui.label(format!(
                            "正在使用 {} · {}    {}",
                            text(&current["name"]),
                            text(&current["model"]),
                            text(&current["base_url"])
                        ));
                    }
                    if view["learning"]["paused"] == true || !current.is_object() {
                        ui.label("调用已暂停，请核对并重新选择模型。");
                    }
                    if view["learning"]["transfer"] != true {
                        ui.label("当前只复盘已验收任务。重新选择模型并确认后才会分析新派任务。");
                    }
                    let checks = &view["learning"]["checks"];
                    if view["learning"]["preflight"] == true {
                        ui.label(format!(
                            "交付前检查 · 待补查 {} · 补查后有回报 {} · 仍无依据 {} · 调用失败 {}",
                            checks["asked"].as_u64().unwrap_or(0),
                            checks["supplied"].as_u64().unwrap_or(0),
                            checks["unconfirmed"].as_u64().unwrap_or(0),
                            checks["failed"].as_u64().unwrap_or(0)
                        ));
                    }
                    let counts = &view["learning"]["counts"];
                    let stats = &view["learning"]["recognition_stats"];
                    if view["learning"]["recognition"] == true {
                        ui.label(format!(
                            "辅助识别 · 已核对 {} 项 · 失败 {} 项",
                            stats["checked"].as_u64().unwrap_or_default(),
                            stats["failed"].as_u64().unwrap_or_default()
                        ));
                    }
                    let n = |key: &str| counts[key].as_u64().unwrap_or(0);
                    if n("unavailable") > 0
                        || checks["unavailable"].as_u64().unwrap_or(0) > 0
                        || stats["unavailable"].as_u64().unwrap_or(0) > 0
                    {
                        ui.label(
                            "模型配置无效或未通过身份验证。请检查原客户端配置，停用后重新选择。",
                        );
                    }
                    ui.label(format!(
                        "近 7 天    等待 {}    已提炼 {}    跨场景建议 {}    复用线索 {}    跳过 {}    调用失败 {}",
                        n("pending") + n("running")+n("waiting")+n("searching"),
                        n("trial"),n("suggested"),
                        n("matched"),
                        n("skipped") + n("rejected")+n("abstained"),
                        n("failed")
                    ));
                    if ui.button("停用助手并清空队列").clicked() {
                        *send =
                            Some(("work-methods", json!({"action":"learning","enabled":false})));
                    }
                }
                ui.collapsing(if active{"更换模型与识别范围"}else{"选择模型与识别范围"},|ui|{
                let choices = items(&view["choices"]);
                let key = egui::Id::unique("recognition-opt-in");
                let mut recognition = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
                if ui
                    .checkbox(&mut recognition, "辅助识别任务、项目与规则冲突")
                    .changed()
                {
                    ui.data_mut(|d| d.insert_temp(key, recognition));
                }
                let extra = if recognition {
                    "额外发送开启后 Codex 新请求短句，每条最多附同工作区 4 条过滤后的旧请求。规则仅发送动作类别。每天最多 2 批，计入总限额。只给线索，不修改归属和原文。"
                } else {
                    ""
                };
                if recognition {
                    ui.weak(extra);
                }
                let ready = choices.iter().filter(|m| m["available"] == true).count();
                meta(ui,&[&format!("{} 个可用配置",ready),"仅核对本机配置"]);
                if ready == 0 {
                    if ui.link("管理模型").clicked(){self.visit(11,send);}
                }
                egui::ScrollArea::vertical().id_salt("learning_models").max_height(210.).show(ui,|ui|{
                    for m in choices{
                        let (model,name,base)=(text(&m["model"]),text(&m["name"]),text(&m["base_url"]));
                        if !match_query(q,&[model,name,base]){continue;}
                        ui.horizontal_wrapped(|ui|{
                            if current["id"]==m["id"] && view["learning"]["preflight"] == true && (view["learning"]["recognition"]==true)==recognition {ui.colored_label(colors(ui).success,"已选");}
                            else if m["available"]!=true {ui.weak(text(&m["reason"]));}
                            else if ui.button("选用").clicked(){
                                self.confirm=Some((format!("启用工作经验助手，使用 {name} 的 {model}？\n{base}\n新派任务会发送过滤后的任务摘要和本端方法原则。交付前还将对照启用后同项目原端最多 24 条已验收任务的过滤摘要，缺少证据时请原执行端补查一次。验收后会发送过滤后的摘要、执行回报、核验短句及适用方法。可能包含业务细节并产生费用。每 24 小时合计最多 12 次。只在原项目原端试用，不自动共享。切换将清空旧队列。{extra}"),("work-methods",json!({"action":"learning","enabled":true,"transfer":true,"recognition":recognition,"preflight":true,"id":m["id"],"revision":m["revision"]}))));
                            }
                            ui.strong(model);ui.label(name);ui.weak(base);
                        });
                    }
                });
                });
            });
        }
        if !on {
            card(ui, |ui| empty(ui, Glyph::Idea, "工作方法试用未开启"));
            return;
        }
        if items(&view["items"]).is_empty() && items(&view["reviews"]).is_empty() {
            card(ui, |ui| empty(ui, Glyph::Idea, "暂无可复用的方法"));
        }
        for r in items(&view["reviews"]) {
            card(ui, |ui| {
                title(
                    ui,
                    &format!("复盘  ·  {}", client_name(h, text(&r["reviewer"]))),
                );
                describe(ui, &r["excerpts"]);
                describe(ui, &r["response"]);
                if r["method"].is_null()
                    && r["response"]["proposal"].is_object()
                    && ui.button("编辑并采纳").clicked()
                {
                    self.edit(recipe(h, Some(r)))
                }
                if r["method"].is_null() && ui.button("移除复盘").clicked() {
                    self.confirm = Some((
                        "移除该复盘及摘录".into(),
                        (
                            "work-methods",
                            json!({"action":"dismiss","id":r["id"],"version":r["version"]}),
                        ),
                    ))
                }
            });
        }
        for m in items(&view["items"]) {
            let r = &m["recipe"];
            if !match_query(
                q,
                &[text(&r["title"]), text(&r["keyword"]), text(&r["steps"])],
            ) {
                continue;
            }
            ui.push_id(text(&m["id"]), |ui| {
                card(ui, |ui| {
                    title(ui, text(&r["title"]));
                    let mode = match text(&m["mode"]) {
                        "trial" => "试用中",
                        "shared" if m["ready"] == true => "已共享",
                        _ => "已暂停",
                    };
                    let project = items(&h["projects"])
                        .iter()
                        .find(|p| p["id"] == m["project"])
                        .map(|p| text(&p["name"]))
                        .unwrap_or("原项目");
                    ui.colored_label(
                        colors(ui).success,
                        format!(
                            "{project} · {} · {mode}    已核验（无对照）{}    达标 {}    待验收 {}",
                            text(&m["owner"]),
                            m["verified_uses"].as_u64().unwrap_or(0),
                            m["wins"].as_u64().unwrap_or(0),
                            m["pending"].as_u64().unwrap_or(0)
                        ),
                    );
                    for (key, n) in [
                        ("steps", "步骤"),
                        ("verify", "核验"),
                        ("avoid", "不适用情形"),
                    ] {
                        labeled_text(ui, n, text(&r[key]), colors(ui).body);
                    }
                    if let Some(plan) = r["transfer"].as_object() {
                        for (key, label) in [
                            ("when", "何时有用"),
                            ("principle", "可复用原则"),
                            ("boundary", "不能照搬"),
                        ] {
                            if let Some(s) = plan.get(key).and_then(Value::as_str) {
                                labeled_text(ui, label, s, colors(ui).body);
                            }
                        }
                    }
                    if ui.button("复制步骤与核验要求").clicked() {
                        self.messages.copy(
                            ui,
                            format!(
                                "{}\n{}\n{}",
                                text(&r["steps"]),
                                text(&r["verify"]),
                                text(&r["avoid"])
                            ),
                        )
                    }
                    if !items(&m["samples"]).is_empty() {
                        ui.collapsing("试用记录", |ui| evidence(ui, m, h));
                    }
                    if items(&h["projects"])
                        .iter()
                        .any(|p| p["id"] != m["project"])
                        && ui.button("在其他项目试用").clicked()
                    {
                        if let Some(form) = copy_trial(h, m) {
                            self.edit(form)
                        }
                    }
                    ui.horizontal_wrapped(|ui| {
                        for (op, name, ok) in [
                            (
                                "share",
                                "复核后共享给同项目",
                                m["mode"] == "trial" && m["ready"] == true,
                            ),
                            ("pause", "暂停", m["mode"] != "paused"),
                            (
                                "retry",
                                "重新试用",
                                m["mode"] == "paused"
                                    || (m["mode"] == "shared" && m["ready"] != true),
                            ),
                            ("remove", "永久移除方法和对照记录", true),
                        ] {
                            if ok && ui.button(name).clicked() {
                                self.confirm = Some((
                                    format!("{name} · {}", text(&r["title"])),
                                    (
                                        "work-methods",
                                        json!({"action":op,"id":m["id"],"version":m["version"]}),
                                    ),
                                ))
                            }
                        }
                    });
                })
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample_card() -> Value {
        json!({"id":"a","version":"1","project":"p1","owner":"codex","ready":true,
            "recipe":{"title":"核对预算","keyword":"核对预算","metric":"seconds","steps":"分币种核对",
                "verify":"总计一致","avoid":"未定汇率","transfer":{"when":"private context"}},
            "samples":[{"task":"t1","outcome":"improved"},{"task":"t2","outcome":"improved"}],
            "mode":"trial","wins":2,"round":3})
    }
    #[test]
    fn refreshing_preserves_cross_project_drafts_and_expires_old_decisions() {
        let h = json!({"projects":[{"id":"p1"},{"id":"p2"}]});
        let mut card = sample_card();
        let mut form = copy_trial(&h, &card).unwrap();
        assert!(copy_trial(&json!({"projects":[{"id":"p1"}]}), &card).is_none());
        form.p["project"] = json!("p2");
        form.p["owner"] = json!("workbuddy");
        form.p["recipe"]["title"] = json!("核对付款");
        form.p["recipe"]["metric"] = json!("rework");
        let draft = form.p.clone();
        assert!(!draft.to_string().contains("private context"));
        for key in ["id", "samples", "mode", "wins", "round", "version"] {
            assert!(draft.get(key).is_none())
        }
        let mut s = Screen::default();
        s.edit(form);
        for version in ["1", "2", "3"] {
            card["version"] = json!(version);
            s.display(
                "work-methods",
                json!({"action":"view"}),
                json!({"items":[card]}),
            );
            let f = s.tools.form.as_ref().unwrap();
            assert_eq!(f.p, draft);
            assert_eq!(f.source_changed, version != "1");
        }
        s.tools.form = None;
        for action in ["remove", "retry", "share", "pause"] {
            s.confirm = Some((
                "确认".into(),
                (
                    "work-methods",
                    json!({"action":action,"id":"a","version":"3"}),
                ),
            ));
            s.refresh_methods(&json!({"items":[card]}));
            assert!(s.confirm.is_some());
            s.refresh_methods(&json!({"items":[sample_card()]}));
            assert!(s.confirm.is_none());
        }
    }
    #[test]
    fn verification_without_comparison_is_neither_failure_nor_improvement() {
        for (key, expected) in [
            ("verified", "已核验，未提供对照"),
            ("missed", "改善未达标"),
            ("failed", "核验未通过"),
            ("pending", "等待验收"),
        ] {
            assert_eq!(outcome(&json!({"outcome":key})), expected);
        }
    }
    #[test]
    fn save_error_belongs_to_one_draft_and_one_input() {
        let mut s = Screen::default();
        s.edit(recipe(&Value::Null, None));
        s.failed("work-methods", "重复".into());
        assert!(s.messages.is_empty());
        let f = s.tools.form.as_mut().unwrap();
        assert_eq!(f.error(), Some("重复"));
        f.p["recipe"]["keyword"] = json!("新词");
        assert!(f.error().is_none());
        s.failed("work-methods", "重复".into());
        s.tools.form = None;
        s.edit(recipe(&Value::Null, None));
        assert!(s.tools.form.as_mut().unwrap().error().is_none());
    }
    #[test]
    fn share_waits_for_both_task_titles_and_exposes_the_matching_details() {
        let mut s = Screen::default();
        let m = sample_card();
        let p = json!({"id":"a","version":"1","action":"share"});
        s.display(
            "work-methods",
            json!({"action":"view"}),
            json!({"items":[m]}),
        );
        assert!(s.missing_method_tasks());
        let ctx = egui::Context::default();
        for full in [false, true] {
            let mut h = json!({"tasks":[{"id":"t1","title":"青荷单"}]});
            if full {
                h["tasks"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"id":"t2","title":"银杏单","summary":"已复核"}));
            }
            s.snapshot = Arc::new(Snapshot {
                data: json!({"hub":h}),
                ..Snapshot::default()
            });
            assert_eq!(s.missing_method_tasks(), !full);
            let mut action = None;
            let _ = ctx.run_ui(Default::default(), |ui| {
                assert_eq!(s.share_review(ui, &p, &h, false, &mut action), full);
            });
            assert!(action.is_none());
            if full {
                assert_eq!(task_for(&h, &m["samples"][1]).unwrap()["summary"], "已复核");
            }
        }
    }
}
