//! Single-entry views over the same task, evidence and order records as the
//! detail pages. UI actions never carry a local filename as a command.
use super::*;
use std::collections::BTreeMap;
#[path = "native_inventory.rs"]
pub(super) mod inventory;
use inventory::file_drawers;
type Confirmation = Option<(String, Action)>;

fn finding_label(kind: &str) -> &'static str {
    match kind {
        "duplicate" => "内容重复",
        "conflict" => "说法冲突",
        "expired" => "已过有效期",
        "stale" => "近期未见使用",
        "listed" => "仅见加载",
        "problem" => "需要检查",
        "unverified" => "来源待核实",
        _ => "",
    }
}

fn dismissal(ui: &mut Ui, entry: &Value, send: &mut Option<Action>) {
    let care = &entry["care"];
    if !care["key"].is_string() {
        return;
    }
    let muted = care["muted"] == true;
    if ui
        .small_button(if muted {
            "恢复提醒"
        } else {
            "收起这条提示"
        })
        .clicked()
    {
        *send = Some(("care-mute", json!({"key":care["key"],"muted":!muted})));
    }
}

fn file_size(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.)
    } else {
        format!("{:.1} MB", n as f64 / 1048576.)
    }
}

fn usage(e: &Value) -> String {
    let a = &e["care"];
    let last = a["last"].as_i64().unwrap_or(0);
    let mut parts = vec![];
    if a["kind"] == "listed" {
        parts.push(format!("{} 个会话列出", a["listed"]));
        if a["listed_chars"].as_u64().unwrap_or(0) > 0 {
            parts.push(format!("已记录 {} 个说明字符", a["listed_chars"]));
        }
    }
    if a["ok"].as_u64().unwrap_or(0) > 0 {
        parts.push(format!("成功 {} 次", a["ok"]));
    }
    if a["sessions"].as_u64().unwrap_or(0) > 0 {
        parts.push(format!("涉及 {} 个会话", a["sessions"]));
    }
    if a["failed"].as_u64().unwrap_or(0) > 0 {
        parts.push(format!("异常 {} 次", a["failed"]));
    }
    if last > 0 {
        parts.push(format!("最近记录 {}", time(last)));
    }
    if parts.is_empty() {
        parts.push(
            if a["visible"].as_u64().unwrap_or(0) > 0 {
                "仅有加载记录"
            } else {
                "当前覆盖内未见调用"
            }
            .to_owned(),
        );
    }
    parts.join(" · ")
}

pub(super) fn capability_actions(
    ui: &mut Ui,
    e: &Value,
    client: &str,
    confirm: &mut Confirmation,
    suggestion: bool,
) {
    if e["unverified"] == true || !crate::delegation::supported(text(&e["agent"])) {
        meta(ui, &["当前仅可在本机核对"]);
        return;
    }
    for (op, caption) in [
        ("check", "核查"),
        ("update", "检查更新"),
        ("repair", "修复"),
        ("optimize", "优化"),
        ("cleanup", "清理"),
    ] {
        if suggestion && e["care"]["kind"] == "listed" && !matches!(op, "check" | "optimize") {
            continue;
        }
        if op != "check" && e["care"]["protected"] == true {
            continue;
        }
        if ui.button(caption).clicked() {
            *confirm = Some((
                format!(
                    "派给 {client} · {caption}「{}」\n{}\n由原端核对当前版本及依赖。",
                    text(&e["name"]),
                    joined(&[text(&e["version"]), text(&e["origin"])])
                ),
                (
                    "capability-dispatch",
                    json!({"id":e["id"],"action":op,"mode":e["mode"],"version":e["version"],"fingerprint":e["fingerprint"]}),
                ),
            ));
        }
    }
}

fn cap_records(
    ui: &mut Ui,
    d: &Value,
    list: &[&Value],
    cleanup: bool,
    limit: usize,
    confirm: &mut Confirmation,
    send: &mut Option<Action>,
    inspect: &mut Option<(String, String)>,
) {
    records(ui, |ui| {
        for (i, e) in list.iter().take(limit).enumerate() {
            if i != 0 {
                divider(ui);
            }
            let agent = text(&e["agent"]);
            let client = client_name(&d["hub"], agent);
            let a = &e["care"];
            let label = if cleanup {
                finding_label(text(&a["kind"]))
            } else if a["reusable"] == true {
                "可推荐"
            } else {
                "历史使用"
            };
            ui.push_id(("care-cap", text(&e["id"])), |ui| {
                record(
                    ui,
                    Mark::Client(agent),
                    text(&e["name"]),
                    &joined(&[client, text(&e["version"]), &usage(e)]),
                    "",
                    label,
                    |ui| {
                        meta(
                            ui,
                            &[text(&e["kind"]), text(&e["origin"]), text(&e["issue"])],
                        );
                        if !text(&e["description"]).is_empty() {
                            ui.label(text(&e["description"]));
                        }
                        if let Some(peer) = a["peer"].as_str() {
                            meta(
                                ui,
                                &[&format!("同版本有 {} 份，另一来源为 {peer}", a["copies"])],
                            );
                        }
                        if a["kind"] == "expired" {
                            meta(ui, &["声明的有效期", text(&e["expires"])]);
                        }
                        if a["protected"] == true {
                            meta(ui, &["已保护或存在依赖，只可派单核查"]);
                        }
                        if a["kind"] == "stale" {
                            meta(
                                ui,
                                &["最近一次记录已超过 90 天，缺少近期记录不能证明已停用。"],
                            );
                        }
                        if !cleanup {
                            for sid in items(&a["use_sessions"]).iter().take(6).filter_map(Value::as_str) {
                                if let Some(source) = items(&d["sessions"]).iter().find(|s| s["agent"] == agent && s["id"] == sid) {
                                    if ui.link(if text(&source["title"]).is_empty() { "查看使用会话" } else { text(&source["title"]) }).clicked() {
                                        *inspect = Some((agent.to_owned(), sid.to_owned()));
                                    }
                                }
                            }
                        }
                        ui.horizontal_wrapped(|ui| {
                            if cleanup || a["used"] == true {
                                capability_actions(ui, e, client, confirm, cleanup);
                            }
                            if cleanup && d["capabilities"]["rules"][text(&e["id"])]["mute"] != true
                            {
                                dismissal(ui, e, send);
                            }
                        });
                    },
                );
            });
        }
    });
}
fn cap_matches(d: &Value, e: &Value, q: &str) -> bool {
    let agent = text(&e["agent"]);
    match_query(
        q,
        &[
            agent,
            client_name(&d["hub"], agent),
            text(&e["name"]),
            text(&e["origin"]),
            text(&e["kind"]),
            finding_label(text(&e["care"]["kind"])),
        ],
    )
}

impl Screen {
    pub(in crate::window) fn reuse_context(
        &mut self,
        ui: &mut Ui,
        task: &work::tasks::Task<'_>,
        s: &Snapshot,
        send: &mut Option<Action>,
    ) {
        if task.sid.is_empty() || task.agent.is_empty() {
            return;
        }
        let d = &s.data;
        let Some((idx, session)) = items(&d["sessions"])
            .iter()
            .enumerate()
            .find(|(_, v)| v["agent"] == task.agent && v["id"] == task.sid)
        else {
            return;
        };
        if session["routine"].is_string() {
            return;
        }
        if let Some(r) = s.report.rounds.iter().rev().find(|r| r.session == idx) {
            if !r.muted && !r.hold && !r.limited && !r.carried.is_empty() {
                ui.label(strong(ui, "同目录上次核对过", 14.));
                ui.label(
                    r.carried
                        .iter()
                        .map(|k| label(k))
                        .collect::<Vec<_>>()
                        .join("、"),
                );
                meta(ui, &["仅作本次自检参考，请核对适用条件。"]);
            }
        }
        // Only consider successful usage in this source session. An equal
        // display name or a matching task caption is insufficient.
        let mut caps = items(&d["capabilities"]["items"])
            .iter()
            .filter(|e| {
                e["agent"] == task.agent
                    && e["care"]["reusable"] == true
                    && items(&e["care"]["ok_sessions"])
                        .iter()
                        .any(|sid| sid == task.sid)
            })
            .collect::<Vec<_>>();
        caps.sort_by_key(|e| std::cmp::Reverse(e["care"]["last"].as_i64()));
        if !caps.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(strong(ui, "原会话用成功过", 14.));
                for e in caps.iter().take(4) {
                    if ui.link(text(&e["name"])).clicked() {
                        self.open_filtered(9, text(&e["name"]), send);
                    }
                }
            });
        }
        if task.agent == "codex" {
            if let Some(rel) = items(&d["relations"])
                .iter()
                .filter(|v| v["sid"] == task.sid && v["follow"]["sid"].is_string())
                .max_by_key(|v| v["at"].as_i64())
            {
                let prev = &rel["follow"];
                let prior = text(&prev["sid"]);
                if !prior.is_empty()
                    && prior != task.sid
                    && items(&d["sessions"]).iter().any(|v| {
                        v["agent"] == task.agent && v["id"] == prior && !v["routine"].is_string()
                    })
                {
                    if ui
                        .link("内置助手识别到可能相关的前一段工作")
                        .on_hover_text(text(&prev["text"]))
                        .clicked()
                    {
                        self.open_session(task.agent, prior, send);
                    }
                }
            }
        }
    }

    pub(in crate::window) fn open_filtered(
        &mut self,
        page: usize,
        q: &str,
        send: &mut Option<Action>,
    ) {
        self.visit(page, send);
        self.route.query = q.to_string();
        self.route.docs_tab = 0;
    }
    pub(super) fn accumulation(
        &mut self,
        ui: &mut Ui,
        s: &Snapshot,
        q: &str,
        send: &mut Option<Action>,
    ) {
        let d = &s.data;
        let methods = self
            .tools
            .results
            .get("work-methods")
            .unwrap_or(&Value::Null);
        let mut open = None;
        let mut ready = vec![];
        let mut trial = 0;
        for m in items(&methods["items"]) {
            let recipe = &m["recipe"];
            if !match_query(
                q,
                &[
                    text(&recipe["title"]),
                    text(&recipe["keyword"]),
                    text(&m["owner"]),
                    text(&recipe["steps"]),
                ],
            ) {
                continue;
            }
            if m["ready"] == true && matches!(text(&m["mode"]), "trial" | "shared") {
                ready.push(m);
            } else if m["mode"] == "trial" {
                trial += 1;
            }
        }
        let learning = &methods["learning"];
        let state = if methods.is_null() {
            "尚未读取方法记录"
        } else if learning["enabled"] == true && learning["paused"] == true {
            "内置助手已暂停"
        } else if learning["enabled"] == true {
            "内置助手已启用 · 从已验收的交付中提炼"
        } else if methods["enabled"] == true && methods["automatic"] == true {
            "执行端复盘已启用"
        } else if methods["enabled"] == true {
            "方法试用已启用"
        } else {
            "自动提炼未启用"
        };
        section(
            ui,
            Glyph::Idea,
            "经过验证的方法",
            Some(ready.len()),
            |ui| {
                if ui.button("全部方法与设置").clicked() {
                    open = Some(8);
                }
            },
        );
        card(ui, |ui| {
            meta(ui, &[state, &format!("{trial} 项试用中")]);
            if ready.is_empty() {
                ui.label(if q.is_empty() {
                    "有验收和对照依据后，适用的做法会出现在这里。"
                } else {
                    "没有匹配的方法"
                });
            }
            for m in ready.iter().take(self.route.limit.max(8)) {
                let r = &m["recipe"];
                ui.push_id(text(&m["id"]), |ui| {
                    ui.collapsing(
                        format!(
                            "{}  ·  达标 {} 次  ·  {}",
                            text(&r["title"]),
                            m["wins"],
                            if m["mode"] == "shared" {
                                "已共享"
                            } else {
                                "原项目试用"
                            }
                        ),
                        |ui| {
                            for (name, k) in [
                                ("做法", "steps"),
                                ("自检", "verify"),
                                ("不适用情形", "avoid"),
                            ] {
                                if !text(&r[k]).is_empty() {
                                    ui.label(strong(ui, name, 14.));
                                    ui.label(text(&r[k]));
                                }
                            }
                            meta(ui, &[text(&m["owner"]), text(&r["keyword"])]);
                        },
                    );
                });
            }
        });
        let mut inspect = None;
        let mut patterns = BTreeMap::new();
        for r in s
            .report
            .rounds
            .iter()
            .rev()
            .filter(|x| x.evidenced_checks())
        {
            let session = &d["sessions"][r.session];
            let area = text(&session["workspace"]);
            let subject = if r.intent == "review" {
                label("review-records")
            } else {
                label(r.intent)
            };
            let names = r
                .checks
                .iter()
                .map(|k| label(k))
                .collect::<Vec<_>>()
                .join("、");
            if area.is_empty() || !match_query(q, &[area, subject, &names]) {
                continue;
            }
            let group = patterns
                .entry((text(&session["agent"]), area, subject, names))
                .or_insert((r, 0usize));
            group.1 += 1;
        }
        if !patterns.is_empty() {
            let mut groups = patterns.into_iter().collect::<Vec<_>>();
            groups.sort_by_key(|(_, (r, n))| std::cmp::Reverse((*n, r.last)));
            section(
                ui,
                Glyph::Check,
                "原端核验过的做法",
                Some(groups.len()),
                |_| {},
            );
            card(ui, |ui| {
                meta(
                    ui,
                    &["来自执行端回报，仅供核对。30 天内，同目录的同类工作会自动提示相关检查。"],
                );
                for ((agent, area, subject, names), (r, n)) in
                    groups.iter().take(self.route.limit.max(8))
                {
                    let row = &d["sessions"][r.session];
                    ui.push_id(("pattern", r.session, r.start), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .link(format!(
                                    "{} · {}",
                                    crate::delegation::workspace_label(area),
                                    subject
                                ))
                                .on_hover_text(*area)
                                .clicked()
                            {
                                inspect = Some((agent.to_string(), text(&row["id"]).to_owned()));
                            }
                            ui.label(names);
                            meta(ui, &[&format!("{n} 次"), &time(r.last)]);
                        });
                    });
                }
            });
            if groups.len() > self.route.limit.max(8) && ui.button("更多核验记录").clicked() {
                self.route.limit = self.route.limit.max(8) + 20;
            }
        }
        let mut caps = items(&d["capabilities"]["items"])
            .iter()
            .filter(|e| (e["care"]["observed"] == true || e["care"]["used"] == true) && cap_matches(d, e, q))
            .collect::<Vec<_>>();
        caps.sort_by_key(|e| {
            std::cmp::Reverse((
                e["care"]["reusable"] == true,
                e["care"]["sessions"].as_u64(),
                e["care"]["last"].as_i64(),
            ))
        });
        section(
            ui,
            Glyph::Blocks,
            "用过的技能和插件 · 历史",
            Some(caps.len()),
            |ui| {
                if ui.button("全部能力").clicked() {
                    open = Some(9);
                }
            },
        );
        let recommend = caps.iter().filter(|e| e["care"]["reusable"] == true).count();
        let sources = items(&d["capabilities"]["sources"]);
        card(ui, |ui| {
            ui.label(strong(ui, &format!("当前可推荐 {recommend} 项"), 15.));
            if caps.is_empty() {
                ui.weak("当前覆盖内没有匹配的读取或调用证据。");
            }
            ui.collapsing("识别覆盖", |ui| {
                if sources.is_empty() {
                    ui.weak("尚未取得来源覆盖信息");
                }
                for src in sources {
                    let sampled = src["sampled"].as_u64().unwrap_or(0);
                    let indexed = src["indexed"].as_u64().unwrap_or(0);
                    meta(ui, &[client_name(&d["hub"], text(&src["agent"])), text(&src["scope"]),
                        &format!("{sampled}/{indexed} 已采样/索引"), text(&src["coverage"]),
                        if src["partial"] == true || !text(&src["error"]).is_empty() { "部分覆盖或读取异常" } else { "" }]);
                }
                ui.weak("未记录的使用不等于从未使用。当前版本、依赖及有效性另行核对。");
            });
        });
        if !caps.is_empty() {
            cap_records(
                ui,
                d,
                &caps,
                false,
                self.route.limit.max(6),
                &mut self.confirm,
                send,
                &mut inspect,
            );
        }
        if (caps.len() > self.route.limit.max(6) || ready.len() > self.route.limit.max(8))
            && ui.button("显示更多记录").clicked()
        {
            self.route.limit = self.route.limit.max(8) + 20;
        }
        let unmatched = items(&d["capabilities"]["unmatched_uses"])
            .iter()
            .filter(|e| cap_matches(d, e, q))
            .collect::<Vec<_>>();
        if !unmatched.is_empty() {
            ui.collapsing(
                format!("另有 {} 项使用记录未能对应到唯一安装项", unmatched.len()),
                |ui| {
                    meta(ui, &["这些记录无法确认当前版本，暂不推荐或派单。"]);
                    for e in unmatched.iter().take(self.route.limit.max(8)) {
                        meta(
                            ui,
                            &[
                                client_name(&d["hub"], text(&e["agent"])),
                                text(&e["name"]),
                                &format!("{} 条", e["count"]),
                                &time(e["at"].as_i64().unwrap_or(0)),
                            ],
                        );
                    }
                    if unmatched.len() > self.route.limit.max(8)
                        && ui.button("更多调用记录").clicked()
                    {
                        self.route.limit = self.route.limit.max(8) + 20;
                    }
                },
            );
        }
        let notes = crate::memory_checks::SOURCES
            .iter()
            .flat_map(|p| items(d.pointer(p).unwrap_or(&Value::Null)))
            .filter(|m| {
                m["care"].is_null()
                    && match_query(
                        q,
                        &[
                            text(&m["title"]),
                            text(&m["source_id"]),
                            text(&m["rel_path"]),
                        ],
                    )
            })
            .count();
        section(ui, Glyph::Book, "记忆和规则", Some(notes), |ui| {
            if ui.button("查看原文").clicked() {
                open = Some(4);
            }
        });
        card(ui, |ui| {
            meta(
                ui,
                &["保留各端的原始归属。重复、过期和冲突提示集中在「清理」。"],
            );
        });
        if let Some((agent, id)) = inspect {
            self.open_session(&agent, &id, send);
        } else if let Some(page) = open {
            self.open_filtered(page, q, send);
        }
    }
}

impl Screen {
    pub(super) fn cleanup(
        &mut self,
        ui: &mut Ui,
        s: &Snapshot,
        q: &str,
        send: &mut Option<Action>,
    ) {
        let d = &s.data;
        let mut open = None;
        let mut opened_doc = None;
        let mut cap_inspect = None;
        let view = self.tools.results.get("artifacts");
        section(
            ui, Glyph::Files, "按会话整理产物",
            view.map(|v| items(&v["items"]).len()),
            |ui| {
                if ui.button("全部文件与比对").clicked() { open = Some((7, q)); }
            },
        );
        if let Some(v) = view {
            file_drawers(ui, d, v, q, &mut self.route.limit, &mut self.confirm, &mut self.tools.form, send);
        } else {
            card(ui, |ui| meta(ui, &["暂无本机盘点结果"]));
        }
        section(ui, Glyph::History, "本机快照", None, |ui| {
            if ui.button("重新盘点").clicked() {
                *send = Some(self.refresh(true));
            }
        });
        card(ui, |ui| {
            if let Some(v) = self.tools.results.get("memory-policy") {
                let p = &v["policy"];
                let stats = &v["stats"];
                meta(
                    ui,
                    &[
                        if p["auto_dedup"] == true {
                            "自动去重已开启"
                        } else {
                            "自动去重已关闭"
                        },
                        if p["auto_prune"] == true {
                            "按保留期自动清理"
                        } else {
                            "旧快照手动清理"
                        },
                        &format!(
                            "已复用 {} 份内容",
                            stats["shared"].as_u64().unwrap_or_default()
                        ),
                        &format!(
                            "节省 {}",
                            file_size(stats["saved_bytes"].as_u64().unwrap_or_default())
                        ),
                    ],
                );
                self.snapshot_policy(ui);
            } else if d["hub"]["server"]["demo"] == true {
                meta(ui, &["演示模式不操作真实快照"]);
            } else {
                meta(ui, &["尚未读取快照策略"]);
                if ui.button("读取策略").clicked() {
                    *send = Some(("memory-policy", json!({"action":"query"})));
                }
            }
        });
        let mut docs = vec![];
        let mut hidden_docs = vec![];
        for path in crate::memory_checks::SOURCES {
            for doc in items(d.pointer(path).unwrap_or(&Value::Null)) {
                let care = &doc["care"];
                if text(&care["kind"]).is_empty()
                    || !match_query(
                        q,
                        &[
                            text(&doc["title"]),
                            text(&doc["rel_path"]),
                            text(&doc["source_id"]),
                            finding_label(text(&care["kind"])),
                        ],
                    )
                {
                    continue;
                }
                if care["muted"] == true {
                    hidden_docs.push(doc);
                } else {
                    docs.push(doc);
                }
            }
        }
        let mut caps = vec![];
        let mut hidden_caps = vec![];
        let mut listed = vec![];
        for e in items(&d["capabilities"]["items"]) {
            let kind = text(&e["care"]["kind"]);
            if kind.is_empty() || !cap_matches(d, e, q) {
                continue;
            }
            if e["care"]["muted"] == true {
                hidden_caps.push(e);
            } else if kind == "listed" {
                listed.push(e);
            } else {
                caps.push(e);
            }
        }
        caps.sort_by_key(|e| match text(&e["care"]["kind"]) {
            "problem" => 0,
            "duplicate" => 1,
            "stale" => 2,
            _ => 3,
        });
        let limit = self.route.limit.max(5);
        let memory_title = if docs.is_empty() && d["checks_partial"] != true {
            "记忆和规则 · 暂无待核查项"
        } else {
            "记忆和规则"
        };
        section(
            ui,
            Glyph::Book,
            memory_title,
            (!docs.is_empty()).then_some(docs.len()),
            |ui| {
                if ui.button("查看全部").clicked() {
                    open = Some((4, q));
                }
            },
        );
        let mut show_docs = |ui: &mut Ui, docs: &[&Value], send: &mut Option<Action>| {
            records(ui, |ui| {
                for (n, doc) in docs.iter().take(limit).enumerate() {
                    if n > 0 {
                        divider(ui);
                    }
                    let key = text(&doc["care"]["key"]);
                    let source = text(&doc["source_id"]);
                    let title = text(&doc["title"]);
                    let path = text(&doc["rel_path"]);
                    ui.push_id(("doc-care", key), |ui| {
                        record(
                            ui,
                            Mark::Symbol(Glyph::Book),
                            if title.is_empty() { path } else { title },
                            &joined(&[client_name(&d["hub"], source), path]),
                            "",
                            finding_label(text(&doc["care"]["kind"])),
                            |ui| {
                                if let Some(peer) = doc["care"]["peer"].as_str() {
                                    meta(ui, &["同一来源和范围内有相同的显示内容，原件已保留。"]);
                                    if !peer.is_empty()
                                        && ui.link(format!("查看另一份 · {peer}")).clicked()
                                    {
                                        opened_doc = Some(peer.to_owned());
                                    }
                                }
                                for flag in items(&doc["flags"]) {
                                    ui.label(format!(
                                        "第 {} 行 · {}",
                                        flag["line"],
                                        text(&flag["reason"])
                                    ));
                                }
                                ui.horizontal_wrapped(|ui| {
                                    if ui.button("查看原文").clicked() {
                                        opened_doc = Some(
                                            if path.is_empty() { title } else { path }.to_owned(),
                                        );
                                    }
                                    dismissal(ui, doc, send);
                                });
                            },
                        );
                    });
                }
            });
        };
        if d["checks_partial"] == true {
            ui.colored_label(colors(ui).warn, "仅检查了部分记忆和规则。");
        }
        if !docs.is_empty() {
            show_docs(ui, &docs, send);
        }
        section(
            ui,
            Glyph::Blocks,
            if caps.is_empty() && listed.is_empty() {
                "技能和插件 · 暂无待核查项"
            } else {
                "技能和插件待核查"
            },
            (!caps.is_empty()).then_some(caps.len()),
            |ui| {
                if ui.button("全部能力").clicked() {
                    open = Some((9, q));
                }
            },
        );
        if !caps.is_empty() {
            cap_records(ui, d, &caps, true, limit, &mut self.confirm, send, &mut cap_inspect);
        }
        if !listed.is_empty() {
            listed.sort_by_key(|e| std::cmp::Reverse(e["care"]["listed"].as_u64()));
            let caption = format!("识别诊断 · {} 项仅见加载", listed.len());
            ui.collapsing(caption, |ui| {
                meta(ui, &["近 30 天至少 3 个会话列出。部分客户端不记录调用，字符数只统计已知说明，每个会话计一次。"]);
                cap_records(ui, d, &listed, true, limit, &mut self.confirm, send, &mut cap_inspect);
                if listed.len() > limit && ui.button("查看更多加载记录").clicked() {
                    self.route.limit = limit + 20;
                }
            });
        }
        if !hidden_docs.is_empty() || !hidden_caps.is_empty() {
            ui.collapsing(
                format!("已收起 {} 条", hidden_docs.len() + hidden_caps.len()),
                |ui| {
                    if !hidden_docs.is_empty() {
                        show_docs(ui, &hidden_docs, send);
                    }
                    if !hidden_caps.is_empty() {
                        cap_records(ui, d, &hidden_caps, true, limit, &mut self.confirm, send, &mut cap_inspect);
                    }
                },
            );
        }
        if [docs.len(), caps.len(), hidden_docs.len(), hidden_caps.len()]
            .into_iter()
            .any(|n| n > limit)
            && ui.button("更多检查结果").clicked()
        {
            self.route.limit = limit + 20;
        }
        if let Some(filter) = opened_doc {
            self.open_filtered(4, &filter, send);
        } else if let Some((page, filter)) = open {
            self.open_filtered(page, filter, send);
        }
    }
}
