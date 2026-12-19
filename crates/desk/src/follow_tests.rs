use super::*;
#[path = "replay.rs"]
mod replay;
fn event(at: i64, kind: &str, flags: &[&str]) -> Value {
    json!({"at":at,"kind":kind,"flags":flags,"turn":"t"})
}
fn sample() -> Value {
    json!({"sessions":[{"agent":"codex","id":"a","workspace":"D:\\Team\\Alpha"},{"agent":"codex","id":"b","workspace":"d:/team/ALPHA/"}],
        "work_signals":{"a":[event(1,"user",&["release","backup"]),event(2,"answer",&["verified","release","backup"]),event(3,"end",&[])],
        "b":[event(4,"user",&["release"]),event(5,"end",&[])]}})
}
#[test]
fn evidence_is_local_ordered_and_independent_of_titles() {
    let mut s = sample();
    let report = analyze(&s, 6);
    assert!(report.rounds[0].verified());
    assert_eq!(report.rounds[1].carried, ["backup"]);
    assert_eq!(report.rounds[1].gaps(), ["未找到明确交付回报"]);
    s["sessions"][1]["title"] = json!("升级 已验证 已发布");
    assert_eq!(analyze(&s, 6), report);
    for folder in [
        "d:/team-beta/alpha",
        "d:/users/p",
        "d:/tmp",
        "d:/team/../Alpha",
        "//remote/team",
        "/home/pc",
        "D:/测试",
    ] {
        s["sessions"][1]["workspace"] = json!(folder);
        assert!(analyze(&s, 6).rounds[1].carried.is_empty());
    }
    for (idx, at) in [(0, 4), (1, 30 * DAY + 3)] {
        let mut s = sample();
        s["work_signals"][if idx == 0 { "a" } else { "b" }][if idx == 0 { 2 } else { 0 }]["at"] =
            json!(at);
        assert!(analyze(&s, 31 * DAY).rounds[1].carried.is_empty());
    }
}
#[test]
fn changes_gates_and_unverified_replies_never_teach() {
    for flag in ["hold", "override", "gate", "upgrade"] {
        let mut s = sample();
        s["work_signals"]["a"][0]["flags"] = json!(["release", "backup", flag]);
        let report = analyze(&s, 6);
        assert!(!report.rounds[0].verified());
        assert!(report.rounds[1].carried.is_empty());
    }
    let mut s = sample();
    s["work_signals"]["a"][1]["turn"] = json!("unrelated");
    assert!(!analyze(&s, 6).rounds[0].verified());
}
#[test]
fn quiet_and_attention_clear_on_new_activity() {
    let mut s = sample();
    s["work_signals"]["b"] = json!([event(4, "user", &["release"])]);
    let report = analyze(&s, 5);
    let r = &report.rounds[1];
    assert_eq!(r.watch("active", 4, 600003), None);
    assert_eq!(r.watch("active", 4, 600004), Some(Watch::Quiet));
    assert_eq!(r.watch("unknown", 4, 900004), Some(Watch::Attention));
    assert_eq!(r.watch("active", 900004, 900004), None);
    assert_eq!(r.watch("waiting", 4, 900004), None);
    assert_eq!(r.watch("active", 4, DAY + 5), None);
    s["work_signals"]["b"] = json!([event(4, "user", &["probe"])]);
    assert_eq!(analyze(&s, 5).rounds[1].watch("active", 4, 900004), None);
}
#[test]
fn separate_clients_and_respect_local_overrides() {
    let mut s = json!({"sessions":[{"agent":"gemini-cli","id":"1"},{"agent":"dsh","id":"1"}],
        "extracted":[{"agent":"gemini-cli","session":"1","source":"会话待办","status":"done"},
        {"agent":"dsh","session":"1","source":"会话待办","status":"done","blocked":true,"key":"a"},
        {"agent":"dsh","session":"1","source":"用户请求","status":"todo"}]});
    let report = analyze(&s, 1);
    assert_eq!(report.groups.len(), 2);
    assert_eq!(report.groups[0].blocked, 1);
    assert_eq!(report.groups[1].closed, 1);
    s["local"]["pauses"][r#"auto:["dsh","1","a"]"#] = json!({"at":2});
    assert_eq!(analyze(&s, 1).groups.len(), 1);
}

#[test]
#[ignore = "reads installed clients, prints aggregate counts only"]
fn replay_native_clients() {
    let mut data = crate::sources::scan(
        std::path::Path::new("."),
        &json!({}),
        false,
        &Default::default(),
    );
    let now = chrono::Utc::now().timestamp_millis();
    let report = analyze(&data, now);
    let mut stats = std::collections::BTreeMap::new();
    for s in items(&data["sessions"]) {
        stats
            .entry(text(&s["agent"]).to_owned())
            .or_insert([0usize; 6])[0] += 1;
    }
    for g in &report.groups {
        let entry = stats
            .get_mut(text(&data["sessions"][g.session]["agent"]))
            .unwrap();
        entry[1] += 1;
        entry[2] += g.closed;
        entry[3] += g.open;
        entry[4] += usize::from(g.open > 0);
        entry[5] += g.blocked;
    }
    #[cfg(all(windows, feature = "native", not(feature = "web")))]
    crate::window::tests::render_records(data.clone(), analyze(&data, now));
    for s in data["sessions"].as_array_mut().unwrap() {
        s["title"] = json!("已发布 已升级 暂停 等待")
    }
    assert!(report == analyze(&data, now), "title changed result");
    println!("sessions,lists,closed,open,unresolved,blocked {stats:?} errors={} rounds={} requests={} verified={} with_history={}",
        items(&data["errors"]).len(),report.rounds.len(),report.rounds.iter().map(|r|r.requests.len()).sum::<usize>(),
        report.rounds.iter().filter(|r|r.verified()).count(),report.rounds.iter().filter(|r|!r.carried.is_empty()).count());
}

#[test]
fn only_quiet_untracked_native_children_can_fold() {
    let rows:Vec<_>=(0..8).map(|i|json!({"agent":"codex","id":i.to_string(),"child":i!=0,"state":if i==2 {"waiting"} else {"done"}})).collect();
    let mut d = json!({"sessions":rows, "local":{
        "marks":[{"agent":"codex","session":"3","pinned":true}],
        "links":[{"agent":"codex","session":"4","task":"1"}]},
        "hub":{"tasks":[{"driver_agent":"codex","session_ref":"5"}]},
        "extracted":[{"agent":"codex","session":"6","status":"doing","desk_ref":"a","key":"k"},
            {"agent":"codex","session":"7","status":"done","key":"m"}]
    });
    let key = crate::identity::auto_id(&d["extracted"][1]);
    d["local"]["flags"][key] = json!("todo");
    let r = analyze(&d, 0);
    assert_eq!(r.sessions[0].index, 3);
    assert_eq!(
        r.sessions
            .iter()
            .filter(|r| r.background)
            .map(|r| r.index)
            .collect::<Vec<_>>(),
        [1]
    );
    assert_eq!(
        r.sessions.iter().find(|r| r.index == 6).unwrap().candidates,
        [0]
    );
}
