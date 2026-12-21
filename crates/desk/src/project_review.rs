//! Prepare evidence and reconcile suggestions locally. A suggestion never
//! enters the automatic membership pass, a title search or a task state.
use sha2::{Digest, Sha256};

pub(crate) fn digest(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for x in parts {
        h.update((x.len() as u64).to_le_bytes());
        h.update(x.as_bytes());
    }
    format!("{:x}", h.finalize())
}

use crate::{
    follow,
    identity::hint,
    project_outline as outline,
    projects::book,
    records::{field, is_task_reference, rows, text},
    App,
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use trellis_local::project::{Prior, Question, Relation, Request, Scope, Source, Vote};

pub(crate) fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
fn file_paths(s: &Value) -> impl Iterator<Item = (&str, bool, i64)> {
    rows(&s["project_evidence"]["trace"]["files"])
        .iter()
        .filter_map(|f| {
            let k = f["path"].as_str()?;
            if f["note"] == true || k.is_empty() {
                return None;
            }
            Some((k, f["write"].as_bool()?, f["at"].as_i64()?))
        })
}
struct Item<'a> {
    index: usize,
    row: &'a Value,
    source: Source,
    lines: Vec<&'a str>,
    files: HashMap<&'a str, i64>,
    grams: HashSet<String>,
    subject: String,
    allow_assignment: bool,
}
fn exists(d: &Value, evidence: &str) -> bool {
    !d["local"]["tracking"]["book"]["dismissed"][evidence].is_null()
}

fn excluded(d: &Value) -> HashSet<String> {
    let mut blocked = HashSet::new();
    for t in rows(&d["hub"]["tasks"]).iter().chain(rows(&d["extracted"])) {
        let hub = t["id"].is_string();
        let id = if hub {
            field(t, "id").to_owned()
        } else {
            crate::identity::auto_id(t)
        };
        if t["blocked"] == true
            || t["missing"] == true
            || !d["local"]["pauses"][&id].is_null()
            || matches!(field(t, "status"), "shelved" | "abandoned" | "hidden")
            || !d["local"]["flags"][&id].is_null()
            || crate::recognition::manually_tracked(d, &id)
        {
            blocked.insert(hint(&[
                "session",
                field(t, if hub { "driver_agent" } else { "agent" }),
                field(t, if hub { "session_ref" } else { "session" }),
            ]));
        }
    }
    blocked
}

fn grams(lines: &[&str]) -> HashSet<String> {
    let mut out = HashSet::new();
    for line in lines {
        let t = line.to_lowercase();
        for word in t.split(|c: char| !c.is_alphanumeric()) {
            for part in word.chars().collect::<Vec<_>>().windows(4) {
                let label: String = part.iter().collect();
                if !matches!(
                    label.as_str(),
                    "帮我整理"
                        | "帮我看看"
                        | "帮我检查"
                        | "帮我分析"
                        | "帮我写一"
                        | "帮我做一"
                        | "上个会话"
                        | "上次的工"
                        | "继续上次"
                        | "之前的工"
                        | "一下这个"
                        | "请你帮我"
                        | "继续之前"
                        | "帮我找一"
                        | "帮我生成"
                        | "完成以后"
                        | "检查一下"
                ) {
                    out.insert(label);
                }
            }
        }
    }
    out
}
fn pick(s: &Value) -> Vec<&str> {
    let lines = rows(&s["view_outline"]["lines"]);
    let mut visible = Vec::new();
    for (i, v) in lines.iter().enumerate() {
        let l = text(v);
        if (i == 0 || i + 3 >= lines.len() || outline::decision(l))
            && !visible.contains(&l)
            && trellis_local::project::safe(l)
        {
            visible.push(l);
        }
    }
    while visible.len() > 4 {
        visible.remove(1);
    }
    visible
}
fn pool<'a>(d: &'a Value, scope: &Scope) -> Vec<Item<'a>> {
    let groups: HashMap<_, _> = rows(&d["project_views"])
        .iter()
        .map(|p| (field(p, "id"), p))
        .collect();
    let disabled = excluded(d);
    let mut seen = HashMap::<_, u32>::new();
    for s in rows(&d["sessions"]) {
        *seen.entry(book::key(s)).or_default() += 1;
    }
    let mut pool = vec![];
    for (index, s) in rows(&d["sessions"]).iter().enumerate() {
        let agent = field(s, "agent");
        let Some(p) = groups.get(field(s, "view_project")) else {
            continue;
        };
        let pending = p["kind"] == "unassigned";
        let project = if pending { "" } else { field(p, "key") };
        let key = book::key(s);
        if !scope.covers(agent, project)
            || disabled.contains(&key)
            || seen[&key] != 1
            || is_task_reference(s)
            || s["child"] == true
            || s["forwarded"] == true
            || !field(s, "routine").is_empty()
            || s["project_evidence"]["trace"]["blocked"] == true
            || s["view_outline"]["restricted"] == true
            || s["view_outline"]["hold"] == true
            || !d["local"]["tracking"]["book"]["edges"][&key].is_null()
            || s["view_issue"] == "conflict"
            || s["view_issue"] == "temporary"
            || s["view_issue"] == "missing_source"
            || p["kind"] == "solo"
            || matches!(
                field(s, "view_basis_kind"),
                "session_rule" | "folder_rule" | "continued_files" | "continued_handoff"
            )
            || field(s, "id").is_empty()
        {
            continue;
        }
        let stamp = follow::stamp(&s["updated_at"]);
        let lines = pick(s);
        if stamp <= 0 || lines.is_empty() {
            continue;
        }
        let subject = digest(&[&key, &lines.join("\n")]);
        if exists(d, &subject) {
            continue;
        }
        let earliest = if s["view_inspected"] == true
            || matches!(
                field(s, "state"),
                "active" | "running" | "waiting" | "blocked"
            ) {
            0
        } else {
            s["view_outline"]["earliest"].as_i64().unwrap_or(0)
        };
        pool.push(Item {
            index,
            row: s,
            source: Source {
                agent: agent.into(),
                project: project.into(),
                stamp,
                earliest,
            },
            files: file_paths(s)
                .filter(|(_, w, _)| *w)
                .map(|(p, _, at)| (p, at))
                .collect(),
            grams: grams(&lines),
            lines,
            subject,
            allow_assignment: pending && s["view_issue"] == "insufficient",
        });
    }
    pool.sort_by_key(|v| std::cmp::Reverse(v.source.stamp));
    pool
}

struct Candidate {
    idx: usize,
    common: usize,
    prior: Prior,
}
fn candidates(i: usize, pool: &[Item<'_>], peers: &[usize]) -> Vec<Candidate> {
    let cur = &pool[i];
    let mut all = vec![];
    let root = follow::folder(field(cur.row, "workspace"));
    let mentions = rows(&cur.row["view_references"]);
    for &j in peers {
        let other = &pool[j];
        if other.source.stamp >= cur.source.stamp {
            continue;
        }
        let a = &cur.source.project;
        let b = &other.source.project;
        if !a.is_empty() && !b.is_empty() && a != b {
            continue;
        }
        let mentioned = mentions
            .iter()
            .any(|n| n.as_u64() == Some(other.index as u64));
        let common = cur.grams.intersection(&other.grams).count();
        let shared_work = file_paths(cur.row)
            .any(|(p, _, at)| other.files.get(p).is_some_and(|&was| was > 0 && was < at));
        let same_directory =
            root.is_some() && root == follow::folder(field(other.row, "workspace"));
        if !mentioned && !shared_work && common == 0 {
            continue;
        }
        let mut best = other
            .lines
            .iter()
            .enumerate()
            .map(|(n, &s)| (n, grams(&[s]).intersection(&cur.grams).count()))
            .collect::<Vec<_>>();
        best.sort_by_key(|&(n, k)| std::cmp::Reverse((k, n)));
        best.truncate(2);
        best.sort_unstable();
        let text = best
            .into_iter()
            .map(|(n, _)| other.lines[n].to_owned())
            .collect();
        all.push(Candidate {
            idx: j,
            common,
            prior: Prior {
                text,
                anchored: !b.is_empty(),
                same_directory,
                shared_work,
                mentioned,
            },
        });
    }
    all.sort_by_key(|v| {
        std::cmp::Reverse((
            v.prior.shared_work,
            v.common >= 2,
            v.prior.mentioned,
            v.common,
            v.prior.same_directory,
            std::cmp::Reverse(v.idx),
        ))
    });
    all
}
fn check_vote(
    cur: &Item<'_>,
    pool: &[Item<'_>],
    prior: &[Candidate],
    q: &Question,
    v: Vote,
) -> Value {
    let mut out = json!({});
    if !v.valid(q) {
        return out;
    }
    let ambiguous = v.relation == Relation::Mixed;
    let mut possible = HashSet::new();
    for c in prior {
        if c.prior.anchored && (c.prior.shared_work || c.common >= 2) {
            possible.insert(&pool[c.idx].source.project);
        }
    }
    let diagnostic = cur.lines.iter().any(|s| {
        [
            "会话卡住",
            "对话卡",
            "会话异常",
            "历史记录",
            "无法看到上条",
            "参考一下",
            "举个例子",
            "示例",
            "借鉴",
            "找回上次",
        ]
        .iter()
        .any(|p| s.contains(p))
    });
    if !diagnostic && !ambiguous && possible.len() <= 1 {
        for (choice, k) in [(v.work, "work"), (v.project, "project")] {
            if choice == 0 {
                continue;
            }
            let c = &prior[choice - 1];
            let old = &pool[c.idx];
            // The model must not use unshown clues. Check overlap on the exact
            // sentences sent, independent of the candidate ranking.
            let actual = grams(&c.prior.text.iter().map(String::as_str).collect::<Vec<_>>());
            let common = cur.grams.intersection(&actual).count();
            if !c.prior.shared_work && common < 2 {
                continue;
            }
            if k == "project" && !c.prior.shared_work && (common < 4 || v.work != choice) {
                continue;
            }
            if k == "project"
                && (!cur.allow_assignment
                    || possible.len() != 1
                    || !possible.contains(&old.source.project))
            {
                continue;
            }
            if !c.prior.shared_work
                && (cur.lines == old.lines
                    || cur.lines.iter().any(|line| old.lines.contains(line))
                    || cur.lines.iter().any(|line| {
                        [
                            "同一模板",
                            "相同模板",
                            "另一个项目",
                            "其他项目",
                            "不同项目",
                            "另做一份",
                            "套用模板",
                            "只是参考",
                        ]
                        .iter()
                        .any(|q| line.contains(q))
                    }))
            {
                continue;
            }
            out[k] = json!(old.index);
            out["reason"] = json!(if c.prior.shared_work {
                "核实到相同项目文件的写入和后续操作"
            } else {
                "两段用户请求中有多处相同内容"
            });
        }
    }
    if possible.len() > 1 {
        out["conflict"] = json!(true);
    }
    if ambiguous {
        out["mixed"] = json!(true);
    }
    if v.relation == Relation::Duplicate && prior.iter().any(|c| cur.lines == pool[c.idx].lines) {
        out["duplicate"] = json!(true);
    }
    if !v.topic.label().is_empty() {
        out["topic"] = json!(v.topic.label());
    }
    for (id, k) in [(v.decision, "decision"), (v.next, "next")] {
        if let Some(line) = id.checked_sub(1).and_then(|i| cur.lines.get(i)) {
            if !ambiguous
                && !line.contains(['?', '？'])
                && ![
                    "如果",
                    "例如",
                    "举例",
                    "是否",
                    "假如",
                    "假设",
                    "他说",
                    "能不能",
                    "要不要",
                ]
                .iter()
                .any(|s| line.contains(s))
            {
                out[k] = json!(line);
            }
        }
    }
    out
}

// Traverse from oldest to newest. Look up potential matches by actual work,
// conversation references and text overlap, never by the displayed title.
fn prepare(d: &mut Value, status: &Value, at: i64, preview: &Value) -> Result<Option<Request>> {
    for row in d["sessions"].as_array_mut().into_iter().flatten() {
        if let Some(o) = row.as_object_mut() {
            o.remove("view_review");
            o.remove("view_suggestion");
        }
    }
    let grant = &status["grant"];
    if grant.is_null() {
        ensure!(preview.is_null(), "本轮授权已撤回");
        return Ok(None);
    }
    let scope: Scope = serde_json::from_value(grant["scope"].clone())?;
    let epoch = field(grant, "epoch");
    let since = grant["since"].as_i64().context("请重新选择项目授权")?;
    ensure!(!epoch.is_empty() && scope.valid(), "请重新选择项目范围");
    let checks = &status["checks"];
    let entries = || checks.as_object().into_iter().flat_map(|c| c.values());
    let automatic = preview.is_null()
        && scope.automatic
        && status["used"].as_u64().unwrap_or(u64::MAX) < scope.limit as u64
        && !entries().any(|c| c["state"] == "running")
        && entries()
            .max_by_key(|c| c["at"].as_i64())
            .is_none_or(|c| c["state"] != "failed");
    let mut selected = None;
    let mut updates = vec![];
    let pool = pool(d, &scope);
    let mut words = HashMap::<&str, Vec<usize>>::new();
    let mut writes = HashMap::<&str, Vec<usize>>::new();
    let mut previous = HashMap::<usize, usize>::new();
    for (i, cur) in pool.iter().enumerate().rev() {
        let mut peers = HashSet::new();
        for word in &cur.grams {
            let items = words.entry(word).or_default();
            // Common phrases alone don't identify a work stream.
            if items.len() <= 64 {
                peers.extend(items.iter().copied());
            }
            items.push(i);
        }
        for (file, _, _) in file_paths(cur.row) {
            if let Some(items) = writes.get(file) {
                peers.extend(items.iter().copied());
            }
        }
        for f in cur.files.keys() {
            writes.entry(f).or_default().push(i);
        }
        for index in rows(&cur.row["view_references"])
            .iter()
            .filter_map(Value::as_u64)
        {
            if let Some(&j) = previous.get(&(index as usize)) {
                peers.insert(j);
            }
        }
        previous.insert(cur.index, i);
        let prior = candidates(i, &pool, &peers.into_iter().collect::<Vec<_>>());
        let presented = prior
            .iter()
            .take(4)
            .map(|c| &pool[c.idx])
            .collect::<Vec<_>>();
        let query = Question {
            current: cur.lines.iter().map(|s| s.to_string()).collect(),
            prior: prior.iter().take(4).map(|v| v.prior.clone()).collect(),
        };
        if !query.valid() {
            continue;
        }
        // Bind votes to local source identities too. A replaced session with
        // identical excerpt text must not silently inherit a suggestion.
        let group = std::iter::once(cur)
            .chain(presented.iter().copied())
            .map(|v| digest(&[&v.subject, &v.source.project]))
            .collect::<String>();
        let subject = digest(&[&group]);
        let cached = &checks[&subject];
        let origins = std::iter::once(cur)
            .chain(presented.iter().copied())
            .map(|v| v.source.clone())
            .collect();
        let mut r = Request {
            query,
            origins,
            subject: subject.clone(),
            epoch: epoch.to_owned(),
            automatic: false,
            previewed: at,
        };
        let proof = digest(&[
            epoch,
            &subject,
            &r.query.fingerprint(),
            &serde_json::to_string(&r.origins)?,
        ]);
        let state = if cached["question"] == r.query.fingerprint() {
            field(cached, "state")
        } else {
            "ready"
        };
        let allowed = matches!(state, "ready" | "failed");
        let token = json!({"proof":proof,"previewed":at});
        let review = json!({"query":r.query,"token":token,"subject":subject,"evidence":cur.subject,
            "state":state,"prior":presented.iter().map(|o|o.index).collect::<Vec<_>>()});
        let mut suggestion = Value::Null;
        if state == "checked" {
            if let Ok(v) = serde_json::from_value::<Vote>(cached["vote"].clone()) {
                suggestion = check_vote(cur, &pool, &prior, &r.query, v);
            }
        }
        updates.push((cur.index, review, suggestion));
        if allowed && preview["proof"] == proof {
            r.previewed = preview["previewed"].as_i64().unwrap_or_default();
            ensure!(r.allowed(&scope, since, at), "请重新预览核对材料");
            selected = Some(r);
        } else if automatic
            && cached.is_null()
            && (!prior.is_empty()
                || cur
                    .lines
                    .iter()
                    .any(|s| outline::decision(s) || outline::next(s)))
        {
            r.automatic = true;
            r.previewed = 0;
            if r.allowed(&scope, since, at) {
                selected = Some(r);
            }
        }
    }
    ensure!(
        preview.is_null() || selected.is_some(),
        "材料或授权已变化，请重新预览"
    );
    for (index, review, suggestion) in updates {
        let s = &mut d["sessions"][index];
        s["view_review"] = review;
        if suggestion.is_object() {
            s["view_suggestion"] = suggestion;
        }
    }
    Ok(selected)
}

pub(crate) fn sync(app: &App, d: &mut Value, preview: &Value) -> Result<()> {
    let mut status = app.hub_request("manager/project", Some(&json!({"action":"status"})))?;
    let selected = prepare(d, &status, now(), preview)?;
    if let Some(r) = selected {
        let subject = r.subject.clone();
        let sent = app.hub_request(
            "manager/project",
            Some(&json!({"action":"review","request":r})),
        );
        if sent.is_ok() {
            for row in d["sessions"].as_array_mut().into_iter().flatten() {
                if row["view_review"]["subject"] == subject {
                    row["view_review"]["state"] = json!("running");
                }
            }
            status["used"] = json!(status["used"].as_u64().unwrap_or_default() + 1);
            status["running"] = json!(true);
        } else if !preview.is_null() {
            anyhow::bail!("未能提交，请检查项目授权、额度和当前任务后刷新。")
        }
    }
    let mut latest = None;
    for entry in status["checks"]
        .as_object()
        .into_iter()
        .flat_map(|v| v.values())
    {
        if entry["state"] == "running" {
            latest = Some((i64::MAX, "running"));
            break;
        }
        let when = entry["at"].as_i64().unwrap_or_default();
        if latest.is_none_or(|v| v.0 < when) {
            latest = Some((when, field(entry, "state")));
        }
    }
    if status["running"] != true {
        let running = latest.is_some_and(|v| v.1 == "running");
        let failed = latest.is_some_and(|v| v.1 == "failed");
        status["running"] = json!(running);
        status["failed"] = json!(failed);
    }
    status
        .as_object_mut()
        .context("未读到授权状态")?
        .remove("checks");
    d["view_model"] = status;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = "hint:aaaaaaaaaaaaaaaa";
    const B: &str = "hint:bbbbbbbbbbbbbbbb";
    const TIME: i64 = 1_793_577_600_000; // 2026-11-02
    fn fixture() -> (Value, Value) {
        let d = json!({
            "project_views":[{"id":"group","key":A,"kind":"hub"},{"id":"extra","key":B,"kind":"folder"},{"id":"pending","kind":"unassigned"}],
            "sessions":[
                {"id":"earlier","agent":"codex","view_project":"group","title":"title-only",
                 "workspace":"D:/Business-private","updated_at":"2026-11-01T09:00:00Z","view_outline":{"lines":["整理春季园艺展览采购预算"],"earliest":1_793_500_000_000i64}},
                {"id":"later","agent":"dsh","view_issue":"insufficient","view_project":"pending","updated_at":"2026-11-01T10:00:00Z",
                 "view_outline":{"lines":["下一步核对春季园艺展览采购预算中的运费"],"earliest":1_793_520_000_000i64}}
            ],
            "local":{"tracking":{"book":{"books":{A:[{"note":"note-only"}]}}}}
        });
        let grant = json!({"used":0,"grant":{"epoch":"current","scope":{"agent":"*","project":"*","unassigned":true,"limit":4,"automatic":false},"since":1}});
        (d, grant)
    }
    fn submit(d: &mut Value, status: &mut Value, v: Vote) -> Result<()> {
        assert!(prepare(d, status, TIME, &Value::Null)?.is_none());
        let review = &d["sessions"][1]["view_review"];
        let question: Question = serde_json::from_value(review["query"].clone())?;
        let key = field(review, "subject");
        status["checks"][key] =
            json!({"state":"checked","question":question.fingerprint(),"vote":v});
        assert!(prepare(d, status, TIME, &Value::Null)?.is_none());
        Ok(())
    }
    fn vote() -> Vote {
        Vote {
            relation: Relation::Continue,
            work: 1,
            project: 1,
            next: 1,
            ..Default::default()
        }
    }
    #[test]
    fn verified_candidate_never_assigns_or_remembers() -> Result<()> {
        let (mut d, mut state) = fixture();
        let original = d["local"].clone();
        submit(&mut d, &mut state, vote())?;
        let s = &d["sessions"][1];
        assert_eq!(s["view_suggestion"]["work"], 0);
        assert_eq!(s["view_suggestion"]["project"], 0);
        assert_eq!(s["view_suggestion"]["next"], s["view_outline"]["lines"][0]);
        assert_eq!(s["view_project"], "pending");
        assert_eq!(d["local"], original);
        // Same content, replaced origin.
        d["sessions"][0]["id"] = json!("replacement");
        prepare(&mut d, &state, TIME, &Value::Null)?;
        assert!(d["sessions"][1]["view_suggestion"].is_null());
        assert_eq!(d["sessions"][1]["view_review"]["state"], "ready");
        Ok(())
    }
    #[test]
    fn grant_scope_exact_preview_and_dismissal() -> Result<()> {
        let (mut d, mut state) = fixture();
        assert!(prepare(&mut d, &json!({}), TIME, &Value::Null)?.is_none());
        assert!(d["sessions"][1]["view_review"].is_null());
        prepare(&mut d, &state, TIME, &Value::Null)?;
        let preview = d["sessions"][1]["view_review"]["token"].clone();
        let r = prepare(&mut d, &state, TIME + 10, &preview)?.unwrap();
        assert!(!r.automatic && r.query.valid() && r.query.prior.len() == 1);
        let wire = serde_json::to_string(&r.query)?;
        for value in [
            "Business-private",
            "note-only",
            "title-only",
            "earlier",
            "later",
            "codex",
            "dsh",
            A,
        ] {
            assert!(!wire.contains(value));
        }
        assert!(prepare(&mut d, &state, TIME + 600_001, &preview).is_err());
        state["grant"]["scope"]["agent"] = json!("dsh");
        assert!(prepare(&mut d, &state, TIME, &preview).is_err());
        prepare(&mut d, &state, TIME, &Value::Null)?;
        assert!(d["sessions"][0]["view_review"].is_null());
        assert_eq!(d["sessions"][1]["view_review"]["query"]["prior"], json!([]));
        let key = field(&d["sessions"][1]["view_review"], "evidence").to_owned();
        d["local"]["tracking"]["book"]["dismissed"][key] = json!("skip");
        prepare(&mut d, &state, TIME, &Value::Null)?;
        assert!(d["sessions"][1]["view_review"].is_null());
        Ok(())
    }
    #[test]
    fn automatic_only_for_new_idle_material_and_never_after_failure() -> Result<()> {
        let (mut d, mut state) = fixture();
        state["grant"]["scope"]["automatic"] = json!(true);
        let r = prepare(&mut d, &state, TIME, &Value::Null)?.unwrap();
        assert!(r.automatic && r.origins.len() == 2);
        state["checks"] = json!({"x":{"state":"failed","at":1}});
        assert!(prepare(&mut d, &state, TIME, &Value::Null)?.is_none());
        state["checks"] = Value::Null;
        let refreshed = follow::stamp(&d["sessions"][1]["updated_at"]) + 300_000;
        assert!(prepare(&mut d, &state, refreshed, &Value::Null)?.is_none());
        state["grant"]["since"] = json!(1_793_505_000_000i64);
        assert!(prepare(&mut d, &state, TIME, &Value::Null)?.is_none());
        state["grant"]["since"] = json!(1);
        d["sessions"][0]["view_inspected"] = json!(true);
        assert!(prepare(&mut d, &state, TIME, &Value::Null)?.is_none());
        d["sessions"][0]["view_inspected"] = json!(false);
        state["used"] = json!(4);
        assert!(prepare(&mut d, &state, TIME, &Value::Null)?.is_none());
        Ok(())
    }
    #[test]
    fn ambiguous_scope_weak_reference_and_duplicate_never_suggest_membership() -> Result<()> {
        let (mut d, mut state) = fixture();
        let mut extra = d["sessions"][0].clone();
        extra["id"] = json!("second");
        extra["view_project"] = json!("extra");
        d["sessions"].as_array_mut().unwrap().push(extra);
        submit(&mut d, &mut state, vote())?;
        let a = &d["sessions"][1]["view_suggestion"];
        assert!(a["conflict"] == true && a["project"].is_null() && a["work"].is_null());
        for example in [
            "参考一下春季园艺展览采购预算",
            "套用模板制作春季园艺展览采购预算",
            "整理春季园艺展览采购预算",
            "最近会话卡住，查查原因",
            "接着之前的工作做",
        ] {
            let (mut d, mut state) = fixture();
            d["sessions"][1]["view_outline"]["lines"] = json!([example]);
            d["sessions"][1]["view_references"] = json!([0]);
            submit(&mut d, &mut state, vote())?;
            let a = &d["sessions"][1]["view_suggestion"];
            assert!(a["project"].is_null() && a["work"].is_null());
        }
        Ok(())
    }
    #[test]
    fn file_overlap_must_be_real_and_in_order() -> Result<()> {
        for (was, at, written, expected) in [
            (5, 10, true, true),
            (5, 10, false, false),
            (10, 3, true, false),
        ] {
            let (mut d, mut state) = fixture();
            d["sessions"][1]["view_outline"]["lines"] = json!(["在原来的材料里补充说明"]);
            for (i, t, w) in [(0, was, written), (1, at, false)] {
                d["sessions"][i]["project_evidence"]["trace"]["files"] =
                    json!([{"at":t,"write":w,"path":"local-file-id"}]);
            }
            submit(&mut d, &mut state, vote())?;
            assert_eq!(
                d["sessions"][1]["view_suggestion"]["project"].is_number(),
                expected
            );
            assert!(!d["sessions"][1]["view_review"]["query"]
                .to_string()
                .contains("local-file-id"));
        }
        Ok(())
    }
    #[test]
    fn excluded_histories_are_not_even_prior_material() -> Result<()> {
        for patch in [
            json!({"child":true}),
            json!({"forwarded":true}),
            json!({"routine":"x"}),
            json!({"view_basis_kind":"session_rule"}),
            json!({"view_issue":"conflict"}),
            json!({"project_evidence":{"trace":{"blocked":true}}}),
        ] {
            let (mut d, state) = fixture();
            d["sessions"][0]
                .as_object_mut()
                .unwrap()
                .extend(patch.as_object().unwrap().clone());
            prepare(&mut d, &state, TIME, &Value::Null)?;
            assert!(d["sessions"][0]["view_review"].is_null());
            assert_eq!(d["sessions"][1]["view_review"]["query"]["prior"], json!([]));
        }
        Ok(())
    }
}

// Offline quality replay. Use an in-memory scope to exercise preview selection
// and invalidation only. This cannot reach either Hub or a provider.
#[cfg(test)]
pub(crate) fn audit(d: &Value) -> Result<()> {
    let mut copy = d.clone();
    let at = now();
    let status = json!({"used":0,"grant":{"epoch":"audit","scope":{"project":"*","agent":"*","unassigned":true,"automatic":true,"limit":2},"since":at}});
    let start = std::time::Instant::now();
    ensure!(
        prepare(&mut copy, &status, at, &Value::Null)?.is_none(),
        "pre-existing data marked automatic"
    );
    let elapsed = start.elapsed().as_millis();
    let mut visible = 0;
    let mut local = 0;
    let mut choices = 0;
    let mut pairs = 0;
    let mut pending = 0;
    let mut seen = HashSet::new();
    let mut model = 0;
    let mut labels = 0;
    for s in rows(&copy["sessions"]) {
        if !rows(&s["view_outline"]["lines"]).is_empty() {
            visible += 1;
        }
        let story = rows(&s["view_outline"]["story"]);
        if !story.is_empty() {
            local += 1;
        }
        choices += story
            .iter()
            .filter(|v| outline::decision(field(v, "line")) || outline::next(field(v, "line")))
            .count();
        if s["view_outline"]["restricted"] == true {
            ensure!(s["view_review"].is_null(), "restricted excerpt included");
        }
        if s["view_review"].is_null() {
            continue;
        }
        model += 1;
        ensure!(
            seen.insert(field(&s["view_review"], "subject")),
            "duplicate subject"
        );
        let q: Question = serde_json::from_value(s["view_review"]["query"].clone())?;
        ensure!(
            q.valid() && s["view_suggestion"].is_null(),
            "invalid preview state"
        );
        if q.current
            .iter()
            .any(|l| outline::decision(l) || outline::next(l))
        {
            labels += 1;
        }
        if s["view_issue"] == "insufficient" {
            pending += 1;
        }
        if !q.prior.is_empty() {
            pairs += 1;
        }
        ensure!(
            s["view_issue"] != "conflict" && s["view_outline"]["hold"] != true,
            "ineligible source included"
        );
    }
    ensure!(
        prepare(&mut copy, &json!({}), at, &Value::Null)?.is_none() && &copy == d,
        "project replay altered local data"
    );
    println!("offline_review stories={local} choices={choices} outlines={visible} eligible={model} candidate_pairs={pairs} pending={pending} decisions_or_plans={labels} elapsed_ms={elapsed}");
    Ok(())
}
