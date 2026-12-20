use super::*;
use std::{
    fs,
    path::PathBuf,
    process::{Child, Command},
};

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
    render(Arc::new(Snapshot { data, report }));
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
    render(Arc::new(Snapshot {
        report: follow::analyze(&data, 0),
        data,
    }));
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
        json!({"id":id,"title":"暂停","note":"复核依据","resume":"2028-01-02"}),
    )?;
    let snapshot = run("state", json!({}))?;
    let pause = &snapshot["local"]["pauses"][text(id)];
    assert_eq!(pause["note"], "复核依据");
    run(
        "pause",
        json!({"id":id,"at":pause["at"],"clear":true,"keep":true,"note":pause["note"]}),
    )?;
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
        ("work-methods", json!({"action":"view"})),
        ("manager-info", json!({})),
    ] {
        let Reply::Data(p, v) = perform(app, op, p).context(op)? else {
            unreachable!()
        };
        screen.display(op, p, v);
    }
    screen.snapshot = Arc::new(Snapshot {
        report: follow::analyze(&snapshot, 0),
        data: snapshot,
    });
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
