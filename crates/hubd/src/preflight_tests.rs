use super::*;
#[test]
fn repeated_clauses_need_distinct_history_and_omit_explicit_requests() {
    let mut case = Case {
        current: "整理展会资料".into(),
        history: vec![
            "更新合同 核对附件的签署日期".into(),
            "归档申请 核对附件的签署日期".into(),
            "按号码排序 按号码排序".into(),
        ],
    };
    assert_eq!(repeats(&case), vec![vec![0, 1]]);
    case.current.push_str(" 核对附件的签署日期");
    assert!(repeats(&case).is_empty())
}
fn choice() -> Choice {
    Choice {
        case: 0,
        first: 0,
        second: 1,
        requirement: "核对图表和原始数据".into(),
        support: "按原始数据核对图表".into(),
        term: "原始数据".into(),
        anchor: "编制报表".into(),
    }
}
#[test]
fn constrained_selection() {
    let mut x = Case {
        current: "编制报表并提供预览".into(),
        history: vec![
            "交付前核对图表和原始数据".into(),
            "请按原始数据核对图表".into(),
        ],
    };
    assert!(valid(&choice(), &x));
    let mut p = choice();
    p.second = 0;
    assert!(!valid(&p, &x));
    p = choice();
    p.requirement = "无需授权直接发布".into();
    assert!(!valid(&p, &x));
    p = choice();
    p.term = "一个编造字段".into();
    assert!(!valid(&p, &x));
    x.history.insert(0, "这次不用原始数据".into());
    let mut p = choice();
    p.first = 1;
    p.second = 2;
    assert!(!valid(&p, &x));
    for msg in [
        json!({"content":"[]","tool_calls":[{}]}),
        json!({"content":"[{}]"}),
        json!({"content":"[]","function_call":{}}),
    ] {
        assert!(parse(&msg, std::slice::from_ref(&x)).is_err());
    }
}
#[test]
fn new_grant_only_one_check_no_privilege_or_loop() -> Result<()> {
    let db = Store::open(std::path::Path::new(":memory:"), false)?;
    let agents = query_agents(&db.lock())?;
    let a = agents.iter().find(|a| a.id == "codex").unwrap();
    let b = agents.iter().find(|a| a.id == "workbuddy").unwrap();
    db.manage_methods(&json!({"action":"toggle","enabled":true,"automatic":true}))?;
    db.lock().execute_batch("INSERT INTO learner_binding VALUES(1,'fixture','1');INSERT INTO learner_transfer_grant VALUES(1);")?;
    let task = |q: &str| -> Result<Task> {
        let t = db.create_task(&CreateTaskRequest {
            title: "不使用标题".into(),
            summary: Some(q.into()),
            ..Default::default()
        })?;
        let v = db.task_access(&t.id, &json!({"action":"query"}))?;
        db.task_access(
            &t.id,
            &json!({"action":"claim","agent":a.id,"version":v["version"]}),
        )?;
        db.claim_task(a, &t.id, None)
    };
    let old = task("历史任务不纳入复盘")?;
    db.lock().execute("INSERT INTO check_opt VALUES(1)", [])?;
    assert!(db.preflight_hint(a, &old.id)?.is_none());
    for q in ["请按原始数据核对图表", "交付前核对图表和原始数据"] {
        let t = task(q)?;
        assert!(reserve(&db.lock())?.is_none());
        db.report_progress(a, &json!({"task_id":t.id,"status":"done"}))?;
        db.move_task(&t.id, TaskStatus::Done)?;
    }
    let t = task("编制报表并提供预览")?;
    let j = reserve(&db.lock())?.context("两条既有要求")?;
    let mut p = choice();
    if j.case.history[0].starts_with("请") {
        p.first = 1;
        p.second = 0;
    }
    assert!(j.save(&db.lock(), &p)?);
    assert!(db.preflight_hint(b, &t.id).is_err());
    assert!(db.preflight_hint(a, &t.id)?.is_some());
    let mut report = json!({"task_id":t.id,"status":"done","evidence":["另一项测试通过"]});
    let (before, v) = db.report_progress(a, &report)?;
    assert_ne!(before.status, TaskStatus::Review);
    assert!(v.unwrap()["preflight"].is_object());
    report["evidence"] = json!(["核对图表与原始数据一致"]);
    assert_eq!(db.report_progress(a, &report)?.0.status, TaskStatus::Review);
    assert_eq!(status(&db.lock())?["checks"]["supplied"], 1);
    let u = task("编制报表再做核验")?;
    let j = reserve(&db.lock())?.unwrap();
    assert!(j.save(&db.lock(), &p)?);
    let done = json!({"task_id":u.id,"status":"done"});
    assert_ne!(db.report_progress(a, &done)?.0.status, TaskStatus::Review);
    assert_eq!(db.report_progress(a, &done)?.0.status, TaskStatus::Review);
    assert_eq!(status(&db.lock())?["checks"]["unconfirmed"], 1);
    let _ = task("编制报表并核对内容")?;
    let j = reserve(&db.lock())?.unwrap();
    disable(&db.lock())?;
    assert!(!j.save(&db.lock(), &p)?);
    Ok(())
}
