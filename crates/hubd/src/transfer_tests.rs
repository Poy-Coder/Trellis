use super::*;

// Replay frozen model replies offline. No provider credentials, live store,
// historical transcript access, or changes to user permissions.
#[test]
#[ignore = "requires a local file of scrubbed methods, requests and frozen answers"]
fn replay_scoped_methods() -> Result<()> {
    let data: Value =
        serde_json::from_slice(&std::fs::read(std::env::var("TRELLIS_SCOPED_CASES")?)?)?;
    let methods: Vec<Recipe> = serde_json::from_value(data["methods"].clone())?;
    let requests: Vec<String> = serde_json::from_value(data["requests"].clone())?;
    let results = data["results"].as_array().unwrap();
    assert_eq!(requests.len(), results.len());
    let mut delivered = 0;
    for (q, result) in requests.iter().zip(results) {
        assert_eq!(safe(q), result["safe"] == true);
        if !safe(q) {
            continue;
        }
        let db = Store::open(std::path::Path::new(":memory:"), false)?;
        db.manage_methods(&json!({"action":"toggle","enabled":true,"automatic":true}))?;
        let a = query_agents(&db.lock())?
            .into_iter()
            .find(|a| a.id == "codex")
            .unwrap();
        let t = db.create_task(&CreateTaskRequest {
            title: "不带任务信息".into(),
            summary: Some(q.clone()),
            ..Default::default()
        })?;
        {
            let c = db.lock();
            c.execute("INSERT INTO learner_binding VALUES(1,'fixture','1')", [])?;
            c.execute("INSERT INTO learner_transfer_grant VALUES(1)", [])?;
            for m in methods.iter().rev() {
                create(&c, &t.project_id, &a.id, m)?;
            }
        }
        let v = db.task_access(&t.id, &json!({"action":"query"}))?;
        db.task_access(
            &t.id,
            &json!({"action":"claim","agent":a.id,"version":v["version"]}),
        )?;
        let j = reserve(&db.lock())?;
        if result["direct"] == true {
            assert!(j.is_none());
            continue;
        }
        let j = j.context("缺少新派任务")?;
        let mut p: Option<Pick> = serde_json::from_value(result["pick"].clone())?;
        if let Some(ref mut one) = p {
            one.case = 0;
            let original = methods.get(one.method).context("旧方法编号越界")?;
            one.method = j
                .pool
                .iter()
                .position(|v| &v.recipe == original)
                .context("候选已变化，不能复用旧模型回复")?;
        }
        let saved = j.save(&db.lock(), p.as_slice())?;
        assert_eq!(p.is_some(), saved);
        db.claim_task(&a, &t.id, None)?;
        let offered = db.method_context(&a, &t.id)?.0;
        assert_eq!(saved, offered.is_some());
        if let Some(m) = offered {
            assert_eq!(m["suggestion"]["adapt"], result["pick"]["adapt"]);
            delivered += 1;
        }
        assert!(!db
            .lock()
            .prepare("SELECT 1 FROM method_results_v1")?
            .exists([])?);
    }
    println!(
        "scoped inputs={} delivered={} measured=0",
        requests.len(),
        delivered
    );
    Ok(())
}

fn proposal() -> Value {
    json!({"decision":"extract","action_quote":"核对来源回报与待办清单","quote":"发现来源已完成但旧表仍挂起",
 "recipe":{"keyword":"清单滞后","title":"核对来源状态和旧表","metric":"rework","steps":"比对两边已有记录","verify":"核验已结项的条目","avoid":"来源不明时先跳过",
 "transfer":{"when":"多端状态可能存在差异","principle":"比对原始进度与展示记录","boundary":"记录冲突时保留待核实"}}})
}
#[test]
fn old_method_can_survive_the_recent_twelve_cutoff() -> Result<()> {
    let db = Store::open(std::path::Path::new(":memory:"), false)?;
    db.manage_methods(&json!({"action":"toggle","enabled":true,"automatic":true}))?;
    let t = db.create_task(&CreateTaskRequest {
        title: "验证筛选".into(),
        summary: Some("重新核对原始进度与展示记录".into()),
        ..Default::default()
    })?;
    let access = db.task_access(&t.id, &json!({"action":"query"}))?;
    db.task_access(
        &t.id,
        &json!({"action":"claim","agent":"codex","version":access["version"]}),
    )?;
    let c = db.lock();
    let original = create(
        &c,
        &t.project_id,
        "codex",
        &serde_json::from_value(proposal()["recipe"].clone())?,
    )?;
    for i in 0..12 {
        let mut r = proposal()["recipe"].clone();
        r["title"] = json!(format!("预算表格复核方法{i}"));
        r["keyword"] = json!(format!("预算表格{i}"));
        r["transfer"]["when"] = json!("需要按币种汇总预算");
        r["transfer"]["principle"] = json!("核验币种和汇率");
        create(&c, &t.project_id, "codex", &serde_json::from_value(r)?)?;
    }
    let pool = candidates(&c, &t.id, "codex")?;
    assert_eq!(pool.len(), 12);
    assert_eq!(pool[0].id, original);
    Ok(())
}
#[test]
fn extraction_requires_both_exact_fields_and_distinct_boundary() -> Result<()> {
    let p = proposal();
    let input =
        json!({"request":"排查清单滞后的原因","action":p["action_quote"],"check":p["quote"]});
    let valid = |v| -> Result<()> { checked_proposal(&input, &serde_json::from_value(v)?) };
    valid(p.clone())?;
    for field in ["quote", "action_quote"] {
        let mut bad = p.clone();
        bad[field] = json!("已完成的其他内容");
        assert!(valid(bad).is_err());
    }
    let mut bad = p.clone();
    bad["recipe"]["transfer"]["boundary"] = p["recipe"]["transfer"]["when"].clone();
    assert!(valid(bad).is_err());
    assert!(!extraction_receipt("准备核对来源回报", "发现旧表仍然滞后"));
    assert!(!extraction_receipt("逐项核对原始回报", "未通过交付检查"));
    Ok(())
}

#[test]
fn transfer_respects_new_grant_scope_staleness_and_acceptance() -> Result<()> {
    let db = Store::open(std::path::Path::new(":memory:"), false)?;
    let agents = query_agents(&db.lock())?;
    let who = |id: &str| agents.iter().find(|v| v.id == id).unwrap();
    let a = who("codex");
    let b = who("workbuddy");
    db.manage_methods(&json!({"action":"toggle","enabled":true,"automatic":true}))?;
    db.lock()
        .execute("INSERT INTO learner_binding VALUES(1,'fixture','1')", [])?;
    let assign = |agent: &Agent, summary: &str| -> Result<Task> {
        let t = db.create_task(&CreateTaskRequest {
            title: "清单滞后".into(),
            summary: Some(summary.into()),
            ..Default::default()
        })?;
        let v = db.task_access(&t.id, &json!({"action":"query"}))?;
        db.task_access(
            &t.id,
            &json!({"action":"claim","agent":agent.id,"version":v["version"]}),
        )?;
        Ok(t)
    };
    let brief = "看板没有显示实际执行进度";
    let old = assign(a, brief)?;
    let id = create(
        &db.lock(),
        &old.project_id,
        &a.id,
        &serde_json::from_value(proposal()["recipe"].clone())?,
    )?;
    assert!(db.method_context(a, &old.id)?.0.is_none());
    db.lock()
        .execute("INSERT INTO learner_transfer_grant VALUES(1)", [])?;
    assert!(reserve(&db.lock())?.is_none());
    assign(b, brief)?;
    assert!(reserve(&db.lock())?.is_none());
    assign(a, "https://example.org/secret")?;
    assert!(reserve(&db.lock())?.is_none());
    assign(a, "排查清单滞后的原因")?;
    assert!(reserve(&db.lock())?.is_none());
    let pick = || Pick {
        case: 0,
        method: 0,
        quote: "看板".into(),
        why: "来源状态和页面可能不同步".into(),
        adapt: "比对执行记录与看板显示".into(),
    };
    let t = assign(a, brief)?;
    let j = reserve(&db.lock())?.unwrap();
    let payload = match_inputs(
        &[j.brief.clone()],
        &[j.pool[0].recipe.transfer.as_ref().unwrap()],
    )[1]
    .to_string();
    assert!(!payload.contains("清单滞后") && !payload.contains("核验已结项的条目"));
    assert!(!j.save(&db.lock(), &[pick(), pick()])?);
    let mut bad = pick();
    bad.quote = "不在原文".into();
    assert!(!j.save(&db.lock(), &[bad])?);
    assert!(j.save(&db.lock(), &[pick()])?);
    db.claim_task(a, &t.id, None)?;
    assert!(db.method_context(b, &t.id).is_err());
    let offer = db.method_context(a, &t.id)?.0.unwrap();
    assert_eq!(offer["suggestion"]["adapt"], pick().adapt);
    assert!(offer["method"].get("steps").is_none());
    assert!(offer["method"]["transfer"]["boundary"].is_string());
    assert_eq!(offer["id"], id);
    assert_eq!(dashboard(&db.lock())?["items"][0]["verified_uses"], 0);
    db.report_progress(a,&json!({"task_id":t.id,"status":"done","summary":"逐项比对执行记录与看板显示","evidence":["核对后两边状态一致"]}))?;
    assert!(next(&db.lock())?.is_none());
    db.move_task(&t.id, TaskStatus::Done)?;
    let job = next(&db.lock())?.unwrap();
    assert_eq!(job.input["suggestion"], offer["suggestion"]);
    assert_eq!(
        apply(
            &db.lock(),
            &job,
            serde_json::from_value(
                json!({"decision":"used","action_quote":job.input["action"],"quote":job.input["check"]})
            )?
        )?,
        "matched"
    );
    let stats = dashboard(&db.lock())?;
    assert_eq!(stats["items"][0]["verified_uses"], 1);
    assert_eq!(stats["items"][0]["wins"], 0);
    let u = assign(a, brief)?;
    let stale = reserve(&db.lock())?.unwrap();
    db.lock()
        .execute("UPDATE tasks SET summary='另一项要求' WHERE id=?1", [&u.id])?;
    assert!(!stale.save(&db.lock(), &[pick()])?);
    assign(a, brief)?;
    let revoked = reserve(&db.lock())?.unwrap();
    disable(&db.lock())?;
    assert!(!revoked.save(&db.lock(), &[pick()])?);
    assert!(!granted(&db.lock())?);
    Ok(())
}
