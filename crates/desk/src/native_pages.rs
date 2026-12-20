//! Local workspace panels. Keep review, activation and deletion as separate choices.
use super::*;
pub(super) fn agents(h: &Value) -> Options {
    items(&h["agents"])
        .iter()
        .filter(|a| trellis_local::supports_mcp(text(&a["id"])) && a["id"] == a["kind"])
        .map(|a| (text(&a["id"]).into(), text(&a["name"]).into()))
        .collect()
}
fn mapping(name: &str, path: &Value, plan: &Value) -> Form {
    let cols = items(&plan["columns"]);
    let mut fields = vec![
        Line("profile.name", "来源名称"),
        Choice(
            "profile.mode",
            "记录用途",
            names(&[
                ("sessions", "会话"),
                ("tasks", "任务"),
                ("memories", "记忆"),
            ]),
        ),
    ];
    for (key, title) in [
        ("profile.fields.title", "标题"),
        ("profile.fields.id", "记录编号"),
        ("profile.fields.session", "会话编号"),
        ("profile.fields.updated", "更新时间"),
        ("profile.fields.state", "执行状态"),
        ("profile.fields.workspace", "项目目录"),
        ("profile.fields.detail", "内容摘要"),
    ] {
        if cols.is_empty() {
            fields.push(Line(key, title))
        } else {
            let mut opts = names(&[("", "不导入")]);
            opts.extend(cols.iter().map(|c| (text(c).into(), text(c).into())));
            fields.push(Choice(key, title, opts));
        }
    }
    let profile = json!({"name":name,"path":path,"kind":plan["kind"],"list":plan["list"],"mode":plan["mode"],"fields":plan["fields"]});
    Form::new(
        "字段映射 · 先预览，再保存",
        "source-preview",
        json!({"profile":profile}),
        fields,
    )
}
fn profile(info: Option<&Value>) -> Form {
    let mut p = json!({});
    if let Some(m) = info {
        for k in ["id", "name", "revision", "model", "base_url"] {
            p[k] = m[k].clone()
        }
    }
    Form::new(
        "模型配置 · 保存后另行授权",
        "manager-profile-save",
        p,
        vec![
            Line("name", "名称"),
            Line("model", "模型"),
            Line("base_url", "服务地址"),
            Line("api_key", "API Key · 不在记录中展示"),
        ],
    )
}
fn upkeep(existing: Option<&Value>) -> Form {
    let mut p = existing
        .cloned()
        .unwrap_or_else(|| json!({"id":uuid::Uuid::new_v4().to_string(),"days":30,"refs":[]}));
    p["action"] = json!("save");
    Form::new(
        "维护与定期复核",
        "upkeep",
        p,
        vec![
            Line("title", "名称"),
            Choice(
                "kind",
                "类型",
                names(&[
                    ("project", "项目"),
                    ("site", "网站"),
                    ("server", "服务器"),
                    ("service", "服务"),
                    ("process", "流程"),
                    ("other", "其他"),
                ]),
            ),
            Line("owner", "负责人"),
            Line("agent", "执行端"),
            Line("last", "上次复核 YYYY-MM-DD"),
            Number("days", "复核周期（天）"),
            Choice(
                "state",
                "状态",
                names(&[
                    ("active", "维护中"),
                    ("paused", "暂停"),
                    ("archived", "归档"),
                    ("ignored", "忽略"),
                ]),
            ),
            Body("note", "备注"),
        ],
    )
}
impl Screen {
    pub(in crate::window) fn more(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        q: &str,
        send: &mut Option<Action>,
    ) {
        let h = &d["hub"];
        match self.page {
            6 => self.projects(ui, d, q, send),
            7 => self.artifacts(ui, q, send),
            8 => self.methods(ui, h, q, send),
            9 => self.capabilities(ui, d, q, send),
            10 => self.discovery(ui, d, send),
            11 => self.manager(ui, h, send),
            12 => self.review(ui, d, q, send),
            13 => self.audit(ui, d, q, send),
            _ => (),
        }
    }
    fn projects(&mut self, ui: &mut Ui, d: &Value, q: &str, send: &mut Option<Action>) {
        relation_hints(ui, d, q, "project");
        let h = &d["hub"];
        ui.horizontal(|ui| {
            if action(ui, "新建项目") {
                self.edit(Form::new(
                    "新建项目",
                    "new-project",
                    json!({}),
                    vec![Line("name", "名称"), Body("description", "说明")],
                ))
            }
            if ui.button("新增维护项").clicked() {
                self.edit(upkeep(None))
            }
        });
        ui.heading("待处理建议");
        let mut pending = 0;
        for entry in items(&h["inbox"])
            .iter()
            .filter(|e| e["status"] == "pending")
        {
            if !match_query(q, &[text(&entry["title"]), text(&entry["summary"])]) {
                continue;
            }
            pending += 1;
            card(ui, |ui| {
                ui.strong(text(&entry["title"]));
                ui.label(text(&entry["summary"]));
                if let Some(detail) = entry["detail"].as_str() {
                    ui.label(detail);
                }
                describe(ui, &entry["evidence"]);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("采纳").clicked() {
                        let mut choices = options(&h["projects"], "name");
                        if choices.is_empty() {
                            choices.push(("".into(), "默认项目".into()))
                        }
                        self.edit(Form::new(
                            "采纳建议",
                            "resolve",
                            json!({"id":entry["id"],"accepted":true}),
                            vec![Choice("project_id", "项目", choices)],
                        ))
                    }
                    if ui.button("不采纳").clicked() {
                        self.confirm = Some((
                            "不采纳该建议".into(),
                            ("resolve", json!({"id":entry["id"],"accepted":false})),
                        ))
                    }
                });
            });
        }
        if pending == 0 {
            ui.colored_label(MUTED, "暂无匹配的待处理建议");
        }
        ui.heading("项目进展");
        for p in items(&h["projects"]) {
            if !match_query(q, &[text(&p["name"]), text(&p["description"])]) {
                continue;
            }
            let rows: Vec<_> = items(&h["tasks"])
                .iter()
                .filter(|t| t["project_id"] == p["id"])
                .collect();
            let count = |status: &str| rows.iter().filter(|t| t["status"] == status).count();
            card(ui, |ui| {
                ui.strong(text(&p["name"]));
                ui.label(text(&p["description"]));
                ui.label(format!(
                    "待办 {}    执行中 {}    待验收 {}    已完成 {}",
                    count("todo"),
                    count("doing"),
                    count("review"),
                    count("done")
                ));
                if ui.button("进入项目任务").clicked() {
                    self.tools.project = text(&p["id"]).into();
                    self.tools.status.clear();
                    self.page = 1;
                    self.query.clear();
                }
            });
        }
        ui.heading("维护与复核");
        for r in items(&d["local"]["upkeep"]) {
            if !match_query(q, &[text(&r["title"]), text(&r["note"])]) {
                continue;
            }
            card(ui, |ui| {
                ui.strong(text(&r["title"]));
                ui.label(format!(
                    "上次复核 {}   ·   每 {} 天   ·   {}",
                    text(&r["last"]),
                    r["days"],
                    text(&r["owner"])
                ));
                ui.label(text(&r["note"]));
                if ui.button("编辑维护项").clicked() {
                    self.edit(upkeep(Some(r)))
                }
                if ui.button("记录复核").clicked() {
                    self.edit(Form::new("记录本次复核","upkeep",json!({"action":"check","id":r["id"],"updated":r["updated"],"date":chrono::Local::now().format("%Y-%m-%d").to_string(),"days":r["days"],"state":r["state"]}),vec![Line("date","日期"),Number("days","下次复核间隔"),Body("note","复核结论")]))
                }
                ui.collapsing("历次复核", |ui| describe(ui, &r["history"]));
            });
        }
        let _ = send;
    }
    fn artifacts(&mut self, ui: &mut Ui, q: &str, send: &mut Option<Action>) {
        if action(ui, "盘点交付物") {
            *send = Some(("artifacts", json!({})))
        }
        let Some(view) = self.tools.results.get("artifacts") else {
            ui.label("仅盘点来源引用和已授权项目中的文件。");
            return;
        };
        if view["truncated"] == true {
            ui.colored_label(AMBER, "部分来源未完整扫描");
        }
        let selected = &mut self.tools.files;
        ui.horizontal_wrapped(|ui|{
            ui.strong(format!("已选 {} 项",selected.len()));
            if ui.button("清空").clicked(){selected.clear()}
            if selected.len()>=2 && ui.button("比对版本").clicked(){*send=Some(("artifact-compare",json!({"files":selected})))}
            if selected.len()==2 && ui.button("查看差异").clicked(){*send=Some(("artifact-diff",json!({"files":selected})))}
            if !selected.is_empty(){
                for (op,name) in [("trace","查明用途"),("archive","整理归档"),("discard","申请删除")]{
                    if ui.button(name).clicked(){self.confirm=Some((format!("向原端派单 · {name} · 共 {} 个文件。请核对范围，Trellis 不会直接删除文件。",selected.len()),
                        ("artifact-dispatch",json!({"files":selected,"checked_at":view["checked_at"],"purpose":op}))))}
                }
            }
        });
        let mut count = 0;
        for f in items(&view["items"]) {
            if !match_query(q, &[text(&f["name"]), text(&f["path"]), text(&f["owner"])]) {
                continue;
            }
            count += 1;
            if count > self.limit.max(40) {
                continue;
            }
            card(ui, |ui| {
                let reference =
                    json!({"id":f["id"],"stamp":f["stamp"],"revision":f["document"]["revision"]});
                let mut checked = selected.contains(&reference);
                if ui.checkbox(&mut checked, text(&f["name"])).changed() {
                    if checked {
                        selected.push(reference)
                    } else {
                        selected.retain(|x| x != &reference)
                    }
                }
                ui.colored_label(MUTED, text(&f["path"]));
                ui.label(format!(
                    "{}   {}   {}",
                    text(&f["owner"]),
                    time(stamp(&f["modified_at"])),
                    text(&f["reason"])
                ));
                ui.horizontal_wrapped(|ui| {
                    if ui.button("定位文件").clicked() {
                        *send = Some(("artifact-reveal", json!({"id":f["id"]})))
                    }
                    if ui
                        .button(if f["kept"] == true {
                            "取消保留"
                        } else {
                            "标为保留"
                        })
                        .clicked()
                    {
                        *send = Some((
                            "artifact-keep",
                            json!({"id":f["id"],"stamp":f["stamp"],"expected":f["kept"]}),
                        ))
                    }
                });
                ui.collapsing("交付依据", |ui| describe(ui, &f["sources"]));
            });
        }
        if count > self.limit.max(40) && ui.button("继续加载文件").clicked() {
            self.limit = self.limit.max(40) + 40
        }
    }
    fn capabilities(&mut self, ui: &mut Ui, d: &Value, q: &str, send: &mut Option<Action>) {
        let c = &d["capabilities"];
        ui.horizontal_wrapped(|ui| {
            if action(ui, "重新盘点") {
                *send = Some(("capability-scan", json!({})))
            }
            if d["hub"]["server"]["demo"] == false && ui.button("添加项目目录").clicked() {
                self.edit(Form::new(
                    "登记目录供本机盘点",
                    "capability-project",
                    json!({}),
                    vec![
                        Choice("id", "项目", options(&d["hub"]["projects"], "name")),
                        Line("path", "完整路径"),
                    ],
                ))
            }
        });
        if let Some(roots) = c["roots"].as_object() {
            for (id, path) in roots {
                ui.horizontal(|ui| {
                    ui.label(text(path));
                    if ui.button("解除关联").clicked() {
                        self.confirm = Some((
                            "停止盘点此目录，保留原文件".into(),
                            (
                                "capability-project",
                                json!({"remove":true,"id":id,"path":path}),
                            ),
                        ))
                    }
                });
            }
        }
        ui.collapsing("来源和变更历史", |ui| {
            describe(ui, &c["sources"]);
            describe(ui, &c["events"]);
        });
        for e in items(&c["items"]) {
            if !match_query(q, &[text(&e["agent"]), text(&e["name"]), text(&e["kind"])]) {
                continue;
            }
            card(ui, |ui| {
                ui.strong(text(&e["name"]));
                ui.colored_label(
                    MUTED,
                    format!(
                        "{}   {}   {}",
                        text(&e["agent"]),
                        text(&e["kind"]),
                        text(&e["version"])
                    ),
                );
                describe(ui, &e["problems"]);
                let rule = &c["rules"][text(&e["id"])];
                ui.horizontal_wrapped(|ui|{
                    if ui.button("保护与提醒").clicked(){
                        let expected=if rule.is_object(){rule.clone()}else{json!({})};
                        self.edit(Form::new("能力设置","capability-rule",json!({"id":e["id"],"rule":expected,"expected":expected}),vec![Bool("rule.protect","保护该能力"),Bool("rule.mute","静默"),Line("rule.aliases","别名")]))
                    }
                    for (op,name) in [("check","核查"),("update","检查更新")]{
                        if ui.button(name).clicked(){
                            self.confirm=Some((format!("派给 {} · {name}「{}」",text(&e["agent"]),text(&e["name"])),("capability-dispatch",json!({"id":e["id"],"action":op,"mode":e["mode"],"version":e["version"],"fingerprint":e["fingerprint"]}))));
                        }
                    }
                });
            });
        }
    }

    fn discovery(&mut self, ui: &mut Ui, d: &Value, send: &mut Option<Action>) {
        ui.horizontal(|ui| {
            ui.label("来源名称");
            ui.text_edit_singleline(&mut self.tools.source);
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("文件或目录");
            ui.text_edit_singleline(&mut self.tools.path);
            if ui.button("查找记录").clicked() {
                *send = Some((
                    "source-search",
                    json!({"path":self.tools.path,"name":self.tools.source}),
                ))
            }
            if action(ui, "检查文件") {
                *send = Some(("source-inspect", json!({"path":self.tools.path})))
            }
        });
        if let Some(search) = self.tools.results.get("source-search") {
            ui.collapsing(
                format!("候选文件   {}", items(&search["files"]).len()),
                |ui| {
                    for f in items(&search["files"]) {
                        if ui.button(text(&f["path"])).clicked() {
                            self.tools.path = text(&f["path"]).into();
                            *send = Some(("source-inspect", json!({"path":f["path"]})))
                        }
                    }
                },
            );
        }
        if let Some(data) = self.tools.results.get("source-inspect").cloned() {
            ui.colored_label(MUTED, text(&data["path"]));
            for p in items(&data["plans"]) {
                if ui
                    .button(format!(
                        "设置字段   ·   {}    {}",
                        text(&p["list"]),
                        text(&p["mode"])
                    ))
                    .clicked()
                {
                    self.edit(mapping(&self.tools.source, &data["path"], p))
                }
            }
        }
        if let Some(result) = self.tools.results.get("source-preview").cloned() {
            card(ui, |ui| {
                let profile = &result["profile"];
                ui.strong(format!(
                    "{}   ·   {}",
                    text(&profile["name"]),
                    text(&profile["path"])
                ));
                ui.label(format!(
                    "{} 个会话   {} 个任务   {} 条记忆",
                    result["sessions"], result["tasks"], result["memories"]
                ));
                describe(ui, &result["titles"]);
                if action(ui, "保存映射") {
                    *send = Some(("source-save", json!({"profile":profile})))
                }
            });
        }
        ui.heading("已配置映射");
        for m in items(&d["mappings"]) {
            let p = &m["profile"];
            card(ui, |ui| {
                ui.strong(text(&p["name"]));
                ui.label(text(&p["path"]));
                if let Some(error) = m["error"].as_str() {
                    ui.colored_label(AMBER, error);
                }
                if ui.button("调整字段").clicked() {
                    self.edit(mapping(text(&p["name"]), &p["path"], p))
                }
                if ui.button("移除").clicked() {
                    self.confirm = Some((
                        "移除映射，保留原文件".into(),
                        ("source-remove", json!({"id":m["id"]})),
                    ))
                }
            });
        }
    }
    fn manager(&mut self, ui: &mut Ui, h: &Value, send: &mut Option<Action>) {
        if h["server"]["demo"] != false {
            ui.label("演示环境不连接外部模型。");
            return;
        }
        ui.horizontal(|ui| {
            if action(ui, "读取模型设置") {
                *send = Some(("manager-info", json!({})))
            }
            if ui.button("新增模型").clicked() {
                self.edit(profile(None))
            }
        });
        ui.colored_label(MUTED, "只有确认的问题和逐次批准的工具结果会发给所选模型。");
        if let Some(info) = self.tools.results.get("manager-info").cloned() {
            for m in items(&info["profiles"]) {
                card(ui, |ui| {
                    ui.strong(format!("{}    {}", text(&m["name"]), text(&m["model"])));
                    ui.label(text(&m["base_url"]));
                    ui.horizontal_wrapped(|ui|{
                        if ui.button("编辑配置").clicked(){self.edit(profile(Some(m)))}
                        let trusted=m["trusted"]==true;
                        if m["configured"]==true&&ui.button(if trusted{"撤销使用授权"}else{"启用模型"}).clicked(){
                            self.confirm=Some((format!("{} · {}",if trusted{"撤销授权"}else{"允许使用该服务"},text(&m["base_url"])),("manager-trust",json!({"identity":m["identity"],"trusted":!trusted}))))
                        }
                        if trusted&&action(ui,"提问"){
                            self.edit(Form::new(format!("发送到 {}",text(&m["base_url"])),"manager-ask",json!({"model":m["model"],"profile_id":m["id"],"identity":m["identity"]}),vec![Body("question","问题")]))
                        }
                        if m["id"]!="hub"&&ui.button("移除配置").clicked(){self.confirm=Some(("移除该模型配置和已保存的密钥".into(),("manager-profile-remove",json!({"id":m["id"],"revision":m["revision"]}))))}
                    });
                });
            }
        }
        if let Some(reply) = self.tools.results.get("manager-ask") {
            if let Some(answer) = reply["reply"].as_str() {
                ui.label(answer);
            }
            if reply["ticket"].is_string() {
                ui.heading("模型请求使用本地资料");
                let mut results = Vec::new();
                for c in items(&reply["calls"]) {
                    ui.label(format!("{}   {}", text(&c["name"]), c["args"]));
                    let preview = tool_response(&self.snapshot.data, c);
                    ui.label(&preview);
                    results.push(preview);
                }
                if ui.button("取消本轮").clicked() {
                    *send = Some(("manager-cancel", json!({"ticket":reply["ticket"]})))
                }
                if action(ui, "发送以上结果") {
                    let mut p = reply["continuation"].clone();
                    p["results"] = json!(results);
                    *send = Some(("manager-ask", p));
                }
            }
        }
    }
    fn review(&mut self, ui: &mut Ui, d: &Value, q: &str, send: &mut Option<Action>) {
        ui.horizontal_wrapped(|ui| {
            if d["hub"]["server"]["demo"] == false {
                if action(ui, "补查记录") {
                    *send = Some(("review-rescan", json!({"sessions":[]})))
                }
                if ui.button("回看依据").clicked() {
                    *send = Some(("review-evidence", json!({})))
                }
            }
        });
        ui.heading("执行与计划");
        for j in items(&d["jobs"]) {
            if !match_query(q, &[text(&j["agent"]), text(&j["title"]), text(&j["name"])]) {
                continue;
            }
            ui.collapsing(
                format!(
                    "{}    {}    {}",
                    text(&j["agent"]),
                    j["title"].as_str().unwrap_or(text(&j["name"])),
                    label(text(&j["state"]))
                ),
                |ui| describe(ui, j),
            );
        }
        ui.heading("历史工作");
        for r in items(&d["review"]["items"]) {
            if !match_query(q, &[text(&r["agent"]), text(&r["title"]), text(&r["day"])]) {
                continue;
            }
            ui.collapsing(
                format!(
                    "{}   {}    {}",
                    text(&r["day"]),
                    text(&r["agent"]),
                    text(&r["title"])
                ),
                |ui| {
                    describe(ui, r);
                    if r["desk_ref"].is_string() {
                        self.dispatch(ui, r, text(&r["agent"]), &d["hub"])
                    }
                },
            );
        }
        ui.collapsing("活动汇总", |ui| describe(ui, &d["activity"]));
    }
    pub(in crate::window) fn order_buttons(
        &mut self,
        ui: &mut Ui,
        o: &Value,
        send: &mut Option<Action>,
    ) {
        let status = text(&o["status"]);
        let name = text(&o["target"]["name"]);
        let cap = !o["target"]["goal"].is_object();
        ui.collapsing("派单范围与历史", |ui| {
            describe(ui, &o["target"]);
            describe(ui, &o["history"]);
        });
        ui.horizontal_wrapped(|ui| {
            if status == "todo" {
                if ui.button("复制交接内容").clicked() {
                    *send = Some(("capability-copy", json!({"id":o["id"]})))
                }
                if ui.button("打开原端").clicked() {
                    *send = Some(("capability-open", json!({"id":o["id"]})))
                }
            }
            if cap && status == "done" && ui.button("申请恢复").clicked() {
                self.confirm = Some((
                    format!("请求原端恢复 {name}"),
                    ("capability-restore", json!({"id":o["id"]})),
                ))
            }
            for (op, n, ok) in [
                ("accept", "验收", status == "review"),
                ("retry", "退回补充", matches!(status, "blocked" | "review")),
                ("cancel", "撤回", matches!(status, "todo" | "blocked")),
            ] {
                if ok && ui.button(n).clicked() {
                    self.edit(Form::new(
                        format!("{n}工单 · {name}"),
                        "capability-resolve",
                        json!({"id":o["id"],"decision":op,"revision":o["revision"]}),
                        vec![Line("reason", "依据或意见（不含路径与私密信息）")],
                    ))
                }
            }
        });
    }
}
fn tool_response(d: &Value, call: &Value) -> String {
    let args = &call["args"];
    let q = text(&args["query"]).to_lowercase();
    let agent = text(&args["agent"]);
    let limit = args["limit"].as_u64().unwrap_or(8).clamp(1, 12) as usize;
    let mut rows = vec![];
    match text(&call["name"]) {
        "list_sessions" => {
            for s in items(&d["sessions"]) {
                if !agent.is_empty() && s["agent"] != agent {
                    continue;
                }
                if !matches!(text(&args["status"]), "" | "all") && args["status"] != s["state"] {
                    continue;
                }
                rows.push(json!({"agent":s["agent"],"state":s["state"],"updated":s["updated_at"]}))
            }
        }
        "search_memory" => {
            for m in items(&d["local"]["notes"])
                .iter()
                .chain(items(&d["hub"]["memory_docs"]))
                .chain(items(&d["feed_docs"]))
            {
                if !agent.is_empty() && m["source_id"] != agent {
                    continue;
                }
                if !match_query(&q, &[text(&m["title"]), text(&m["content"])]) {
                    continue;
                }
                if let Some(line) = text(&m["content"])
                    .lines()
                    .find(|l| crate::delegation::shareable(l, 180) && match_query(&q, &[l]))
                {
                    rows.push(json!({"source":m["source_id"],"excerpt":line}));
                }
            }
        }
        "list_tasks" | "analyze_progress" | "propose_task_change" => {
            for t in items(&d["hub"]["tasks"])
                .iter()
                .chain(items(&d["extracted"]))
            {
                let source = t["driver_agent"].as_str().unwrap_or(text(&t["agent"]));
                if !agent.is_empty() && source != agent {
                    continue;
                }
                let title = text(&t["title"]);
                if !crate::delegation::shareable(title, 96) || !match_query(&q, &[title]) {
                    continue;
                }
                let status = text(&t["status"]);
                if !match text(&args["status"]) {
                    "" | "all" => true,
                    "open" => status != "done",
                    "blocked" => t["blocked"] == true,
                    k => k == status,
                } {
                    continue;
                }
                rows.push(json!({"title":title,"agent":source,"status":status,"blocked":t["blocked"],"priority":t["priority"]}))
            }
        }
        _ => return "暂不支持该查询".into(),
    }
    rows.truncate(limit);
    json!({"scope":"仅当前可见记录的抽样，未执行变更","items":rows}).to_string()
}
