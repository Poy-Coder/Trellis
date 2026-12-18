use super::*;

use uuid::Uuid;
struct TestHome(PathBuf);
impl TestHome {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("trellis-capabilities-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        // macOS can return a temp path under the /var -> /private/var
        // system alias. Resolve only the test root we just created. Real
        // sources and every child are still subject to the no-links check.
        let home = Self(root.canonicalize().unwrap());
        assert!(directory(&home.0));
        home
    }
    fn save(&self, name: &str, body: &str) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap()
    }
    fn profile(&self, agent: &str) -> Profile {
        Profile {
            agent: agent.into(),
            home: self.0.clone(),
            scope: String::new(),
            shared: None,
        }
    }
}
impl Drop for TestHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
#[test]
fn inventory_and_usage_reject_linked_sources_within_a_real_test_root() {
    let home = TestHome::new();
    home.save("real/skills/demo/SKILL.md", "---\nname: demo\n---\n");
    home.save(
        "real/capability-events/codex.json",
        r#"{"agent":"codex","events":[]}"#,
    );
    let alias = home.0.join("alias");
    std::os::unix::fs::symlink(home.0.join("real"), &alias).unwrap();
    let mut profile = home.profile("codex");
    profile.home = home.0.join("real");
    assert!(inventory::collect(&profile, &Source::default(), true).is_ok());
    assert!(usage::report(&profile.home, &profile, &Source::default()).is_ok());
    profile.home = alias;
    assert!(inventory::collect(&profile, &Source::default(), true).is_err());
    assert!(usage::report(&profile.home, &profile, &Source::default()).is_err());
}

#[test]
fn inventory_separates_installed_cached_and_disabled() {
    let home = TestHome::new();
    home.save(
        "config.toml",
        r#"[plugins."docs@mine"]
enabled=true
[mcp_servers.books]
enabled=false
env = { KEY = "do-not-export" }
[[skills.config]]
name = "draft"
enabled = false
"#,
    );
    home.save(
        "skills/first/SKILL.md",
        "---\nname: draft\ndescription: >\n  请排版\n  文档\n---\nDo-not-export instructions",
    );
    home.save(
        "skills/first/again/SKILL.md",
        "---\nname: draft\ndescription: password=do-not-export\n---\n",
    );
    for name in ["docs", "extra"] {
        home.save(
            &format!("plugins/cache/mine/{name}/1/.codex-plugin/plugin.json"),
            r#"{"version":"1.0","hooks":{"PreToolUse":[{"hooks":[{"command":"do-not-export"}]}]}}"#,
        );
        home.save(
            &format!("plugins/cache/mine/{name}/1/skills/write/SKILL.md"),
            "---\nname: write\n---\n",
        );
    }
    let p = home.profile("codex");
    let s = inventory::collect(&p, &Source::default(), true).unwrap();
    let rows = |name: &str| {
        s.items
            .iter()
            .filter(|e| e.name == name)
            .collect::<Vec<_>>()
    };
    assert!(rows("draft").len() == 2 && rows("draft").iter().all(|e| e.mode == "disabled"));
    assert!(rows("draft").iter().any(|e| e.description == "请排版 文档"));
    assert_eq!(rows("books")[0].mode, "disabled");
    assert!(rows("write")
        .iter()
        .any(|e| e.parent == rows("extra@mine")[0].id && e.mode == "cache"));
    assert!(rows("write")
        .iter()
        .any(|e| e.parent == rows("docs@mine")[0].id && e.mode == "enabled"));
    assert_eq!(rows("PreToolUse").len(), 2);
    assert!(!serde_json::to_string(&s)
        .unwrap()
        .to_lowercase()
        .contains("do-not-export"));
    assert_eq!(inventory::collect(&p, &s, false).unwrap().items, s.items);
}

#[test]
fn preferences_do_not_overwrite_newer_edits_or_scan_on_demo() {
    let mut db = Connection::open_in_memory().unwrap();
    init(&db).unwrap();
    let req = json!({"id":"demo-budget","rule":{"protect":true},"expected":{}});
    rule(&mut db, &req, true).unwrap();
    assert!(rule(&mut db, &req, true).is_err());
    let v = read(&db, true, &Value::Null).unwrap();
    assert_eq!(v["rules"]["demo-budget"]["protect"], true);
    assert!(read(&db, true, &v["revision"]).unwrap().is_null());
    assert!(v["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| val(e, "origin").starts_with("示例/")));
}
#[test]
fn failures_leave_the_last_good_cursor_in_place() {
    let mut old = BTreeMap::new();
    old.insert(
        "inventory".into(),
        Source {
            at: "before".into(),
            sweep: "yesterday".into(),
            items: demo_source().items,
            ..Default::default()
        },
    );
    let mut next = BTreeMap::new();
    let p = TestHome::new().profile("claude-code");
    update_source(&old, &mut next, "inventory".into(), &p, |_| {
        bail!("private parser input")
    });
    assert_eq!(next["inventory"].at, "before");
    assert_eq!(next["inventory"].sweep, "yesterday");
    assert_eq!(next["inventory"].items.len(), 6);
    assert!(!next["inventory"].error.contains("private"));
}
#[test]
#[ignore = "local aggregate diagnostics only"]
fn local_counts() {
    for p in profiles(&BTreeMap::new()).unwrap() {
        let start = std::time::Instant::now();
        let rows = inventory::collect(&p, &Source::default(), true).unwrap();
        let count = |kind: &str| {
            rows.items
                .iter()
                .filter(|e| e.kind == kind && e.mode != "cache")
                .count()
        };
        let events = usage::native(&p, &Source::default(), true).unwrap();
        let again = inventory::collect(&p, &rows, false).unwrap();
        assert_eq!(rows.items.len(), again.items.len());
        let follow = usage::native(&p, &events, false).unwrap();
        println!("{} skills={} plugins={} hooks={} mcp={} cache={} partial={} sessions={} events={} follow={} elapsed={:?}",p.agent,count("skill"),count("plugin"),count("hook"),count("mcp"),rows.items.iter().filter(|e|e.mode=="cache").count(),rows.partial,events.sampled,events.events.len(),follow.events.len(),start.elapsed());
    }
}

#[test]
fn dispatch_uses_source_identity_and_only_a_minimal_snapshot() {
    let mut db = Connection::open_in_memory().unwrap();
    init(&db).unwrap();
    rule(&mut db,&json!({"id":"demo-budget","expected":{},"rule":{
        "protect":true,"aliases":"private-alias","projects":["private-project"],"tasks":["private-task"]}}),true).unwrap();
    let mut pick = json!({"id":"demo-budget","agent":"myagents","name":"untrusted","action":"cleanup","prompt":"ignored",
        "mode":"enabled","fingerprint":hash("demo-budget"),"version":""});
    let target = dispatch::target(&db, true, &pick).unwrap();
    assert_eq!(target["agent"], "codex");
    assert_eq!(target["name"], "季度报表");
    assert_eq!(target["protected"], true);
    assert_eq!(target["dependents"], 2);
    for s in ["private-", "untrusted", "ignored", "Excel", "description"] {
        assert!(!target.to_string().contains(s));
    }
    assert!(dispatch::target(&db, false, &pick).is_err());
    pick["version"] = json!("stale");
    assert!(dispatch::target(&db, true, &pick).is_err());
}
#[test]
fn project_override_is_distinct_from_user_install_and_read_only() {
    let h = TestHome::new();
    h.save("skills/demo/SKILL.md", "---\nname: demo\n---\n");
    let setting = "[[skills.config]]\nname='demo'\nenabled=false\n";
    h.save("project/.codex/config.toml", setting);
    let user = h.profile("codex");
    let project = Profile {
        home: h.0.join("project/.codex"),
        scope: "project".into(),
        ..user.clone()
    };
    let global = inventory::collect(&user, &Source::default(), false).unwrap();
    let item = &global.items[0];
    assert_eq!(item.mode, "found");
    assert_eq!(
        inventory::overrides(&project, &user, &global).unwrap()[&item.id],
        "disabled"
    );
    assert_eq!(fs::read_to_string(project.config()).unwrap(), setting);
}
#[test]
fn report_filters_duplicates_excludes_maintenance_and_preserves_last_good_date() {
    let h = TestHome::new();
    let p = h.profile("codex");
    let t = now();
    let use_skill = json!({"id":"x","session":"chat-1","action":"read","name":"example","kind":"skill","at":t,
        "tokens":100,"unrelated":"never-export"});
    let mut housekeeping = use_skill.clone();
    housekeeping["id"] = json!("y");
    housekeeping["maintenance"] = json!(true);
    let mut report = json!({"agent":"codex","events":[use_skill,use_skill,housekeeping],"complete":true,
        "since":"2025-01-01T00:00:00Z","through":t});
    h.save("capability-events/codex.json", &report.to_string());
    let good = usage::report(&h.0, &p, &Source::default()).unwrap();
    assert_eq!(good.events.len(), 1);
    assert_eq!(good.cursors["through"], t);
    assert!(!serde_json::to_string(&good)
        .unwrap()
        .contains("never-export"));
    report["events"][0]["name"] = json!("password=private");
    h.save("capability-events/codex.json", &report.to_string());
    assert!(usage::report(&h.0, &p, &good).is_err());
    report["agent"] = json!("workbuddy");
    h.save("capability-events/codex.json", &report.to_string());
    assert!(usage::report(&h.0, &p, &good).is_err());
}
