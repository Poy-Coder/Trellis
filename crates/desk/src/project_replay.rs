//! Opt-in project quality checks. Never print raw paths, titles or object keys.
use super::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

fn source(s: &str) -> &str {
    if trellis_local::clients::builtin(s).is_some() {
        s
    } else {
        "other"
    }
}

fn location(raw: &str) -> &'static str {
    let path = raw.to_lowercase().replace('\\', "/");
    let path = path.trim_end_matches('/');
    let name = path.rsplit('/').next().unwrap_or_default();
    if path.is_empty() {
        "empty"
    } else if path.contains("/.sessions/") {
        "store"
    } else if path.contains("/.codex/worktrees/") {
        "worktree"
    } else if path.contains("/.codex/") || path.contains("/.claude/") {
        "agent_data"
    } else if path.contains("/appdata/") || path.contains("/temp/") || path.contains("/tmp/") {
        "appdata"
    } else if path.starts_with("//?/") {
        "extended"
    } else if path.starts_with("//") {
        "share"
    } else if path.len() == 2 && path.ends_with(':') {
        "drive"
    } else if path.contains("/users/") && path.split('/').count() == 3 {
        "home"
    } else if matches!(
        name,
        "desktop" | "documents" | "downloads" | "桌面" | "下载" | "文档"
    ) {
        "generic"
    } else if name.starts_with('.') {
        "dot"
    } else if !path.contains('/') {
        "label"
    } else if name.chars().count() == 1 {
        "single"
    } else if name.chars().all(|c| c.is_ascii_digit()) {
        "numeric"
    } else if follow::folder(raw).is_none() {
        "other_rejected"
    } else {
        "dedicated"
    }
}
fn pending_fingerprint(d: &Value, insufficient_only: bool) -> (usize, String) {
    use sha2::{Digest, Sha256};
    let pending = crate::identity::hint(&["unassigned"]);
    let mut members: Vec<_> = items(&d["sessions"])
        .iter()
        .filter(|s| s["view_project"] == pending)
        .filter(|s| !insufficient_only || s["view_issue"] == "insufficient")
        .map(|s| (text(&s["agent"]), text(&s["id"])))
        .collect();
    members.sort_unstable();
    (
        members.len(),
        format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&members).unwrap())
        ),
    )
}

fn count(map: &mut BTreeMap<String, usize>, key: String) {
    *map.entry(key).or_default() += 1;
}

#[test]
#[ignore = "reads only on local request and prints aggregate counts"]
fn replay_open_project() -> Result<()> {
    let (_, data) = replay_input(false)?;
    let mut snapshot = Snapshot::from_state(data, chrono::Utc::now().timestamp_millis());
    let d = &mut snapshot.data;
    let suffix = std::env::var("TRELLIS_REVIEW_SESSION")?;
    anyhow::ensure!(suffix.len() >= 8);
    let candidates: Vec<_> = items(&d["sessions"])
        .iter()
        .filter(|s| text(&s["id"]).ends_with(&suffix))
        .collect();
    anyhow::ensure!(candidates.len() == 1);
    let key = text(&candidates[0]["view_project"]).to_string();
    let now = std::time::Instant::now();
    let mut cache = crate::project_history::Cache::default();
    cache.project(d, &key, true);
    let sessions: Vec<_> = items(&d["sessions"])
        .iter()
        .filter(|s| s["view_project"] == key)
        .collect();
    let work: Vec<_> = sessions
        .iter()
        .flat_map(|s| items(&s["view_work"]))
        .collect();
    let p = items(&d["project_views"])
        .iter()
        .find(|p| p["id"] == key)
        .context("project missing")?;
    let answer = Screen::project_answer(d, p).context("no answer")?;
    if let Ok(ending) = std::env::var("TRELLIS_REVIEW_ACTIVE") {
        anyhow::ensure!(ending.len() >= 8);
        let active = sessions
            .iter()
            .find(|s| text(&s["id"]).ends_with(&ending))
            .context("active absent")?;
        println!("active_read={}", active["view_work"].is_array());
    }
    if let Ok(terms) = std::env::var("TRELLIS_REVIEW_EXPECT") {
        let matched: Vec<_> = terms.split('|').map(|t| answer.contains(t)).collect();
        println!("visible={matched:?}");
        anyhow::ensure!(matched.iter().all(|v| *v));
    }
    println!(
        "opened={}ms sources={} readings={} missing={} units={} reports={} pending={} checked={}",
        now.elapsed().as_millis(),
        sessions.len(),
        sessions
            .iter()
            .filter(|s| s["view_reading"].is_object())
            .count(),
        d["view_opened"]["missing"],
        work.len(),
        work.iter()
            .filter(|w| !text(&w["answer"]).is_empty())
            .count(),
        work.iter()
            .filter(|w| !text(&w["pending"]).is_empty())
            .count(),
        work.iter()
            .filter(|w| w["later"]["checked"] == true)
            .count()
    );
    if let Ok(needle) = std::env::var("TRELLIS_REVIEW_BUILD") {
        let specific: Vec<_> = work.iter().filter(|w| w["artifact"] == needle).collect();
        println!(
            "matching={} with_handoff={} verified={}",
            specific.len(),
            specific
                .iter()
                .filter(|w| !text(&w["pending"]).is_empty())
                .count(),
            specific
                .iter()
                .filter(|w| w["later"]["checked"] == true)
                .count()
        );
        anyhow::ensure!(specific.iter().any(|w| w["later"]["checked"] == true));
        if let Ok(terms) = std::env::var("TRELLIS_REVIEW_SCOPE") {
            anyhow::ensure!(specific.iter().any(|w| w["later"]["checked"] == true
                && terms.split('|').all(|term| items(&w["context"])
                    .iter()
                    .any(|line| text(line).contains(term)))));
        }
    }
    if let Ok(phrase) = std::env::var("TRELLIS_REVIEW_PHRASE") {
        anyhow::ensure!(sessions.iter().any(|s| items(&s["view_reading"]["story"])
            .iter()
            .any(|p| text(&p["line"]).contains(&phrase))));
    }
    let mut screen = Screen::default();
    screen.snapshot = Arc::new(snapshot);
    screen.route.page = 6;
    screen.route.project_focus = key.clone();
    for question in ["上次做到哪了", "下一步", "查看进度"] {
        screen.ask_local(question, &mut None);
        anyhow::ensure!(screen.assistant.history[0].answer == answer);
    }
    let d = &mut Arc::get_mut(&mut screen.snapshot).unwrap().data;
    for s in d["sessions"].as_array_mut().unwrap() {
        let fields = s.as_object_mut().unwrap();
        fields.remove("view_reading");
        fields.remove("view_work");
    }
    let then = std::time::Instant::now();
    cache.project(d, &key, false);
    println!("refresh={}ms", then.elapsed().as_millis());
    let p = items(&d["project_views"])
        .iter()
        .find(|p| p["id"] == key)
        .context("project missing")?;
    anyhow::ensure!(Screen::project_answer(d, p).as_deref() == Some(answer.as_str()));
    Ok(())
}

#[test]
#[ignore = "opens up to eight recent local projects; aggregate output only"]
fn replay_recent_project_switches() -> Result<()> {
    let (_, data) = replay_input(false)?;
    let snapshot = Snapshot::from_state(data, chrono::Utc::now().timestamp_millis());
    let initial = &snapshot.data;
    let mut cache = crate::project_history::Cache::default();
    let mut projects = items(&initial["project_views"])
        .iter()
        .filter(|p| crate::project_history::available(initial, text(&p["id"])))
        .collect::<Vec<_>>();
    projects.sort_by_key(|p| std::cmp::Reverse(p["updated"].as_i64()));
    anyhow::ensure!(!projects.is_empty(), "no supported projects");
    let mut clients = BTreeMap::<String, usize>::new();
    let mut without_turns = BTreeMap::new();
    let (mut mixed, mut summarized, mut work, mut missing) = (0, 0, 0, 0);
    for p in projects.iter().take(8) {
        let id = text(&p["id"]);
        let mut data = initial.clone();
        cache.project(&mut data, id, true);
        anyhow::ensure!(data["view_opened"]["id"] == id);
        missing += data["view_opened"]["missing"].as_u64().unwrap_or(0);
        let mut origins = BTreeSet::new();
        for s in items(&data["sessions"]) {
            if s["view_project"] == id {
                origins.insert(source(text(&s["agent"])));
                if crate::project_history::eligible(s)
                    && s["view_issue"].is_null()
                    && !s["view_work"].is_array()
                {
                    count(&mut without_turns, source(text(&s["agent"])).into());
                }
            }
            if s["view_work"].is_array() || s["view_reading"].is_object() {
                anyhow::ensure!(s["view_project"] == id && s["view_issue"].is_null());
                anyhow::ensure!(crate::project_history::eligible(s));
                let agent = source(text(&s["agent"]));
                count(&mut clients, agent.into());
                work += items(&s["view_work"]).len();
                for w in items(&s["view_work"]) {
                    if w["later"].is_object() {
                        anyhow::ensure!(w["later"]["at"].as_i64() > w["reported"].as_i64());
                        anyhow::ensure!(!text(&w["artifact"]).is_empty());
                    }
                }
            }
        }
        let answer = Screen::project_answer(&data, p);
        mixed += usize::from(origins.len() > 1);
        summarized += usize::from(answer.is_some());
        let mut refreshed = initial.clone();
        cache.project(&mut refreshed, id, false);
        anyhow::ensure!(Screen::project_answer(&refreshed, p) == answer);
        for field in ["hub", "local", "project_views", "extracted"] {
            anyhow::ensure!(data[field] == initial[field]);
        }
        for (a, b) in items(&data["sessions"])
            .iter()
            .zip(items(&initial["sessions"]))
        {
            anyhow::ensure!(a["view_outline"] == b["view_outline"]);
            anyhow::ensure!(a["view_project"] == b["view_project"]);
        }
    }
    println!("projects={} mixed={mixed} summaries={summarized} units={work} missing={missing} readings={clients:?}", projects.len().min(8));
    println!("ordinary_sources_only={without_turns:?}");
    Ok(())
}

#[test]
#[ignore = "reads installed clients and the specified local workspace; counts only"]
fn replay_project_quality() -> Result<()> {
    let (_, data) = replay_input(false)?;
    let now = chrono::Utc::now().timestamp_millis();
    let mut snapshots = Snapshot::from_state(data, now);
    if std::env::var("TRELLIS_REVIEW_DSH").as_deref() == Ok("1") {
        let batch = crate::project_scope::Audit::batch(&snapshots.data);
        let mut audit = crate::project_scope::Audit::default();
        audit.apply(&mut snapshots.data, &json!(batch));
        println!("dsh_audit={}", snapshots.data["dsh_audit"]);
        snapshots = Snapshot::assemble(snapshots.data, snapshots.report);
    }
    let d = &snapshots.data;
    crate::project_review::audit(d)?;
    let (remaining, remaining_digest) = pending_fingerprint(d, true);
    println!("remaining={remaining} digest={remaining_digest}");
    // Recompute both versions on the same frozen snapshot. No identities or
    // text leave the process; the aggregate digest verifies cohort stability.
    let mut prior = d.clone();
    crate::project_index::directory_baseline(&mut prior, &snapshots.report);
    let (cohort_size, fingerprint) = pending_fingerprint(&prior, false);
    let unassigned = crate::identity::hint(&["unassigned"]);
    let mut before = d.clone();
    crate::project_index::continuity_baseline(&mut before, &snapshots.report);
    let (original, digest) = pending_fingerprint(&before, true);
    let mut changes = BTreeMap::new();
    for (i, (old, s)) in items(&before["sessions"])
        .iter()
        .zip(items(&d["sessions"]))
        .enumerate()
    {
        let previous = items(&s["view_previous"]);
        let member = old["view_project"] == unassigned && old["view_issue"] == "insufficient";
        if old["view_project"] != s["view_project"] {
            anyhow::ensure!(
                member && previous.len() == 1,
                "unexpected continuity assignment"
            );
            let j = previous[0].as_u64().unwrap() as usize;
            anyhow::ensure!(
                before["sessions"][j]["view_project"] == s["view_project"]
                    && items(&d["sessions"][j]["view_next"]).contains(&json!(i)),
                "invalid or transitive predecessor"
            );
        }
        if member {
            let kind = if !previous.is_empty() {
                text(&s["view_basis_kind"])
            } else if !items(&s["view_references"]).is_empty() {
                "reference_only"
            } else if s["project_evidence"]["trace"]["resume"]
                .as_i64()
                .unwrap_or(0)
                > 0
            {
                "resume_without_link"
            } else {
                "unresolved"
            };
            count(
                &mut changes,
                format!("{} {kind}", source(text(&s["agent"]))),
            );
        }
    }
    println!("continuity_cohort={original} digest={digest} changes={changes:?}");
    let mut previous = d.clone();
    for s in previous["sessions"].as_array_mut().unwrap() {
        s.as_object_mut().unwrap().remove("project_evidence");
        s.as_object_mut().unwrap().remove("audit_unavailable");
    }
    crate::project_index::project(&mut previous, &snapshots.report);
    let (size, digest) = pending_fingerprint(&previous, true);
    let mut evidence = BTreeMap::new();
    let mut coverage: BTreeMap<&str, [u64; 6]> = BTreeMap::new();
    for (old, new) in items(&previous["sessions"])
        .iter()
        .zip(items(&d["sessions"]))
    {
        if old["view_project"] == unassigned && old["view_issue"] == "insufficient" {
            count(
                &mut evidence,
                format!(
                    "{} {}",
                    source(text(&new["agent"])),
                    text(&new["view_basis_kind"])
                ),
            );
            let e = &new["project_evidence"];
            let v = coverage.entry(source(text(&new["agent"]))).or_default();
            v[0] += u64::from(e["users"].as_u64().unwrap_or(0) > 0);
            let r = e["reads"].as_u64().unwrap_or(0);
            let w = e["writes"].as_u64().unwrap_or(0);
            v[1] += u64::from(w == 0 && r == 0);
            v[2] += u64::from(w == 0 && r > 0);
            v[3] += u64::from(w > 0);
            v[4] += r;
            v[5] += w;
            if new["view_project"] != unassigned {
                println!(
                    "resolved {} files={} turns={}",
                    text(&new["view_basis_kind"]),
                    e["package"]["files"].as_u64().unwrap_or(0),
                    e["package"]["turns"].as_u64().unwrap_or(0)
                );
            }
        } else {
            anyhow::ensure!(
                old["view_project"] == new["view_project"],
                "a session outside the cohort moved"
            );
        }
    }
    println!("insufficient_cohort={size} digest={digest} results={evidence:?}");
    println!("coverage[text,neither,read_only,changed,reads,writes]={coverage:?}");
    let prior_keys = items(&prior["project_views"])
        .iter()
        .map(|p| text(&p["id"]))
        .collect::<HashSet<_>>();
    let mut moves = BTreeMap::new();
    for key in ["sessions", "extracted"] {
        for (old, new) in items(&prior[key]).iter().zip(items(&d[key])) {
            if old["view_project"] == new["view_project"] {
                continue;
            }
            anyhow::ensure!(
                old["view_project"] == unassigned && !text(&new["view_project"]).is_empty(),
                "a previously assigned record moved"
            );
            let kind = if prior_keys.contains(text(&new["view_project"])) {
                "existing"
            } else {
                "new"
            };
            count(
                &mut moves,
                format!(
                    "{key} {} {kind} {}",
                    source(text(&new["agent"])),
                    text(&new["view_basis_kind"])
                ),
            );
        }
    }
    println!("prior_cohort={cohort_size} digest={fingerprint} moves={moves:?}");
    let ss = items(&d["sessions"]);
    let projects = items(&d["project_views"]);
    let mut counts = BTreeMap::new();
    let mut kinds = BTreeMap::new();
    let mut names = HashSet::new();
    let mut keys = HashSet::new();
    let mut seen = HashSet::new();
    let mut membership = vec![0usize; ss.len()];
    let mut primary = vec![false; ss.len()];
    let mut pending = 0;
    let mut issues = BTreeMap::new();
    let mut inherited = 0;
    let mut ids = HashSet::new();
    let mut task_ids = HashSet::new();
    let mut peers = HashMap::<String, HashSet<&str>>::new();
    let mut source_ids = HashMap::<&str, BTreeSet<&str>>::new();
    let mut groups = vec![];
    let mut dup_members = 0;
    for p in projects {
        let mut members = HashSet::new();
        let mut sources = BTreeSet::new();
        let mut roots = HashSet::new();
        for j in items(&p["sessions"]) {
            let i = j.as_u64().unwrap() as usize;
            membership[i] += 1;
            let s = &ss[i];
            primary[i] |= s["view_project"] == p["id"];
            pending += usize::from(p["kind"] == "unassigned");
            dup_members += usize::from(!members.insert((text(&s["agent"]), text(&s["id"]))));
            sources.insert(source(text(&s["agent"])));
            roots.insert(text(&s["workspace"]).replace('\\', "/").to_lowercase());
        }
        keys.insert(text(&p["id"]));
        names.insert(text(&p["name"]).to_lowercase());
        count(&mut kinds, text(&p["kind"]).into());
        groups.push((members.len(), roots.len(), sources.len(), text(&p["kind"])));
    }
    groups.sort_unstable_by(|a, b| b.cmp(a));
    println!(
        "projects={kinds:?} same_name_extra={} largest(session,roots,sources,kind)={:?}",
        projects.len() - names.len(),
        &groups[..groups.len().min(15)]
    );
    for (i, s) in ss.iter().enumerate() {
        let (agent, id, raw) = (text(&s["agent"]), text(&s["id"]), text(&s["workspace"]));
        ids.insert((agent, id));
        source_ids.entry(id).or_default().insert(agent);
        let key = text(&s["view_project"]);
        let basis = text(&s["view_basis_kind"]);
        if s["view_project"] == unassigned {
            count(&mut issues, format!("session {}", text(&s["view_issue"])));
        }
        if !key.is_empty() && !primary[i] {
            count(&mut kinds, "missing_primary".into());
        }
        let cat = location(raw);
        count(&mut counts, format!("{} {basis} {cat}", source(agent)));
        if !raw.is_empty() && !key.is_empty() {
            let path = raw.replace('\\', "/").trim_end_matches('/').to_lowercase();
            peers
                .entry(path.trim_start_matches("//?/").to_string())
                .or_default()
                .insert(key);
        }
        if let Some(path) = follow::folder(raw) {
            seen.insert(path);
        }
    }
    for (k, v) in counts {
        println!("sessions {k} {v}");
    }
    let mut tasks = BTreeMap::new();
    let mut unknown = 0;
    let mut missing = 0;
    let mut task_dup = 0;
    let mut repeated = HashSet::new();
    let mut similar = 0;
    let mut seen_visible = 0;
    let mut pending_tasks = 0;
    let mut pending_reviews = 0;
    let mut bases = BTreeMap::new();
    for t in work::tasks::task_rows(d) {
        if t.state() == "hidden" {
            continue;
        }
        seen_visible += 1;
        let basis = text(&t.raw["view_basis_kind"]);
        count(&mut tasks, format!("{} {basis}", source(t.agent)));
        task_dup += usize::from(!task_ids.insert(t.id.into_owned()));
        unknown += usize::from(!keys.contains(text(&t.raw["view_project"])));
        if !t.sid.is_empty() && !ids.contains(&(t.agent, t.sid)) {
            missing += 1;
            println!(
                "missing sid agent={} basis={basis} review={}",
                source(t.agent),
                t.raw["reviewed_item"] == true
            );
        }
        let kind = if t.raw["reviewed_item"] == true {
            "review"
        } else if t.raw["id"].is_string() {
            "hub"
        } else {
            "native"
        };
        count(&mut bases, kind.to_owned());
        if t.raw["view_project"] == crate::identity::hint(&["unassigned"]) {
            pending_tasks += 1;
            pending_reviews += usize::from(kind == "review");
            if t.raw["view_inherited"] == true {
                inherited += 1;
            } else {
                count(&mut issues, format!("task {}", text(&t.raw["view_issue"])));
            }
        }
        if !repeated.insert((t.agent, t.sid, text(&t.raw["title"]))) {
            similar += 1;
        }
    }
    let multi = membership.iter().filter(|&&n| n > 1).count();
    let grouped = membership.iter().filter(|&&n| n > 0).count();
    let same = source_ids.values().filter(|v| v.len() > 1).count();
    let splits = peers.values().filter(|v| v.len() > 1).count();
    println!("pending_issues={issues:?} inherited_tasks={inherited}");
    println!("pending_sessions={pending} pending_tasks={pending_tasks} pending_reviews={pending_reviews}");
    println!("sessions={} grouped={grouped} multi={multi} missing_primary={} duplicate_ids={} duplicate_members={dup_members} cross_id={same} paths={} splits={splits} mapped={} errors={}",ss.len(),kinds.get("missing_primary").unwrap_or(&0),ss.len()-ids.len(),seen.len(),d["mapping_count"],items(&d["errors"]).len());
    println!("tasks={seen_visible} origin={bases:?} repeated_names={similar} missing_session={missing} no_group={unknown} duplicate_tasks={task_dup} by_source={tasks:?}");
    let mut altered = d.clone();
    if let Some(ss) = altered["sessions"].as_array_mut() {
        for s in ss {
            s["title"] = json!("测试 标题修改");
        }
    }
    crate::project_index::project(&mut altered, &snapshots.report);
    anyhow::ensure!(
        d["project_views"] == altered["project_views"] && d["extracted"] == altered["extracted"],
        "project membership changed after retitling"
    );
    let total: usize = work::tasks::project_totals(d)
        .values()
        .flatten()
        .map(|(_, n)| n)
        .sum();
    anyhow::ensure!(
        total == seen_visible && task_dup == 0 && unknown == 0,
        "inconsistent project task totals"
    );
    anyhow::ensure!(
        dup_members == 0
            && ss.len() == ids.len()
            && keys.len() == projects.len()
            && !kinds.contains_key("missing_primary"),
        "inconsistent project index"
    );
    Ok(())
}
