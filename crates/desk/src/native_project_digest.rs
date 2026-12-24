use super::*;

pub(super) fn work_events<'a>(list: &mut Vec<Event<'a>>, d: &'a Value, s: &'a Value) {
    let name = client_name(&d["hub"], text(&s["agent"]));
    for w in items(&s["view_work"]) {
        let at = w["at"].as_i64().unwrap_or(0);
        if at <= 0 || text(&w["request"]).is_empty() {
            continue;
        }
        let later = &w["later"];
        let proof = later["checked"] == true;
        let info = joined(&[
            text(&w["answer"]),
            text(&w["artifact"]),
            text(&w["pending"]),
        ]);
        list.push(Event {
            at,
            tag: joined(&[name, "用户请求"]),
            title: text(&w["request"]).into(),
            detail: String::new(),
            source: Source::Session(s),
        });
        if !info.is_empty() {
            list.push(Event {
                at: w["reported"].as_i64().unwrap_or(at),
                tag: joined(&[name, "当时回报"]),
                title: info,
                detail: text(&w["request"]).into(),
                source: Source::Session(s),
            });
        }
        if let Some(s) = receipt(d, later) {
            list.push(Event {
                at: later["at"].as_i64().unwrap_or(at),
                tag: joined(&[
                    client_name(&d["hub"], text(&s["agent"])),
                    if proof {
                        "后续核验"
                    } else {
                        "同一交付物的后续回报"
                    },
                ]),
                title: joined(&[text(&w["artifact"]), text(&later["description"])]),
                detail: text(&w["request"]).into(),
                source: Source::Session(s),
            });
        }
    }
}

fn receipt<'a>(d: &'a Value, later: &Value) -> Option<&'a Value> {
    if !later.is_object() {
        return None;
    }
    let mut matches = items(&d["sessions"])
        .iter()
        .filter(|s| s["agent"] == later["agent"] && s["id"] == later["session"]);
    let s = matches.next()?;
    matches.next().is_none().then_some(s)
}

struct Fact<'a> {
    label: &'static str,
    body: String,
    source: Option<Source<'a>>,
    proof: Option<&'a Value>,
    work: Option<&'a Value>,
    at: i64,
}

impl Screen {
    pub(in crate::window) fn project_answer(d: &Value, p: &Value) -> Option<String> {
        let ts = project_members(d, text(&p["id"]));
        let summary = facts(d, p, &ts);
        if summary.is_empty() {
            return None;
        }
        let mut lines = vec![project_label(p)];
        for f in summary {
            let source = match f.source {
                Some(Source::Session(s)) => client_name(&d["hub"], text(&s["agent"])),
                Some(Source::Task(_)) => "任务记录",
                Some(Source::Note) => "项目记录",
                None => "",
            };
            let peer = f
                .proof
                .map_or("", |s| client_name(&d["hub"], text(&s["agent"])));
            let when = if f.at > 0 { date(f.at) } else { String::new() };
            lines.push(joined(&[f.label, &f.body, source, peer, &when]));
        }
        lines.push(format!("建议下一步 · {}", recommend(d, p, &ts).body));
        Some(lines.join("\n"))
    }

    pub(in crate::window) fn project_digest(
        &mut self,
        ui: &mut Ui,
        d: &Value,
        p: &Value,
        ts: &[Member<'_>],
        send: &mut Option<Action>,
    ) {
        let (current, history): (Vec<_>, Vec<_>) = facts(d, p, ts).into_iter().enumerate()
            .partition(|(_, f)| !matches!(f.label, "已定事项" | "方向原话"));
        let mut render = |ui: &mut Ui, n, f: Fact<'_>| {
            ui.push_id(("digest", text(&p["id"]), f.at, n), |ui| {
                let key = ui.make_persistent_id(("basis", f.label, &f.body));
                let mut expanded = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(f.label).color(colors(ui).accent).strong());
                    // Put source links before the preview; the entire fact
                    // stays accessible through hover and its existing evidence.
                    if f.at > 0 {
                        meta(ui, &[&date(f.at)]);
                    }
                    match &f.source {
                        Some(Source::Session(s)) => {
                            jump(self, ui, s, client_name(&d["hub"], text(&s["agent"])), send)
                        }
                        Some(Source::Task(id)) => {
                            if link_button(ui, "回看任务") {
                                self.open_task(id, send);
                            }
                        }
                        Some(Source::Note) => {
                            if link_button(ui, "查看决定") {
                                self.route.project_tab = 3;
                            }
                        }
                        _ => {}
                    }
                    if let Some(peer) = f.proof {
                        jump(
                            self,
                            ui,
                            peer,
                            &format!("{} 后续", client_name(&d["hub"], text(&peer["agent"]))),
                            send,
                        );
                    }
                    if f.work.is_some()
                        && link_button(
                            ui,
                            if expanded {
                                "收起依据"
                            } else {
                                "回看依据"
                            },
                        )
                    {
                        expanded = !expanded;
                        ui.data_mut(|d| d.insert_temp(key, expanded));
                    }
                });
                let response = ui.add(egui::Label::new(&f.body).truncate().selectable(true));
                response.on_hover_text(&f.body);
                if let Some(w) = f.work.filter(|_| expanded) {
                    ui.indent(key, |ui| {
                        ui.weak(joined(&[
                            "当时的请求",
                            &date(w["at"].as_i64().unwrap_or(0)),
                        ]));
                        ui.label(text(&w["request"]));
                        for line in items(&w["context"]) {
                            ui.label(text(line));
                        }
                        ui.weak(joined(&[
                            "当时的回报",
                            &date(w["reported"].as_i64().unwrap_or(0)),
                        ]));
                        ui.label(joined(&[text(&w["answer"]), text(&w["pending"])]));
                        if let Some(dir) = text(&w["identity"]).strip_prefix("build/") {
                            ui.label(format!("构建目录 · {dir}/public"));
                        } else if !text(&w["artifact"]).is_empty() {
                            ui.label(joined(&["交付物", text(&w["artifact"])]));
                        }
                        if f.proof.is_some() {
                            let later = &w["later"];
                            let status = if later["checked"] == true {
                                "后续核验所在轮次"
                            } else {
                                "后续回报，仍需核实"
                            };
                            ui.weak(joined(&[status, &date(later["at"].as_i64().unwrap_or(0))]));
                            ui.label(joined(&[text(&w["artifact"]), text(&later["description"])]));
                        }
                    });
                }
            });
        };
        for (n, f) in current {
            render(ui, n, f);
        }
        if !history.is_empty() {
            ui.collapsing("历史决定与方向", |ui| {
                for (n, f) in history { render(ui, n, f); }
            });
        }
        if d["view_opened"]["id"] == p["id"]
            && d["view_opened"]["missing"].as_u64().unwrap_or(0) > 0
        {
            ui.weak("部分会话缺少完整记录，仍可从下方回看原会话。");
        }
    }
}

fn facts<'a>(d: &'a Value, p: &'a Value, ts: &[Member<'a>]) -> Vec<Fact<'a>> {
    let mut result = vec![];
    let mut goals = vec![];
    let mut decisions = vec![];
    let mut confirmed = vec![];
    let mut reports = vec![];
    let mut pending = vec![];
    let mut limits = vec![];
    let mut task_limits = vec![];
    let mut underway = vec![];
    for n in notes(d, p)
        .iter()
        .filter(|n| active(n) && n["kind"] == "decision")
    {
        decisions.push(Fact {
            label: "已定事项",
            body: joined(&[text(&n["note"]), text(&n["reason"])]),
            source: Some(Source::Note),
            proof: None,
            work: None,
            at: n["created"].as_i64().unwrap_or(0),
        });
    }
    let mut original = vec![];
    for s in primary(d, p) {
        if !crate::project_history::eligible(s) {
            continue;
        }
        let fact = |label, body: String, at| Fact {
            label,
            body,
            source: Some(Source::Session(s)),
            proof: None,
            work: None,
            at,
        };
        let passages = items(&reading(s)["story"]);
        for (i, record) in passages.iter().enumerate() {
            let line = text(&record["line"]);
            let at = record["at"].as_i64().unwrap_or(0);
            if outline::goal(line) {
                goals.push(fact("目标原话", line.to_string(), at));
            }
            if outline::stop(line)
                && outline::decision(line)
                && !passages[i + 1..]
                    .iter()
                    .any(|p| outline::resumed(line, text(&p["line"])))
            {
                limits.push(fact("暂停与限制", line.to_owned(), at));
            } else if outline::decision(line)
                && !outline::stop(line)
                && !outline::resume(line)
                && line.chars().count() >= 8
                && !line.contains("决定是否")
            {
                original.push(fact("方向原话", line.to_owned(), at));
            }
        }
        for w in items(&s["view_work"]) {
            let at = w["reported"].as_i64().unwrap_or(0);
            if at <= 0 {
                continue;
            }
            let summary = text(&w["answer"]);
            let artifact = text(&w["artifact"]);
            let missing = text(&w["pending"]);
            if let Some(peer) = receipt(d, &w["later"]) {
                let checked = w["later"]["checked"] == true;
                let label = if checked {
                    "交付核验"
                } else {
                    "后续回报待核对"
                };
                let mut f = fact(
                    label,
                    joined(&[summary, artifact, text(&w["later"]["description"])]),
                    w["later"]["at"].as_i64().unwrap_or(0),
                );
                f.proof = Some(peer);
                f.work = Some(w);
                if checked {
                    confirmed.push(f);
                } else {
                    pending.push(f);
                }
            } else if !missing.is_empty() {
                pending.push(Fact {
                    work: Some(w),
                    ..fact(
                        "当时未完成",
                        joined(&[
                            if summary.is_empty() {
                                text(&w["request"])
                            } else {
                                summary
                            },
                            missing,
                        ]),
                        at,
                    )
                });
            } else if !summary.is_empty() {
                reports.push(Fact {
                    work: Some(w),
                    ..fact("近期回报", joined(&[summary, artifact]), at)
                });
            }
        }
    }
    for t in ts {
        let at = stamp(&t.raw["updated_at"]);
        let fact = |label, body: String| Fact {
            label,
            body,
            at,
            source: Some(Source::Task(t.id.to_string())),
            proof: None,
            work: None,
        };
        match t.state() {
            "shelved" | "abandoned" => {
                task_limits.push(fact("暂不推进", joined(&[label(t.state()), t.title()])))
            }
            "done" if t.raw["id"].is_string() && t.raw["status"] == "done" => {
                confirmed.push(fact("任务已完成", t.title().into()))
            }
            "blocked" | "review" | "doing" | "todo" if !held(d, t) => {
                underway.push(fact("待跟进", joined(&[label(t.state()), t.title()])))
            }
            _ => {}
        }
    }
    let newest = |v: Vec<Fact<'a>>| v.into_iter().max_by_key(|f| f.at);
    if !text(&p["description"]).trim().is_empty() {
        result.push(Fact {
            label: "项目说明",
            body: text(&p["description"]).into(),
            source: None,
            proof: None,
            work: None,
            at: 0,
        });
    } else {
        result.extend(newest(goals));
    }
    let verified = newest(confirmed);
    let last_check = verified.as_ref().map_or(0, |f| f.at);
    result.extend(verified);
    result.extend(newest(reports).filter(|f| f.at > last_check));
    result.extend(newest(pending));
    result.extend(newest(underway));
    result.extend(newest(decisions).or_else(|| newest(original)));
    result.extend(newest(limits));
    result.extend(newest(task_limits));
    // A genuine request can help recover a project even when the client
    // never stored a usable response. Do not infer progress from the ask.
    if result.is_empty() {
        let last = primary(d, p)
            .filter(|s| crate::project_history::eligible(s))
            .flat_map(|s| {
                let requests = items(&s["view_work"])
                    .iter()
                    .map(|w| (w["at"].as_i64().unwrap_or(0), text(&w["request"])));
                let quotes = items(&reading(s)["story"])
                    .iter()
                    .map(|v| (v["at"].as_i64().unwrap_or(0), text(&v["line"])));
                requests.chain(quotes).map(move |(at, line)| (at, line, s))
            })
            .filter(|(at, line, _)| *at > 0 && line.chars().count() >= 6)
            .max_by_key(|(at, _, _)| *at);
        if let Some((at, line, s)) = last {
            result.push(Fact {
                label: "最近请求",
                body: line.to_owned(),
                source: Some(Source::Session(s)),
                proof: None,
                work: None,
                at,
            });
        }
    }
    result
}
