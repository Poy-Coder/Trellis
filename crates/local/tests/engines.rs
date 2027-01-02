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
fn switching_vaults_is_explicit_and_keeps_local_recovery_state_separate() -> Result<()> {
    let (dir, a) = setup()?;
    let b = Vault::open(&dir.path().join("other-machine"))?;
    let root = dir.path().join("docs");
    fs::create_dir(&root)?;
    fs::write(root.join("draft.txt"), "preserved bytes")?;
    let engine = Engine::new(&a)?;
    let n = engine.apply(&candidates(&root)?[0], Destination::Quarantine, "", None)?;
    a.rebuild()?;
    let db_before = fs::read(a.state().join("index.db"))?;
    let plan = a.plan_switch(&b.root)?;
    assert_eq!(plan.devices, 0);
    b.record(Batch {
        sessions: vec![session("remote")],
        ..Default::default()
    })?;
    assert!(a.switch(&plan).is_err());
    assert_eq!(Vault::open(&a.data)?.root, a.root);
    let plan = a.plan_switch(&b.root)?;
    assert_eq!((plan.devices, plan.sessions), (1, 1));
    let current = a.switch(&plan)?;
    assert_eq!(current.device, a.device);
    assert_ne!(current.state(), a.state());
    assert_eq!(Vault::open(&a.data)?.root, b.root);
    assert!(Engine::new(&current)?.entries()?.is_empty());
    assert!(Engine::new(&current)?.restore(&n.id).is_err());
    current.rebuild()?;
    assert_eq!(db_before, fs::read(a.state().join("index.db"))?);
    assert_eq!(current.merged()?[0].0, b.device);
    let back = current.switch(&current.plan_switch(&a.root)?)?;
    assert_eq!(back.state(), a.state());
    assert_eq!(Vault::open(&a.data)?.root, a.root);
    Engine::new(&back)?.restore(&n.id)?;
    assert_eq!(
        fs::read_to_string(root.join("draft.txt"))?,
        "preserved bytes"
    );
    Ok(())
}

#[test]
fn index_is_disposable_and_cancel_preserves_the_last_complete_database() -> Result<()> {
    let (_t, v) = setup()?;
    v.record(Batch {
        memories: vec![Memory {
            agent: "codex".into(),
            path: "memo.md".into(),
            text: "real note".into(),
            ..Default::default()
        }],
        sessions: vec![session("s")],
        ..Default::default()
    })?;
    v.rebuild()?;
    let file = v.state().join("index.db");
    let complete = fs::read(&file)?;
    assert!(v
        .rebuild_with(|i, _| {
            ensure!(i < 2, "cancelled");
            Ok(())
        })
        .is_err());
    assert_eq!(complete, fs::read(&file)?);
    let db = rusqlite::Connection::open(&file)?;
    db.execute(
        "UPDATE documents SET body='forged note' WHERE path LIKE '%/memories/%.md'",
        [],
    )?;
    drop(db);
    assert_eq!(v.snapshot(&v.device)?.memories[0].text, "real note");
    fs::write(&file, b"not a database")?;
    assert_eq!(v.snapshot(&v.device)?.memories[0].text, "real note");
    v.rebuild()?;
    let doc = v
        .files()?
        .into_iter()
        .find(|s| s.contains("/memories/") && s.ends_with(".md"))
        .unwrap();
    fs::write(v.root.join(doc), "external edit\npassword=must-not-appear")?;
    let hits = v.search_history(&json!({"query":"external"}))?;
    assert_eq!(hits.len(), 1);
    assert!(!hits[0].to_string().contains("must-not-appear"));
    Ok(())
}

#[test]
fn damaged_items_do_not_hide_healthy_history_or_authorize_partial_writes() -> Result<()> {
    let (t, v) = setup()?;
    v.record(Batch {
        sessions: vec![session("healthy")],
        memories: ["first", "second"]
            .map(|s| Memory {
                path: format!("{s}.md"),
                agent: "codex".into(),
                text: s.into(),
                ..Default::default()
            })
            .into(),
        ..Default::default()
    })?;
    let root = v.slot(&v.device)?;
    let rows = root.join("sessions.jsonl");
    let corrupt = format!("{}\n{{broken\n", fs::read_to_string(&rows)?);
    fs::write(&rows, &corrupt)?;
    let memory = v
        .files()?
        .into_iter()
        .find(|s| s.contains("/memories/") && s.ends_with(".md"))
        .unwrap();
    fs::remove_file(v.root.join(memory))?;
    let mut valid = v.propose("保留", "经核实", None, vec![], vec![])?;
    valid.status = ExperienceStatus::Verified;
    v.edit_card(valid.clone())?;
    let mut ambiguous = v.propose("重复", "需核实", None, vec![], vec![])?;
    ambiguous.status = ExperienceStatus::Verified;
    v.edit_card(ambiguous.clone())?;
    let file = v
        .files()?
        .into_iter()
        .find(|s| s.contains(&ambiguous.id))
        .unwrap();
    fs::copy(v.root.join(file), v.root.join("experiences/conflict.md"))?;
    fs::write(
        v.root.join("experiences/broken.md"),
        "---\n- item\n---\ntext",
    )?;
    fs::write(v.root.join("projects/danger.md"), "password=do-not-log")?;
    fs::write(v.root.join("projects/visible.md"), "项目结论")?;
    let view = v.browse()?;
    let local = &view.devices.iter().find(|d| d.0 == v.device).unwrap().1;
    assert_eq!(local.sessions.len(), 1);
    assert_eq!(local.memories.len(), 1);
    assert_eq!(view.cards.len(), 1);
    assert_eq!(view.cards[0].id, valid.id);
    assert_eq!(view.notes.len(), 1);
    assert_eq!(view.issues.len(), 5, "{:?}", view.issues);
    assert!(!view.issues.join(" ").contains("do-not-log"));
    let brief = v.tool("codex", "get_briefing", &json!({}))?;
    assert_eq!(brief["experiences"].as_array().unwrap().len(), 1);
    assert_eq!(brief["experiences"][0]["id"], valid.id);
    assert!(v.cards().is_err());
    assert!(v.edit_card(ambiguous).is_err());
    assert!(v.snapshot(&v.device).is_err());
    assert!(v.record(Batch::default()).is_err());
    assert_eq!(fs::read_to_string(rows)?, corrupt);
    let zip = t.path().join("blocked.zip");
    assert!(v.export_zip(&zip).is_err());
    assert!(!zip.exists());
    Ok(())
}

#[test]
fn history_filters_before_opening_other_devices_and_uses_the_source_project() -> Result<()> {
    let (t, home) = setup()?;
    let other = Vault::at(&t.path().join("office"), &home.root)?;
    let original_id = home.device.clone();
    home.rename_local("家里电脑")?;
    home.record(Batch {
        sessions: vec![session("a")],
        memories: vec![Memory {
            agent: "dsh".into(),
            path: "memo.md".into(),
            session_id: "a".into(),
            text: "恢复证书".into(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    assert_eq!(other.device_label(&home.device), "家里电脑");
    assert_eq!(home.device, original_id);
    assert!(home.rename_local("password=abc").is_err());
    other.record(Batch {
        sessions: vec![session("b")],
        ..Default::default()
    })?;
    fs::write(
        other.slot(&other.device)?.join("memories/index.jsonl"),
        "incomplete",
    )?;
    let hits =
        home.search_history(&json!({"device":home.device,"query":"恢复 dsh","project":"demo"}))?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["project"], "demo");
    let p = Period::for_date("2026-04-08".parse()?, "year", false)?;
    assert_eq!(review::stats(&home, &p)?.sessions, 2);
    Ok(())
}

#[test]
fn review_context_is_limited_to_matching_projects_and_excludes_mixed_sources() -> Result<()> {
    let (_t, v) = setup()?;
    v.record(Batch {
        sessions: vec![session("local-session-only")],
        artifacts: vec![Artifact {
            agent: "dsh".into(),
            session_id: "local-session-only".into(),
            path: r"C:\Users\private-folder\final.md".into(),
            date: "2026-04-09".into(),
            status: "final".into(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    v.write_project(
        "demo",
        &Project {
            name: "相关项目".into(),
            summary: "本期上线".into(),
            host: "internal-only".into(),
            ..Default::default()
        },
    )?;
    v.write_project(
        "other",
        &Project {
            name: "无关项目".into(),
            summary: "不可带出".into(),
            ..Default::default()
        },
    )?;
    let mut c = v.propose(
        "跨设备",
        "另一台设备的细节",
        None,
        vec![],
        vec![
            SourceRef {
                device: v.device.clone(),
                ..ref1()
            },
            ref1(),
        ],
    )?;
    c.status = ExperienceStatus::Verified;
    v.edit_card(c)?;
    let period = Period::for_date("2026-04-09".parse()?, "month", false)?;
    let data = review::preview(
        &v,
        &Input::Annual {
            period: period.clone(),
        },
    )?
    .to_string();
    assert!(
        data.contains("本期上线") && !data.contains("不可带出") && !data.contains("internal-only")
    );
    assert!(data.contains("final.md") && !data.contains("private-folder"));
    assert!(!data.contains("local-session-only") && !data.contains(&v.device));
    let local = review::stats(&v, &period)?.markdown(&period);
    assert!(local.contains("private-folder") && local.contains("local-session-only"));
    let data = review::preview(
        &v,
        &Input::Annual {
            period: Period {
                local: true,
                ..period
            },
        },
    )?
    .to_string();
    assert!(!data.contains("另一台设备的细节") && !data.contains("本期上线"));
    Ok(())
}

#[test]
fn vault_selection_refuses_random_nested_missing_or_changed_folders() -> Result<()> {
    let (dir, v) = setup()?;
    let ordinary = dir.path().join("ordinary");
    fs::create_dir(&ordinary)?;
    fs::write(ordinary.join("mine.txt"), "keep this")?;
    assert!(v.plan_switch(&ordinary).is_err());
    assert_eq!(fs::read_dir(&ordinary)?.count(), 1);
    assert!(v.plan_switch(&v.root).is_err());
    assert!(v.plan_switch(&v.root.join("projects")).is_err());
    assert!(v.plan_switch(&v.data).is_err());
    assert!(v.plan_switch(&v.data.join("quarantine")).is_err());
    let empty = dir.path().join("new");
    fs::create_dir(&empty)?;
    let plan = v.plan_switch(&empty)?;
    assert_eq!(fs::read_dir(&empty)?.count(), 0);
    fs::write(empty.join("note.txt"), "intervening edit")?;
    assert!(v.switch(&plan).is_err());
    assert_eq!(fs::read_dir(&empty)?.count(), 1);
    fs::remove_file(empty.join("note.txt"))?;
    let new = v.switch(&plan)?;
    assert_eq!(new.device, v.device);
    assert!(new.root.join("vault.json").is_file());
    fs::rename(&empty, dir.path().join("unmounted"))?;
    assert!(Vault::open(&v.data).is_err());
    assert!(!empty.exists());
    Ok(())
}

#[test]
fn offset_timestamps_follow_the_desktop_calendar_and_instant_order() -> Result<()> {
    use chrono::{FixedOffset, TimeZone};
    let (_t, v) = setup()?;
    let local = chrono::Local
        .with_ymd_and_hms(2027, 1, 1, 0, 15, 0)
        .single()
        .unwrap();
    let date = local
        .with_timezone(&FixedOffset::west_opt(10 * 3600).unwrap())
        .to_rfc3339();
    let mut item = session("a");
    item.date = date.clone();
    item.digest = "最新结论".into();
    v.record(Batch {
        sessions: vec![item.clone()],
        ..Default::default()
    })?;
    item.date = (local - chrono::Duration::minutes(10))
        .with_timezone(&FixedOffset::east_opt(12 * 3600).unwrap())
        .to_rfc3339();
    item.digest = "过期回答".into();
    v.record(Batch {
        sessions: vec![item],
        ..Default::default()
    })?;
    assert_eq!(local_day(&date), Some(local.date_naive()));
    let p = Period::for_date(local.date_naive(), "year", true)?;
    let stats = review::stats(&v, &p)?;
    assert_eq!(stats.sessions, 1);
    assert!(
        stats.timeline[0].contains("2027-01-01 00:15") && stats.timeline[0].contains("最新结论")
    );
    assert_eq!(
        v.search_history(&json!({"since":"2027-01-01","until":"2027-01-01"}))?
            .len(),
        1
    );
    assert!(v.search_history(&json!({"until":"2026-12-31"}))?.is_empty());
    Ok(())
}

#[test]
fn markdown_edits_preserve_unknown_metadata_and_require_fresh_content() -> Result<()> {
    let (t, v) = setup()?;
    let draft = v.propose("手动记录", "已实测", None, vec![], vec![])?;
    let path = fs::read_dir(v.root.join("experiences"))?
        .next()
        .unwrap()?
        .path();
    let raw = fs::read_to_string(&path)?.replacen("---\n", "---\ncssclasses: [work]\n", 1);
    fs::write(&path, format!("{raw}\n补充验证范围"))?;
    let mut updated = draft.clone();
    updated.status = ExperienceStatus::Verified;
    assert!(v.edit_card_checked(&draft, updated.clone()).is_err());
    let current = v.cards()?.remove(0);
    updated.markdown = current.markdown.clone();
    v.edit_card_checked(&current, updated)?;
    assert!(fs::read_to_string(path)?.contains("cssclasses:"));
    let file = t.path().join("AGENTS.md");
    assert!(v
        .export_cards(&[draft.id.clone(), "missing".into()], &file)
        .is_err());
    assert!(!file.exists());
    v.export_cards(&[draft.id], &file)?;
    assert!(fs::read_to_string(&file)?.contains("补充验证范围"));
    assert!(parse_card("---\n- array\n---\nbody").is_err());
    Ok(())
}

#[test]
fn project_markdown_allows_locations_only_and_preserves_external_edits() -> Result<()> {
    let (_dir, v) = setup()?;
    let raw="# 山野地图\n\n## 关键决定\n离线优先\n### 凭据位置\n|凭据名称|位置|设备|Agent|\n|---|---|---|---|\n|API Key|钥匙串:地图部署|家里电脑|Codex|";
    let key = v.create_project("山野地图", raw)?;
    assert!(v.create_project("山野地图", "overwrite").is_err());
    assert!(v.create_project("../outside", raw).is_err());
    for invalid in [
        "unstructured-value",
        "https://example.invalid",
        "keychain:",
        "密码管理器:部署=example",
    ] {
        assert!(v
            .save_note(&key, raw, &raw.replace("钥匙串:地图部署", invalid))
            .is_err());
    }
    fs::write(v.root.join(&key), "外部改动")?;
    assert!(v.save_note(&key, raw, "覆盖").is_err());
    assert_eq!(v.read_note(&key)?, "外部改动");
    Ok(())
}

#[test]
fn cache_totals_cover_nested_content_once_and_keep_current_versions() -> Result<()> {
    let (dir, _) = setup()?;
    let root = dir.path().join("client");
    let stale = std::time::SystemTime::now() - Duration::from_secs(120 * 86_400);
    for part in [
        "cache/log",
        "cache/node_modules/active",
        "versions/1.9.0/a",
        "versions/1.10.0/a",
        "versions/current/a",
    ] {
        let p = root.join(part);
        fs::create_dir_all(p.parent().unwrap())?;
        fs::write(&p, b"12345")?;
        if !part.contains("active") {
            fs::OpenOptions::new()
                .write(true)
                .open(&p)?
                .set_times(fs::FileTimes::new().set_modified(stale))?;
        }
    }
    let rule = Rule {
        id: "tester".into(),
        name: "Tester".into(),
        kind: "cli".into(),
        data_roots: vec![root.display().to_string()],
        cache_dirs: vec![
            "cache".into(),
            "Cache".into(),
            "cache/node_modules".into(),
            "versions".into(),
        ],
        ..Default::default()
    };
    let report = radar(dir.path()).scan(&[rule.clone(), rule], &[]);
    assert_eq!(report.caches.iter().map(|c| c.bytes).sum::<u64>(), 25);
    let list = scan_tools(&report)?;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].target(), root.join("versions/1.9.0"));
    assert!(!report
        .caches
        .iter()
        .find(|c| c.path.ends_with("cache"))
        .unwrap()
        .eligible());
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

#[test]
fn cancelled_migration_does_not_publish_a_partial_archive_or_folder() -> Result<()> {
    let (t, v) = setup()?;
    for i in 0..14 {
        v.propose(&format!("笔记 {i}"), "可回看", None, vec![], vec![])?;
    }
    let export = t.path().join("out.zip");
    let target = t.path().join("imported");
    let before = fs::read_dir(t.path())?.count();
    assert!(v
        .plan_redacted_zip_with(|i, _| {
            ensure!(i < 4, "cancel");
            Ok(())
        })
        .is_err());
    assert!(v
        .export_zip_with(&export, None, |i, _| {
            ensure!(i < 4, "cancel");
            Ok(())
        })
        .is_err());
    assert!(!export.exists());
    assert_eq!(fs::read_dir(t.path())?.count(), before);
    v.export_zip(&export)?;
    for stop in [0, 9, v.files()?.len()] {
        assert!(Vault::import_zip_with(&export, &target, |i, n| {
            ensure!(i <= n && i < stop, "cancel");
            Ok(())
        })
        .is_err());
        assert!(!target.exists());
        assert_eq!(fs::read_dir(t.path())?.count(), before + 1);
    }
    assert!(v.check_target(&v.root.join("nested")).is_err());
    assert!(v
        .check_target(&v.state().join("quarantine").join("bad"))
        .is_err());
    v.check_target(&target)?;
    Vault::import_zip(&export, &target)?;
    assert_eq!(v.plan_switch(&target)?.cards, 14);
    Ok(())
}

#[test]
fn redacted_migration_is_reviewed_rekeyed_deduplicated_and_keeps_originals() -> Result<()> {
    let (t, v) = setup()?;
    v.record(Batch {
        memories: ["one", "two"]
            .map(|s| Memory {
                path: format!("{s}.md"),
                agent: "codex".into(),
                text: s.into(),
                session_id: s.into(),
                ..Default::default()
            })
            .into(),
        ..Default::default()
    })?;
    let originals = v
        .files()?
        .into_iter()
        .filter(|p| p.contains("/memories/") && p.ends_with(".md"))
        .collect::<Vec<_>>();
    for (i, rel) in originals.iter().enumerate() {
        fs::write(
            v.root.join(rel),
            format!("共同结论\npassword=hidden-{i}\n保留尾句"),
        )?;
    }
    let zip = t.path().join("redacted.zip");
    assert!(v.export_zip(&zip).is_err());
    let plan = v.plan_redacted_zip()?;
    assert_eq!(plan.redacted, originals);
    assert!(!format!("{plan:?}").contains("hidden-"));
    fs::write(v.root.join("me.md"), "新的说明")?;
    assert!(v.export_redacted_zip(&zip, &plan).is_err() && !zip.exists());
    let plan = v.plan_redacted_zip()?;
    let snapshot = || -> Result<Vec<_>> {
        Ok(v.files()?
            .into_iter()
            .map(|s| fs::read(v.root.join(s)))
            .collect::<std::io::Result<Vec<_>>>()?)
    };
    let before = snapshot()?;
    v.export_redacted_zip(&zip, &plan)?;
    assert_eq!(before, snapshot()?);
    let dest = t.path().join("transfer");
    Vault::import_zip(&zip, &dest)?;
    let peer = Vault::configure(&t.path().join("peer"), &dest)?;
    let memories = peer.snapshot(&v.device)?.memories;
    assert_eq!(memories.len(), 2);
    assert_ne!(memories[0].session_id, memories[1].session_id);
    for m in memories {
        assert!(m.text.contains("共同结论") && m.text.contains("保留尾句"));
    }
    assert_eq!(
        fs::read_dir(peer.slot(&v.device)?.join("memories"))?.count(),
        2
    );
    for f in peer.files()? {
        assert!(!fs::read_to_string(dest.join(f))?.contains("hidden-"));
    }
    peer.export_zip(&t.path().join("strict.zip"))?;
    fs::write(v.root.join("me.md"), "password=do-not-silently-edit")?;
    assert!(v.plan_redacted_zip().is_err());
    Ok(())
}

#[test]
fn incomplete_memory_mirrors_cannot_be_exported_or_published_by_import() -> Result<()> {
    use std::io::Write;
    let (t, v) = setup()?;
    v.record(Batch {
        memories: vec![Memory {
            agent: "codex".into(),
            path: "memory.md".into(),
            text: "完整记录".into(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    let file = v
        .files()?
        .into_iter()
        .find(|s| s.contains("/memories/") && s.ends_with(".md"))
        .unwrap();
    fs::remove_file(v.root.join(&file))?;
    let export = t.path().join("export.zip");
    assert!(v
        .export_zip(&export)
        .unwrap_err()
        .to_string()
        .contains(&file));
    assert!(!export.exists());
    let bad = t.path().join("incomplete.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&bad)?);
    for rel in v.files()? {
        zip.start_file(&rel, zip::write::SimpleFileOptions::default())?;
        zip.write_all(&fs::read(v.root.join(rel))?)?;
    }
    zip.finish()?;
    let target = t.path().join("new");
    let before = fs::read_dir(t.path())?.count();
    assert!(Vault::import_zip(&bad, &target)
        .unwrap_err()
        .to_string()
        .contains(&file));
    assert!(!target.exists());
    assert_eq!(before, fs::read_dir(t.path())?.count());
    Ok(())
}

#[test]
fn remote_deletion_of_a_required_memory_is_rejected_before_rebase() -> Result<()> {
    let (t, v) = setup()?;
    v.record(Batch {
        memories: vec![Memory {
            agent: "dsh".into(),
            path: "memo.md".into(),
            text: "healthy".into(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    let file = v
        .files()?
        .into_iter()
        .find(|s| s.contains("/memories/") && s.ends_with(".md"))
        .unwrap();
    let repo = t.path().join("remote.git");
    let url = repo.to_str().unwrap();
    git(t.path(), &["init", "--bare", "-b", "main", url])?;
    let sync = Sync::new(&v);
    sync.init()?;
    identity(&v.root)?;
    sync.connect(url)?;
    assert_eq!(sync.sync()?, Outcome::Published);
    let before = git(&v.root, &["rev-parse", "HEAD"])?;
    git(t.path(), &["clone", url, "other"])?;
    let other = t.path().join("other");
    identity(&other)?;
    git(&other, &["rm", &file])?;
    git(&other, &["commit", "-m", "incomplete transfer"])?;
    git(&other, &["push", "origin", "main"])?;
    assert!(sync.sync().unwrap_err().to_string().contains(&file));
    assert_eq!(git(&v.root, &["rev-parse", "HEAD"])?, before);
    assert_eq!(fs::read_to_string(v.root.join(file))?, "healthy");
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
fn pins_block_old_reviews_and_dispatch_but_never_follow_another_device() -> Result<()> {
    let (t, v) = setup()?;
    let root = t.path().join("workspace");
    fs::create_dir(&root)?;
    let file = root.join("draft.md");
    fs::write(&file, "original")?;
    v.record(Batch {
        artifacts: vec![Artifact {
            agent: "dsh".into(),
            path: file.display().to_string(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    let engine = Engine::new(&v)?;
    let c = candidates(&root)?.remove(0);
    let old = engine.plan(&c, "", None)?;
    assert!(!old.protected);
    let pin = engine.pin(&c)?.remove(0);
    assert_eq!(engine.pin(&c)?.len(), 1);
    assert!(engine.plan(&c, "", None)?.protected);
    assert!(engine.inspect(vec![c.clone()])?.remove(0)?.1.protected);
    assert!(engine
        .apply_confirmed(&c, Destination::Quarantine, &old)
        .is_err());
    assert!(engine.send_back(&c, "旧稿", None).is_err());
    let peer = Vault::configure(&t.path().join("peer"), &v.root)?;
    assert!(Engine::new(&peer)?.pins()?.is_empty());
    assert!(!v.files()?.iter().any(|p| p.contains("pinned")));
    assert!(engine.unpin(&pin)?.is_empty());
    assert_eq!(engine.plan(&c, "", None)?, old);
    engine.send_back(&c, "旧稿", None)?;
    assert!(engine.pin(&c).is_err());
    assert_eq!(fs::read(file)?, b"original");
    Ok(())
}

#[test]
fn skill_duplicate_protection_checks_whole_directories_and_kept_assets() -> Result<()> {
    let (t, v) = setup()?;
    let r = radar(t.path());
    let root = t.path().join("tools");
    for (folder, asset) in [("tide", "x"), ("tide-copy", "x"), ("tide-other", "y")] {
        let dir = root.join("skills").join(folder);
        fs::create_dir_all(&dir)?;
        fs::write(
            dir.join("SKILL.md"),
            "---\nname: tide\ndescription: demo\n---\nhello",
        )?;
        fs::write(dir.join("asset.txt"), asset)?;
    }
    let mut rule = r.preview_directory(&root)?;
    rule.id = "shared".into();
    let e = Engine::new(&v)?;
    let items = e
        .inspect(scan_tools(&r.scan(&[rule], &[]))?)?
        .into_iter()
        .collect::<Result<Vec<_>>>()?;
    let get = |key: &str| items.iter().find(|(_, p)| p.name == key).unwrap();
    assert!(get("tide").1.protected);
    assert!(get("tide-other").0.retained().is_empty());
    let (copy, p) = get("tide-copy");
    assert_eq!(copy.retained().len(), 1);
    assert!(!p.protected && p.reasons.iter().any(|s| s == "identical_skill"));
    fs::write(root.join("skills/tide/asset.txt"), "updated")?;
    assert!(e.apply_confirmed(copy, Destination::Quarantine, p).is_err());
    assert!(copy.target().exists());
    assert!(e.entries()?.is_empty() && v.ledger()?.is_empty());
    Ok(())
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
fn grouped_cleanup_keeps_a_real_copy_and_rechecks_it_before_moving() -> Result<()> {
    let (dir, v) = setup()?;
    let root = dir.path().join("docs");
    fs::create_dir(&root)?;
    let a = root.join("report-v1.md");
    let b = root.join("report-v2.md");
    let c = root.join("reference.md");
    fs::write(&a, "same")?;
    fs::write(&b, "updated")?;
    fs::write(&c, "same")?;
    fs::write(root.join("server.py"), "application code")?;
    fs::write(root.join("20250101.md"), "unrelated")?;
    fs::write(root.join("20250102.md"), "another day")?;
    let all = scan_project(&root, &BTreeSet::from([c.clone()]), &BTreeSet::new())?;
    assert_eq!(all.len(), 3);
    let draft = all.iter().find(|item| item.target() == a).unwrap();
    assert!(!draft.protected());
    assert!(all
        .iter()
        .filter(|i| i.target() != a)
        .all(Candidate::protected));
    assert_eq!(draft.retained().len(), 2);
    let engine = Engine::new(&v)?;
    let plan = engine.plan(draft, "", None)?;
    fs::write(&b, "changed since scan")?;
    assert!(engine
        .apply_confirmed(draft, Destination::Quarantine, &plan)
        .is_err());
    assert!(a.exists() && v.ledger()?.is_empty() && engine.entries()?.is_empty());
    fs::write(&b, "updated")?;
    fs::remove_file(&c)?;
    assert!(engine
        .apply_confirmed(draft, Destination::Quarantine, &plan)
        .is_err());
    assert_eq!(fs::read_to_string(&a)?, "same");
    Ok(())
}

#[test]
fn a_git_tree_is_checked_in_bulk_and_again_on_cleanup() -> Result<()> {
    let (dir, v) = setup()?;
    let repo = dir.path().join("repo");
    let root = repo.join("sub");
    fs::create_dir_all(root.join("target"))?;
    git(&repo, &["init", "-b", "main"])?;
    fs::write(root.join("target/tracked.txt"), "keep")?;
    git(&repo, &["add", "sub/target/tracked.txt"])?;
    let draft = root.join("draft.md");
    fs::write(&draft, "review")?;
    let engine = Engine::new(&v)?;
    let list = engine
        .inspect(candidates(&root)?)?
        .into_iter()
        .collect::<Result<Vec<_>>>()?;
    assert!(list
        .iter()
        .any(|(c, p)| c.target().ends_with("target") && c.protected() && p.git_tracked));
    let (c, p) = list.iter().find(|(c, _)| c.target() == draft).unwrap();
    assert!(!p.protected);
    git(&repo, &["add", "sub/draft.md"])?;
    assert!(engine
        .apply_confirmed(c, Destination::Quarantine, p)
        .is_err());
    assert!(draft.is_file());
    Ok(())
}
#[test]
fn cleanup_references_respect_names_extensions_paths_and_service_context() -> Result<()> {
    let (t, v) = setup()?;
    let root = t.path().join("demo");
    fs::create_dir_all(root.join("docs"))?;
    let file = root.join("docs/draft.md");
    fs::write(&file, "content")?;
    let raw = [
        "redraft.md",
        "draft.md.bak",
        "other/draft.md",
        "old-docs/draft.md",
        "请使用 docs/draft.md。",
        "使用 draft.md.",
        "see ./docs/draft.md",
    ]
    .join("\n");
    v.record(Batch {
        sessions: vec![Session {
            digest: "other/draft.md 和 redraft.md".into(),
            ..session("similar")
        }],
        memories: vec![Memory {
            agent: "codex".into(),
            text: raw,
            path: "guide.md".into(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    let e = Engine::new(&v)?;
    let n = e.apply(
        &candidates(&root)?.remove(0),
        Destination::Quarantine,
        "草稿",
        None,
    )?;
    assert_eq!(n.agents, ["codex"]);
    let lines = n
        .stale_memory_refs
        .iter()
        .map(|r| r["line"].as_u64().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(lines, [5, 6, 7]);
    assert!(refers_to("use MCP a", "a", "mcp"));
    assert!(!refers_to("a normal word", "a", "mcp"));
    assert!(!refers_to("my-calendar", "calendar", "mcp"));
    assert!(refers_to(
        r"查看 C:\Workspace\tools\old\guide.txt",
        r"c:/workspace/tools/old",
        "skill"
    ));
    assert!(!refers_to("old.md.backup", "old.md", "file"));
    Ok(())
}

#[test]
fn mcp_filters_externally_edited_identifiers_and_notices_individually() -> Result<()> {
    let (_t, v) = setup()?;
    v.record(Batch {
        sessions: vec![session("good"), session("replace-this-id")],
        ..Default::default()
    })?;
    let root = v.slot(&v.device)?;
    let sessions = root.join("sessions.jsonl");
    let fake = format!("th_{}", "b2".repeat(32));
    let raw = fs::read_to_string(&sessions)?.replace("replace-this-id", &fake);
    fs::write(sessions, &raw)?;
    let ledger = ["old.md", &fake]
        .into_iter()
        .enumerate()
        .map(|(i, target)| {
            json!({"id":format!("n{i}"),"target":target,"agents":["codex"]}).to_string()
        })
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(root.join("cleanup-ledger.jsonl"), ledger)?;
    fs::write(v.root.join("me.md"), format!("接入配置 {fake}"))?;
    let info = v.tool("codex", "get_briefing", &json!({}))?;
    assert!(!info.to_string().contains(&fake));
    assert_eq!(info["cleanup_notices"].as_array().unwrap().len(), 1);
    let result = v.tool("codex", "search_work_history", &json!({}))?;
    assert_eq!(result["results"].as_array().unwrap().len(), 1);
    assert_eq!(result["results"][0]["session_id"], "good");
    assert!(!result.to_string().contains(&fake));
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
fn rule_consent_stays_local_tracks_only_reviewed_files_and_obeys_restores() -> Result<()> {
    let (t, v) = setup()?;
    let engine = Engine::new(&v)?;
    let project = t.path().join("project");
    fs::create_dir(&project)?;
    let file = project.join("AGENTS.md");
    let second = project.join("CLAUDE.md");
    assert!(engine.preview_rules(&project).is_err() && !file.exists());
    fs::write(&file, "规则\r\n")?;
    fs::write(project.join("draft-v1.md"), "older")?;
    fs::write(project.join("draft-v2.md"), "newer")?;
    let item = candidates(&project)?
        .into_iter()
        .find(|c| !c.protected())
        .unwrap();
    let notice = engine.apply(&item, Destination::Quarantine, "旧稿", None)?;
    engine.maintain_rules()?;
    assert_eq!(fs::read_to_string(&file)?, "规则\r\n");
    let old = engine.preview_rules(&project)?;
    let raw = "\u{feff}新规则\r\n";
    fs::write(&file, raw)?;
    assert!(engine.enable_rules(&old).is_err());
    assert!(engine.rule_scopes()?.is_empty());
    let plan = engine.preview_rules(&project)?;
    assert_eq!(plan.lines.len(), 1);
    assert!(!plan.lines[0].contains(project.to_str().unwrap()));
    assert_eq!(engine.enable_rules(&plan)?, 1);
    let updated = fs::read_to_string(&file)?;
    assert!(updated.starts_with(raw) && updated.contains(&plan.lines[0]));
    fs::write(&second, "后加入的规则")?;
    assert!(engine.maintain_rules()?.is_empty());
    assert_eq!(fs::read_to_string(&second)?, "后加入的规则");
    let other = Vault::configure(&t.path().join("other"), &v.root)?;
    assert!(Engine::new(&other)?.rule_scopes()?.is_empty());
    assert!(v.files()?.iter().all(|s| !s.ends_with("notice-rules.json")));
    engine.restore(&notice.id)?;
    assert!(engine.maintain_rules()?.is_empty());
    assert_eq!(fs::read_to_string(&file)?, raw);
    let edited = updated.replace(
        "<!-- trellis:cleanup:end -->",
        "我的补充\r\n<!-- trellis:cleanup:end -->",
    );
    fs::write(&file, &edited)?;
    assert_eq!(engine.maintain_rules()?.len(), 1);
    assert!(engine.stop_rules(&plan.scope, true).is_err());
    assert!(engine.rule_scopes()?.is_empty());
    assert_eq!(fs::read_to_string(file)?, edited);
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
fn unsafe_manual_edits_stay_out_of_briefings_exports_and_intermediate_commits() -> Result<()> {
    let (t, v) = setup()?;
    let note = v.root.join("me.md");
    let default = v.read_note("me.md")?;
    assert!(v
        .save_note("me.md", &default, "password=hidden-value")
        .is_err());
    fs::write(&note, "password=hidden-value")?;
    assert!(!v
        .tool("codex", "get_briefing", &json!({}))?
        .to_string()
        .contains("hidden-value"));
    assert!(v.export_zip(&t.path().join("private.zip")).is_err());
    assert!(!t.path().join("private.zip").exists());
    v.save_note("me.md", "password=hidden-value", "只记录密码位置")?;
    let mut card = v.propose("经验", "已核对", None, vec![], vec![])?;
    card.status = ExperienceStatus::Verified;
    v.edit_card(card.clone())?;
    let file = fs::read_dir(v.root.join("experiences"))?
        .next()
        .unwrap()?
        .path();
    let raw = fs::read_to_string(&file)?;
    fs::write(&file, format!("{raw}\napi_key=private-value"))?;
    assert!(v
        .tool("codex", "read_experience", &json!({"id":card.id}))
        .is_err());
    assert!(v.export_cards(&[], &t.path().join("AGENTS.md")).is_err());
    fs::write(file, raw)?;
    let sync = Sync::new(&v);
    sync.init()?;
    identity(&v.root)?;
    let bare = t.path().join("origin.git");
    git(
        t.path(),
        &["init", "--bare", "-b", "main", bare.to_str().unwrap()],
    )?;
    sync.connect(bare.to_str().unwrap())?;
    fs::write(v.root.join("reviews/daily.md"), "Bearer do-not-publish")?;
    git(&v.root, &["add", "reviews/daily.md"])?;
    git(&v.root, &["commit", "-m", "intermediate edit"])?;
    fs::write(v.root.join("reviews/daily.md"), "修正后的总结")?;
    let error = sync.sync().unwrap_err().to_string();
    assert!(error.contains("reviews/daily.md") && !error.contains("do-not-publish"));
    assert!(git(&bare, &["branch", "--list"])?.is_empty());
    Ok(())
}

#[test]
fn real_git_rejects_multiple_push_destinations_and_inspects_before_checkout() -> Result<()> {
    let (t, v) = setup()?;
    let sync = Sync::new(&v);
    sync.init()?;
    identity(&v.root)?;
    let remote = t.path().join("remote.git");
    let other = t.path().join("other.git");
    let url = remote.to_str().unwrap();
    for p in [&remote, &other] {
        git(
            t.path(),
            &["init", "--bare", "-b", "main", p.to_str().unwrap()],
        )?;
    }
    sync.connect(url)?;
    git(
        &v.root,
        &["remote", "set-url", "--add", "--push", "origin", url],
    )?;
    git(
        &v.root,
        &[
            "remote",
            "set-url",
            "--add",
            "--push",
            "origin",
            other.to_str().unwrap(),
        ],
    )?;
    assert!(sync.sync().is_err());
    for p in [&remote, &other] {
        assert!(git(p, &["branch", "--list"])?.is_empty());
    }
    git(&v.root, &["config", "--unset-all", "remote.origin.pushurl"])?;
    assert_eq!(sync.sync()?, Outcome::Published);
    git(t.path(), &["clone", url, "second"])?;
    let second = t.path().join("second");
    identity(&second)?;
    fs::write(second.join("me.md"), "password=remote-example")?;
    git(&second, &["commit", "-am", "invalid remote note"])?;
    git(&second, &["push", "origin", "main"])?;
    let before = git(&v.root, &["rev-parse", "HEAD"])?;
    let err = sync.sync().unwrap_err().to_string();
    assert!(err.contains("me.md") && !err.contains("remote-example"));
    assert_eq!(git(&v.root, &["rev-parse", "HEAD"])?, before);
    assert!(!v.read_note("me.md")?.contains("remote-example"));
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
fn confirmed_review_never_overwrites_a_newer_digest_even_on_the_same_day() -> Result<()> {
    let (_dir, v) = setup()?;
    let mut s = session("one");
    s.date = "2026-04-08T11:40:00+08:00".into();
    let record = |s: Session| {
        v.record(Batch {
            sessions: vec![s],
            ..Default::default()
        })
    };
    record(s.clone())?;
    let input = Input::Digest {
        source: SourceRef {
            device: v.device.clone(),
            date: s.date.clone(),
            ..ref1()
        },
        turns: vec![],
    };
    let pending = review::Prepared::new(&v, input.clone())?;
    let later = review::Prepared::new(&v, input.clone())?;
    let reply = r#"{"problem":"握手失败","conclusion":"更新根证书"}"#;
    later.finish(&v, reply)?;
    assert!(pending
        .finish(&v, r#"{"problem":"旧问题","conclusion":"过期回答"}"#)
        .is_err());
    let pending = review::Prepared::new(&v, input.clone())?;
    s.date = "2026-04-08T12:40:00+08:00".into();
    s.digest = "用户已更正".into();
    record(s)?;
    assert!(pending.finish(&v, reply).is_err());
    assert!(review::Prepared::new(&v, input).is_err());
    assert_eq!(v.snapshot(&v.device)?.sessions[0].digest, "用户已更正");
    Ok(())
}

#[test]
fn stale_review_is_bound_to_the_original_memory_line() -> Result<()> {
    let (dir, v) = setup()?;
    let root = dir.path().join("drafts");
    fs::create_dir(&root)?;
    fs::write(root.join("draft.md"), "original")?;
    let record = |body: &str| {
        v.record(Batch {
            memories: vec![
                Memory {
                    agent: "codex".into(),
                    path: "guide.md".into(),
                    session_id: "a".into(),
                    text: body.into(),
                    ..Default::default()
                },
                Memory {
                    agent: "codex".into(),
                    path: "guide.md".into(),
                    session_id: "b".into(),
                    text: "另一个会话的内容".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        })
    };
    record("使用 draft.md")?;
    let engine = Engine::new(&v)?;
    let n = engine.apply(&candidates(&root)?[0], Destination::Quarantine, "", None)?;
    let input = Input::Stale { cleanup_id: n.id };
    let request = review::Prepared::new(&v, input.clone())?;
    let data = request.messages().to_string();
    assert!(data.contains("使用 draft.md"));
    assert!(
        !data.contains("另一个会话") && !data.contains("line_revision") && !data.contains("drafts")
    );
    record("改用 final.md")?;
    assert!(request
        .finish(&v, r#"[{"index":0,"stale":false,"reason":"已更新"}]"#)
        .is_err());
    assert!(v.ledger()?[0].stale_memory_refs[0]
        .get("model_stale")
        .is_none());
    assert!(review::Prepared::new(&v, input).is_err());
    Ok(())
}

#[test]
fn document_advice_is_read_only_bounded_and_limited_to_a_scanned_pair() -> Result<()> {
    let (dir, v) = setup()?;
    let root = dir.path().join("drafts");
    fs::create_dir(&root)?;
    let draft = root.join("draft-v1.md");
    let final_copy = root.join("draft-v2.md");
    fs::write(&draft, "draft\npassword=never-send\nversion 1")?;
    fs::write(&final_copy, "version 2")?;
    let before = fs::read(&draft)?;
    let list = candidates(&root)?;
    let item = list.iter().find(|c| c.target() == draft).unwrap();
    assert!(item.documents(Some(&v.root.join("me.md"))).is_err());
    let input = Input::Documents {
        files: item.documents(Some(&final_copy))?,
    };
    let request = review::Prepared::new(&v, input)?;
    let data = request.messages().to_string();
    assert!(data.contains("version 2") && !data.contains("never-send") && !data.contains("drafts"));
    let v1 = request.finish(&v, r#"[{"index":0,"kind":"draft","replacement":1}]"#)?;
    assert_eq!(v1["suggestions"][0]["replacement"], "draft-v2.md");
    assert_eq!(fs::read(&draft)?, before);
    assert!(v.ledger()?.is_empty());
    fs::write(&draft, "version 3")?;
    assert!(item.documents(None).is_err());
    Ok(())
}

#[test]
fn copying_is_not_a_receipt_and_changed_backups_cannot_be_acknowledged() -> Result<()> {
    let (dir, v) = setup()?;
    let root = dir.path().join("demo");
    fs::create_dir(&root)?;
    let file = root.join("draft.md");
    fs::write(&file, "version")?;
    v.record(Batch {
        artifacts: vec![Artifact {
            agent: "doubao".into(),
            session_id: "a".into(),
            path: file.to_string_lossy().into(),
            ..Default::default()
        }],
        ..Default::default()
    })?;
    let engine = Engine::new(&v)?;
    let c = candidates(&root)?.remove(0);
    let pending = engine.send_back(&c, "", None)?;
    let id = pending["id"].as_str().unwrap();
    engine.copy_and_jump(id)?;
    assert_eq!(engine.assigned()?.len(), 1);
    assert!(!engine.verify_manual("doubao", id)?);
    assert!(engine.verify_manual("codex", id).is_err());
    let backup = pending["quarantine"].as_str().unwrap();
    fs::rename(&file, backup)?;
    fs::write(backup, "not the original")?;
    assert!(engine.verify_manual("doubao", id).is_err());
    assert!(v.ledger()?.is_empty());
    fs::write(backup, "version")?;
    assert!(engine.verify_manual("doubao", id)?);
    assert_eq!(v.ledger()?[0].acknowledgements["doubao"]["manual"], true);
    assert!(engine.assigned()?.is_empty());
    engine.restore(id)?;
    let notice =
        engine.apply_confirmed(&c, Destination::Quarantine, &engine.plan(&c, "", None)?)?;
    assert!(v.mark_informed("codex", &notice.id).is_err());
    v.mark_informed("doubao", &notice.id)?;
    let ack = v
        .ledger()?
        .pop()
        .unwrap()
        .acknowledgements
        .remove("doubao")
        .unwrap();
    assert_eq!(ack["manual"], true);
    assert!(ack["locally_verified"].is_null());
    assert_eq!(ack["memory_updated"], false);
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
    let (kept, old) = items.iter().find(|(_, p)| p.name == "keep").unwrap();
    e.pin(kept)?;
    assert!(selection
        .apply(&e, kept, Destination::Quarantine, old)
        .is_err());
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

#[test]
fn same_device_cli_aliases_merge_without_crossing_projects_or_devices() -> Result<()> {
    use std::hash::{Hash, Hasher};
    let (tmp, v) = setup()?;
    let other = Vault::configure(&tmp.path().join("second"), &v.root)?;
    let path = r"E:\Codex\AGENTS.md";
    let mut h = siphasher::sip::SipHasher13::new();
    path.hash(&mut h);
    let file = Memory {
        path: path.into(),
        agent: "codex".into(),
        text: "same".into(),
        ..Default::default()
    };
    let alias = Memory {
        path: format!("cli:codex:{:016x}/AGENTS.md", h.finish()),
        project: "全局指令".into(),
        ..file.clone()
    };
    v.record(Batch {
        memories: vec![alias],
        ..Default::default()
    })?;
    v.record(Batch {
        memories: vec![
            file.clone(),
            Memory {
                path: "e:/codex/AGENTS.md".into(),
                ..file.clone()
            },
            Memory {
                project: "另一项目".into(),
                ..file.clone()
            },
        ],
        ..Default::default()
    })?;
    other.record(Batch {
        memories: vec![file],
        ..Default::default()
    })?;
    let b = v.snapshot(&v.device)?;
    assert_eq!(b.memories.len(), 2);
    assert!(b.memories.iter().any(|m| m.sources == ["CLI", "文件"]));
    assert_eq!(
        v.browse()?
            .devices
            .iter()
            .map(|(_, b)| b.memories.len())
            .sum::<usize>(),
        3
    );
    Ok(())
}

#[test]
fn summaries_ignore_derived_threads_and_refuse_empty_ranges() -> Result<()> {
    let (_tmp, v) = setup()?;
    let p = Period::for_date("2026-04-08".parse()?, "month", false)?;
    let sub = Session {
        agent: "codex".into(),
        title: "子 Agent · Guardian review".into(),
        ..session("legacy")
    };
    let child = Session {
        session_id: "new".into(),
        child: Some(true),
        ..sub.clone()
    };
    v.record(Batch {
        sessions: vec![sub, child],
        ..Default::default()
    })?;
    for _ in 0..2 {
        assert!(review::basic(&v, &p).is_err());
        assert!(review::preview(&v, &Input::Annual { period: p.clone() }).is_err());
    }
    assert!(v.browse()?.notes.keys().all(|s| !s.starts_with("reviews/")));
    v.record(Batch {
        sessions: vec![session("main")],
        ..Default::default()
    })?;
    let stats = review::stats(&v, &p)?;
    assert_eq!(stats.sessions, 1);
    assert!(!stats.themes.contains_key("Guardian"));
    assert!(!stats.markdown(&p).contains("review"));
    Ok(())
}

#[test]
fn old_files_and_loaded_skills_are_not_idle_without_invocation_evidence() -> Result<()> {
    let (tmp, _v) = setup()?;
    let dir = tmp.path().join(".agents/skills/writer");
    fs::create_dir_all(&dir)?;
    let file = dir.join("SKILL.md");
    fs::write(&file, "---\nname: writer\ndescription: ok\n---")?;
    fs::File::options()
        .write(true)
        .open(&file)?
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(100 * 86400))?;
    let rule = Rule {
        id: "shared".into(),
        data_roots: vec![tmp.path().join(".agents").display().to_string()],
        skills_dirs: vec!["skills".into()],
        ..Default::default()
    };
    let events = [
        json!({"agent":"shared","kind":"skill","name":"writer","action":"load","at":"2020-01-01T00:00:00Z"}),
    ];
    let report = radar(tmp.path()).scan(&[rule], &events);
    let cap = &report.batch.capabilities[0];
    assert!(cap.shared_skill() && cap.last_used.is_empty());
    assert_eq!(cap.issues, ["old_file"]);
    assert!(scan_tools(&report)?.is_empty());
    Ok(())
}
#[test]
fn group_parents_are_not_broken_and_myagents_arrays_stay_read_only() -> Result<()> {
    let (tmp, _v) = setup()?;
    let root = tmp.path().join("myagents");
    for sub in [".system", "category/nested", "broken"] {
        fs::create_dir_all(root.join("skills").join(sub))?;
    }
    fs::write(root.join("skills/.system/.codex-system-skills.marker"), "1")?;
    fs::write(
        root.join("skills/category/nested/SKILL.md"),
        "---\nname: nested\ndescription: ok\n---",
    )?;
    let body =
        r#"{"mcpServers":[{"name":"one","command":"absent"},{"id":"two","enabled":false},{}]}"#;
    fs::write(root.join("config.json"), body)?;
    let rule = Rule {
        id: "myagents".into(),
        data_roots: vec![root.display().to_string()],
        skills_dirs: vec!["skills".into()],
        mcp_configs: vec![Config {
            path: "config.json".into(),
            format: "json".into(),
            key: "mcpServers".into(),
        }],
        ..Default::default()
    };
    let report = radar(tmp.path()).scan(&[rule], &[]);
    assert!(report.warnings.is_empty() && report.configs.is_empty());
    let tools = &report.batch.capabilities;
    assert_eq!(
        tools
            .iter()
            .filter(|t| t.issues == ["array_readonly"])
            .count(),
        3
    );
    assert_eq!(
        tools
            .iter()
            .filter(|t| t.issues == ["broken"])
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>(),
        ["broken"]
    );
    assert_eq!(fs::read_to_string(root.join("config.json"))?, body);
    Ok(())
}

#[test]
fn missing_git_identity_reports_only_missing_keys_before_snapshot() -> Result<()> {
    let (_tmp, v) = setup()?;
    let sync = Sync::new(&v);
    sync.init()?;
    for key in ["user.name", "user.email"] {
        git(&v.root, &["config", "--local", key, " "])?;
    }
    let message = sync.sync().unwrap_err().to_string();
    assert!(
        message.contains("user.name")
            && message.contains("user.email")
            && !message.contains("凭据"),
        "{message}"
    );
    git(&v.root, &["config", "--local", "user.name", "Tester"])?;
    let message = sync.sync().unwrap_err().to_string();
    assert!(!message.contains("user.name") && message.contains("user.email"));
    identity(&v.root)?;
    assert!(matches!(sync.sync()?, Outcome::Local));
    Ok(())
}

#[test]
fn event_history_is_idempotent_project_specific_and_uses_native_days() -> Result<()> {
    let (_tmp, v) = setup()?;
    let first = TimelineEvent {
        agent: "dsh".into(),
        session_id: "long".into(),
        date: "2026-04-06T12:00:00Z".into(),
        project: "atlas".into(),
        line: 12,
        role: "assistant".into(),
        kind: "发布回报".into(),
        body: String::new(),
        source: "transcript.jsonl".into(),
        digest: format!("{} 已发布 v1.3.0 abc1234", "说明".repeat(250)),
    };
    let other = TimelineEvent {
        line: 22,
        project: "beta".into(),
        digest: "不同项目".into(),
        ..first.clone()
    };
    let batch = Batch {
        sessions: vec![session("long")],
        events: vec![first, other],
        ..Default::default()
    };
    v.record(batch.clone())?;
    v.record(batch)?;
    let loaded = v.browse()?;
    assert_eq!(loaded.devices[0].1.events.len(), 2);
    let hits = v.search_history(
        &json!({"project":"atlas","query":"v1.3.0 abc1234","until":"2026-04-07"}),
    )?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["line"], 12);
    let p = Period::for_date("2026-04-06".parse()?, "month", true)?;
    let key = review::project_review(&v, &p, "atlas")?;
    let body = v.read_note(&format!("reviews/{key}"))?;
    assert!(body.contains("abc1234") && !body.contains("不同项目"));
    Ok(())
}

fn legacy_events(v: &Vault, n: u64) -> Result<(std::path::PathBuf, Vec<TimelineEvent>)> {
    use std::io::Write;
    let dir = v.slot(&v.device)?;
    fs::create_dir_all(&dir)?;
    let path = dir.join("events.jsonl");
    let mut file = std::io::BufWriter::new(fs::File::create(&path)?);
    let mut expected = vec![];
    for line in 1..=n {
        let row = TimelineEvent {
            agent: "codex".into(),
            session_id: "sample".into(),
            date: "2026-12-31T18:00:00Z".into(),
            project: "test".into(),
            kind: "核查".into(),
            role: "assistant".into(),
            source: "conversation.jsonl".into(),
            line,
            digest: format!("v2.0.2 abc1234 node-{line}-end {}", "核对结果 ".repeat(172)),
            ..Default::default()
        };
        serde_json::to_writer(&mut file, &row)?;
        writeln!(file)?;
        expected.push(row);
    }
    file.flush()?;
    Ok((path, expected))
}

#[test]
fn event_shards_first_push_and_second_device_preflight() -> Result<()> {
    let (t, a) = setup()?;
    let remote = t.path().join("bare.git");
    let url = remote.to_str().unwrap();
    git(t.path(), &["init", "--bare", "-b", "main", url])?;
    let sender = Sync::new(&a);
    sender.init()?;
    identity(&a.root)?;
    sender.connect(url)?;
    // Same logical Vault, independent device, before A's very first commit.
    let seed = t.path().join("seed.zip");
    a.export_zip(&seed)?;
    let dest = t.path().join("second");
    Vault::import_zip(&seed, &dest)?;
    let b = Vault::at(&t.path().join("peer"), &dest)?;
    assert_ne!(a.device, b.device);
    let receiver = Sync::new(&b);
    receiver.init()?;
    identity(&b.root)?;
    receiver.connect(url)?;

    let (old, expected) = legacy_events(&a, 4600)?;
    let before = old.metadata()?.len();
    assert!(before > 10 * 1024 * 1024);
    assert_eq!(a.activity(&a.device)?.events, expected);
    git(&a.root, &["add", "devices"])?;
    let query = json!({"query":"node-4245-end abc1234"});
    let hits = a.search_history(&query)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["line"], 4245);
    assert_eq!(sender.sync()?, Outcome::Published);
    assert!(!old.exists());
    assert!(!git(&a.root, &["ls-files"])?.contains("/events.jsonl"));
    let shards: Vec<_> = a
        .files()?
        .into_iter()
        .filter(|f| f.contains("/events/"))
        .collect();
    assert!(shards.len() > 10);
    let max = shards
        .iter()
        .map(|f| a.root.join(f).metadata().unwrap().len())
        .max()
        .unwrap();
    assert!(max <= 1024 * 1024);
    println!(
        "{} events, {before} bytes, {} shards, max {max}",
        expected.len(),
        shards.len()
    );
    assert_eq!(a.snapshot(&a.device)?.events, expected);
    assert_eq!(receiver.sync()?, Outcome::Published);
    assert_eq!(b.activity(&a.device)?.events, expected);
    assert_eq!(b.search_history(&query)?, hits);
    Ok(())
}

#[test]
fn event_shards_month_unknown_mixed_zip_and_stable_replacement() -> Result<()> {
    use std::io::Write;
    let (t, a) = setup()?;
    let (old, expected) = legacy_events(&a, 500)?;
    let legacy_zip = t.path().join("legacy.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&legacy_zip)?);
    for rel in a.files()? {
        zip.start_file(&rel, zip::write::SimpleFileOptions::default())?;
        zip.write_all(&fs::read(a.root.join(rel))?)?;
    }
    zip.finish()?;
    let new_zip = t.path().join("new.zip");
    a.export_zip(&new_zip)?;
    assert!(old.exists());
    let mut zip = zip::ZipArchive::new(fs::File::open(&new_zip)?)?;
    assert!(zip
        .by_name(&format!("devices/{}/events.jsonl", a.device))
        .is_err());
    zip.by_name(&format!("devices/{}/events/2026-12-02.jsonl", a.device))?;
    for (i, file) in [legacy_zip, new_zip].iter().enumerate() {
        let root = t.path().join(format!("target{i}"));
        Vault::import_zip(file, &root)?;
        let other = Vault::at(&t.path().join(format!("data{i}")), &root)?;
        assert!(!other.slot(&a.device)?.join("events.jsonl").exists());
        assert_eq!(other.activity(&a.device)?.events, expected);
    }
    let old_bytes = fs::read(&old)?;
    a.record(Batch::default())?;
    assert!(!old.exists());
    fs::write(&old, &old_bytes)?;
    assert_eq!(a.browse()?.devices[0].1.events, expected);
    let folder = old.parent().unwrap().join("events");
    let first = folder.join("2026-12.jsonl");
    let before = fs::read(&first)?;
    let mut batch = Batch {
        events: expected.clone(),
        ..Default::default()
    };
    batch.events.reverse();
    batch.events.push(TimelineEvent {
        line: 501,
        date: "invalid".into(),
        ..expected[0].clone()
    });
    batch.events.push(TimelineEvent {
        line: 502,
        date: "2027-01-01T00:00:00+08:00".into(),
        ..expected[0].clone()
    });
    a.record(batch)?;
    assert!(!old.exists());
    assert_eq!(fs::read(&first)?, before);
    assert!(folder.join("unknown.jsonl").is_file() && folder.join("2027-01.jsonl").is_file());
    Sync::new(&a).prepare_snapshot()?;
    a.record(Batch {
        events: vec![expected[0].clone()],
        ..Default::default()
    })?;
    assert_eq!(fs::read_dir(&folder)?.count(), 1);
    assert_eq!(a.activity(&a.device)?.events, expected[..1]);
    fs::write(&old, b"{bad data}")?;
    assert!(Sync::new(&a).prepare_snapshot().is_err());
    assert_eq!(fs::read(&old)?, b"{bad data}");
    assert!(first.exists());
    Ok(())
}

#[test]
fn event_shards_reject_unsafe_names_credentials_and_oversize_history() -> Result<()> {
    for bad in [
        "../x.jsonl",
        "2026-00.jsonl",
        "2026-13.jsonl",
        "2026-01-01.jsonl",
        "unknown-2.jsonl",
        "unknown-002.jsonl",
        "unknown.jsonl.tmp",
        "2026-01\\x.jsonl",
        "💬中-03.jsonl",
    ] {
        assert!(!portable(&format!("devices/home/events/{bad}")));
    }
    for good in ["2026-01.jsonl", "unknown-02.jsonl", "2026-11-100.jsonl"] {
        assert!(portable(&format!("devices/home/events/{good}")));
    }
    let (t, a) = setup()?;
    let (old, _) = legacy_events(&a, 900)?;
    let sync = Sync::new(&a);
    sync.init()?;
    identity(&a.root)?;
    git(&a.root, &["add", "devices"])?;
    git(&a.root, &["commit", "-m", "legacy"])?;
    let head = git(&a.root, &["rev-parse", "HEAD"])?;
    assert!(sync
        .prepare_snapshot()
        .unwrap_err()
        .to_string()
        .contains(&head));
    assert!(!old.exists());
    let remote = t.path().join("empty.git");
    let url = remote.to_str().unwrap();
    git(t.path(), &["init", "--bare", "-b", "main", url])?;
    sync.connect(url)?;
    assert!(sync.sync().unwrap_err().to_string().contains("超限旧事件"));
    git(&a.root, &["merge-base", "--is-ancestor", &head, "HEAD"])?;
    assert!(git(&remote, &["branch"])?.is_empty());
    let file = old.parent().unwrap().join("events/2026-12.jsonl");
    fs::write(
        &file,
        fs::read_to_string(&file)?.replacen("abc1234", "password=forbidden", 1),
    )?;
    assert!(sync.sync().unwrap_err().to_string().contains("凭据"));
    Ok(())
}
