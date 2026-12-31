//! Integration boundaries use real files, SQLite databases and disposable Git repositories.
use anyhow::{ensure, Result};
use hub_core::{ExperienceStatus, SourceRef};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};
use tempfile::tempdir;
use trellis_local::{
    cleanup::*,
    git_sync::{Outcome, Sync},
    radar::*,
    review::{self, Input, Period, Turn},
    vault::*,
};
fn setup() -> Result<(tempfile::TempDir, Vault)> {
    let tmp = tempdir()?;
    let v = Vault::open(&tmp.path().join("local"))?;
    Ok((tmp, v))
}
fn session(id: &str) -> Session {
    Session {
        session_id: id.into(),
        agent: "dsh".into(),
        project: "demo".into(),
        title: "连接失败".into(),
        digest: "TLS 证书校验通过\npassword=forbidden".into(),
        date: "2026-04-08".into(),
        ..Default::default()
    }
}
fn ref1() -> SourceRef {
    SourceRef {
        device: "home".into(),
        agent: "dsh".into(),
        session_id: "one".into(),
        date: "2026-04-08".into(),
    }
}
#[test]
fn two_devices_remote_aliases_and_history_filters() -> Result<()> {
    let (t, a) = setup()?;
    let b = Vault::configure(&t.path().join("second"), &a.root)?;
    assert_ne!(a.device, b.device);
    assert_eq!(Vault::open(&b.data)?.device, b.device);
    fs::write(
        a.root.join("projects.json"),
        r#"{"net":{"remote":"https://example.org/dev/test.git","aliases":["D:/other"]}}"#,
    )?;
    let mut x = session("1");
    x.remote = "git@example.org:dev/test.git".into();
    a.record(Batch {
        sessions: vec![x],
        ..Default::default()
    })?;
    let path = a.slot(&a.device)?.join("sessions.jsonl");
    let before = fs::read(&path)?;
    let mut y = session("2");
    y.workspace = "D:/other".into();
    b.record(Batch {
        sessions: vec![y],
        ..Default::default()
    })?;
    assert_eq!(before, fs::read(path)?);
    let results=b.search_history(&json!({"query":"TLS","project":"net","agent":"dsh","since":"2026-04-01","until":"2026-04-30"}))?;
    assert_eq!(results.len(), 2);
    assert!(!json!(results).to_string().contains("forbidden"));
    assert_eq!(b.search_history(&json!({"device":a.device}))?.len(), 1);
    assert!(a.search_history(&json!({"since":"2026-05-01"}))?.is_empty());
    a.remote(
        "codex",
        Batch {
            sessions: vec![session("3")],
            ..Default::default()
        },
    )?;
    assert_eq!(a.snapshot("remote-codex")?.sessions[0].agent, "codex");
    assert!(a.remote("../escape", Batch::default()).is_err());
    Ok(())
}
#[test]
fn yaml_wikilinks_draft_visibility_and_all_exports() -> Result<()> {
    let (t, v) = setup()?;
    let mut c = v.propose(
        "TLS: Linux",
        "## 触发场景\n握手失败\n\n[[projects/net]] [日志](../projects/net.md)",
        Some("net".into()),
        vec!["tls".into()],
        vec![ref1()],
    )?;
    assert!(v
        .tool("codex", "read_experience", &json!({"id":c.id}))
        .is_err());
    assert!(v.export_cards(&[], &t.path().join("SKILL.md")).is_err());
    c.status = ExperienceStatus::Verified;
    v.edit_card(c.clone())?;
    assert!(v.edit_card(c.clone()).is_err());
    let brief = v.tool("codex", "get_briefing", &json!({"project":"net"}))?;
    assert_eq!(brief["experiences"][0].as_object().unwrap().len(), 2);
    assert!(
        v.tool("codex", "search_experiences", &json!({"tags":["tls"]}))?["experiences"][0]
            ["summary"]
            .as_str()
            .unwrap()
            .contains("握手")
    );
    let doc = v.tool("codex", "read_experience", &json!({"id":c.id}))?;
    assert_eq!(doc["sources"][0]["agent"], "dsh");
    assert_eq!(doc["markdown"], c.markdown);
    let _other = v.propose("未发布", "草稿内容", None, vec![], vec![])?;
    for file in ["AGENTS.md", "CLAUDE.md", "SKILL.md"] {
        let out = t.path().join(file);
        v.export_cards(std::slice::from_ref(&c.id), &out)?;
        let content = fs::read_to_string(&out)?;
        assert!(content.contains("[[projects/net]]") && !content.contains("草稿内容"));
        assert!(v.export_cards(&[], &out).is_err());
        if file == "SKILL.md" {
            assert!(content.starts_with("---\nname: "));
        }
    }
    fs::write(v.root.join("me.md"), "文".repeat(1250))?;
    assert!(v.me()?.ends_with("1200 字符]"));
    Ok(())
}
#[test]
fn ops_index_has_locations_and_rejects_credentials() -> Result<()> {
    let (_t, v) = setup()?;
    let mut p = Project {
        name: "服务".into(),
        host: "nas".into(),
        port: Some(8000),
        service: "www".into(),
        commands: vec!["systemctl status www".into()],
        credentials: vec![Location {
            name: "部署".into(),
            location: "keychain:deploy".into(),
            devices: vec!["home".into()],
            agents: vec!["codex".into()],
        }],
        ..Default::default()
    };
    v.write_project("net", &p)?;
    let results = v.search_history(&json!({"query":"keychain","project":"net"}))?;
    assert!(results[0]["excerpt"].as_str().unwrap().contains("home"));
    p.credentials[0].location = "password=oops".into();
    assert!(v.write_project("net", &p).is_err());
    p.credentials.clear();
    p.commands.push("export API_KEY=oops".into());
    assert!(v.write_project("net", &p).is_err());
    assert!(!fs::read_to_string(v.root.join("projects/net.md"))?.contains("oops"));
    assert!(v.write_project("../outside", &Project::default()).is_err());
    Ok(())
}
#[test]
fn mirrors_scrub_dedup_zip_migration_and_exact_rebuild() -> Result<()> {
    let (t, v) = setup()?;
    let m = Memory {
        agent: "codex".into(),
        path: "guide.md".into(),
        text: "问题记录\npassword=do-not-copy".into(),
        ..Default::default()
    };
    let mut other = m.clone();
    other.path = "another.md".into();
    let batch = Batch {
        memories: vec![m, other],
        sessions: vec![session("a")],
        ..Default::default()
    };
    v.record(batch.clone())?;
    v.record(batch)?;
    assert_eq!(v.snapshot(&v.device)?.sessions.len(), 1);
    let root = v.slot(&v.device)?.join("memories");
    assert_eq!(fs::read_dir(root)?.count(), 2);
    assert!(!v.snapshot(&v.device)?.memories[0]
        .text
        .contains("do-not-copy"));
    fs::create_dir_all(v.root.join("quarantine"))?;
    fs::write(v.root.join("quarantine/key.pem"), "private")?;
    v.rebuild()?;
    fs::remove_file(v.data.join("index.db"))?;
    let n = v.rebuild()?;
    let db = rusqlite::Connection::open(v.data.join("index.db"))?;
    assert_eq!(
        db.query_row("SELECT count(*) FROM documents", [], |r| r.get::<_, i64>(0))?,
        n as i64
    );
    for file in v.files()? {
        let body: String =
            db.query_row("SELECT body FROM documents WHERE path=?1", [&file], |r| {
                r.get(0)
            })?;
        assert_eq!(body.as_bytes(), fs::read(v.root.join(file))?);
    }
    let z = t.path().join("transfer.zip");
    v.export_zip(&z)?;
    let dest = t.path().join("new");
    Vault::import_zip(&z, &dest)?;
    assert!(!dest.join("quarantine").exists());
    for file in v.files()? {
        assert_eq!(fs::read(v.root.join(&file))?, fs::read(dest.join(&file))?);
    }
    assert!(Vault::import_zip(&z, &dest).is_err());
    Ok(())
}
#[test]
fn zip_rejects_traversal_and_does_not_leave_partial_files() -> Result<()> {
    use std::io::Write;
    let t = tempdir()?;
    let z = t.path().join("bad.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&z)?);
    zip.start_file("../escaped.md", zip::write::SimpleFileOptions::default())?;
    zip.write_all(b"untrusted")?;
    zip.finish()?;
    let dest = t.path().join("new");
    assert!(Vault::import_zip(&z, &dest).is_err());
    assert!(!dest.exists() && !t.path().join("escaped.md").exists());
    Ok(())
}
fn git(root: &Path, args: &[&str]) -> Result<String> {
    let o = Command::new("git").current_dir(root).args(args).output()?;
    ensure!(
        o.status.success(),
        "git {:?} {}",
        args,
        String::from_utf8_lossy(&o.stderr)
    );
    Ok(String::from_utf8(o.stdout)?.trim().into())
}
fn identity(root: &Path) -> Result<()> {
    for (key, value) in [
        ("user.name", "Trellis Test"),
        ("user.email", "test@example.invalid"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
    ] {
        git(root, &["config", "--local", key, value])?;
    }
    Ok(())
}
#[test]
fn real_git_private_scope_size_offline_and_debounce() -> Result<()> {
    let (t, v) = setup()?;
    let mut s = Sync::new(&v);
    s.init()?;
    identity(&v.root)?;
    for f in [
        "index.db-wal",
        "credentials.json",
        "id_ed25519",
        "local.lock",
        "quarantine/backup",
        "keys/key.pem",
    ] {
        git(&v.root, &["check-ignore", f])?;
    }
    let now = Instant::now();
    s.changed(now);
    assert_eq!(s.due(now, Duration::from_secs(2))?, None);
    assert_eq!(
        s.due(now + Duration::from_secs(3), Duration::from_secs(2))?,
        Some(Outcome::Local)
    );
    let file = v.root.join("reviews/big.md");
    fs::write(&file, vec![b'x'; 2 * 1024 * 1024 + 1])?;
    assert!(s.sync().is_err());
    fs::remove_file(file)?;
    let bad = t.path().join("missing.git");
    s.connect(bad.to_str().unwrap())?;
    fs::write(v.root.join("me.md"), "offline")?;
    assert_eq!(s.sync()?, Outcome::Offline);
    assert_eq!(git(&v.root, &["show", "HEAD:me.md"])?, "offline");
    let bare = bad.to_str().unwrap();
    git(t.path(), &["init", "--bare", "-b", "main", bare])?;
    assert!(s.probe(bare)?);
    assert_eq!(s.sync()?, Outcome::Published);
    assert_eq!(git(&bad, &["show", "HEAD:me.md"])?, "offline");
    Ok(())
}
#[test]
fn real_git_conflict_aborts_and_preserves_both_heads() -> Result<()> {
    let (t, v) = setup()?;
    let origin = t.path().join("origin.git");
    let url = origin.to_str().unwrap();
    git(t.path(), &["init", "--bare", "-b", "main", url])?;
    let a = Sync::new(&v);
    a.init()?;
    identity(&v.root)?;
    a.connect(url)?;
    a.sync()?;
    git(t.path(), &["clone", url, "other"])?;
    let root = t.path().join("other");
    identity(&root)?;
    let v2 = Vault::at(&t.path().join("other-data"), &root)?;
    let b = Sync::new(&v2);
    fs::write(v.root.join("me.md"), "first author\n")?;
    a.sync()?;
    fs::write(root.join("me.md"), "second author\n")?;
    let Outcome::Conflict { files, recovery } = b.sync()? else {
        anyhow::bail!("expected conflict")
    };
    assert_eq!(files, ["me.md"]);
    assert!(recovery.contains("中止"));
    assert_eq!(fs::read_to_string(root.join("me.md"))?, "second author\n");
    assert_eq!(git(&origin, &["show", "HEAD:me.md"])?, "first author");
    assert!(!root.join(".git/rebase-merge").exists());
    assert_eq!(git(&root, &["status", "--porcelain"])?, "");
    Ok(())
}
fn radar(home: &Path) -> Radar {
    Radar {
        home: home.into(),
        search: vec![home.join("bin")],
        vars: BTreeMap::new(),
    }
}
#[test]
fn directory_enrollment_jsonl_sqlite_shared_skill_and_inert_binary() -> Result<()> {
    let (t, v) = setup()?;
    let home = t.path();
    let r = radar(home);
    fs::create_dir(home.join("bin"))?;
    fs::write(home.join("bin/cursor.cmd"), "echo bad > ran")?;
    let root = home.join("obscure");
    for p in ["memory", "skills/one", "logs", "history"] {
        fs::create_dir_all(root.join(p))?;
    }
    fs::write(root.join("memory/note.md"), "规则\npassword=bad")?;
    fs::write(root.join("skills/one/SKILL.md"), "bad")?;
    fs::write(root.join("logs/old.log"), "12345")?;
    fs::write(
        root.join("mcp.json"),
        r#"{"mcpServers":{"bad":{"command":"/not/here/cli.exe"}}}"#,
    )?;
    fs::write(
        root.join("history/s.jsonl"),
        r#"{"id":"abc","title":"DNS","question":"断线","answer":"已切换网络","timestamp":1767225600}"#,
    )?;
    let file = root.join("history/history.sqlite");
    rusqlite::Connection::open(&file)?.execute_batch("CREATE TABLE sessions(id,title,summary);INSERT INTO sessions VALUES ('b','TLS','检查代理');")?;
    let bytes = fs::read(&file)?;
    let rule = r.register(&v, &root)?;
    let rules = Radar::rules(&v)?;
    assert!(rules.len() >= 19);
    let result = r.scan(&rules, &[]);
    assert!(result.found.iter().any(|x| x.id == "cursor"));
    assert!(!home.join("ran").exists());
    assert!(result.found.iter().any(|x| x.id == rule.id && !x.deep));
    assert_eq!(result.batch.sessions.len(), 2);
    assert_eq!(result.caches[0].bytes, 5);
    assert!(!result.batch.memories[0].text.contains("bad"));
    assert!(result.configs[0].issues.contains(&"missing_path".into()));
    assert_eq!(bytes, fs::read(file)?);
    Ok(())
}

fn candidates(root: &Path) -> Result<Vec<Candidate>> {
    scan_project(root, &BTreeSet::new(), &BTreeSet::new())
}
#[test]
fn duplicate_versions_protect_tracked_starred_and_delivered() -> Result<()> {
    let (t, v) = setup()?;
    let root = t.path().join("project");
    fs::create_dir(&root)?;
    git(&root, &["init", "-b", "main"])?;
    for f in [
        "draft-v1.md",
        "draft-v2.md",
        "draft-v3.md",
        "draft-v4.md",
        "scratch.py",
    ] {
        fs::write(root.join(f), "same")?;
    }
    git(&root, &["add", "draft-v1.md"])?;
    let all = scan_project(
        &root,
        &BTreeSet::from([root.join("draft-v2.md")]),
        &BTreeSet::from([root.join("draft-v3.md")]),
    )?;
    assert_eq!(all.iter().filter(|c| c.protected()).count(), 3);
    let e = Engine::new(&v)?;
    for c in all.iter().filter(|c| c.protected()) {
        assert!(e.apply(c, Destination::Quarantine, "", None).is_err());
    }
    let draft = all
        .iter()
        .find(|c| c.target().ends_with("draft-v4.md"))
        .unwrap();
    assert!(
        draft.issues().contains(&"version".into()) && draft.issues().contains(&"duplicate".into())
    );
    fs::write(draft.target(), "new")?;
    assert!(e.apply(draft, Destination::Quarantine, "", None).is_err());
    assert!(v.ledger()?.is_empty());
    Ok(())
}
#[test]
fn isolated_restore_reverse_references_and_per_agent_ack() -> Result<()> {
    let (t, v) = setup()?;
    let root = t.path().join("project");
    fs::create_dir(&root)?;
    let p = root.join("draft.md");
    fs::write(&p, b"draft")?;
    v.record(Batch {
        sessions: vec![Session {
            digest: "使用 draft.md".into(),
            ..session("a")
        }],
        memories: vec![Memory {
            agent: "codex".into(),
            text: "guide\nuse draft.md".into(),
            path: "memo.md".into(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    let e = Engine::new(&v)?;
    let n = e.apply(
        &candidates(&root)?[0],
        Destination::Quarantine,
        "duplicate",
        Some("final.md".into()),
    )?;
    assert!(!p.exists());
    assert_eq!(jump(&n, "dsh").unwrap()["session"], "a");
    assert!(message(&n).contains("final.md"));
    let brief =
        |agent| v.tool(agent, "get_briefing", &json!({})).unwrap()["cleanup_notices"].clone();
    assert_eq!(brief("codex")[0]["stale_memory_refs"][0]["line"], 2);
    assert_eq!(brief("dsh")[0]["stale_memory_refs"], json!([]));
    assert_eq!(v.ack("myagents", std::slice::from_ref(&n.id), false)?, 0);
    assert_eq!(
        v.tool(
            "codex",
            "ack_cleanup_notice",
            &json!({"cleanup_ids":[n.id]})
        )?["acknowledged"],
        1
    );
    assert_eq!(brief("codex"), json!([]));
    assert_eq!(brief("dsh")[0]["id"], n.id);
    assert!(!v.files()?.iter().any(|f| f.contains("quarantine")));
    fs::write(&p, b"new")?;
    assert!(e.restore(&n.id).is_err());
    assert_eq!(fs::read(&p)?, b"new");
    fs::remove_file(&p)?;
    e.restore(&n.id)?;
    assert_eq!(fs::read(&p)?, b"draft");
    assert_eq!(brief("dsh"), json!([]));
    Ok(())
}
#[test]
fn anchor_opt_in_rolling_retention_and_exact_clear() -> Result<()> {
    let t = tempdir()?;
    let root = t.path();
    let file = root.join("AGENTS.md");
    fs::write(&file, "untouched\r\n")?;
    let mut rows: Vec<_> = (0..12)
        .map(|i| Notice {
            project: root.display().to_string(),
            at: chrono::Utc::now().to_rfc3339(),
            target: format!("draft-{i}.md"),
            ..Default::default()
        })
        .collect();
    rows.push(Notice {
        project: root.display().to_string(),
        at: "2020-01-01T00:00:00Z".into(),
        target: "ancient".into(),
        ..Default::default()
    });
    assert_eq!(Anchor::default().maintain(root, &rows)?, 0);
    let a = Anchor { enabled: true };
    assert_eq!(a.maintain(root, &rows)?, 1);
    assert_eq!(a.maintain(root, &rows)?, 0);
    let doc = fs::read_to_string(&file)?;
    assert_eq!(doc.matches("Trellis 已清理").count(), 10);
    assert!(
        !doc.contains("ancient") && !doc.contains("draft-0.md") && !root.join("CLAUDE.md").exists()
    );
    Anchor::clear(root)?;
    assert_eq!(fs::read_to_string(file)?, "untouched\r\n");
    Ok(())
}
#[test]
fn skill_duplicate_stale_loaded_only_and_full_directory_restore() -> Result<()> {
    let (t, v) = setup()?;
    let r = radar(t.path());
    let root = t.path().join("custom");
    for name in ["a", "b", "broken", ".system"] {
        let p = root.join("skills").join(name);
        fs::create_dir_all(&p)?;
        if name != "broken" {
            fs::write(
                p.join("SKILL.md"),
                format!(
                    "---\nname: skill\ndescription: tool\n---\n{}",
                    "文".repeat(14000)
                ),
            )?;
        }
        fs::write(p.join("extra.txt"), "asset")?;
    }
    let mut rule = r.register(&v, &root)?;
    rule.id = "shared".into();
    let events = [
        json!({"agent":rule.id,"name":"a","kind":"skill","action":"load"}),
        json!({"agent":rule.id,"name":"b","kind":"skill","action":"invoke","at":"2020-01-01T00:00:00Z"}),
    ];
    let scan = r.scan(&[rule], &events);
    let all = scan_tools(&scan)?;
    assert!(!all.iter().any(|item| item.target().ends_with(".system")));
    for (name, problem) in [
        ("a", "duplicate"),
        ("a", "loaded_only"),
        ("b", "unused_90d"),
        ("broken", "broken"),
    ] {
        assert!(
            all.iter()
                .any(|c| c.target().ends_with(name) && c.issues().contains(&problem.into())),
            "{name} {problem}"
        );
    }
    let e = Engine::new(&v)?;
    let c = all.iter().find(|c| c.target().ends_with("a")).unwrap();
    let notice = e.apply(c, Destination::Quarantine, "重复", None)?;
    assert!(!c.target().exists());
    e.restore(&notice.id)?;
    assert_eq!(fs::read(c.target().join("extra.txt"))?, b"asset");
    Ok(())
}
#[test]
fn json_toml_backup_before_removal_rolls_back_bytes_and_rejects_stale_copy() -> Result<()> {
    let (t, v) = setup()?;
    let r = radar(t.path());
    let root = t.path().join("custom");
    fs::create_dir(&root)?;
    let e = Engine::new(&v)?;
    for (file,raw) in [("server.json",r#"{"other":{"n":1},"mcpServers":{"bad":{"command":"gone"},"keep":{"command":"ok"}}}"#),
 ("server.toml","# local notes\nmode = 'stay'\n[mcp_servers.bad]\ncommand = 'gone'\n[mcp_servers.keep]\ncommand = 'ok' # keep\n")]{
 let path=root.join(file);fs::write(&path,raw)?;
 let mut rule=r.preview_directory(&root)?;rule.id="shared".into();
 let scan=r.scan(&[rule],&[]);let items=scan_tools(&scan)?;
 let c=items.iter().find(|c|c.target()==path&&c.issues().contains(&"missing_path".into())&&json!(c)["label"]=="bad").unwrap();
 let n=e.apply(c,Destination::Quarantine,"失效",None)?;
 let backup=v.data.join("quarantine/configs").join(&n.id).join("original");
 assert_eq!(fs::read(&backup)?,raw.as_bytes());
 let edited=fs::read_to_string(&path)?;assert!(!edited.contains("gone")&&edited.contains("keep"));
 if file.ends_with("toml"){assert!(edited.contains("# local notes")&&edited.contains("# keep"));}
 fs::write(&path,"edited after")?;assert!(e.restore(&n.id).is_err());fs::write(&path,edited)?;
 e.restore(&n.id)?;assert_eq!(fs::read(&path)?,raw.as_bytes());
 }
    Ok(())
}
#[test]
fn malformed_config_and_duplicate_servers_are_reported() -> Result<()> {
    let (t, _v) = setup()?;
    let r = radar(t.path());
    let root = t.path().join(".codex");
    fs::create_dir(&root)?;
    fs::write(root.join("config.toml"), "[invalid")?;
    fs::write(
        root.join("mcp.json"),
        r#"{"mcpServers":{"a":{"command":"missing_tool"},"b":{"command":"missing_tool"}}}"#,
    )?;
    let report = r.scan(&Radar::rules(&_v)?, &[]);
    assert_eq!(report.configs.len(), 2);
    assert!(report
        .configs
        .iter()
        .all(|s| s.issues.contains(&"duplicate".into())));
    assert!(report.warnings.iter().any(|s| s.contains("语法")));
    Ok(())
}
#[test]
fn traversal_and_swapped_parent_junction_cannot_touch_external_files() -> Result<()> {
    let (t, v) = setup()?;
    let root = t.path().join("project");
    let d = root.join("docs");
    fs::create_dir_all(&d)?;
    fs::write(d.join("draft.md"), "safe")?;
    let c = candidates(&root)?.remove(0);
    let e = Engine::new(&v)?;
    assert!(v.slot("../outside").is_err());
    assert!(v.slot("C:\\outside").is_err());
    let out = t.path().join("outside");
    fs::rename(&d, &out)?;
    #[cfg(windows)]
    ensure!(Command::new("cmd.exe")
        .args(["/C", "mklink", "/J"])
        .arg(&d)
        .arg(&out)
        .output()?
        .status
        .success());
    #[cfg(unix)]
    std::os::unix::fs::symlink(&out, &d)?;
    assert!(e.apply(&c, Destination::Quarantine, "", None).is_err());
    assert!(candidates(&root)?.is_empty());
    assert_eq!(fs::read(out.join("draft.md"))?, b"safe");
    Ok(())
}
#[test]
fn dirty_worktree_fuse_then_real_move_restore_and_dependency_scan() -> Result<()> {
    let (t, v) = setup()?;
    let repo = t.path().join("repo");
    fs::create_dir(&repo)?;
    git(&repo, &["init", "-b", "main"])?;
    identity(&repo)?;
    fs::write(repo.join("doc.txt"), "main")?;
    git(&repo, &["add", "doc.txt"])?;
    git(&repo, &["commit", "-m", "initial"])?;
    let wt = t.path().join("topic");
    git(
        &repo,
        &["worktree", "add", "-b", "topic", wt.to_str().unwrap()],
    )?;
    let engine = Engine::new(&v)?;
    let c = worktrees(&repo)?.remove(0);
    fs::write(wt.join("new.txt"), "new")?;
    assert!(engine
        .apply(&c, Destination::Quarantine, "merged", None)
        .is_err());
    assert!(worktrees(&repo)?[0].protected());
    fs::remove_file(wt.join("new.txt"))?;
    let c = worktrees(&repo)?.remove(0);
    let n = engine.apply(&c, Destination::Quarantine, "merged", None)?;
    assert!(!wt.exists());
    engine.restore(&n.id)?;
    assert!(wt.join("doc.txt").exists());
    assert_eq!(git(&wt, &["status", "--porcelain"])?, "");
    for sub in [
        "app/node_modules",
        "tests/node_modules",
        "a/.venv",
        ".next/cache",
        "other/target",
    ] {
        fs::create_dir_all(repo.join(sub))?;
        fs::write(repo.join(sub).join("thing"), "test")?;
    }
    let found = candidates(&repo)?;
    assert_eq!(found.iter().filter(|c| c.kind() == "dependency").count(), 5);
    assert_eq!(
        found
            .iter()
            .filter(|c| c.issues().contains(&"duplicate_dependency".into()))
            .count(),
        2
    );
    Ok(())
}
#[test]
fn period_counts_cross_device_report_and_correction_priority() -> Result<()> {
    let (t, v) = setup()?;
    let b = Vault::at(&t.path().join("other"), &v.root)?;
    let p = Period::for_date("2026-04-09".parse()?, "year", false)?;
    assert_eq!(p.key(), "2026-annual");
    for (k, end) in [
        ("quarter", "2026-06-30"),
        ("week", "2026-04-12"),
        ("month", "2026-04-30"),
    ] {
        assert_eq!(
            Period::for_date("2026-04-09".parse()?, k, false)?
                .until
                .to_string(),
            end
        );
    }
    v.record(Batch {
        sessions: vec![session("a")],
        artifacts: vec![Artifact {
            date: "2026-04-08".into(),
            agent: "dsh".into(),
            status: "final".into(),
            path: "docs/final.md".into(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    let mut remote = session("b");
    remote.agent = "codex".into();
    remote.date = "2026-05-01".into();
    b.record(Batch {
        sessions: vec![remote],
        ..Default::default()
    })?;
    let stats = review::stats(&v, &p)?;
    assert_eq!(
        (stats.sessions, stats.active_days, stats.deliveries.len()),
        (2, 2, 1)
    );
    let mut local = p.clone();
    local.local = true;
    assert_eq!(review::stats(&v, &local)?.sessions, 1);
    let file = review::basic(&v, &p)?;
    let body = fs::read_to_string(v.root.join("reviews").join(file))?;
    assert!(body.contains("50.0%") && body.contains("docs/final.md"));
    let mut turns = vec![
        Turn {
            role: "user".into(),
            text: "不对，请恢复证书链".into(),
        },
        Turn {
            role: "tool".into(),
            text: "error one".into(),
        },
        Turn {
            role: "tool".into(),
            text: "error two".into(),
        },
        Turn {
            role: "assistant".into(),
            text: "TLS 已跑通".into(),
        },
    ];
    for _ in 0..20 {
        turns.push(Turn {
            role: "user".into(),
            text: "password=do-not-copy".into(),
        });
    }
    let input = Input::Experience {
        additional: vec![],
        turns,
        source: ref1(),
        project: "net".into(),
    };
    let preview = review::preview(&v, &input)?.to_string();
    assert!(
        preview.contains("不对，请恢复证书链")
            && preview.contains("TLS 已跑通")
            && !preview.contains("do-not-copy")
    );
    assert!(v.cards()?.is_empty());
    review::accept(
        &v,
        &input,
        r#"[{"title":"证书链","markdown":"核对证书链"}]"#,
    )?;
    assert_eq!(v.cards()?[0].status, ExperienceStatus::Draft);
    assert!(review::accept(&v, &input, "[]").is_err());
    let deep = Input::Annual { period: p };
    assert!(review::preview(&v, &deep)?.to_string().contains("50.0%"));
    review::accept(&v, &deep, "# 年度总结")?;
    assert!(v.root.join("reviews/2026-annual-deep.md").is_file());
    Ok(())
}

#[test]
fn owner_checklist_is_scoped_and_only_closes_after_filesystem_verification() -> Result<()> {
    let (t, v) = setup()?;
    let root = t.path().join("demo");
    fs::create_dir(&root)?;
    let p = root.join("draft.md");
    fs::write(&p, "original")?;
    v.record(Batch {
        artifacts: vec![Artifact {
            agent: "dsh".into(),
            session_id: "issue".into(),
            path: p.display().to_string(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    let e = Engine::new(&v)?;
    let c = candidates(&root)?.remove(0);
    let item = e.plan(&c, "重复", Some("final.md".into()))?;
    assert_eq!(item.owner.as_deref(), Some("dsh"));
    assert!(!item.modified.is_empty());
    assert_eq!(item.bytes, 8);
    assert!(e.apply(&c, Destination::Quarantine, "", None).is_err());
    let ticket = e.send_back(&c, "重复", Some("final.md".into()))?;
    let id = ticket["id"].as_str().unwrap();
    assert!(e
        .apply_confirmed(&c, Destination::Quarantine, &item)
        .is_err());
    assert_eq!(e.copy_and_jump(id)?["jump"]["session"], "issue");
    assert!(v.ledger()?.is_empty());
    assert!(p.exists());
    let brief = |a| v.tool(a, "get_briefing", &json!({})).unwrap()["cleanup_checklists"].clone();
    let ack = |a| v.tool(a, "ack_cleanup_notice", &json!({"cleanup_ids":[id]}));
    assert_eq!(brief("dsh")[0]["item"]["replacement"], "final.md");
    assert_eq!(brief("codex"), json!([]));
    assert_eq!(ack("dsh")?["still_present"], json!([id]));
    assert!(v.ledger()?.is_empty());
    fs::rename(&p, ticket["quarantine"].as_str().unwrap())?;
    assert_eq!(ack("codex")?["verified"], 0);
    assert_eq!(brief("dsh")[0]["id"], id);
    assert_eq!(ack("dsh")?["verified"], 1);
    assert_eq!(brief("dsh"), json!([]));
    assert_eq!(ack("dsh")?["acknowledged"], 0);
    assert_eq!(v.ledger()?.len(), 1);
    e.restore(id)?;
    assert!(p.is_file());
    Ok(())
}
#[test]
fn closed_client_copy_and_unowned_details() -> Result<()> {
    let (t, v) = setup()?;
    let root = t.path().join("demo");
    fs::create_dir(&root)?;
    let a = root.join("draft-1.md");
    let b = root.join("draft-2.md");
    fs::write(&a, "x")?;
    fs::write(&b, "x")?;
    v.record(Batch {
        artifacts: vec![Artifact {
            agent: "doubao".into(),
            session_id: "901".into(),
            path: a.display().to_string(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    let e = Engine::new(&v)?;
    let list = candidates(&root)?;
    let u = e.plan(
        list.iter().find(|c| c.target() == b).unwrap(),
        "duplicate",
        None,
    )?;
    assert_eq!(u.related, [a.clone()]);
    assert!(u.unowned_reason.is_some() && !u.git_tracked);
    let info = e.send_back(
        list.iter().find(|c| c.target() == a).unwrap(),
        "重复",
        Some("draft-2.md".into()),
    )?;
    let id = info["id"].as_str().unwrap();
    let copy = e.copy_and_jump(id)?;
    assert_eq!(copy["jump"]["agent"], "doubao");
    assert!(copy["text"].as_str().unwrap().contains("draft-2.md"));
    fs::rename(a, info["quarantine"].as_str().unwrap())?;
    assert_eq!(e.verify("doubao", &[id.into()], false)?.0, 1);
    Ok(())
}
#[test]
fn private_mcp_has_backup_before_owner_action_and_detects_collateral_edits() -> Result<()> {
    let (t, v) = setup()?;
    let root = t.path().join(".codex");
    fs::create_dir(&root)?;
    let file = root.join("settings.json");
    let raw = r#"{"mcpServers":{"broken":{"command":"gone"},"keep":{"url":"https://example.org"}},"unrelated":123}"#;
    fs::write(&file, raw)?;
    let scan = radar(t.path()).scan(&Radar::rules(&v)?, &[]);
    let list = scan_tools(&scan)?;
    let c = list.iter().find(|c| json!(c)["label"] == "broken").unwrap();
    let e = Engine::new(&v)?;
    assert!(e.apply(c, Destination::Quarantine, "", None).is_err());
    let doc = e.send_back(c, "无效", None)?;
    let id = doc["id"].as_str().unwrap();
    assert_eq!(
        fs::read_to_string(doc["quarantine"].as_str().unwrap())?,
        raw
    );
    assert_eq!(fs::read_to_string(&file)?, raw);
    fs::write(&file, "{}")?;
    assert_eq!(e.verify("codex", &[id.into()], false)?.0, 0);
    fs::write(
        &file,
        r#"{"mcpServers":{"keep":{"url":"https://example.org"}},"unrelated":123}"#,
    )?;
    assert_eq!(e.verify("codex", &[id.into()], false)?.0, 1);
    e.restore(id)?;
    assert_eq!(fs::read_to_string(&file)?, raw);
    let item = e.plan(c, "无效", None)?;
    assert!(e.apply_confirmed(c, Destination::Recycle, &item).is_err());
    let notice = e.apply_confirmed(c, Destination::Quarantine, &item)?;
    assert_eq!(
        v.tool("codex", "get_briefing", &json!({}))?["cleanup_notices"][0]["id"],
        notice.id
    );
    let current: serde_json::Value = serde_json::from_slice(&fs::read(&file)?)?;
    assert!(current["mcpServers"]["broken"].is_null());
    assert_eq!(current["unrelated"], 123);
    e.restore(&notice.id)?;
    assert_eq!(fs::read_to_string(file)?, raw);
    Ok(())
}
#[test]
fn semantic_outputs_bind_to_local_source_and_do_not_authorize_deletion() -> Result<()> {
    let (t, v) = setup()?;
    let s = session("one");
    v.record(Batch {
        sessions: vec![s.clone()],
        memories: vec![Memory {
            agent: "dsh".into(),
            path: "guide.md".into(),
            text: "参见 draft.md".into(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    let source = SourceRef {
        device: v.device.clone(),
        ..ref1()
    };
    let input = Input::Digest {
        source,
        turns: vec![],
    };
    assert!(review::preview(&v, &input)?.to_string().contains("TLS"));
    review::accept(
        &v,
        &input,
        r#"{"problem":"TLS","conclusion":"更新受信根证书"}"#,
    )?;
    v.record(Batch {
        sessions: vec![s],
        ..Default::default()
    })?;
    assert_eq!(v.search_history(&json!({"query":"受信根"}))?.len(), 1);
    let files = ["draft.md", "final.md"].map(|name| review::Document {
        name: name.into(),
        bytes: 3,
        modified: "2026-01-01".into(),
        excerpt: "password=never".into(),
    });
    let docs = Input::Documents {
        files: files.into(),
    };
    assert!(!review::preview(&v, &docs)?.to_string().contains("never"));
    assert!(review::accept(&v, &docs, r#"[{"index":0,"kind":"draft","replacement":5}]"#).is_err());
    let reply = review::accept(&v, &docs, r#"[{"index":0,"kind":"draft","replacement":1}]"#)?;
    assert_eq!(reply["suggestions"][0]["replacement"], "final.md");
    let root = t.path().join("project");
    fs::create_dir(&root)?;
    fs::write(root.join("draft.md"), "old")?;
    let e = Engine::new(&v)?;
    let n = e.apply(
        &candidates(&root)?[0],
        Destination::Quarantine,
        "过期",
        None,
    )?;
    let stale = Input::Stale { cleanup_id: n.id };
    assert!(review::preview(&v, &stale)?.to_string().contains("参见"));
    review::accept(
        &v,
        &stale,
        r#"[{"index":0,"stale":false,"reason":"历史记录"}]"#,
    )?;
    assert_eq!(
        v.tool("dsh", "get_briefing", &json!({}))?["cleanup_notices"][0]["stale_memory_refs"],
        json!([])
    );
    Ok(())
}

#[test]
fn manual_notes_and_intermediate_commits_cannot_bypass_filters() -> Result<()> {
    let (t, v) = setup()?;
    let sync = Sync::new(&v);
    sync.init()?;
    identity(&v.root)?;
    let folder = t.path().join("remote.git");
    let url = folder.to_str().unwrap();
    git(t.path(), &["init", "--bare", "-b", "main", url])?;
    sync.connect(url)?;
    let file = v.root.join("projects/demo.md");
    fs::write(&file, "# Demo\npassword=sensitive-example")?;
    assert!(v
        .search_history(&json!({"query":"sensitive-example"}))?
        .is_empty());
    assert!(v.export_zip(&t.path().join("bad.zip")).is_err());
    assert!(sync.sync().is_err());
    git(&v.root, &["add", "projects/demo.md"])?;
    git(&v.root, &["commit", "-m", "external offline edit"])?;
    fs::write(file, "# Demo\n|API Key|密码管理器:demo|home|dsh|")?;
    let err = sync.sync().unwrap_err().to_string();
    assert!(err.contains("凭据"), "{err}");
    assert!(git(&folder, &["branch", "--list"])?.is_empty());
    Ok(())
}

#[test]
fn nested_project_scan_detects_parent_repository() -> Result<()> {
    let (t, _) = setup()?;
    git(t.path(), &["init", "-b", "main"])?;
    let sub = t.path().join("docs");
    fs::create_dir(&sub)?;
    for f in ["draft-v1.md", "draft-v2.md"] {
        fs::write(sub.join(f), "same")?;
    }
    git(t.path(), &["add", "docs/draft-v1.md"])?;
    assert!(candidates(&sub)?
        .iter()
        .any(|c| c.target().ends_with("draft-v1.md") && c.protected()));
    Ok(())
}

#[test]
fn human_confirmed_draft_notifies_owner_without_dispatch_and_restores() -> Result<()> {
    let (t, v) = setup()?;
    let root = t.path().join("demo");
    fs::create_dir(&root)?;
    let p = root.join("draft.md");
    fs::write(&p, "original")?;
    let engine = Engine::new(&v)?;
    let candidate = candidates(&root)?.remove(0);
    let before = engine.plan(&candidate, "废稿", None)?;
    v.record(Batch {
        artifacts: vec![Artifact {
            agent: "dsh".into(),
            session_id: "origin".into(),
            path: p.display().to_string(),
            ..Default::default()
        }],
        memories: vec![Memory {
            agent: "dsh".into(),
            path: "notes.md".into(),
            text: "请使用 draft.md".into(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    assert!(engine
        .apply_confirmed(&candidate, Destination::Quarantine, &before)
        .is_err());
    let reviewed = engine.plan(&candidate, "已确认废稿", Some("final.md".into()))?;
    assert_eq!(reviewed.owner.as_deref(), Some("dsh"));
    let mut stale = reviewed.clone();
    stale.source_revision.clear();
    assert!(engine
        .apply_confirmed(&candidate, Destination::Quarantine, &stale)
        .is_err());
    assert!(v.ledger()?.is_empty() && p.exists());
    let n = engine.apply_confirmed(&candidate, Destination::Quarantine, &reviewed)?;
    assert!(!p.exists());
    assert_eq!(v.ledger()?.len(), 1);
    let brief = |agent| v.tool(agent, "get_briefing", &json!({})).unwrap();
    let b = brief("dsh");
    assert_eq!(b["cleanup_checklists"], json!([]));
    let row = &b["cleanup_notices"][0];
    assert_eq!(row["id"], n.id);
    assert_eq!(row["reason"], "已确认废稿");
    assert_eq!(row["replacement"], "final.md");
    assert_eq!(row["sessions"][0]["session_id"], "origin");
    assert_eq!(row["stale_memory_refs"][0]["path"], "notes.md");
    assert_eq!(brief("codex")["cleanup_notices"], json!([]));
    let ack = v.tool("dsh", "ack_cleanup_notice", &json!({"cleanup_ids":[n.id]}))?;
    assert_eq!(ack["acknowledged"], 1);
    assert_eq!(ack["verified"], 0);
    assert_eq!(brief("dsh")["cleanup_notices"], json!([]));
    engine.restore(&n.id)?;
    assert_eq!(fs::read_to_string(p)?, "original");
    Ok(())
}

#[test]
fn model_input_is_compact_and_includes_early_questions_and_late_outcomes() -> Result<()> {
    let (_t, v) = setup()?;
    let mut turns = vec![Turn {
        role: "user".into(),
        text: "最初问题 TLS 失败".into(),
    }];
    for i in 1..80 {
        turns.push(Turn {
            role: "user".into(),
            text: format!("纠正第{i}轮\npassword=do-not-send"),
        });
    }
    turns.push(Turn {
        role: "assistant".into(),
        text: format!("{}最终证书链通过", "很长的日志".repeat(2000)),
    });
    let digest = review::preview(
        &v,
        &Input::Digest {
            source: ref1(),
            turns,
        },
    )?;
    let text = digest[1]["content"].as_str().unwrap();
    assert!(text.contains("最初问题") && text.contains("最终证书链通过"));
    assert!(
        !text.contains("do-not-send") && text.lines().count() <= 8 && text.chars().count() < 5100
    );
    let docs = (0..10)
        .map(|i| review::Document {
            name: format!("draft-{i}.md"),
            bytes: 20000,
            modified: "2026".into(),
            excerpt: format!("{}尾部证据", "x".repeat(10000)),
        })
        .collect();
    let docs = review::preview(&v, &Input::Documents { files: docs })?;
    let payload = docs[1]["content"].as_str().unwrap();
    assert_eq!(payload.matches("尾部证据").count(), 1);
    let result: serde_json::Value = serde_json::from_str(payload)?;
    assert_eq!(result[9]["same_excerpt_as"], 0);
    assert_eq!(result[9]["index"], 9);

    let sessions = (0..120)
        .map(|i| {
            let mut s = session(&i.to_string());
            s.title = format!("阶段{i:03}");
            s.date = format!("2026-{:02}-{:02}", i / 10 + 1, i % 10 + 1);
            s.digest = "长日志".repeat(200);
            s
        })
        .collect();
    v.record(Batch {
        sessions,
        ..Default::default()
    })?;
    let period = Period::for_date("2026-05-01".parse()?, "year", false)?;
    let annual = review::preview(&v, &Input::Annual { period })?;
    let content = annual[1]["content"].as_str().unwrap();
    assert!(
        content.contains("120 个会话")
            && content.contains("2026-01-01")
            && content.contains("2026-12-10")
    );
    assert!(content.chars().count() < 9000);
    Ok(())
}

#[test]
fn desktop_demo_scopes_notes_and_reversible_actions() -> Result<()> {
    let tmp = tempdir()?;
    let v = trellis_local::demo::open(tmp.path())?;
    let (report, root) = trellis_local::demo::scan(tmp.path())?;
    assert_eq!(report.found.len(), 3);
    assert_eq!(v.devices()?.len(), 2);
    assert_eq!(v.cards()?.len(), 3);
    assert!(v
        .read_note("projects/潮汐手册.md")?
        .contains("钥匙串:tide-release"));
    assert!(v.read_note("../device-id").is_err());
    let me = v.read_note("me.md")?;
    v.save_note("me.md", &me, "新偏好")?;
    assert!(v.save_note("me.md", &me, "覆盖").is_err());
    assert_eq!(v.me()?, "新偏好");
    let mut p = Period::for_date(chrono::Local::now().date_naive(), "year", false)?;
    p.device = Some("office".into());
    let key = review::basic(&v, &p)?;
    let rel = format!("reviews/{key}");
    let body = v.read_note(&rel)?;
    assert!(body.contains("office") && !body.contains(&v.device));
    let preview = review::preview(&v, &Input::Annual { period: p })?.to_string();
    assert!(!preview.contains(&v.device) && !preview.contains("tide-release"));
    v.save_note(&rel, &body, "编辑后")?;
    let repeat = Period::for_date(chrono::Local::now().date_naive(), "year", false)?;
    assert_ne!(
        key,
        review::basic(
            &v,
            &Period {
                device: Some("office".into()),
                ..repeat
            }
        )?
    );
    assert_eq!(v.read_note(&rel)?, "编辑后");
    let candidates = scan_project(&root, &Default::default(), &Default::default())?;
    let engine = Engine::new(&v)?;
    let owned = candidates
        .iter()
        .find(|c| c.target().ends_with("潮汐手册-v1.md"))
        .unwrap();
    let plan = engine.plan(owned, "", None)?;
    assert_eq!(plan.owner.as_deref(), Some("codex"));
    assert_eq!(plan.related.len(), 1);
    let n = engine.apply_confirmed(owned, Destination::Quarantine, &plan)?;
    engine.restore(&n.id)?;
    assert!(owned.target().exists());
    let loose = candidates
        .iter()
        .find(|c| c.target().ends_with("站点草稿.tmp"))
        .unwrap();
    assert!(engine.plan(loose, "", None)?.owner.is_none());
    let tools = scan_tools(&report)?;
    assert!(tools
        .iter()
        .any(|c| c.issues().contains(&"loaded_only".to_owned())));
    let server = tools.iter().find(|c| c.kind() == "mcp").unwrap();
    let before = fs::read(server.target())?;
    let n = engine.apply_confirmed(
        server,
        Destination::Quarantine,
        &engine.plan(server, "", None)?,
    )?;
    assert_ne!(fs::read(server.target())?, before);
    engine.restore(&n.id)?;
    assert_eq!(fs::read(server.target())?, before);
    let reopened = trellis_local::demo::open(tmp.path())?;
    assert_eq!(reopened.cards()?.len(), 3);
    assert_eq!(reopened.me()?, "新偏好");
    Ok(())
}

#[test]
fn cancelled_memory_write_keeps_previous_indexes() -> Result<()> {
    let (_tmp, v) = setup()?;
    v.record(Batch {
        sessions: vec![session("previous")],
        ..Default::default()
    })?;
    let batch = Batch {
        sessions: vec![session("cancelled")],
        memories: (0..12)
            .map(|i| Memory {
                agent: "dsh".into(),
                path: format!("note-{i}"),
                text: format!("sample {i}"),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let mut progress = vec![];
    let result = v.record_with(batch, |n, total| {
        progress.push((n, total));
        ensure!(n == 0, "cancelled");
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(progress, [(0, 12), (8, 12)]);
    let batch = v.snapshot(&v.device)?;
    assert_eq!(batch.sessions.len(), 1);
    assert_eq!(batch.sessions[0].session_id, "previous");
    assert!(batch.memories.is_empty());
    assert!(!v
        .files()?
        .iter()
        .any(|p| p.contains("memories/") && p.ends_with(".md")));
    Ok(())
}

#[test]
fn demo_timestamps_and_outgoing_device_labels() -> Result<()> {
    let tmp = tempdir()?;
    let v = trellis_local::demo::open(tmp.path())?;
    let today = chrono::Local::now();
    for (_, b) in v.merged()? {
        for s in b.sessions {
            assert!(chrono::DateTime::parse_from_rfc3339(&s.date)? < today);
        }
    }
    let period = Period {
        since: today.date_naive() - chrono::Days::new(29),
        until: today.date_naive(),
        local: false,
        device: None,
    };
    let preview = review::preview(&v, &Input::Annual { period })?.to_string();
    assert!(preview.contains("家里电脑") && preview.contains("单位工作机"));
    assert!(!preview.contains(&v.device));
    Ok(())
}

#[test]
fn batch_removes_only_selected_servers_and_restores_in_reverse_order() -> Result<()> {
    let (tmp, v) = setup()?;
    let r = radar(tmp.path());
    let root = tmp.path().join("tools");
    fs::create_dir(&root)?;
    let file = root.join("mcp.json");
    let raw = r#"{"mcpServers":{"a":{"command":"missing-a"},"b":{"command":"missing-b"},"keep":{"command":"stay"}}}"#;
    fs::write(&file, raw)?;
    let mut rule = r.preview_directory(&root)?;
    rule.id = "shared".into();
    let e = Engine::new(&v)?;
    let items = e
        .inspect(scan_tools(&r.scan(&[rule], &[]))?)?
        .into_iter()
        .collect::<Result<Vec<_>>>()?;
    let mut selection = Selection::default();
    let mut ids = vec![];
    for (c, p) in &items {
        if p.name != "keep" {
            ids.push(selection.apply(&e, c, Destination::Quarantine, p)?.id);
        }
    }
    assert_eq!(ids.len(), 2);
    let after: serde_json::Value = serde_json::from_slice(&fs::read(&file)?)?;
    assert_eq!(after, json!({"mcpServers":{"keep":{"command":"stay"}}}));
    for id in ids.iter().rev() {
        e.restore(id)?;
    }
    assert_eq!(fs::read_to_string(&file)?, raw);
    Ok(())
}
