//! The project grant is independent of assistant selection and work methods.
//! Only a user gesture here can create it. Never use display labels as scope.
use super::*;
use crate::projects::book;
use trellis_local::project::Scope;

fn profile<'a>(state: &'a Value) -> Option<&'a Value> {
    items(&state["profiles"])
        .iter()
        .find(|p| p["id"] == state["grant"]["profile"])
}
fn destination(p: &Value) -> String {
    format!(
        "{} · {} · {}",
        if p["local"] == true {
            "本机地址"
        } else {
            "外部服务"
        },
        text(&p["name"]),
        text(&p["model"])
    )
}
fn area(d: &Value, scope: &Scope) -> String {
    let agent = if scope.agent == "*" {
        "全部内置来源"
    } else {
        client_name(&d["hub"], &scope.agent)
    };
    let name = match scope.project.as_str() {
        "*" => "所有已归组项目".to_owned(),
        "none" => "仅待整理".to_owned(),
        key => items(&d["project_views"])
            .iter()
            .find(|p| p["key"] == key)
            .map(project_label)
            .unwrap_or_else(|| "项目暂不可见".into()),
    };
    format!(
        "{}{} · {} · 24 小时内最多 {} 次",
        name,
        if scope.unassigned && scope.project != "none" {
            "和待整理"
        } else {
            ""
        },
        agent,
        scope.limit
    )
}
fn activate(p: &Value, scope: &Scope, external: bool, background: bool) -> Option<Value> {
    if !scope.valid() || (p["local"] != true && !external) || (scope.automatic && !background) {
        return None;
    }
    Some(
        json!({"action":"enable","epoch":"","profile":p["id"],"revision":p["revision"],"identity":p["identity"],
        "scope":scope,"consent":true,"local":p["local"],"external":external,"background":background}),
    )
}
fn tick(ui: &mut Ui, d: &mut Value, key: &str, label: &str) -> bool {
    let mut on = d[key] == true;
    ui.checkbox(&mut on, label);
    d[key] = json!(on);
    on
}
fn states(s: &Value) -> &'static str {
    let v = &s["view_suggestion"];
    if v["conflict"] == true {
        "有多个项目线索，需手动区分"
    } else if v["mixed"] == true {
        "可能涉及多个目标"
    } else if v["duplicate"] == true {
        "请求内容相同，请核对是否重复"
    } else if v["project"].is_number() {
        "有待核对的项目建议"
    } else if v["work"].is_number() {
        "可能接着之前的工作"
    } else if v["decision"].is_string() || v["next"].is_string() {
        "有待核对的原话"
    } else {
        match text(&s["view_review"]["state"]) {
            "checked" if v["topic"].is_string() => "有意图提示",
            "checked" => "没有足够依据提出建议",
            "running" => "正在核对",
            "failed" => "核对未成功",
            "ready" => "预览分析材料",
            _ => "",
        }
    }
}
impl Screen {
    pub(super) fn project_controls(&mut self, ui: &mut Ui, d: &Value, send: &mut Option<Action>) {
        let state = &d["view_model"];
        if d["hub"]["server"]["demo"] == true || state.is_null() {
            return;
        }
        let enabled = state["grant"].is_object();
        if enabled {
            let mut review = items(&d["sessions"])
                .iter()
                .filter(|s| {
                    let v = &s["view_suggestion"];
                    s["view_review"]["state"] == "failed"
                        || v.as_object()
                            .is_some_and(|fields| fields.keys().any(|k| k != "topic"))
                })
                .collect::<Vec<_>>();
            review.sort_by_key(|s| std::cmp::Reverse(stamp(&s["updated_at"])));
            if !review.is_empty() {
                ui.collapsing(
                    format!("智能建议待核对 · {} 条会话", review.len()),
                    |ui| {
                        for s in review {
                            ui.push_id(crate::projects::book::key(s), |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.weak(states(s));
                                    let name = text(&s["title"]);
                                    if link_button(
                                        ui,
                                        if name.is_empty() {
                                            "打开会话"
                                        } else {
                                            name
                                        },
                                    ) {
                                        self.open_session(text(&s["agent"]), text(&s["id"]), send);
                                    }
                                    meta(
                                        ui,
                                        &[
                                            text(&s["view_name"]),
                                            client_name(&d["hub"], text(&s["agent"])),
                                            &time(stamp(&s["updated_at"])),
                                        ],
                                    );
                                });
                            });
                        }
                    },
                );
            }
        }
        let label = if state["offline"] == true {
            "本机规则 · 模型设置暂不可用"
        } else if !enabled {
            "已关闭 · 仅用本机规则"
        } else if state["running"] == true {
            "正在分析"
        } else if state["grant"]["local"] == true {
            "已启用 · 本机地址"
        } else {
            "已启用 · 外部服务"
        };
        egui::CollapsingHeader::new(format!("智能项目理解  ·  {label}")).id_salt("project-consent").show(ui,|ui|{
            ui.label("模型只提出候选。Trellis 在本机比对请求和文件线索，由你决定是否关联、归组或记下。");
            if state["offline"]==true {
                ui.weak("本次未读取到授权状态，请检查配套的本机中枢。");
            }else if enabled{
                if let Some(p)=profile(state){
                    ui.label(strong(ui,&destination(p),14.));
                    ui.add(egui::Label::new(text(&p["base_url"])).wrap());
                }
                if let Ok(scope)=serde_json::from_value::<Scope>(state["grant"]["scope"].clone()){
                    ui.label(area(d,&scope));
                    ui.weak(format!("过去 24 小时已请求 {} 次。{}",state["used"],if scope.automatic{"新材料静置十分钟后自动核对。"}else{"仅在会话中预览后手动发送。"}));
                    if state["failed"]==true{
                        ui.colored_label(colors(ui).warn,"上次核对未成功。自动分析暂停，可在会话内预览后重试。");
                    }
                }
                let n=items(&d["sessions"]).iter().filter(|s|s["view_review"]["state"]=="ready").count();
                if n==0{ui.weak("当前范围没有可新核对的材料。已手动指定、存在冲突、暂停或无法安全摘录的会话会跳过。");}
                else{ui.weak(format!("有 {n} 条会话可预览。打开会话详情，展开「逐条预览」即可核对。"));}
                ui.label("旧会话只可逐条预览后发送。设置在本机持续生效。关闭会撤销授权并清除候选，已发出的内容无法收回，你确认的项目记录仍保留。");
                ui.horizontal_wrapped(|ui|{
                    if ui.button("关闭并清除模型候选").clicked(){
                        *send=Some(("project-model",json!({"action":"disable","epoch":state["grant"]["epoch"]})));
                    }
                    if link_button(ui,"查看最新结果"){*send=Some(("state",json!({})));}
                });
            }else{
                self.select_project_model(ui,d,state);
            }
            if link_button(ui,"管理模型配置"){self.visit(11,send);}
            if d["local"]["tracking"]["book"]["dismissed"].as_object().is_some_and(|m|!m.is_empty()) && link_button(ui,"恢复所有项目忽略的建议"){
                self.confirm=Some(("恢复之前忽略的项目建议？".into(),("project-book",json!({"action":"restore-hints","revision":d["local"]["tracking"]["revision"]}))));
            }
        });
    }

    fn select_project_model(&mut self, ui: &mut Ui, d: &Value, state: &Value) {
        let profiles = items(&state["profiles"]);
        if profiles.is_empty() {
            ui.weak("尚无可用模型。可在助手设置里新增配置，回到这里单独授权。聊天授权不会同时开启项目理解。");
            return;
        }
        let id = ui.scope_id().with("model-options");
        let mut form = ui
            .data_mut(|v| v.get_temp::<Value>(id))
            .unwrap_or_else(|| json!({"project":"none","limit":3}));
        Choice(
            "profile",
            "使用已有模型",
            profiles
                .iter()
                .map(|p| (text(&p["id"]).to_owned(), destination(p)))
                .collect(),
        )
        .draw(ui, &mut form);
        if let Some(p) = profiles.iter().find(|p| p["id"] == form["profile"]) {
            ui.add(egui::Label::new(text(&p["base_url"])).wrap());
            let mut projects = names(&[("none", "仅待整理"), ("*", "所有已归组项目")]);
            projects.extend(
                items(&d["project_views"])
                    .iter()
                    .filter(|p| !matches!(text(&p["kind"]), "unassigned" | "solo"))
                    .map(|p| (text(&p["key"]).to_owned(), project_label(p))),
            );
            let visible = projects.iter().any(|(k, _)| form["project"] == *k);
            Choice("project", "允许分析的项目", projects).draw(ui, &mut form);
            let pending = form["project"] == "none"
                || tick(
                    ui,
                    &mut form,
                    "pending",
                    "也允许使用待整理会话，对照项目时需要",
                );
            let mut agents = names(&[("*", "全部内置来源")]);
            agents.extend(
                trellis_local::clients::BUILTINS
                    .iter()
                    .map(|a| (a.id.clone(), a.name.clone())),
            );
            Choice("agent", "允许使用的来源", agents).draw(ui, &mut form);
            let mut limit = form["limit"].as_u64().unwrap_or(3) as u8;
            ui.add(egui::Slider::new(&mut limit, 1..=12).text("24 小时内请求上限"));
            form["limit"] = json!(limit);
            let auto = tick(ui, &mut form, "auto", "后台核对授权后的新工作");
            let scope = Scope {
                project: text(&form["project"]).to_owned(),
                unassigned: pending,
                agent: text(&form["agent"]).to_owned(),
                automatic: auto,
                limit,
            };
            let check = json!([p["identity"], p["revision"], scope]);
            if form["check"] != check {
                form["external"] = json!(false);
                form["background"] = json!(false);
                form["check"] = check;
            }
            ui.weak("仅发送少量用户原话及有无共同文件、同目录、提及和已归组等标记。原话仍可能含业务信息。不会附带会话编号、完整路径、文件内容或项目笔记。旧材料逐条核对。");
            let external = if p["local"] == true {
                ui.weak("本机地址也可能由代理转发。请先确认该服务的数据去向。");
                false
            } else {
                ui.colored_label(
                    colors(ui).warn,
                    "其他设备或云端能看到明文，可能保存内容或产生费用。",
                );
                tick(
                    ui,
                    &mut form,
                    "external",
                    "我单独允许将所选范围的摘录发给此外部服务",
                )
            };
            let background = auto
                && tick(
                    ui,
                    &mut form,
                    "background",
                    "我允许新材料静置十分钟后自动发送，无需逐条预览",
                );
            if let Some(payload) = activate(p, &scope, external, background).filter(|_| visible) {
                if ui.button("核对并启用").clicked() {
                    let note = if auto {
                        "新工作可自动发送。"
                    } else {
                        "每条需预览后手动发送。"
                    };
                    self.confirm=Some((format!("允许项目理解持续使用「{}」？\n{}\n{}\n{}历史材料仍需逐条确认。可在这里随时撤回。",destination(p),text(&p["base_url"]),area(d,&scope),note),
                        ("project-model",payload)));
                    form = json!({"project":"none","limit":3});
                }
            } else {
                ui.weak("请先选择有效范围并核对以上授权。");
            }
        }
        ui.data_mut(|v| v.insert_temp(id, form));
    }

    pub(super) fn review_link(&mut self, ui: &mut Ui, s: &Value, send: &mut Option<Action>) {
        let name = states(s);
        if !name.is_empty() && link_button(ui, &format!("智能项目理解 · {name}")) {
            self.open_session(text(&s["agent"]), text(&s["id"]), send);
        }
    }
    pub(in crate::window) fn connect_project_session(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        s: &Value,
        send: &mut Option<Action>,
    ) {
        if s["child"] == true
            || s["forwarded"] == true
            || !text(&s["routine"]).is_empty()
            || text(&s["id"]).is_empty()
            || text(&s["view_project"]).is_empty()
            || crate::records::is_task_reference(s)
        {
            return;
        }
        let current = book::key(s);
        let revision = &d["local"]["tracking"]["revision"];
        if !d["local"]["tracking"]["book"]["edges"][&current].is_null() {
            if link_button(ui, "解除我确认的接续") {
                *send = Some((
                    "project-book",
                    json!({"action":"edge","revision":revision,"current":current,"earlier":""}),
                ));
            }
            return;
        }
        if !link_button(ui, "选择之前的会话建立接续") {
            return;
        }
        let mut choices = vec![];
        let at = stamp(&s["updated_at"]);
        for row in items(&d["sessions"]) {
            let then = stamp(&row["updated_at"]);
            if then <= 0
                || then >= at
                || row["child"] == true
                || row["forwarded"] == true
                || !text(&row["routine"]).is_empty()
                || text(&row["id"]).is_empty()
                || text(&row["view_project"]).is_empty()
                || crate::records::is_task_reference(row)
                || book::key(row) == current
            {
                continue;
            }
            let name = format!(
                "{} · {} · {} · {}",
                time(then),
                client_name(&d["hub"], text(&row["agent"])),
                text(&row["view_name"]),
                text(&row["title"])
            );
            choices.push((
                row["view_project"] != s["view_project"],
                std::cmp::Reverse(then),
                book::key(row),
                name,
            ));
        }
        if choices.is_empty() {
            self.messages.success("没有可选的更早会话");
            return;
        }
        choices.sort();
        self.edit(Form::new(
            "确认工作接续 · 只在本机建立联系，项目归属不变",
            "project-book",
            json!({"action":"edge","current":current,"revision":revision,"earlier":""}),
            vec![Choice(
                "earlier",
                "接着哪条会话进行？同一项目排在前面",
                choices.into_iter().map(|(_, _, a, b)| (a, b)).collect(),
            )],
        ));
    }

    pub(in crate::window) fn project_suggestion(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        s: &Value,
        send: &mut Option<Action>,
    ) {
        let review = &s["view_review"];
        let state = &d["view_model"];
        let Some(p) = profile(state) else { return };
        if review.is_null() {
            return;
        }
        let name = states(s);
        let v = &s["view_suggestion"];
        ui.separator();
        ui.label(strong(ui, &format!("智能项目理解 · {name}"), 15.));
        let revision = &d["local"]["tracking"]["revision"];
        let peers = items(&d["sessions"]);
        if review["state"] == "checked" {
            ui.weak("以下为模型候选，归属、任务状态和项目记录均未改变。");
            if let Some(t) = v["topic"].as_str() {
                ui.label(format!("可能的意图 · {t}"));
            }
            for (field, title) in [("decision", "可能的决定"), ("next", "可能的下一步")]
            {
                if let Some(line) = v[field].as_str() {
                    ui.label(format!("{title} · {line}"));
                }
            }
            if let Some(reason) = v["reason"].as_str() {
                ui.label(format!("本机核对 · {reason}"));
            }
            if let Some(row) = v["work"].as_u64().and_then(|n| peers.get(n as usize)) {
                ui.horizontal_wrapped(|ui|{
                    ui.weak("可能接续自");
                    if link_button(ui,text(&row["title"])){self.open_session(text(&row["agent"]),text(&row["id"]),send);}
                    if ui.button("确认接续").clicked(){
                        *send=Some(("project-book",json!({"action":"edge","current":book::key(s),"earlier":book::key(row),"revision":revision})));
                    }
                });
            }
            if let Some(row) = v["project"].as_u64().and_then(|n| peers.get(n as usize)) {
                if let Some(group) = items(&d["project_views"])
                    .iter()
                    .find(|g| g["id"] == row["view_project"])
                {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!("可能属于「{}」", project_label(group)));
                        if link_button(ui, "查看依据会话") {
                            self.open_session(text(&row["agent"]), text(&row["id"]), send);
                        }
                        if ui.button("核对并调整归属").clicked() {
                            self.edit_session_project(d, s);
                            if let Some(form) = self.tools.form.as_mut() {
                                form.p["target"] = group["key"].clone();
                            }
                        }
                    });
                }
            }
            if link_button(ui, "忽略本次建议") {
                *send = Some((
                    "project-book",
                    json!({"action":"dismiss","revision":revision,"evidence":review["evidence"]}),
                ));
            }
        }
        if state["running"] == true && link_button(ui, "查看最新结果") {
            *send = Some(("state", json!({})));
        }
        let sent = matches!(text(&review["state"]), "checked" | "running");
        ui.push_id(text(&review["subject"]), |ui| {
            ui.collapsing(
                if sent {
                    "查看本次分析材料"
                } else {
                    "逐条预览 · 展开不会发送"
                },
                |ui| {
                    ui.label(destination(p));
                    ui.add(egui::Label::new(text(&p["base_url"])).wrap());
                    ui.label("本次用户原话");
                    let q = &review["query"];
                    for t in items(&q["current"]) {
                        ui.label(text(t));
                    }
                    for (i, prior) in items(&q["prior"]).iter().enumerate() {
                        let flags = [
                            ("anchored", "已归组"),
                            ("same_directory", "同目录"),
                            ("shared_work", "共用工作文件"),
                            ("mentioned", "提及过"),
                        ]
                        .map(|(k, n)| format!("{n}{}", if prior[k] == true { " ✓" } else { " ×" }))
                        .join(" · ");
                        ui.weak(format!("对照 {} · {}", i + 1, flags));
                        for t in items(&prior["text"]) {
                            ui.label(text(t));
                        }
                    }
                    if sent {
                        return;
                    }
                    if p["local"] != true {
                        ui.colored_label(
                            colors(ui).warn,
                            "外部服务能看到上列原话和标记，请核对后再发送。",
                        );
                    }
                    if state["running"] == true {
                        ui.weak("已有材料正在核对，请稍后再试。");
                        return;
                    }
                    if state["used"].as_u64() >= state["grant"]["scope"]["limit"].as_u64() {
                        ui.weak("已达到过去 24 小时的请求上限。");
                        return;
                    }
                    if ui
                        .button(if review["state"] == "failed" {
                            "重新发送这一组"
                        } else {
                            "仅发送以上材料"
                        })
                        .clicked()
                    {
                        self.confirm = Some((
                            format!(
                                "将以上摘录和标记发送至「{}」？\n{}\n模型只能提出候选。",
                                destination(p),
                                text(&p["base_url"])
                            ),
                            ("state", json!({"project_preview":review["token"]})),
                        ));
                    }
                },
            );
        });
        ui.separator();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn configuration_needs_explicit_separate_consent_and_background_opt_in() {
        let mut s = Scope {
            agent: "*".into(),
            project: "none".into(),
            unassigned: true,
            limit: 2,
            automatic: false,
        };
        let remote = json!({"id":"p","local":false});
        let local = json!({"id":"p","local":true});
        assert!(activate(&remote, &s, false, false).is_none());
        assert!(activate(&local, &s, false, false).is_some());
        assert_eq!(
            activate(&remote, &s, true, false).unwrap()["scope"]["automatic"],
            false
        );
        s.automatic = true;
        assert!(
            activate(&remote, &s, true, false).is_none()
                && activate(&local, &s, false, false).is_none()
        );
        assert!(activate(&remote, &s, true, true).is_some());
    }
}
