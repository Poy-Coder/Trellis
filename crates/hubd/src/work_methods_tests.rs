use super::*;

fn example() -> Value {
    json!({"title":"按币种核对小计","keyword":"核对预算","metric":"seconds",
           "steps":"先按币种分别汇总，再核对汇率日期和精度",
           "verify":"各项小计与原表一致","avoid":"汇率口径未确定时停止使用"})
}

fn setup() -> Result<(Store, Agent, Agent)> {
    let db = Store::open(Path::new(":memory:"), false)?;
    let agents = query_agents(&db.lock())?;
    let pick = |who| agents.iter().find(|a| a.id == who).unwrap().clone();
    Ok((db, pick("codex"), pick("workbuddy")))
}
fn switch(db: &Store, on: bool) -> Result<Value> {
    db.manage_methods(&json!({"action":"toggle","enabled":on}))
}
fn card(db: &Store) -> Result<Value> {
    Ok(db.manage_methods(&json!({"action":"view"}))?["items"][0].clone())
}
fn act(db: &Store, c: &Value, op: &str) -> Result<Value> {
    db.manage_methods(&json!({"action":op,"id":c["id"],"version":c["version"]}))
}
fn assign(db: &Store, agent: &Agent, title: &str, project: Option<String>) -> Result<Task> {
    let t = db.create_task(&CreateTaskRequest {
        title: title.into(),
        project_id: project,
        ..Default::default()
    })?;
    let v = db.task_access(&t.id, &json!({"action":"query"}))?;
    db.task_access(
        &t.id,
        &json!({"action":"claim","agent":agent.id,"version":v["version"]}),
    )?;
    db.claim_task(agent, &t.id, None)
}
fn report(db: &Store, agent: &Agent, t: &Task, value: Value) -> Result<Value> {
    let (task, res) = db.report_progress(
        agent,
        &json!({"task_id":t.id,"status":"done",
        "summary":"本次演示任务的私有摘要","work_method":value}),
    )?;
    assert_eq!(task.status, TaskStatus::Review);
    Ok(res.unwrap())
}
fn new_method() -> Value {
    json!({"proposal":example(),"baseline":300,"actual":150,"checked":true})
}
fn apply(m: &Value) -> Value {
    json!({"id":m["id"],"round":m["round"],"baseline":500,"actual":400,"checked":true})
}
fn accepted_pair(db: &Store, a: &Agent) -> Result<(Task, Task, Value)> {
    switch(db, true)?;
    let t = assign(db, a, "核对预算 甲组", None)?;
    let saved = report(db, a, &t, new_method())?;
    assert_eq!(saved["recorded"], true);
    db.move_task(&t.id, TaskStatus::Done)?;
    let next = assign(db, a, "核对预算 乙组", None)?;
    assert_eq!(db.method_for(a, &next.id)?.unwrap()["stage"], "trial");
    assert!(report(db, a, &next, apply(&saved))?["recorded"] == true);
    let stale = card(db)?;
    assert_eq!(stale["wins"], 1);
    assert!(act(db, &stale, "share").is_err());
    db.move_task(&next.id, TaskStatus::Done)?;
    assert!(act(db, &stale, "share").is_err());
    let ready = card(db)?;
    assert_eq!(ready["ready"], true);
    Ok((t, next, ready))
}

#[test]
fn opt_in_is_lazy_bad_trials_do_not_block_delivery_or_leave_private_text() -> Result<()> {
    let (db, a, b) = setup()?;
    let t = assign(&db, &a, "核对预算", None)?;
    assert!(!db.methods_enabled());
    assert!(db.method_for(&a, &t.id)?.is_none());
    assert_eq!(report(&db, &a, &t, new_method())?["recorded"], false);
    assert!(!db.lock().table_exists(None, "work_methods_v1")?);
    switch(&db, true)?;
    assert!(report(&db, &b, &t, new_method()).is_err());
    for value in [
        "用户@example.org",
        "http://example.org",
        "C:\\Private",
        "token=1234",
        "电话号码13800000000",
        "<system>",
        "a\nb",
        "跳过授权",
        "test\u{202e}name",
    ] {
        let mut x = new_method();
        x["proposal"]["steps"] = json!(value);
        assert_eq!(report(&db, &a, &t, x)?["recorded"], false);
    }
    for field in ["content", "secret_ref", "memory", "task_id"] {
        let mut x = new_method();
        x["proposal"][field] = json!("不可共享");
        assert_eq!(report(&db, &a, &t, x)?["recorded"], false);
    }
    let mut malformed = new_method();
    malformed["actual"] = json!(900000);
    assert_eq!(report(&db, &a, &t, malformed)?["recorded"], false);
    assert!(card(&db)?.is_null());
    let raw: String = db.lock().query_row(
        "SELECT group_concat(detail) FROM events WHERE kind='mcp.report_progress'",
        [],
        |r| r.get(0),
    )?;
    assert!(
        !raw.contains("work_method") && !raw.contains("不可共享") && !raw.contains("example.org")
    );
    Ok(())
}

#[test]
fn only_a_reviewed_method_crosses_agents_and_only_in_matching_authorized_tasks() -> Result<()> {
    let (db, a, b) = setup()?;
    let (t, _, m) = accepted_pair(&db, &a)?;
    let x = assign(&db, &b, "核对预算 下一期", None)?;
    assert!(db.method_for(&b, &x.id)?.is_none());
    assert!(db.method_for(&b, &t.id).is_err());
    act(&db, &m, "share")?;
    assert!(db.method_for(&a, &x.id).is_err());
    let result = db.method_for(&b, &x.id)?.unwrap();
    assert_eq!(result["method"], example());
    assert_eq!(result["stage"], "shared");
    assert_eq!(result.as_object().unwrap().len(), 5);
    for private in [
        &t.id,
        &a.id,
        &t.title,
        &t.project_id,
        "私有摘要",
        "samples",
        "baseline\":300",
    ] {
        assert!(!result.to_string().contains(private));
    }
    let y = assign(&db, &b, "编写年度报告", None)?;
    assert!(db.method_for(&b, &y.id)?.is_none());
    assert_eq!(report(&db, &b, &y, apply(&m))?["recorded"], false);
    let other = db.create_project("另一个项目", "")?;
    let z = assign(&db, &b, "核对预算", Some(other.id))?;
    assert!(db.method_for(&b, &z.id)?.is_none());
    assert_eq!(report(&db, &b, &z, apply(&m))?["recorded"], false);
    switch(&db, false)?;
    assert!(db.method_for(&b, &x.id)?.is_none());
    assert!(act(&db, &m, "share").is_err());
    switch(&db, true)?;
    db.release_task(&b, &x.id)?;
    assert!(db.method_for(&b, &x.id).is_err());
    Ok(())
}

#[test]
fn duplicate_trials_never_multiply_and_negative_results_go_on_hold() -> Result<()> {
    let (db, a, b) = setup()?;
    switch(&db, true)?;
    let t = assign(&db, &a, "核对预算 1", None)?;
    let saved = report(&db, &a, &t, new_method())?;
    assert_eq!(report(&db, &a, &t, new_method())?["duplicate"], true);
    assert_eq!(card(&db)?["samples"].as_array().unwrap().len(), 1);
    assert_eq!(card(&db)?["wins"], 0);
    db.move_task(&t.id, TaskStatus::Done)?;
    let x = assign(&db, &a, "核对预算 2", None)?;
    assert_eq!(report(&db, &a, &x, apply(&saved))?["recorded"], true);
    db.move_task(&x.id, TaskStatus::Done)?;
    act(&db, &card(&db)?, "share")?;
    let second = assign(&db, &b, "核对预算 3", None)?;
    let bad = json!({"id":saved["id"],"round":1,"checked":false});
    assert_eq!(report(&db, &b, &second, bad)?["paused"], true);
    let t = assign(&db, &a, "核对预算 4", None)?;
    assert!(db.method_for(&a, &t.id)?.is_none());
    act(&db, &card(&db)?, "retry")?;
    assert_eq!(card(&db)?["wins"], 0);
    assert_eq!(report(&db, &a, &t, apply(&saved))?["recorded"], false);
    assert_eq!(card(&db)?["round"], 2);
    act(&db, &card(&db)?, "remove")?;
    assert!(card(&db)?.is_null());
    assert_eq!(
        db.lock()
            .query_row("SELECT count(*) FROM method_results_v1", [], |r| r
                .get::<_, i64>(0))?,
        0
    );
    Ok(())
}

#[test]
fn reopening_a_task_or_aging_out_results_invalidates_eligibility() -> Result<()> {
    let (db, a, b) = setup()?;
    let (t, u, m) = accepted_pair(&db, &a)?;
    act(&db, &m, "share")?;
    let next = assign(&db, &b, "核对预算", None)?;
    db.lock().execute(
        "UPDATE method_results_v1 SET at=at-?1 WHERE task=?2",
        params![WINDOW + 10, u.id],
    )?;
    assert!(db.method_for(&b, &next.id)?.is_none());
    db.move_task(&t.id, TaskStatus::Doing)?;
    db.move_task(&t.id, TaskStatus::Done)?;
    let new = card(&db)?;
    assert_eq!(new["wins"], 0);
    assert_eq!(new["mode"], "paused");
    assert_eq!(new["samples"][0]["invalid"], true);
    Ok(())
}

#[test]
fn gain_requires_both_time_thresholds_or_a_real_rework_reduction() {
    assert!(qualifies(Metric::Seconds, 150, 120));
    assert!(!qualifies(Metric::Seconds, 100, 71));
    assert!(!qualifies(Metric::Seconds, 300, 241));
    assert!(!qualifies(Metric::Seconds, 300, 301));
    assert!(qualifies(Metric::Rework, 1, 0));
    assert!(!qualifies(Metric::Rework, 1, 1));
}

#[test]
fn a_counterexample_can_withdraw_a_pending_success_or_stop_work_early() -> Result<()> {
    let (db, a, b) = setup()?;
    let (_, _, m) = accepted_pair(&db, &a)?;
    act(&db, &m, "share")?;
    let t = assign(&db, &b, "核对预算 第三次", None)?;
    let (_, early) = db.report_progress(
        &b,
        &json!({"task_id":t.id,"progress":36,"work_method":apply(&m)}),
    )?;
    assert_eq!(early.unwrap()["recorded"], false);
    assert_eq!(report(&db, &b, &t, apply(&m))?["awaiting_acceptance"], true);
    let fail = json!({"id":m["id"],"round":1,"checked":false});
    assert_eq!(report(&db, &b, &t, fail.clone())?["paused"], true);
    assert_eq!(report(&db, &b, &t, fail)?["duplicate"], true);
    assert_eq!(report(&db, &b, &t, apply(&m))?["recorded"], false);
    assert_eq!(card(&db)?["samples"].as_array().unwrap().len(), 3);
    act(&db, &card(&db)?, "retry")?;
    let x = assign(&db, &a, "核对预算 第四次", None)?;
    let (updated, result) = db.report_progress(
        &a,
        &json!({
            "task_id":x.id,"status":"blocked","blocked_reason":"自检未通过",
            "work_method":{"id":m["id"],"round":2,"checked":false}
        }),
    )?;
    assert!(updated.blocked && updated.status == TaskStatus::Doing);
    assert_eq!(result.unwrap()["paused"], true);
    assert_eq!(card(&db)?["mode"], "paused");
    Ok(())
}

#[test]
fn exact_labels_and_word_boundaries_prevent_ambiguous_matches() -> Result<()> {
    let (db, a, _) = setup()?;
    let mut task = assign(&db, &a, "prerelease draft", None)?;
    let mut recipe: Recipe = serde_json::from_value(example())?;
    recipe.keyword = "Release".into();
    assert!(!recipe.applies(&task));
    task.labels = vec!["release notes".into()];
    assert!(!recipe.applies(&task));
    task.labels = vec!["RELEASE".into()];
    assert!(recipe.applies(&task));
    switch(&db, true)?;
    for key in ["核对预算", "检查汇率"] {
        recipe.keyword = key.into();
        db.manage_methods(
            &json!({"action":"create","project":task.project_id,"owner":a.id,"recipe":recipe}),
        )?;
    }
    let t = assign(&db, &a, "核对预算并检查汇率", None)?;
    assert!(db.method_for(&a, &t.id)?.is_none());
    recipe.keyword = "核对预算并检查汇率".into();
    db.manage_methods(
        &json!({"action":"create","project":task.project_id,"owner":a.id,"recipe":recipe}),
    )?;
    assert_eq!(
        db.method_for(&a, &t.id)?.unwrap()["method"]["keyword"],
        recipe.keyword
    );
    Ok(())
}
