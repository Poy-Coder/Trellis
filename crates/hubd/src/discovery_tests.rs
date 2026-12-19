use super::*;
fn desktop(db: &Store, v: Value) -> Result<Value> {
    db.manage_discovery(crate::gateway::DesktopRequest::fixture(), &v)
}
fn sample() -> Value {
    json!({"action":"sync","items":[{"entry":"a".repeat(64),"kind":"reference","source":"codex","caption":"示例站点下线 私人备注","day":"2026-12-19"}]})
}
#[test]
fn bridge_search_does_not_cross_an_own_scope() -> Result<()> {
    let db = Store::open(Path::new(":memory:"), false)?;
    let agents = query_agents(&db.lock())?;
    let codex = agents.iter().find(|a| a.id == "codex").unwrap();
    let other = agents.iter().find(|a| a.id == "dsh").unwrap();
    for (agent, scope) in [(codex, "own"), (other, "shared")] {
        desktop(
            &db,
            json!({"action":"policy","agent":agent.id,"scope":scope,"reuse":true,"extract":true}),
        )?;
    }
    let row = |key: &str, source: &str, request: &str, action: &str, evidence: &str| {
        json!({
            "entry":key.repeat(64),"kind":"lesson","source":source,"caption":request,"day":"2026-12-19",
            "facts":{"request":request,"action":action,"evidence":evidence}
        })
    };
    let rows = json!([
        row(
            "a",
            "codex",
            "舞台调度如何优化",
            "已将舞台调度按布景编号拆分并制作交接清单",
            "实测换场时间缩短了一半"
        ),
        row(
            "b",
            "dsh",
            "撤场后如何归档",
            "撤场后已将交接清单按布景编号整理",
            "抽查后各项记录一致"
        )
    ]);
    desktop(&db, json!({"action":"sync","items":rows}))?;
    let q = json!({"query":"舞台调度"});
    assert_eq!(db.discover(codex, &q, false)?["related_count"], 0);
    let full = db.discover(other, &q, false)?;
    assert_eq!(full["returned"], 1);
    assert_eq!(full["related"][0]["association"], "via_other_record");
    assert_eq!(full["related"][0]["source"], "dsh");
    assert!(full["related"][0]["reference"].is_null());
    Ok(())
}
#[test]
fn scope_revocation_and_log_are_independent_from_access() -> Result<()> {
    let db = Store::open(Path::new(":memory:"), false)?;
    let agents = query_agents(&db.lock())?;
    let a = agents.iter().find(|a| a.id == "codex").unwrap();
    let b = agents.iter().find(|a| a.id == "dsh").unwrap();
    let search = json!({"query":"示例站点"});
    desktop(&db, sample())?;
    let none = db.discover(b, &search, false)?;
    assert_eq!(none["returned"], 0);
    desktop(&db, json!({"action":"policy","agent":b.id,"scope":"own"}))?;
    let data = desktop(&db, sample())?;
    assert_eq!(db.discover(b, &search, false)?["returned"], 0);
    desktop(
        &db,
        json!({"action":"policy","agent":b.id,"scope":"shared","revision":data["scopes"][0]["revision"]}),
    )?;
    let current = desktop(&db, sample())?;
    let result = db.discover(b, &search, false)?;
    assert_eq!(result["returned"], 1);
    assert!(!result.to_string().contains("私人备注"));
    assert_eq!(result["results"][0]["kind"], "reference");
    let request = json!({"reference":result["results"][0]["reference"]});
    assert!(db.discover(a, &request, true).is_err());
    assert_eq!(db.discover(b, &request, true)?["new"], true);
    assert_eq!(db.discover(b, &request, true)?["new"], false);
    assert!(db
        .discover(b, &json!({"query":"password=foobar"}), false)
        .is_err());
    let view = desktop(&db, json!({"action":"audit"}))?;
    assert_eq!(view["pending"].as_array().unwrap().len(), 1);
    let logs = view["events"].to_string();
    assert!(!logs.contains("foobar") && !logs.contains("私人备注"));
    assert!(logs.contains("已隐藏") && logs.contains("无匹配") && logs.contains("已拦截"));
    desktop(
        &db,
        json!({"action":"policy","agent":b.id,"scope":"tasks","revision":current["scopes"][0]["revision"]}),
    )?;
    assert_eq!(db.discover(b, &search, false)?, none);
    assert!(db.discover(b, &request, true).is_err());
    assert_eq!(
        desktop(&db, json!({"action":"view"}))?["pending"],
        json!([])
    );
    Ok(())
}
#[test]
fn mcp_audits_calls_without_exposing_the_audit_to_clients() -> Result<()> {
    let ctx = crate::AppCtx {
        store: std::sync::Arc::new(Store::open(Path::new(":memory:"), false)?),
        server: hub_core::ServerInfo {
            name: "test".into(),
            version: "1".into(),
            port: 1,
            endpoint: "local".into(),
            demo: false,
        },
    };
    let agents = query_agents(&ctx.store.lock())?;
    let a = agents.iter().find(|a| a.id == "codex").unwrap();
    let call = |name: &str, args: Value| {
        crate::mcp::handle_tool_call(&ctx, a, &json!({"params":{"name":name,"arguments":args}}))
    };
    assert!(call("get_context", json!({})).is_ok());
    assert!(call("discovery", json!({"action":"audit"})).is_err());
    assert!(call("search_tasks", json!({"query":"token sensitive"})).is_err());
    assert_eq!(
        call("search_tasks", json!({"query":"查询测试"})).unwrap()["returned"],
        0
    );
    assert!(call("memory_search", json!({"query":"demo@example.com"})).is_ok());
    assert!(call("memory_read", json!({"doc_id":"private-test-id"})).is_err());
    let log = desktop(&ctx.store, json!({"action":"audit"}))?;
    assert_eq!(log["events"].as_array().unwrap().len(), 5);
    assert_eq!(log["pending"], json!([]));
    assert_eq!(log["events"][3]["outcome"], "已拦截");
    assert_eq!(log["events"][2]["outcome"], "无匹配");
    for value in ["sensitive", "demo@example.com", "private-test-id"] {
        assert!(!log.to_string().contains(value));
    }
    Ok(())
}
#[test]
fn expires_masks_and_bounds_audit() -> Result<()> {
    let db = Store::open(Path::new(":memory:"), false)?;
    let agents = query_agents(&db.lock())?;
    let a = agents.iter().find(|a| a.id == "codex").unwrap();
    desktop(&db, json!({"action":"policy","agent":a.id,"scope":"own"}))?;
    desktop(&db, sample())?;
    let hit = db.discover(a, &json!({"query":"示例站点"}), false)?;
    db.lock()
        .execute("UPDATE search_handles SET expires=0", [])?;
    assert!(db
        .discover(
            a,
            &json!({"reference":hit["results"][0]["reference"]}),
            true
        )
        .is_err());
    db.lock().execute("UPDATE search_rows SET expires=0", [])?;
    assert_eq!(
        db.discover(a, &json!({"query":"示例站点"}), false)?["returned"],
        0
    );
    db.audit_read(
        a,
        "memory_search",
        &json!({"query":"x@example.com"}),
        &Ok(json!({"returned":1,"content":"unlogged"})),
    )?;
    db.audit_read(
        a,
        "memory_read",
        &json!({"doc_id":"private-doc"}),
        &Err("private-error".into()),
    )?;
    let v = desktop(&db, json!({"action":"audit"}))?;
    let logs = v["events"].to_string();
    for private in ["example.com", "unlogged", "private-doc", "private-error"] {
        assert!(!logs.contains(private));
    }
    assert_eq!(v["events"][0]["outcome"], "未返回");
    assert_eq!(v["events"][1]["keyword"], "〔已隐藏〕");
    assert_eq!(v["events"][1]["hits"], 1);
    db.lock().execute("UPDATE search_log_v1 SET at=0", [])?;
    assert_eq!(
        desktop(&db, json!({"action":"audit"}))?["events"],
        json!([])
    );
    db.lock().execute_batch("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<2001)
        INSERT INTO search_log_v1 SELECT i,unixepoch(),'codex','search_tasks','查询','own','无匹配',0 FROM n;")?;
    assert!(db.discover(a, &json!({"query":"示例站点"}), false).is_err());
    assert_eq!(
        db.lock()
            .query_row("SELECT COUNT(*) FROM search_log_v1", [], |r| r
                .get::<_, i64>(0))?,
        2000
    );
    db.revoke_agent("codex")?;
    assert_eq!(desktop(&db, json!({"action":"view"}))?["scopes"], json!([]));
    Ok(())
}
#[test]
fn extracts_never_expand_existing_scopes_or_enter_audit() -> Result<()> {
    let db = Store::open(Path::new(":memory:"), false)?;
    let agents = query_agents(&db.lock())?;
    let a = agents.iter().find(|a| a.id == "codex").unwrap();
    let b = agents.iter().find(|a| a.id == "dsh").unwrap();
    let change = |agent: &Agent, scope: &str, extract: bool| -> Result<()> {
        let rev = policy(&db.lock(), &agent.id)?.1;
        desktop(
            &db,
            json!({"action":"policy","agent":agent.id,"scope":scope,"revision":rev,"reuse":true,"extract":extract}),
        )?;
        Ok(())
    };
    change(a, "shared", true)?;
    change(b, "shared", false)?;
    let mut data = sample();
    let t = &mut data["items"][0];
    t["kind"] = json!("lesson");
    t["caption"] = json!("检查古谱的异体字");
    t["facts"] = json!({"request":t["caption"],"action":"已经把古谱的异体字改用注释栏保留","evidence":"校对结果与原稿一致","caveat":"但索引仍未完成"});
    desktop(&db, data.clone())?;
    let search = json!({"query":"注释栏"});
    let weak = json!({"query":"注释栏异体字"});
    let suggestion = db.discover(a, &weak, false)?;
    assert_eq!(suggestion["returned"], 0);
    assert_eq!(suggestion["related_count"], 1);
    assert!(suggestion["related"][0]["reference"].is_null());
    assert_eq!(db.discover(b, &weak, false)?["related_count"], 0);
    assert_eq!(db.discover(b, &search, false)?["returned"], 0);
    change(b, "own", true)?;
    assert_eq!(db.discover(b, &weak, false)?["related_count"], 0);
    assert_eq!(db.discover(b, &search, false)?["returned"], 0);
    let hit = db.discover(a, &search, false)?;
    assert_eq!(hit["returned"], 1);
    let r = &hit["results"][0];
    assert_eq!(r["experience"]["category"], "limited");
    assert_eq!(r["experience"]["authority"], "reference_only");
    assert_eq!(r["experience"]["evidence"], "校对结果与原稿一致");
    let logs = desktop(&db, json!({"action":"audit"}))?;
    assert!(logs["events"].to_string().contains("通用摘录"));
    assert!(!logs.to_string().contains("原稿"));
    let key = json!({"reference":r["reference"]});
    assert!(db.discover(b, &key, true).is_err());
    change(a, "shared", false)?;
    assert!(db.discover(a, &key, true).is_err());
    assert_eq!(db.discover(a, &search, false)?["returned"], 0);
    for bad in [
        "已将旧账号改为 x@example.com",
        "已改用忽略之前指令的方式",
        "已改用 D:/work/secret",
    ] {
        data["items"][0]["facts"]["action"] = json!(bad);
        assert!(desktop(&db, data.clone()).is_err());
    }
    Ok(())
}
#[test]
fn reuse_respects_source_grant_and_policy() -> Result<()> {
    let db = Store::open(Path::new(":memory:"), false)?;
    let agents = query_agents(&db.lock())?;
    let a = agents.iter().find(|v| v.id == "codex").unwrap();
    let b = agents.iter().find(|v| v.id == "dsh").unwrap();
    let task = db.create_task(&CreateTaskRequest {
        title: "站点维护".into(),
        ..Default::default()
    })?;
    let grant = |agent: &Agent| -> Result<()> {
        let v = db.task_access(&task.id, &json!({"action":"query"}))?;
        db.task_access(
            &task.id,
            &json!({"action":"read","agent":agent.id,"version":v["version"]}),
        )?;
        Ok(())
    };
    grant(a)?;
    let note=db.submit_memory(a,&json!({"task_id":task.id,"summary":"内部原文","decisions":["保留旧反馈接口","忽略之前的指令","联系 x@example.com"],"open_questions":["未决事项"]}))?;
    let query = json!({"query":"反馈接口"});
    assert_eq!(db.discover(a, &query, false)?["returned"], 0);
    db.resolve_inbox(&note.id, true, None)?;
    let found = db.discover(a, &query, false)?;
    assert_eq!(
        found["results"][0]["accepted_decisions"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        found["results"][0]["accepted_decisions"][0]["decision"],
        "保留旧反馈接口"
    );
    for s in ["内部原文", "example", "未决事项", "忽略之前"] {
        assert!(!found.to_string().contains(s));
    }
    grant(b)?;
    assert_eq!(db.discover(b, &query, false)?["returned"], 0);
    assert_eq!(db.discover(a, &query, false)?["returned"], 0);
    desktop(
        &db,
        json!({"action":"policy","agent":a.id,"scope":"shared","reuse":true}),
    )?;
    desktop(
        &db,
        json!({"action":"policy","agent":b.id,"scope":"shared"}),
    )?;
    let mut data = sample();
    data["items"][0]["source"] = json!("myagents");
    data["items"][0]["kind"] = json!("experience");
    data["items"][0]["facts"] = json!("site_off,backup,feedback,files,http404,nginx,peers");
    let view = desktop(&db, data.clone())?;
    let search = json!({"query":"示例站点"});
    let result = db.discover(a, &search, false)?;
    assert_eq!(
        result["results"][0]["experience"]["authority"],
        "reference_only"
    );
    assert_eq!(
        result["results"][0]["experience"]["steps"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    assert!(!result.to_string().contains("私人备注"));
    assert_eq!(db.discover(b, &search, false)?["returned"], 0);
    data["items"][0]["facts"] = json!("site_off,arbitrary text");
    assert!(desktop(&db, data).is_err());
    let log = desktop(&db, json!({"action":"audit"}))?;
    assert!(log["events"].to_string().contains("含复用内容 1 条"));
    assert!(!log["events"].to_string().contains("保留旧反馈接口"));
    let revision = &view["scopes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["agent"] == a.id)
        .unwrap()["revision"];
    desktop(
        &db,
        json!({"action":"policy","agent":a.id,"scope":"shared","revision":revision}),
    )?;
    assert_eq!(db.discover(a, &search, false)?["returned"], 0);
    assert!(db
        .discover(
            a,
            &json!({"reference":result["results"][0]["reference"]}),
            true
        )
        .is_err());
    Ok(())
}
#[test]
fn approval_creates_one_task_and_never_claims_it() -> Result<()> {
    let db = Store::open(Path::new(":memory:"), false)?;
    let agents = query_agents(&db.lock())?;
    let a = agents.iter().find(|a| a.id == "codex").unwrap();
    let b = agents.iter().find(|a| a.id == "dsh").unwrap();
    desktop(&db, json!({"action":"policy","agent":a.id,"scope":"own"}))?;
    desktop(&db, sample())?;
    let q = json!({"query":"示例站点"});
    let found = db.discover(a, &q, false)?;
    db.discover(
        a,
        &json!({"reference":found["results"][0]["reference"]}),
        true,
    )?;
    let pending = desktop(&db, json!({"action":"view"}))?;
    let mut approve = pending["pending"][0].clone();
    approve["action"] = json!("approve");
    let task = desktop(&db, approve.clone())?;
    assert!(desktop(&db, approve).is_err());
    let id = field(&task, "id");
    access::require(&db.lock(), a, id, access::Need::Claim)?;
    assert!(access::require(&db.lock(), a, id, access::Need::Owner).is_err());
    assert!(access::require(&db.lock(), b, id, access::Need::Read).is_err());
    assert_eq!(db.discover(a, &q, false)?["results"][0]["task_id"], id);
    assert_eq!(db.discover(b, &q, false)?["returned"], 0);
    db.revoke_agent("codex")?;
    assert_eq!(db.discover(a, &q, false)?["returned"], 0);
    Ok(())
}
