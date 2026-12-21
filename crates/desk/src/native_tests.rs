use super::*;
use std::{
    fs,
    path::PathBuf,
    process::{Child, Command},
};

#[path = "project_replay.rs"]
mod project_replay;

// The project audit reads only memory identities, never bodies or artifact inventory.
fn replay_input(areas: bool) -> Result<(PathBuf, Value)> {
    let dir = PathBuf::from(
        std::env::var_os("TRELLIS_REVIEW_DATA")
            .context("set TRELLIS_REVIEW_DATA to a Trellis data directory")?,
    );
    anyhow::ensure!(dir.is_absolute());
    let open = |file: &str| -> Result<rusqlite::Connection> {
        let db =
            trellis_local::storage::open_local(&dir.join(file))?.context("missing database")?;
        db.pragma_update(None, "query_only", true)?;
        Ok(db)
    };
    let local = open("desk.db")?;
    crate::client_dirs::restore(&local)?;
    let db = open("trellis.db")?;
    let read = |sql: &str| -> Result<Value> {
        let mut query = db.prepare(sql)?;
        let names = query
            .column_names()
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        let mut cursor = query.query([])?;
        let mut rows = Vec::new();
        while let Some(row) = cursor.next()? {
            let mut v = json!({});
            for (n, k) in names.iter().enumerate() {
                v[k] = match k.as_str() {
                    "blocked" => json!(row.get::<_, bool>(n)?),
                    "progress" => json!(row.get::<_, i64>(n)?),
                    _ => json!(row.get::<_, Option<String>>(n)?),
                };
            }
            rows.push(v);
        }
        Ok(Value::Array(rows))
    };
    let mut hub = json!({"server":{"demo":false}});
    hub["tasks"] =
        read("SELECT id,title,project_id,status,driver_agent,session_ref,updated_at,priority,due,blocked,progress FROM tasks ORDER BY lane_order,updated_at DESC")?;
    hub["projects"] = read("SELECT id,name FROM projects")?;
    if areas {
        hub["inbox"]=read("SELECT id,agent_id,kind,title,summary,status,created_at FROM inbox WHERE status='pending' ORDER BY created_at DESC")?;
        hub["capability_orders"] =
            read("SELECT id,status FROM capability_orders WHERE status='review'")?;
        hub["memory_docs"]=read("SELECT id,source_id,workspace,rel_path,title,layer,content,captured_at FROM memory_values
        WHERE privacy_version>=1 AND rid IN (SELECT rid FROM memory_versions WHERE n=1) ORDER BY captured_at DESC,rid DESC")?;
    } else {
        // Hub filters legacy identifiers at read time. Do not skip those
        // versions or load legacy bodies for an identity-only check.
        let mut docs = read(
            "SELECT source_id,workspace,rel_path FROM memory_docs
            WHERE rowid IN (SELECT rid FROM memory_versions WHERE n=1)",
        )?;
        docs.as_array_mut().unwrap().retain(|doc| {
            ["workspace", "rel_path"]
                .iter()
                .all(|&k| trellis_local::privacy::safe_text(text(&doc[k])))
        });
        let mut bindings = read("SELECT label,root_digest FROM myagents_workspaces")?;
        bindings.as_array_mut().unwrap().retain(|row| {
            trellis_local::privacy::order_field(text(&row["label"]), 512)
                && trellis_local::is_sha256(text(&row["root_digest"]))
                && items(&docs)
                    .iter()
                    .any(|m| m["source_id"] == "myagents" && m["workspace"] == row["label"])
        });
        hub["myagents_workspaces"] = bindings;
        hub["memory_docs"] = docs;
    }
    let mut data = crate::sources::scan(&dir, &hub, false, &Default::default());
    data["hub"] = hub;
    data["local"] = crate::local::read(&local)?;
    data["review"] = crate::history::load(&dir)?;
    if areas {
        data["rule_docs"] = json!(crate::memory_checks::global_rules());
        data["capabilities"] = crate::capabilities::read_snapshot(&local, false, &Value::Null)?;
        data["activity"] = crate::review::replay_activity(&local)?;
        data["activity"]["file_links"] = crate::review::replay_links(&local, &data)?;
    } else {
        data["mapping_count"] = json!(local.query_row(
            "SELECT COUNT(*) FROM mapped_sources",
            [],
            |r| r.get::<_, i64>(0)
        )?);
    }
    data["activity"]["task_decisions"] = crate::lifecycle::decisions(&local)?;
    crate::lifecycle::apply(&mut data);
    crate::delegation::annotate(&mut data);
    Ok((dir, data))
}

/// Replay without a Hub server, scanner writes, model requests, or outbound
/// orders. The desk database and the installed clients are opened read-only.
/// Only previously filtered, current Hub memory documents are included.
#[test]
#[ignore = "reads installed clients and a specified local Trellis catalog; aggregate output only"]
fn replay_three_areas() -> Result<()> {
    use crate::records::field;
    let (dir, mut data) = replay_input(true)?;
    crate::memory_checks::Cache::default().inspect(&mut data, chrono::Local::now().date_naive());
    let mut files = crate::artifacts::replay_index(&dir, &data);
    files["compared"] = crate::artifacts::similar_documents(&files);
    let now = chrono::Utc::now().timestamp_millis();
    let manual = crate::identity::stamp(&data["local"]);
    let Snapshot {
        data,
        report,
        brief,
    } = Snapshot::from_state(data, now);
    let mut counts = std::collections::BTreeMap::new();
    for n in &brief.needs {
        *counts.entry(n.label).or_insert(0usize) += n.count;
    }
    println!(
        "areas assistant decisions={} categories={counts:?}",
        brief.count(now)
    );
    assert_eq!(manual, crate::identity::stamp(&data["local"]));
    let mut decisions = 0;
    for row in items(&data["extracted"]) {
        let id = crate::identity::auto_id(row);
        let t = work::tasks::Task::read(&data, row);
        if let Some(flag) = data["local"]["flags"][&id].as_str() {
            decisions += 1;
            assert!(t.state() == flag || t.state() == "shelved" || t.state() == "blocked");
        }
    }
    let route = Route::default();
    let board = route.tasks(&data, "").collect::<Vec<_>>();
    for item in items(&data["review"]["items"]) {
        let id = crate::identity::review_id(item);
        let matching = board.iter().filter(|t| t.id.as_ref() == id).count();
        assert_eq!(
            matching,
            usize::from(data["local"]["flags"][&id] != "hidden")
        );
    }
    println!(
        "areas respected manual={decisions} maintained={} board={}",
        items(&data["local"]["upkeep"])
            .iter()
            .filter(|r| r["state"] == "active")
            .count(),
        board.len()
    );
    let mut task_counts = std::collections::BTreeMap::<String, usize>::new();
    for task in &board {
        *task_counts.entry(task.state().to_owned()).or_default() += 1;
    }
    let priorities = work::tasks::priorities(&data);
    assert!(priorities
        .iter()
        .all(|t| !crate::lifecycle::stopped(t.state())));
    println!(
        "areas states={task_counts:?} idle={}",
        data["idle_days"].as_object().unwrap().len()
    );
    // Check for explicit instructions missed by an older index. The same
    // role-aware adapter is used in production. Never emit source text or IDs.
    let pending = board
        .iter()
        .filter(|t| matches!(t.state(), "todo" | "doing" | "unsure") && !t.sid.is_empty())
        .map(|t| (t.agent, t.sid))
        .collect::<std::collections::BTreeSet<_>>();
    let index = crate::handoff::MyAgentIndex::load();
    let (mut readable, mut directives) = (0, 0);
    let mut by_source = std::collections::BTreeMap::new();
    for &(agent, sid) in &pending {
        let (lines, _) = crate::handoff::review_lines(agent, sid, index.as_ref());
        let has_text = lines
            .iter()
            .any(|(user, text, _)| *user && !text.trim().is_empty());
        let m = by_source.entry(agent).or_insert([0usize; 4]);
        m[0] += 1;
        m[1] += usize::from(
            items(&data["sessions"])
                .iter()
                .any(|s| s["agent"] == agent && s["id"] == sid),
        );
        m[2] += usize::from(has_text);
        m[3] += usize::from(
            lines
                .iter()
                .any(|(user, text, at)| *user && !text.trim().is_empty() && at.is_some()),
        );
        readable += usize::from(has_text);
        directives += lines
            .iter()
            .filter(|(user, msg, at)| {
                *user && at.is_some() && crate::lifecycle::directive(msg).is_some()
            })
            .count();
    }
    println!(
        "areas pending sessions={} readable={readable} explicit={directives} by_source(total,indexed,body,dated)={by_source:?}",
        pending.len()
    );
    let sessions = items(&data["sessions"]);
    let runs = report.sessions.iter().filter(|s| s.routine).count();
    assert_eq!(sessions.len(), report.sessions.len());
    assert_eq!(runs, report.routines.iter().map(|g| g.count).sum::<usize>());
    for row in &report.sessions {
        let s = &sessions[row.index];
        if row.routine {
            assert!(!row.pinned && !text(&s["routine"]).is_empty());
            assert!(!crate::local::upkeep_reference(
                &data["local"],
                text(&s["agent"]),
                text(&s["id"]),
                ""
            ));
            assert!(!matches!(
                text(&s["state"]),
                "waiting" | "blocked" | "waiting_for_user"
            ));
        }
    }
    let mut counts = std::collections::BTreeMap::new();
    for s in sessions {
        let c = counts.entry(field(s, "agent")).or_insert([0usize; 3]);
        c[0] += 1;
        c[1] += usize::from(s["routine"].is_string());
    }
    for g in &report.routines {
        counts.get_mut(g.agent.as_str()).unwrap()[2] += g.count;
    }
    let relays: Vec<_> = report.sessions.iter().filter_map(|r| r.forwards).collect();
    assert_eq!(relays.iter().sum::<usize>(), relays.len());
    println!(
        "areas forwards={} groups={}",
        relays.len(),
        relays.iter().filter(|&&n| n > 1).count()
    );
    let entries = items(&data["capabilities"]["items"]);
    let mut issues = std::collections::BTreeMap::new();
    for e in entries {
        *issues.entry(field(&e["care"], "kind")).or_insert(0) += 1;
    }
    let docs = crate::memory_checks::SOURCES
        .into_iter()
        .flat_map(|p| items(data.pointer(p).unwrap_or(&Value::Null)))
        .collect::<Vec<_>>();
    let mut alerts = std::collections::BTreeMap::new();
    for doc in &docs {
        *alerts.entry(field(&doc["care"], "kind")).or_insert(0) += 1;
    }
    let f = items(&files["items"]);
    let mut actions = std::collections::BTreeMap::new();
    for ev in items(&data["capabilities"]["events"]) {
        *actions.entry(field(ev, "action")).or_insert(0) += 1;
    }
    println!(
        "areas sessions={} auto={} groups={} errors={} sources(total,hint,folded)={counts:?}",
        sessions.len(),
        runs,
        report.routines.len(),
        items(&data["errors"]).len()
    );
    println!("areas work hub={} reviewed={} local={} receipts={} priorities={} rounds={} checks={} carried={}",items(&data["hub"]["tasks"]).len(),items(&data["review"]["items"]).len(),items(&data["extracted"]).len(),data["stage_receipts"],work::tasks::priorities(&data).len(),report.rounds.len(),report.rounds.iter().filter(|r|r.evidenced_checks()).count(),report.rounds.iter().filter(|r|!r.carried.is_empty()).count());
    println!(
        "areas learn current={} successful={} used={} checks={issues:?} events={actions:?}",
        entries.len(),
        entries
            .iter()
            .filter(|e| e["care"]["reusable"] == true)
            .count(),
        entries.iter().filter(|e| e["care"]["used"] == true).count()
    );
    println!("areas clean documents={} findings={alerts:?} partial={} files={} groups={} candidates={} compared={} equal_groups={} skipped={}",docs.len(),data["checks_partial"],f.len(),f.iter().map(|f|field(f,"group_ref")).collect::<std::collections::HashSet<_>>().len(),f.iter().filter(|f|f["candidate"]==true).count(),files["compared"]["read"],items(&files["compared"]["sets"]).len(),files["compared"]["skipped"]);
    let ctx = egui::Context::default();
    theme(&ctx);
    let mut screen = Screen {
        snapshot: Arc::new(Snapshot {
            data,
            report,
            brief,
        }),
        ..Default::default()
    };
    screen.display("inventory", json!({}), json!({"files":files}));
    for width in [880., 1200.] {
        for (page, tab) in [
            (0, 0),
            (1, 0),
            (2, 0),
            (2, 4),
            (2, 5),
            (LEARN, 0),
            (CLEAN, 0),
            (7, 0),
            (11, 0),
        ] {
            screen.route.page = page;
            screen.route.session_tab = tab;
            if page == 2 && tab == 0 {
                assert!(screen
                    .route
                    .sessions(&screen.snapshot, "")
                    .all(|row| !row.routine));
            }
            let result = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 680.),
                    )),
                    ..Default::default()
                },
                |ui| assert!(screen.draw(ui, false).is_none()),
            );
            assert!(!result.shapes.is_empty());
        }
        screen.visit(0, &mut None);
        let before = screen.route.clone();
        for tab in 0..3 {
            screen.assistant.show(tab);
            for _ in 0..3 {
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 680.),
                        )),
                        ..Default::default()
                    },
                    |ui| assert!(screen.draw(ui, false).is_none()),
                );
                assert!(!output.shapes.is_empty());
            }
            assert_eq!(screen.route, before);
        }
        screen.assistant.hide();
    }
    Ok(())
}

// No HWND, no clipboard and no client activation during render checks.
pub(crate) fn render_records(mut data: Value, report: Report) {
    let all = [json!({"agent":"codex","scope":"shared"})];
    let projection = lookup::project(&data, &all);
    let extended = [json!({"agent":"codex","scope":"shared","reuse":true})];
    let enriched = lookup::project(&data, &extended);
    let generic = [json!({"agent":"codex","scope":"shared","reuse":true,"extract":true})];
    let batches =
        crate::handoff::lessons::collect(&data, &generic, &lookup::excluded_sessions(&data));
    let mut projected = enriched.clone();
    lookup::append_lessons(&mut projected, &batches);
    crate::handoff::lessons::check_later_requests(
        &data,
        &lookup::excluded_sessions(&data),
        &projected,
    );
    let mut counts = std::collections::BTreeMap::new();
    for batch in &batches {
        let stats = counts.entry(text(&batch["source"])).or_insert([0usize; 7]);
        stats[0] += 1;
        stats[1] += batch["pairs"].as_u64().unwrap_or_default() as usize;
        let rows = items(&batch["rows"]);
        stats[2] += usize::from(!rows.is_empty());
        for row in rows {
            let card: trellis_local::experience::Lesson =
                serde_json::from_value(row["facts"].clone()).unwrap();
            assert!(card.valid());
            stats[3] += 1;
            stats[match card.category() {
                "limited" => 4,
                "rationale" => 5,
                _ => 6,
            }] += 1;
        }
    }
    println!(
        "generic sessions,pairs,matched,lessons,limited,rationale,reported {counts:?} indexed={}",
        projected.len() - enriched.len()
    );
    for term in [
        "升级", "发布", "迁移", "核对", "派单", "Trellis", "格式", "数据", "方案", "任务",
    ] {
        let count = |kind: &str| {
            projected
                .iter()
                .filter(|r| {
                    r["kind"] == kind
                        && (text(&r["caption"])
                            .to_lowercase()
                            .contains(&term.to_lowercase())
                            || (kind == "lesson"
                                && r["facts"]
                                    .to_string()
                                    .to_lowercase()
                                    .contains(&term.to_lowercase())))
                })
                .count()
                .min(10)
        };
        println!(
            "reuse term={term} fixed={} general={}",
            count("experience"),
            count("lesson")
        );
    }
    let mut corpus: Vec<_> = projected
        .iter()
        .filter(|r| r["kind"] == "lesson" || r["kind"] == "experience")
        .collect();
    corpus.sort_by_key(|r| (std::cmp::Reverse(text(&r["day"])), text(&r["entry"])));
    corpus.truncate(120);
    let shareable: Vec<_> = corpus.iter().map(|r| r["kind"] == "lesson").collect();
    let docs: Vec<_> = corpus
        .iter()
        .map(|r| {
            if r["kind"] == "experience" {
                return text(&r["caption"]).to_owned();
            }
            let card: trellis_local::experience::Lesson =
                serde_json::from_value(r["facts"].clone()).unwrap();
            card.searchable()
        })
        .collect();
    let mut distinct = std::collections::BTreeSet::new();
    let mut weak_hits = 0;
    let mut literal_hits = 0;
    for term in [
        "报价单位换算",
        "换场道具摆放",
        "分发站改主页",
        "异体字注释",
        "桌面文件迁移",
        "录制窗口",
        "视频成品预览检查",
        "界面执行状态",
        "账目金额汇总",
        "查找任务记忆",
        "外语听力训练",
        "水稻育种",
        "烘焙面包",
        "天文观测",
        "文件搬迁核对",
        "分发网站恢复",
        "批量上传评查",
        "录屏窗口前台",
        "记忆隔离任务发现",
        "单份上传页面",
        "原件入口对比",
        "视频产物单独检查",
        "路况拥堵预测",
        "海水盐度测量",
        "冬季养花技巧",
        "声乐练习",
    ] {
        let near = trellis_local::association::related(term, &docs, &shareable);
        let literal = docs.iter().filter(|s| s.contains(term)).count();
        weak_hits += usize::from(!near.is_empty());
        literal_hits += usize::from(literal != 0);
        distinct.extend(near.iter().map(|r| r.index));
        println!(
            "WEAK {term} literal={literal} candidates={} indirect={} slots={:?}",
            near.len(),
            near.iter().filter(|r| r.indirect).count(),
            near.iter().map(|r| r.index).collect::<Vec<_>>()
        );
    }
    println!(
        "WEAK total literal={literal_hits} weak={weak_hits} distinct={} general={}",
        distinct.len(),
        distinct.iter().filter(|&&i| shareable[i]).count()
    );
    // Probe the graph separately: use one literal prefix per shareable
    // record as the seed. Never print the prefix or returned excerpts.
    let mut bridges = 0;
    let mut probes = 0;
    for (slot, (doc, open)) in docs.iter().zip(&shareable).enumerate() {
        if !open {
            continue;
        }
        let Some(prefix) = doc
            .lines()
            .next()
            .unwrap()
            .split(|c: char| !c.is_alphanumeric())
            .find(|s| s.chars().count() >= 2)
        else {
            continue;
        };
        let seed: String = prefix.chars().take(12).collect();
        probes += 1;
        for link in trellis_local::association::related(&seed, &docs, &shareable)
            .iter()
            .filter(|r| r.indirect)
        {
            bridges += 1;
            println!(
                "WEAK bridge slots={slot}->{} widths={:?}",
                link.index,
                link.terms
                    .iter()
                    .map(|s| s.chars().count())
                    .collect::<Vec<_>>()
            );
        }
    }
    println!("WEAK seed_probes={probes} indirect={bridges}");
    let cards = |source: &str| {
        enriched
            .iter()
            .filter(|r| r["kind"] == "experience" && r["source"] == source)
            .count()
    };
    let query = std::env::var("TRELLIS_REPLAY_QUERY").unwrap_or_else(|_| "分发网站".into());
    let site = enriched
        .iter()
        .find(|r| r["kind"] == "experience" && text(&r["caption"]).contains(&query));
    if std::env::var_os("TRELLIS_REPLAY_QUERY").is_some() {
        let found = site.expect("expected matching historical record");
        assert!(text(&found["caption"]).contains(&format!("{query}分发网站")));
        let own = lookup::project(
            &data,
            &[json!({"agent":"codex","scope":"own","reuse":true})],
        );
        assert!(!own.iter().any(|r| r["entry"] == found["entry"]));
    }
    println!(
        "reuse myagents={} codex={} site={} aliases={} fields={}",
        cards("myagents"),
        cards("codex"),
        site.is_some(),
        site.is_some_and(|r| text(&r["caption"]).contains("分发网站")),
        site.map(|r| text(&r["facts"])).unwrap_or_default()
    );
    assert!(!projection.iter().any(|r| r["kind"] == "experience"));
    let own = lookup::project(&data, &[json!({"agent":"codex","scope":"own"})]);
    assert!(own.iter().all(|r| r["source"] == "codex"));
    for word in ["升级", "发布", "迁移", "核对", "派单", "Trellis"] {
        let hits = |rows: &[Value]| {
            rows.iter()
                .filter(|r| {
                    text(&r["caption"])
                        .to_lowercase()
                        .contains(&word.to_lowercase())
                })
                .count()
                .min(10)
        };
        println!(
            "offline keyword={word} codex={} shared={}",
            hits(&own),
            hits(&projection)
        );
    }
    assert!(lookup::project(&data, &[]).is_empty());
    for session in data["sessions"].as_array_mut().unwrap() {
        session["title"] = json!("替换会话标题");
    }
    assert!(lookup::project(&data, &all) == projection);
    assert!(lookup::project(&data, &extended) == enriched);
    assert!(
        lookup::project(&data, &generic) == projected,
        "session titles affected lessons"
    );
    println!(
        "offline candidates={} mentions={} requests={} checklists={} default=0 changed_by_title=0",
        projection.len(),
        projection.iter().filter(|r| r["kind"] == "mention").count(),
        projection
            .iter()
            .filter(|r| r["kind"] == "reference")
            .count(),
        projection
            .iter()
            .filter(|r| r["kind"] == "session_task")
            .count()
    );
    render(Arc::new(Snapshot::assemble(data, report)));
}
fn render(snapshot: Arc<Snapshot>) {
    let ctx = egui::Context::default();
    theme(&ctx);
    for (mode, size) in [
        (egui::Theme::Light, egui::vec2(1024., 680.)),
        (egui::Theme::Dark, egui::vec2(880., 560.)),
    ] {
        ctx.set_theme(mode);
        let mut screen = Screen {
            snapshot: snapshot.clone(),
            ..Screen::default()
        };
        for page in 0..PAGES.len() + 2 {
            screen.route.page = page.min(PAGES.len() - 1);
            if page == PAGES.len() {
                screen.create(&Value::Null, Value::Null);
            }
            if page == PAGES.len() + 1 {
                screen.confirm = Some(("确认派单".into(), ("work-dispatch", json!({}))));
            }
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                },
                |ui| assert!(screen.draw(ui, false).is_none()),
            );
            assert!(!output.shapes.is_empty());
        }
    }
}
#[test]
fn task_date_accepts_a_real_day_and_preserves_an_unchanged_legacy_label() {
    let mut p = json!({"due":"2028/2/29"});
    normalize_due(&mut p).unwrap();
    assert_eq!(p["due"], "2028-02-29");
    assert!(normalize_due(&mut json!({"due":"2027-02-29"})).is_err());
    let mut legacy = json!({"due":"今天","original_due":"今天"});
    normalize_due(&mut legacy).unwrap();
    assert_eq!(legacy, json!({"due":"今天"}));
}
#[test]
fn history_projection_requires_evidence_and_scope() {
    let mut d = json!({"sessions":[{"agent":"codex","id":"s","title":"不可信的会话名称"}],
        "extracted":[{"agent":"codex","session":"s","key":"a","source":"用户请求","title":"核对公开清单"},
            {"agent":"codex","session":"s","key":"b","source":"执行计划","title":"a/b"},
            {"agent":"codex","session":"s","key":"c","source":"用户请求","title":"password=unsafe"},
            {"agent":"codex","session":"s","key":"d","source":"未知来源","title":"不可信摘要"}],
        "local":{"notes":[{"title":"仅自己可见"}]}});
    assert!(lookup::project(&d, &[json!({"agent":"dsh","scope":"own"})]).is_empty());
    let scope = [json!({"agent":"codex","scope":"own"})];
    let v = lookup::project(&d, &scope);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0]["caption"], "核对公开清单");
    d["work_signals"]["s"] = json!([
        {"kind":"answer","at":1,"topics":["升级"]},
        {"kind":"user","at":2,"topics":["派单"]}]);
    let v = lookup::project(&d, &scope);
    assert_eq!(v.len(), 2);
    assert_eq!(v[1]["kind"], "mention");
    assert_eq!(v[1]["caption"], "派单");
    let id = format!("auto:{}", json!(["codex", "s", "a"]));
    d["local"]["flags"][&id] = json!("hidden");
    assert!(lookup::project(&d, &scope).is_empty());
    d["local"]["flags"] = json!({});
    d["local"]["pauses"][&id] = json!({"at":1});
    assert!(lookup::project(&d, &scope).is_empty());
}
#[test]
fn configuration_is_never_a_notice() {
    let Reply::Copy(secret, notice) = setup_reply(json!({"snippet":"test-secret"})).unwrap() else {
        panic!()
    };
    assert_eq!(secret, "test-secret");
    assert!(!notice.contains(&secret));
    for action in ["removed", "revoked", "requires_rotation"] {
        let mut result = json!({});
        result[action] = json!(true);
        assert!(matches!(setup_reply(result), Ok(Reply::Message(_))));
    }
    assert!(setup_reply(json!({})).is_err())
}
#[test]
fn bundled_fonts_cover_the_interface_without_system_fonts() {
    let ctx = egui::Context::default();
    theme(&ctx);
    let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
        let labels = format!("Trellis 小满，接着上次 · 下一步… {}", PAGES.concat());
        for font in [regular(14.), weight(16.)] {
            assert!(ui.fonts_mut(|fonts| fonts.has_glyphs(&font, &labels)));
        }
    });
}
#[test]
fn no_actions_on_render() {
    render(Arc::new(Snapshot::default()));
    let data = json!({"sessions":[{"id":"x","agent":"dsh","title":"test"}],
        "extracted":[{"session":"x","agent":"dsh","source":"会话待办","status":"todo","desk_ref":"unit","title":"check"}],
        "mappings":[{"profile":{"name":"未连接"},"error":"lost"}],"local":{"notes":[{"id":"1","title":"x","content":"y"}]}});
    let report = follow::analyze(&data, 0);
    render(Arc::new(Snapshot::assemble(data, report)));
}
struct Demo {
    process: Child,
    path: PathBuf,
}
impl Drop for Demo {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = fs::remove_dir_all(&self.path);
    }
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires TRELLIS_TEST_HUBD built by xtask"]
async fn native_demo_smoke() -> Result<()> {
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    let exe = std::env::var_os("TRELLIS_TEST_HUBD").context("missing test executable")?;
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))?
        .local_addr()?
        .port();
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&dir)?;
    fs::create_dir(dir.join("demo-feeds"))?;
    let mut command = Command::new(exe);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let _demo = Demo {
        process: command
            .args(["--demo", "--port", &port.to_string(), "--data-dir"])
            .arg(&dir)
            .spawn()?,
        path: dir.clone(),
    };
    let app = App {
        runtime: tokio::runtime::Handle::current(),
        port,
        local: std::sync::Mutex::new(crate::local::open(&dir, true)?),
        dir,
        cache: Default::default(),
        turns: Default::default(),
        demo: true,
        review: Default::default(),
        capabilities: Default::default(),
        prompts: Default::default(),
        dsh_audit: Default::default(),
    };
    for _ in 0..80 {
        if app.hub_request("health", None).is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(125)).await;
    }
    let Reply::Snapshot(first) = perform(&app, "state", json!({}))? else {
        unreachable!()
    };
    let h = &first.data["hub"];
    assert_eq!(h["server"]["demo"], true);
    assert!(!items(&first.data["sessions"]).is_empty());
    render(first.clone());
    assert!(
        matches!(perform(&app,"display-name",json!({"name":"  小满  "}))?,Reply::DisplayName(s) if s=="小满")
    );
    assert!(matches!(
        perform(&app, "appearance", json!({"dark":true}))?,
        Reply::Appearance(egui::Theme::Dark)
    ));
    {
        let local = app.local.lock().unwrap();
        assert!(crate::local::dark_mode(&local)?);
        assert_eq!(crate::local::display_name(&local)?, "小满");
    }
    let session = &first.data["sessions"][0];
    let link = json!({"agent":session["agent"],"session":session["id"]});
    perform(
        &app,
        "new-task",
        json!({"title":"原生界面回归","priority":"medium","status":"todo","summary":"","next_action":"","project_id":h["projects"][0]["id"],"link":link}),
    )?;
    let Reply::Snapshot(second) = perform(&app, "state", json!({}))? else {
        unreachable!()
    };
    assert_eq!(
        items(&second.data["hub"]["tasks"]).len(),
        items(&h["tasks"]).len() + 1
    );
    assert!(items(&second.data["local"]["links"])
        .iter()
        .any(|l| l["session"] == session["id"]));
    let candidate = items(&h["tasks"])
        .iter()
        .find(|t| t["desk_ref"].is_string())
        .context("demo has no dispatchable tasks")?;
    let p = json!({"id":candidate["desk_ref"],"title":candidate["title"],"at":candidate["updated_at"],"hold":true,"request_id":uuid::Uuid::new_v4().simple().to_string(),"expires":chrono::Utc::now().timestamp()+900});
    perform(&app, "work-dispatch", p.clone())?;
    perform(&app, "work-dispatch", p)?;
    let Reply::Snapshot(third) = perform(&app, "state", json!({}))? else {
        unreachable!()
    };
    assert_eq!(
        items(&third.data["hub"]["work_orders"])
            .iter()
            .filter(|o| o["target"]["entry"] == candidate["desk_ref"])
            .count(),
        1
    );
    render(third.clone());
    exercise_workspace(&app, &third)?;
    Ok(())
}

fn exercise_workspace(app: &App, s: &Snapshot) -> Result<()> {
    let run = |op: &str, p: Value| {
        app.command(op, p)
            .with_context(|| format!("operation: {op}"))
    };
    let h = &s.data["hub"];
    run(
        "discovery",
        json!({"action":"policy","agent":"codex","scope":"own"}),
    )?;
    let view = search_scope(app, &s.data)?;
    assert_eq!(view["scopes"][0]["scope"], "own");
    run(
        "discovery",
        json!({"action":"policy","agent":"codex","scope":"tasks","revision":view["scopes"][0]["revision"]}),
    )?;
    let audit = run("discovery", json!({"action":"audit"}))?;
    assert_eq!(audit["events"][0]["tool"], "policy");
    assert_eq!(audit["scopes"], json!([]));
    let t = items(&h["tasks"])
        .iter()
        .find(|t| t["title"] == "原生界面回归")
        .unwrap();
    let id = &t["id"];
    let other = run(
        "new-task",
        json!({"title":"确认前置工作","project_id":t["project_id"],"status":"todo"}),
    )?;
    run(
        "edit-task",
        json!({"id":id,"title":"核对原生工作台","priority":"high","summary":"重新读取","due":"2028-05-20","depends_on":[other["id"]]}),
    )?;
    let snapshot = run("state", json!({}))?;
    assert!(items(&snapshot["hub"]["task_dependencies"])
        .iter()
        .any(|r| r["task_id"] == *id && r["depends_on_task_id"] == other["id"]));
    let updated = items(&snapshot["hub"]["tasks"])
        .iter()
        .find(|x| x["id"] == *id)
        .unwrap();
    assert_eq!(updated["priority"], "high");
    assert_eq!(updated["due"], "2028-05-20");
    run("edit-task", json!({"id":id,"depends_on":[]}))?;
    let a = run("mcp-access", json!({"id":id,"action":"query"}))?;
    let grant = json!({"id":id,"action":"claim","agent":"codex","version":a["version"]});
    let b = run("mcp-access", grant.clone())?;
    assert_eq!(b["claim"], true);
    assert!(run("mcp-access", grant).is_err());
    run(
        "mcp-access",
        json!({"id":id,"action":"revoke","version":b["version"]}),
    )?;
    run(
        "pause",
        json!({"id":id,"title":"暂停","note":"复核依据","resume":"2028-01-02","hub_before":updated["status"]}),
    )?;
    let snapshot = run("state", json!({}))?;
    let pause = &snapshot["local"]["pauses"][text(id)];
    assert_eq!(pause["note"], "复核依据");
    let held = items(&snapshot["hub"]["tasks"])
        .iter()
        .find(|r| r["id"] == *id)
        .unwrap();
    assert_eq!(held["status"], "shelved");
    assert!(!held.to_string().contains("复核依据"));
    assert!(run("move", json!({"id":id,"status":"done","expected":"doing"})).is_err());
    run(
        "pause",
        json!({"id":id,"at":pause["at"],"clear":true,"keep":true,"note":pause["note"]}),
    )?;
    let restored = run("state", json!({}))?;
    assert_eq!(
        items(&restored["hub"]["tasks"])
            .iter()
            .find(|r| r["id"] == *id)
            .unwrap()["status"],
        updated["status"]
    );
    let n = run(
        "note",
        json!({"task":id,"title":"核验记录","agent":"本机","content":"整理中"}),
    )?;
    run(
        "note",
        json!({"id":n["id"],"title":"核验记录","agent":"本机","content":"已整理"}),
    )?;
    let snapshot = run("state", json!({}))?;
    assert!(items(&snapshot["local"]["notes"])
        .iter()
        .any(|v| v["id"] == n["id"] && v["content"] == "已整理"));
    run("remove-note", json!({"id":n["id"],"agent":"本机"}))?;
    run("move", json!({"id":id,"status":"review"}))?;
    let done = run("move", json!({"id":id,"status":"done"}))?;
    assert_eq!(done["status"], "done");
    // A memory needs no project. Only a task proposal should create a task.
    let memory = run("resolve", json!({"id":"in-pref","accepted":true}))?;
    let project = &h["projects"][0]["id"];
    let proposal = run(
        "resolve",
        json!({"id":"in-split","accepted":true,"project_id":project}),
    )?;
    let after = run("state", json!({}))?;
    let tasks = items(&after["hub"]["tasks"]);
    assert_eq!(tasks.len(), items(&snapshot["hub"]["tasks"]).len() + 1);
    assert!(tasks
        .iter()
        .any(|t| t["id"] == proposal["task_id"] && t["project_id"] == *project));
    assert!(items(&after["hub"]["memory_docs"]).iter().any(|m| {
        m["rel_path"] == "hub-inbox/in-pref.md"
            && crate::inbox::memory_body(m).contains(text(&memory["summary"]))
    }));
    run("new-project", json!({"name":"隔离核验"}))?;
    let mut screen = Screen::default();
    for (op, p) in [
        ("artifacts", json!({})),
        ("inventory", json!({"compare":true})),
        ("work-methods", json!({"action":"view","overview":true})),
        ("work-methods", json!({"action":"view"})),
        ("manager-info", json!({})),
    ] {
        let Reply::Data(p, v) = perform(app, op, p).context(op)? else {
            unreachable!()
        };
        screen.display(op, p, v);
    }
    let report = follow::analyze(&snapshot, 0);
    screen.snapshot = Arc::new(Snapshot::assemble(snapshot, report));
    let ctx = egui::Context::default();
    theme(&ctx);
    for i in 0..PAGES.len() {
        screen.route.page = i;
        let output = ctx.run_ui(Default::default(), |ui| {
            assert!(screen.draw(ui, false).is_none())
        });
        assert!(!output.shapes.is_empty())
    }
    Ok(())
}
