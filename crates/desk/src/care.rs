//! Cross-page evidence calculated once per native snapshot. These labels are
//! not written back into the Hub, source clients, or any model context.
use crate::{
    delegation::hash,
    follow::stamp,
    records::{field, rows},
};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};

const DAY: i64 = 86_400_000;

#[derive(Default)]
struct Usage {
    ok: u32,
    failed: u32,
    last: i64,
    last_ok: i64,
    last_problem: i64,
    visible: u32,
    listed: HashMap<String, u64>,
    sessions: BTreeSet<String>,
    use_sessions: BTreeSet<String>,
    used: bool,
    recovered: i64,
}

pub fn annotate(data: &mut Value, now: i64) {
    let muted: HashSet<String> = rows(&data["local"]["muted_care"])
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    documents(data, &muted);
    if data["capabilities"].is_object() {
        capabilities(&mut data["capabilities"], now, &muted);
    }
}

// Only compare full display copies in the same source, project and class.
// Never infer "superseded" from the date or title of an unrelated note.
fn documents(data: &mut Value, muted: &HashSet<String>) {
    let mut seen = HashMap::new();
    let mut budget = crate::memory_checks::DOCUMENT_BUDGET;
    let mut partial = false;
    for path in crate::memory_checks::SOURCES {
        let Some(docs) = data.pointer_mut(path).and_then(Value::as_array_mut) else {
            continue;
        };
        for doc in docs {
            if let Some(o) = doc.as_object_mut() {
                o.remove("care");
            } else {
                continue;
            }
            let size = field(doc, "content").len();
            if size > budget {
                partial = true;
                continue;
            }
            budget -= size;
            let body = crate::inbox::memory_body(doc);
            if body.is_empty() && rows(&doc["flags"]).is_empty() {
                continue;
            }
            let scope = field(doc, "workspace");
            let agent = field(doc, "source_id");
            let digest = hash(json!(body));
            let mut peer = None;
            if !scope.is_empty()
                && !agent.is_empty()
                && doc["truncated"] != true
                && body.trim().chars().take(16).count() == 16
            {
                let group = (
                    agent.to_owned(),
                    scope.to_owned(),
                    path,
                    field(doc, "layer").to_owned(),
                    digest.clone(),
                );
                let key = if field(doc, "rel_path").is_empty() {
                    field(doc, "title")
                } else {
                    field(doc, "rel_path")
                };
                match seen.entry(group) {
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        slot.insert(key.to_owned());
                    }
                    std::collections::hash_map::Entry::Occupied(slot) => {
                        peer = Some(slot.get().clone());
                    }
                }
            }
            let alerts = rows(&doc["flags"]);
            if peer.is_none() && alerts.is_empty() {
                continue;
            }
            let conflict = alerts
                .iter()
                .any(|x| matches!(field(x, "kind"), "conflict" | "agent-conflict"));
            let key = hash(json!([
                "doc",
                path,
                agent,
                scope,
                doc["id"],
                doc["rel_path"],
                digest,
                alerts
            ]));
            let kind = if conflict {
                "conflict"
            } else if alerts.iter().any(|a| a["kind"] == "expired") {
                "expired"
            } else if peer.is_some() {
                "duplicate"
            } else {
                continue;
            };
            doc["care"] = json!({"key":key,"muted":muted.contains(&key),"kind":kind,"peer":peer});
        }
    }
    if partial {
        data["checks_partial"] = json!(true);
    }
}

fn capabilities(c: &mut Value, now: i64, muted: &HashSet<String>) {
    let inventory = rows(&c["items"]);
    let mut stats: Vec<Usage> = (0..inventory.len()).map(|_| Usage::default()).collect();
    fn name_key(v: &Value) -> [&str; 3] {
        ["agent", "kind", "name"].map(|k| field(v, k))
    }
    fn installed(e: &Value) -> bool {
        !matches!(field(e, "mode"), "cache" | "disabled" | "inactive" | "off")
            && e["unverified"] != true
    }
    fn version(e: &Value) -> [&str; 6] {
        ["agent", "kind", "name", "scope", "version", "fingerprint"].map(|k| field(e, k))
    }
    let today = chrono::DateTime::from_timestamp_millis(now)
        .map(|t| t.with_timezone(&chrono::Local).date_naive());
    let mut by_name = HashMap::new();
    let mut by_id = HashMap::new();
    let mut protected = HashSet::new();
    let mut duplicate_groups = HashMap::new();
    for (i, e) in inventory.iter().enumerate() {
        let id = field(e, "id");
        let rule = &c["rules"][id];
        if rule["protect"] == true
            || ["tasks", "projects", "jobs"]
                .iter()
                .any(|k| !rows(&rule[*k]).is_empty())
        {
            protected.insert(id);
            if !field(e, "parent").is_empty() {
                protected.insert(field(e, "parent"));
            }
        }
        if !installed(e) || id.is_empty() {
            continue;
        }
        by_name
            .entry(name_key(e))
            .and_modify(|index| *index = None)
            .or_insert(Some(i));
        by_id
            .entry(id)
            .and_modify(|index| *index = None)
            .or_insert(Some(i));
        // Bundled caches are normal, and distinct versions can have equal text.
        // Only a verified duplicate of an installed version is a useful finding.
        if trellis_local::is_sha256(field(e, "fingerprint"))
            && matches!(field(e, "kind"), "skill" | "plugin" | "rule")
        {
            duplicate_groups
                .entry(version(e))
                .or_insert_with(Vec::new)
                .push(i);
        }
    }
    let mut history: HashMap<(&str, &str, &str), (usize, i64)> = HashMap::new();
    let mut seen = HashSet::new();
    for ev in rows(&c["events"]) {
        let explicit = field(ev, "ref_id");
        let result = if explicit.is_empty() {
            by_name.get(&name_key(ev))
        } else {
            by_id.get(explicit)
        };
        let action = field(ev, "action");
        let at = stamp(&ev["at"]);
        if at <= 0 || at > now {
            continue;
        }
        let Some(i) = result.copied().flatten() else {
            if matches!(action, "read" | "invoke" | "ok") && !field(ev, "name").is_empty() {
                let key = (field(ev, "agent"), field(ev, "kind"), field(ev, "name"));
                let h = history.entry(key).or_default();
                h.0 += 1;
                h.1 = h.1.max(at);
            }
            continue;
        };
        let e = &inventory[i];
        if name_key(ev) != name_key(e)
            || !field(ev, "version").is_empty() && ev["version"] != e["version"]
            || at < stamp(&e["changed"])
        {
            continue;
        }
        if !seen.insert((i, field(ev, "session"), field(ev, "id"), at, action)) {
            continue;
        }
        let u = &mut stats[i];
        match action {
            "ok" => {
                u.ok += 1;
                u.last_ok = u.last_ok.max(at);
                if !field(ev, "session").is_empty() {
                    u.sessions.insert(field(ev, "session").to_owned());
                }
            }
            "fail" | "expired" | "incompatible" | "missing" | "disconnected" => {
                u.failed += 1;
                u.last_problem = u.last_problem.max(at);
            }
            "available" | "connected" => {
                u.recovered = u.recovered.max(at);
                continue;
            }
            "visible" => {
                u.visible += 1;
                // One declaration per distinct session in the recent window.
                // Missing usage is not a failed call or proof of wasted tokens.
                if now - at <= 30 * DAY && !field(ev, "session").is_empty() {
                    let length = ev["chars"].as_u64().unwrap_or(0).min(1_000_000);
                    let entry = u.listed.entry(field(ev, "session").to_owned()).or_default();
                    *entry = (*entry).max(length);
                }
                continue;
            }
            "read" | "invoke" => (),
            _ => continue,
        }
        if matches!(action, "read" | "invoke" | "ok") {
            u.used = true;
            if !field(ev, "session").is_empty() {
                u.use_sessions.insert(field(ev, "session").to_owned());
            }
        }
        u.last = u.last.max(at);
    }
    // Show one comparison per set. The most used or protected copy is the
    // reference, without declaring any copy safe to delete.
    let mut duplicates = HashMap::new();
    for mut group in duplicate_groups.into_values().filter(|g| g.len() > 1) {
        group.sort_by_key(|&i| {
            let e = &inventory[i];
            let s = &stats[i];
            (
                std::cmp::Reverse((
                    protected.contains(field(e, "id")),
                    s.last_ok,
                    s.last,
                    e["mode"] == "enabled",
                )),
                field(e, "id"),
            )
        });
        let reference = group[0];
        duplicates.insert(group[1], (reference, group.len()));
    }
    let mut annotations = Vec::new();
    for (i, (e, u)) in inventory.iter().zip(stats).enumerate() {
        let id = field(e, "id");
        let rule = &c["rules"][id];
        let protected = protected.contains(id)
            || (!field(e, "parent").is_empty() && protected.contains(field(e, "parent")));
        let issue = field(e, "issue");
        let expires = field(e, "expires").parse::<chrono::NaiveDate>().ok();
        let duplicate = duplicates.get(&i);
        let stale = u.last > 0 && now - u.last > 90 * DAY;
        let problem = if e["unverified"] == true {
            "unverified"
        } else if !installed(e) {
            ""
        } else if expires.zip(today).is_some_and(|(end, now)| end < now) {
            "expired"
        } else if !matches!(issue, "" | "仅手动调用")
            || u.last_problem > 0 && u.last_problem >= u.last_ok.max(u.recovered)
        {
            "problem"
        } else if duplicate.is_some() {
            "duplicate"
        } else if stale {
            "stale"
        } else if u.last == 0
            && u.listed.len() >= 3
            && !protected
            && matches!(field(e, "kind"), "skill" | "plugin")
        {
            "listed"
        } else {
            ""
        };
        let peer = duplicate.map(|(idx, _)| field(&inventory[*idx], "origin"));
        let key = hash(json!([
            "capability",
            id,
            e["fingerprint"],
            e["version"],
            e["mode"],
            problem,
            issue,
            u.last_problem,
            e["expires"],
            peer,
            u.last
        ]));
        let can_use = installed(e) && problem.is_empty() && rule["mute"] != true;
        annotations.push(json!({"kind":problem,"key":key,"muted":rule["mute"]==true || muted.contains(&key),
            "listed":u.listed.len(),"listed_chars":u.listed.values().sum::<u64>(),
            "peer":peer,"copies":duplicate.map(|(_,n)|n),"protected":protected,"ok":u.ok,"failed":u.failed,"last":u.last,"visible":u.visible,"sessions":u.sessions.len(),
            "reusable":can_use && u.last_ok>u.last_problem,"used":can_use && u.used,"observed":u.used,
            "use_sessions":u.use_sessions,"ok_sessions":u.sessions}));
    }
    let mut older=history.into_iter().map(|((agent,kind,name),(n,at))|{
        json!({"agent":agent,"kind":kind,"name":name,"count":n,"at":at})
    }).collect::<Vec<_>>();
    older.sort_by(|x, y| {
        y["at"]
            .as_i64()
            .cmp(&x["at"].as_i64())
            .then_with(|| name_key(x).cmp(&name_key(y)))
    });
    c["unmatched_uses"] = Value::Array(older);
    if let Some(list) = c["items"].as_array_mut() {
        for (e, note) in list.iter_mut().zip(annotations) {
            e["care"] = note;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn now() -> i64 {
        stamp(&json!("2026-12-20T10:00:00Z"))
    }
    fn entry(id: &str, mode: &str) -> Value {
        json!({"id":id,"agent":"codex","kind":"skill","mode":mode,"name":"核对","version":"1","fingerprint":"a".repeat(64),"origin":format!("project/{id}")})
    }
    fn event(action: &str, at: &str) -> Value {
        json!({"agent":"codex","kind":"skill","name":"核对","action":action,"session":"s","at":at,"id":"x"})
    }
    #[test]
    fn activation_is_not_success_and_ambiguous_names_cannot_supply_success() {
        let mut ev = event("ok", "2026-12-19T09:00:00Z");
        let mut c = json!({"items":[entry("a","enabled"),entry("b","cache")],"events":[event("visible","2026-12-18T09:00:00Z")]});
        capabilities(&mut c, now(), &HashSet::new());
        assert_eq!(c["items"][0]["care"]["visible"], 1);
        assert_eq!(c["items"][0]["care"]["used"], false);
        assert_eq!(c["items"][1]["care"]["kind"], "");
        c["items"][1]["mode"] = json!("enabled");
        c["events"] = json!([ev]);
        capabilities(&mut c, now(), &HashSet::new());
        assert_eq!(c["items"][0]["care"]["ok"], 0);
        assert_eq!(rows(&c["unmatched_uses"]).len(), 1);
        assert_eq!(
            rows(&c["items"])
                .iter()
                .filter(|e| e["care"]["kind"] == "duplicate")
                .count(),
            1
        );
        ev["ref_id"] = json!("a");
        ev["version"] = json!("1");
        c["events"] = json!([ev, ev]);
        capabilities(&mut c, now(), &HashSet::new());
        assert_eq!(c["items"][0]["care"]["ok"], 1);
        assert_eq!(c["items"][0]["care"]["reusable"], true);
        c["items"][0]["version"] = json!("2");
        capabilities(&mut c, now(), &HashSet::new());
        assert_eq!(c["items"][0]["care"]["ok"], 0);
        assert_eq!(c["items"][1]["care"]["kind"], "");
    }
    #[test]
    fn repeated_declarations_are_a_single_optional_review_never_proof_of_use() {
        let mut events = Vec::new();
        for sid in ["s1", "s1", "s2", "s3"] {
            let mut ev = event("visible", "2026-12-17T00:00:00Z");
            ev["session"] = json!(sid);
            ev["chars"] = json!(42);
            events.push(ev);
        }
        let mut c = json!({"items":[entry("skill","enabled")],"events":events});
        capabilities(&mut c, now(), &HashSet::new());
        assert_eq!(c["items"][0]["care"]["kind"], "listed");
        assert_eq!(c["items"][0]["care"]["listed_chars"], 126);
        assert_eq!(c["items"][0]["care"]["used"], false);
        c["events"][3]["at"] = json!("2026-09-17T00:00:00Z");
        capabilities(&mut c, now(), &HashSet::new());
        assert_eq!(c["items"][0]["care"]["kind"], "");
        c["events"] = json!(events);
        c["events"]
            .as_array_mut()
            .unwrap()
            .push(event("invoke", "2026-12-18T01:00:00Z"));
        capabilities(&mut c, now(), &HashSet::new());
        assert_eq!(c["items"][0]["care"]["kind"], "");
        assert_eq!(c["items"][0]["care"]["used"], true);
        assert_eq!(c["items"][0]["care"]["reusable"], false);
    }
    #[test]
    fn latest_result_version_and_protection_control_care() {
        let mut c = json!({"items":[entry("a","enabled")],"events":[event("fail","2026-12-19T23:00:00Z"),event("ok","2026-12-19T09:00:00Z")],"rules":{"a":{"tasks":["t"]}}});
        capabilities(&mut c, now(), &HashSet::new());
        assert_eq!(c["items"][0]["care"]["kind"], "problem");
        assert_eq!(c["items"][0]["care"]["protected"], true);
        assert_eq!(c["items"][0]["care"]["reusable"], false);
        c["events"]
            .as_array_mut()
            .unwrap()
            .push(event("connected", "2026-12-20T01:00:00Z"));
        capabilities(&mut c, now(), &HashSet::new());
        assert_eq!(c["items"][0]["care"]["kind"], "");
        assert_eq!(c["items"][0]["care"]["reusable"], false);
        c["events"][1]["at"] = json!("2026-12-20T08:00:00Z");
        capabilities(&mut c, now(), &HashSet::new());
        assert_eq!(c["items"][0]["care"]["reusable"], true);
        c["items"][0]["changed"] = json!("2026-12-20T09:00:00Z");
        capabilities(&mut c, now(), &HashSet::new());
        assert_eq!(c["items"][0]["care"]["ok"], 0);
        c["items"][0]["expires"] = json!("2026-12-10");
        capabilities(&mut c, now(), &HashSet::new());
        assert_eq!(c["items"][0]["care"]["kind"], "expired");
        c["items"][0]["expires"] = json!("");
        c["items"][0]["changed"] = json!("");
        c["events"] = json!([event("invoke", "2026-01-01T02:00:00Z")]);
        capabilities(&mut c, now(), &HashSet::new());
        assert_eq!(c["items"][0]["care"]["kind"], "stale");
        assert_eq!(c["items"][0]["care"]["reusable"], false);
        assert_eq!(c["items"][0]["care"]["observed"], true);
        assert_eq!(c["items"][0]["care"]["use_sessions"], json!(["s"]));
    }
    #[test]
    fn scope_and_layer_limit_duplicate_matches_and_mutes_follow_the_exact_revision() {
        let a = json!({"id":"a","source_id":"codex","workspace":"one","layer":"project","content":"本项目归档前应当核对当前已确认的交付与来源。"});
        let mut d = json!({"feed_docs":[a,a,a,a,a]});
        d["feed_docs"][1]["id"] = json!("b");
        d["feed_docs"][2]["workspace"] = json!("two");
        d["feed_docs"][3]["layer"] = json!("other");
        d["feed_docs"][4]["truncated"] = json!(true);
        annotate(&mut d, now());
        assert_eq!(
            rows(&d["feed_docs"])
                .iter()
                .filter(|e| e["care"].is_object())
                .count(),
            1
        );
        assert_eq!(d["feed_docs"][1]["care"]["kind"], "duplicate");
        d["local"]["muted_care"] = json!([d["feed_docs"][1]["care"]["key"]]);
        annotate(&mut d, now());
        assert_eq!(d["feed_docs"][1]["care"]["muted"], true);
        d["feed_docs"][1]["flags"] = json!([{"kind":"conflict","line":1}]);
        annotate(&mut d, now());
        assert_eq!(d["feed_docs"][1]["care"]["muted"], false);
        assert_eq!(d["feed_docs"][1]["care"]["kind"], "conflict");
        d["feed_docs"][1]["content"] = json!("覆写后的新内容");
        d["feed_docs"][1]["flags"] = json!([]);
        annotate(&mut d, now());
        assert!(d["feed_docs"][1]["care"].is_null());
    }
}
