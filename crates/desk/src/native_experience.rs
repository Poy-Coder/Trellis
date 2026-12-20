//! Only deliberate desktop actions can release a question. The invitation
//! travels via Reply::Copy, never through a cached view or the assistant.
use super::*;

pub(super) fn grant_form(h: &Value) -> work::Form {
    work::Form::new(
        "允许主动请教 · 24 小时",
        "experience",
        json!({"action":"grant_day","asker":"","target":"","task_id":"-",
               "revision":h["experience"]["revision"]}),
        vec![],
    )
}

pub(super) fn grant_fields(ui: &mut Ui, h: &Value, p: &mut Value) -> bool {
    use work::Field::Choice;
    let state = &h["experience"];
    if p["revision"] != state["revision"] {
        ui.colored_label(colors(ui).warn, "客户端或任务已变更，请重新打开授权。");
        return false;
    }
    let options = |skip: &str| {
        items(&state["clients"])
            .iter()
            .map(text)
            .filter(|id| *id != skip)
            .map(|id| (id.to_owned(), client_name(h, id).to_owned()))
            .collect()
    };
    let before = p["asker"].clone();
    ui.columns(2, |cols| {
        Choice("asker", "提问端", options("")).draw(&mut cols[0], p);
        if p["asker"] != before {
            p["target"] = json!("");
            p["task_id"] = json!("-");
        }
        Choice("target", "回答端", options(text(&p["asker"]))).draw(&mut cols[1], p);
    });
    let mut scopes = vec![];
    for t in items(&h["tasks"]) {
        if t["driver_agent"] == p["asker"] && matches!(text(&t["status"]), "doing" | "review") {
            scopes.push((
                text(&t["id"]).to_owned(),
                format!("仅限「{}」", text(&t["title"])),
            ));
        }
    }
    scopes.push((String::new(), "所有未关联任务的问题".to_owned()));
    Choice("task_id", "可直接发送的范围", scopes).draw(ui, p);
    !text(&p["asker"]).is_empty()
        && !text(&p["target"]).is_empty()
        && p["asker"] != p["target"]
        && p["task_id"] != "-"
}

pub(super) fn pending(h: &Value) -> u64 {
    h["experience"]["pending"].as_u64().unwrap_or_default()
}

pub(super) fn summary(h: &Value) -> String {
    let n = pending(h);
    if n > 0 {
        return format!("有 {n} 条问答待授权。");
    }
    let rows = items(&h["experience"]["items"]);
    let replies = rows.iter().filter(|v| v["status"] == "answered").count();
    match (replies, rows.len()) {
        (0, 0) => "暂无经验问答。".into(),
        (0, count) => format!("共 {count} 条问答。"),
        _ => format!("已收到 {replies} 条答复。"),
    }
}

pub(super) fn dialog(p: &Value) -> (&'static str, Glyph, &'static str) {
    match text(&p["action"]) {
        "allow_named" => ("定向请教", Glyph::Send, "允许并复制"),
        "allow_once" => ("仅此一次", Glyph::Send, "允许本次"),
        "allow_day" => ("允许 24 小时", Glyph::Link, "确认授权"),
        "invite" => ("更新邀请", Glyph::Send, "重新复制"),
        "revoke_grant" => ("撤销授权", Glyph::Link, "确认撤销"),
        _ => ("撤回问答", Glyph::Tray, "确认撤回"),
    }
}

fn status(code: &str) -> (&'static str, &'static str) {
    match code {
        "pending" => ("待授权", "waiting"),
        "queued" => ("未读", "doing"),
        "seen" => ("已读", "doing"),
        "answered" => ("已回答", "done"),
        "declined" => ("已婉拒", "paused"),
        "denied" => ("未允许", "inactive"),
        _ => ("已授权", "ready"),
    }
}

fn action(row: &Value, verb: &str) -> Action {
    let mut p = json!({"action":verb,"id":row["id"]});
    if let Some(rev) = row.get("revision") {
        p["revision"] = rev.clone()
    }
    ("experience", p)
}

impl Screen {
    pub(super) fn open_questions(&mut self, send: &mut Option<Action>) {
        self.visit(3, send);
        self.route.orders_tab = 3;
    }

    pub(super) fn experience(
        &mut self,
        ui: &mut Ui,
        h: &Value,
        q: &str,
        fits: &mut impl FnMut() -> bool,
        send: &mut Option<Action>,
    ) {
        let state = &h["experience"];
        let rows = items(&state["items"]);
        let (pending, history) = rows.split_at((pending(h) as usize).min(rows.len()));
        for row in pending.iter().chain(items(&state["grants"])).chain(history) {
            let grant = row["status"].is_null();
            let code = text(&row["status"]);
            let (caption, tone) = status(code);
            let asker = text(&row["asker"]);
            let from = client_name(h, asker);
            let client = client_name(h, text(&row["target"]));
            let name = text(&row["recipient"]);
            let named = !name.is_empty();
            let to = if named {
                format!("{name}（{client}）")
            } else {
                client.to_owned()
            };
            let pair = format!("{from} 向 {to} 请教");
            let task = items(&h["tasks"])
                .iter()
                .find(|t| t["id"].is_string() && t["id"] == row["task_id"])
                .map(|t| text(&t["title"]))
                .unwrap_or_default();
            let question = text(&row["question"]);
            let answer = &row["answer"];
            let method = text(&answer["method"]);
            let evidence = text(&answer["evidence"]);
            let caveat = text(&answer["caveat"]);
            if !match_query(
                q,
                &[&pair, task, question, method, evidence, caveat, caption],
            ) || !fits()
            {
                continue;
            }
            let expires = time(row["expires"].as_i64().unwrap_or_default() * 1000);
            let scope = if task.is_empty() {
                "未关联任务".to_owned()
            } else {
                format!("仅限「{task}」")
            };
            ui.push_id(("experience", text(&row["id"])), |ui| {
                card(ui, |ui| {
                    record_status(ui, asker, &pair, caption, tone);
                    if !grant {
                        title(ui, question);
                    }
                    if answer.is_object() {
                        let c = colors(ui);
                        labeled_text(ui, "做法", method, c.ink);
                        labeled_text(ui, "依据", evidence, c.body);
                        labeled_text(ui, "适用范围", caveat, c.body);
                    }
                    meta(
                        ui,
                        &[
                            if grant { &scope } else { task },
                            &format!("{expires} 到期"),
                        ],
                    );
                    let mut confirm = |verb, message| {
                        self.confirm = Some((message, action(row, verb)));
                    };
                    ui.horizontal_wrapped(|ui| {
                        if grant {
                            if ui.button("撤销授权").clicked() {
                                let msg =
                                    format!("{pair}，{scope}。中枢将一并移除这次授权下的问答。");
                                confirm("revoke_grant", msg);
                            }
                        } else if code == "pending" {
                            let label = if named {
                                "复制定向邀请"
                            } else {
                                "仅本次"
                            };
                            if primary(ui, label, Some(Glyph::Send)) {
                                let (verb, note) = if named {
                                    let text = format!(
                                        "只把邀请交给{name}。持有邀请的 {client} 会话可读此题。"
                                    );
                                    ("allow_named", text)
                                } else {
                                    ("allow_once", format!("{client} 的会话可读此题并回传回答。"))
                                };
                                confirm(verb, format!("{pair}\n\n{question}\n\n{note}"));
                            }
                            if !named && ui.button("允许 24 小时").clicked() {
                                let msg = format!(
                                    "{pair}，{scope}。\n\n{question}\n\n\
                                     24 小时内，同一范围的新问题也会直接送到 {client}，可随时撤销。"
                                );
                                confirm("allow_day", msg);
                            }
                            if ui.button("不允许").clicked() {
                                *send = Some(action(row, "deny"));
                            }
                        } else {
                            if named && code == "queued" {
                                meta(ui, &[&format!("请把邀请交给{name}")]);
                                if ui.button("重新复制邀请").clicked() {
                                    let msg = format!("请将新邀请交给{name}。旧邀请将失效。");
                                    confirm("invite", msg);
                                }
                            }
                            if ui.button("撤回问答").clicked() {
                                let msg =
                                    format!("{question}\n\n中枢将移除这组问答，已读内容无法收回。");
                                confirm("revoke", msg);
                            }
                        }
                    });
                });
            });
        }
    }
}
