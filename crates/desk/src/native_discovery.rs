//! Only the native desktop builds the bounded, in-memory history index.
//! No session titles, raw transcript, notes, paths, or arbitrary mappings.
use super::work::{Field, Form};
use super::*;
use std::collections::HashSet;

pub(super) fn project(d: &Value, scopes: &[Value]) -> Vec<Value> {
    let mut rows = legacy(d, scopes);
    if scopes
        .iter()
        .any(|r| r["extract"] == true && r["reuse"] == true)
    {
        let batches = crate::handoff::lessons::collect(d, scopes, &excluded_sessions(d));
        append_lessons(&mut rows, &batches);
    }
    rows
}
pub(super) fn append_lessons(rows: &mut Vec<Value>, batches: &[Value]) {
    let mut bytes = serde_json::to_vec(rows).map_or(usize::MAX, |v| v.len());
    let mut added = 0;
    for i in 0..4 {
        for batch in batches {
            let Some(row) = items(&batch["rows"]).get(i) else {
                continue;
            };
            let next = bytes.saturating_add(row.to_string().len() + 1);
            if next > 120 * 1024 || added >= 60 || rows.len() >= 360 {
                return;
            }
            bytes = next;
            rows.push(row.clone());
            added += 1;
        }
    }
}
fn legacy(d: &Value, scopes: &[Value]) -> Vec<Value> {
    let cross = scopes.iter().any(|p| p["scope"] == "shared");
    let sessions: HashSet<_> = items(&d["sessions"])
        .iter()
        .map(|s| (text(&s["agent"]), text(&s["id"])))
        .collect();
    let mut rows = Vec::new();
    let mut bytes = 0;
    let permits = |a: &str| {
        scopes.iter().any(|p| {
            p["reuse"] == true && (p["scope"] == "shared" || p["scope"] == "own" && p["agent"] == a)
        })
    };
    if permits("myagents") || permits("codex") {
        experiences(
            d,
            &mut rows,
            &mut bytes,
            permits("myagents"),
            permits("codex"),
        );
    }
    let mut excluded = HashSet::new();
    let mut covered = HashSet::new();
    let mut candidates: Vec<_> = items(&d["extracted"]).iter().collect();
    candidates.sort_by_cached_key(|v| std::cmp::Reverse(stamp(&v["updated_at"])));
    let mut seen = HashSet::new();
    for t in candidates {
        let (a, id, key, caption) = (
            text(&t["agent"]),
            text(&t["session"]),
            text(&t["key"]),
            text(&t["title"]).trim(),
        );
        if !sessions.contains(&(a, id))
            || id.is_empty()
            || key.is_empty()
            || !trellis_local::supports_handoff(a)
            || !(cross
                || scopes
                    .iter()
                    .any(|p| p["agent"] == a && p["scope"] == "own"))
        {
            continue;
        }
        let kind = match text(&t["source"]) {
            "用户请求" => "reference",
            s if follow::checklist(a, s) => "session_task",
            _ => continue,
        };
        let skip = excluded_task(d, t);
        if a == "codex" {
            covered.insert((id, t["topic_order"].as_i64().unwrap_or(0)));
            if skip {
                excluded.insert(id);
            }
        }
        if skip
            || !trellis_local::privacy::discovery_caption(caption)
            || !seen.insert((a, id, caption))
        {
            continue;
        }
        let day = chrono::DateTime::parse_from_rfc3339(text(&t["updated_at"]))
            .map(|t| t.date_naive().to_string())
            .unwrap_or_default();
        let entry = crate::delegation::hash(json!([a, id, key, caption, kind, day]));
        let row = json!({"entry":entry,"source":a,"kind":kind,"caption":caption,"day":day});
        bytes += row.to_string().len() + 1;
        if bytes > 100 * 1024 || rows.len() >= 300 {
            return rows;
        }
        rows.push(row);
    }
    if cross
        || scopes
            .iter()
            .any(|p| p["agent"] == "codex" && p["scope"] == "own")
    {
        let mut mentions = Vec::new();
        for &(a, id) in &sessions {
            if a != "codex" || id.is_empty() || excluded.contains(id) {
                continue;
            }
            for e in items(&d["work_signals"][id]) {
                let at = e["at"].as_i64().unwrap_or(0);
                if e["kind"] != "user"
                    || at <= 0
                    || covered.contains(&(id, at))
                    || items(&e["topics"]).is_empty()
                {
                    continue;
                }
                let Some(dt) = chrono::DateTime::from_timestamp_millis(at) else {
                    continue;
                };
                let day = dt.date_naive().to_string();
                let caption = items(&e["topics"])
                    .iter()
                    .map(text)
                    .collect::<Vec<_>>()
                    .join(" · ");
                if trellis_local::privacy::discovery_caption(&caption) {
                    mentions.push((std::cmp::Reverse(at), id, day, caption));
                }
            }
        }
        mentions.sort_unstable();
        let mut unique = HashSet::new();
        for (_, id, day, caption) in mentions {
            if !unique.insert((id, day.clone(), caption.clone())) {
                continue;
            }
            let entry = crate::delegation::hash(json!(["mention", "codex", id, day, caption]));
            let row = json!({"entry":entry,"source":"codex","kind":"mention","caption":caption,"day":day});
            bytes += row.to_string().len() + 1;
            if bytes > 100 * 1024 || rows.len() >= 300 {
                break;
            }
            rows.push(row);
        }
    }
    rows
}
fn excluded_task(d: &Value, t: &Value) -> bool {
    let local = crate::identity::auto_id(t);
    t["missing"] == true
        || matches!(text(&t["status"]), "hidden" | "shelved" | "abandoned")
        || !t["continuation"].is_null()
        || !d["local"]["flags"][&local].is_null()
        || !d["local"]["pauses"][&local].is_null()
}

pub(super) fn excluded_sessions(d: &Value) -> HashSet<(&str, &str)> {
    items(&d["extracted"])
        .iter()
        .filter(|t| excluded_task(d, t))
        .map(|t| (text(&t["agent"]), text(&t["session"])))
        .collect()
}
fn experiences(d: &Value, rows: &mut Vec<Value>, bytes: &mut usize, my: bool, codex: bool) {
    let sessions = items(&d["sessions"]);
    let blocked = excluded_sessions(d);
    let mut insert = |s: &Value, caption: String, facts: String, at: i64| {
        let Some(at) = chrono::DateTime::from_timestamp_millis(at).filter(|_| at > 0) else {
            return;
        };
        if !trellis_local::privacy::discovery_caption(&caption) || rows.len() >= 60 {
            return;
        }
        let day = at.date_naive().to_string();
        let entry = crate::delegation::hash(json!([
            "experience",
            s["agent"],
            s["id"],
            at.timestamp_millis(),
            caption,
            facts
        ]));
        let row = json!({"source":s["agent"],"entry":entry,"kind":"experience","day":day,"caption":caption,"facts":facts});
        *bytes += row.to_string().len() + 1;
        rows.push(row);
    };
    if my && sessions.iter().any(|s| s["agent"] == "myagents") {
        if let Some(index) = crate::handoff::MyAgentIndex::for_reuse() {
            let mut budget = 64 * 1024 * 1024;
            let mut selected: Vec<_> = sessions
                .iter()
                .filter(|s| s["agent"] == "myagents")
                .collect();
            selected.sort_by_cached_key(|s| std::cmp::Reverse(stamp(&s["updated_at"])));
            for s in selected {
                let id = text(&s["id"]);
                if blocked.contains(&("myagents", id)) {
                    continue;
                }
                if let Some((caption, facts)) = index.site_history(id, &mut budget) {
                    insert(s, caption, facts, stamp(&s["updated_at"]));
                }
            }
        }
    }
    if codex {
        for r in follow::analyze(d, chrono::Utc::now().timestamp_millis())
            .rounds
            .iter()
            .rev()
        {
            let s = &sessions[r.session];
            let id = text(&s["id"]);
            if !r.verified()
                || !r.gaps().is_empty()
                || r.muted
                || blocked.contains(&("codex", id))
                || r.checks.is_empty()
            {
                continue;
            }
            let mut caption = match r.intent {
                "release" => "发布",
                "upgrade" => "升级",
                _ => continue,
            }
            .to_owned();
            let mut codes = vec![r.intent];
            // Never inherit conditions from another round or turn a privacy request into a public hint.
            if r.checks.contains(&"private")
                || r.requests.iter().any(|at| {
                    !items(&d["work_signals"][id]).iter().any(|e| {
                        e["kind"] == "user" && e["at"] == *at && !items(&e["topics"]).is_empty()
                    })
                })
            {
                continue;
            }
            for &k in &r.checks {
                caption.push_str(match k {
                    "backup" => " 备份",
                    "format" => " 保留格式",
                    "real" => " 真实数据 真实任务",
                    _ => continue,
                });
                codes.push(k);
            }
            if codes.len() > 1 {
                insert(s, caption, codes.join(","), r.last);
            }
        }
    }
}
pub(crate) fn search_scope(app: &App, d: &Value) -> Result<Value> {
    let v = app.hub_request("discovery", Some(&json!({"action":"view"})))?;
    let scopes = items(&v["scopes"]);
    if scopes.is_empty() || app.demo {
        return Ok(v);
    }
    app.hub_request(
        "discovery",
        Some(&json!({"action":"sync","items":project(d,scopes)})),
    )
}
pub(super) fn refresh() -> Action {
    ("discovery", json!({"action":"audit"}))
}
fn scope(s: &str) -> &str {
    match s {
        "tasks" => "已授权任务",
        "own" => "加本端线索",
        "shared" => "加跨端线索",
        s => s,
    }
}
impl Screen {
    pub(super) fn open_audit(&mut self, send: &mut Option<Action>) {
        self.visit(13, send);
    }
    pub(super) fn audit(&mut self, ui: &mut Ui, d: &Value, q: &str, send: &mut Option<Action>) {
        let h = &d["hub"];
        let v = &d["discovery"];
        if v["unavailable"] == true {
            ui.colored_label(
                colors(ui).warn,
                "无法更新检索范围，请检查是否在使用配套版本的 Hub。",
            );
            return;
        }
        section(ui, Glyph::History, "查询足迹", None, |ui| {
            if ui
                .button("刷新足迹")
                .on_hover_text("本机保留近 30 天的 2,000 条记录")
                .clicked()
            {
                *send = Some(refresh());
            }
        });
        for r in items(&v["pending"]) {
            let agent = text(&r["agent"]);
            card(ui, |ui| {
                ui.strong(format!("{agent} 申请接手 · {}", text(&r["keyword"])));
                let blind = r["entry"] == "";
                let valid = blind || r["caption"].is_string();
                let caption = if blind {
                    text(&r["keyword"])
                } else {
                    text(&r["caption"])
                };
                if blind {
                    ui.label("仅有关键词。没有向执行端透露历史是否存在。");
                } else if valid {
                    ui.label(format!("{} · {caption}", text(&r["source"])));
                } else {
                    ui.colored_label(colors(ui).warn, "线索已不可用，无法授权。");
                }
                ui.horizontal_wrapped(|ui|{
                    if valid && ui.button("核对授权内容").clicked(){
                        let mut fields=vec![];
                        if blind{fields.push(Field::Line("caption","给执行端的摘要"));}
                        let mut choices=vec![(String::new(),"未指定".to_string())];
                        choices.extend(items(&h["projects"]).iter().map(|x|(text(&x["id"]).to_owned(),text(&x["name"]).to_owned())));
                        fields.push(Field::Choice("project_id","项目",choices));
                        self.edit(Form::new(format!("创建核对任务并允许 {agent} 认领\n{caption}"),"discovery",json!({"action":"approve","id":r["id"],"entry":r["entry"],"caption":caption}),fields));
                    }
                    if ui.button("拒绝").clicked(){*send=Some(("discovery",json!({"action":"dismiss","id":r["id"]})));}
                });
            });
        }
        card(ui, |ui| {
            ui.collapsing(strong(ui,"各 Agent 可查范围",15.),|ui|{
            ui.label("线索只显示匹配信息。含经验可读固定事实。通用摘录还允许读取历史要求、做法、依据和限制的过滤短句，可能包含人名或项目名。更改范围会清除该端待处理申请和旧编号。");
            for a in items(&h["agents"]){
                let id=text(&a["id"]);
                if !trellis_local::supports_mcp(id)||a["kind"]!=id {continue;}
                let rule=items(&v["scopes"]).iter().find(|r|r["agent"]==id);
                let current=rule.map(|r|text(&r["scope"])).unwrap_or("tasks");
                let reusable=rule.is_some_and(|p|p["reuse"]==true);
                let extracted=rule.is_some_and(|p|p["extract"]==true);
                let options=[("tasks",false,false,"授权任务"),("own",false,false,"本端线索"),("own",true,false,"本端含经验"),("own",true,true,"本端通用摘录"),("shared",false,false,"跨端线索"),("shared",true,false,"跨端含经验"),("shared",true,true,"跨端通用摘录")];
                ui.horizontal(|ui|{
                    let r=ui.allocate_space(egui::vec2(190.,35.)).1;
                    logo(ui,r.left_center()+egui::vec2(14.,0.),23.,id);
                    line(ui,r.left_center()+egui::vec2(35.,0.),148.,text(&a["name"]),weight(14.),colors(ui).ink);
                    let selected=options.iter().find(|(k,r,e,_)| *k==current&&*r==reusable&&*e==extracted).map_or("授权任务",|v|v.3);
                    egui::ComboBox::from_id_salt(("access",id)).width(216.).selected_text(selected).show_ui(ui,|ui|{
                    for (k,reuse,extract,title) in options{
                        let selected=k==current && reusable==reuse && extracted==extract;
                        if ui.selectable_label(selected,title).clicked()&& !selected{
                            let op=("discovery",json!({"action":"policy","agent":id,"scope":k,"reuse":reuse,"extract":extract,"revision":rule.map(|r|&r["revision"])}));
                            if k=="tasks"{*send=Some(op);}
                            else{ self.confirm=Some((format!("将 {id} 的范围设为「{title}」？{}后续查询自动记入足迹。",if extract{"允许自动提取并共享经过过滤的历史对话短句。可能包含人名、业务细节及项目名称，只对可信接收端开启。"}else if reuse{"允许直接读取脱敏的历史要求、回报和核验建议。"}else{"关键词命中会透露工作曾经存在。"}),op)); }
                        }
                    }
                    });
                });
            }
        });
        });
        let Some(log) = self.tools.results.get("discovery") else {
            ui.label("等待加载足迹");
            return;
        };
        let mut count = 0;
        let limit = self.route.limit.max(40);
        records(ui, |ui| {
            for r in items(&log["events"]) {
                let a = text(&r["agent"]);
                let name = if a == "desktop" {
                    "工作台"
                } else {
                    client_name(h, a)
                };
                let tool = text(&r["tool"]);
                let word = text(&r["keyword"]);
                let status = text(&r["outcome"]);
                let range = scope(text(&r["scope"]));
                let date = chrono::DateTime::from_timestamp(r["at"].as_i64().unwrap_or(0), 0)
                    .map(|t| {
                        t.with_timezone(&chrono::Local)
                            .format("%Y-%m-%d %H:%M:%S")
                            .to_string()
                    })
                    .unwrap_or_default();
                if !match_query(q, &[a, name, tool, word, status, range, &date]) {
                    continue;
                }
                count += 1;
                if count > limit {
                    continue;
                }
                let hits = r["hits"]
                    .as_i64()
                    .map(|n| format!(" · {n} 条"))
                    .unwrap_or_default();
                if count > 1 {
                    divider(ui);
                }
                let c = colors(ui);
                let row = ui.allocate_space(egui::vec2(ui.available_width(), 68.)).1;
                let x = row.left_center();
                logo(ui, x + egui::vec2(32., 0.), 27., a);
                let title = if word.is_empty() {
                    name.to_string()
                } else {
                    format!("{name}  ·  {word}")
                };
                line(
                    ui,
                    x + egui::vec2(62., -11.),
                    row.width() - 255.,
                    &title,
                    weight(14.5),
                    c.ink,
                );
                let operation = match tool {
                    "search_tasks" => "查找任务",
                    "memory_search" => "搜索记忆",
                    "memory_read" => "查看记忆",
                    "request_handoff" => "请求接手",
                    "ask_experience" => "请教经验",
                    "read_experience" => "查看问答",
                    "reply_experience" => "回答问题",
                    "manage_experience" => "管理问答",
                    "get_resume_packet" => "查看接续资料",
                    "get_context" => "查看上下文",
                    _ => tool,
                };
                line(
                    ui,
                    x + egui::vec2(62., 11.),
                    row.width() - 200.,
                    &format!("{date}  ·  {operation}  ·  {range}"),
                    regular(12.5),
                    c.muted,
                );
                right(
                    ui,
                    row.right_center() - egui::vec2(22., 0.),
                    &format!("{status}{hits}"),
                    regular(13.),
                    if matches!(status, "已拦截" | "未返回") {
                        c.warn
                    } else {
                        c.success
                    },
                );
            }
            if count == 0 {
                empty(ui, Glyph::History, "暂无匹配足迹");
            }
        });
        if count > limit
            && ui
                .button(format!("再显示 40 条 · 还有 {} 条", count - limit))
                .clicked()
        {
            self.route.limit = limit + 40;
        }
    }
}
