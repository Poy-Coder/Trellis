//! Read-only suggestions. The desktop owns scope, adjacency, identities,
//! display text and the link back to evidence. No model-authored text.
use crate::records::{rows, text};
use crate::{codex, memory_checks::Comparison, App};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashSet};
use trellis_local::evidence::{shortlist, Prior, Probe, Vote};
// Matches watchId in projectLinks.ts (UTF-16, including non-BMP names).
fn manually_tracked(d: &Value, id: &str) -> bool {
    let rules = rows(&d["local"]["tracking"]["rules"]);
    if rules.is_empty() {
        return false;
    }
    let (mut a, mut b) = (2166136261u32, 5381u32);
    for u in json!(["task", id]).to_string().encode_utf16() {
        a = (a ^ u as u32).wrapping_mul(16777619);
        b = b.wrapping_mul(33) ^ u as u32;
    }
    let key = format!("hint:{a:08x}{b:08x}");
    rules
        .iter()
        .any(|r| r["id"] == key && (!text(&r["target"]).is_empty() || r["state"] != "auto"))
}
fn blocked(d: &Value) -> HashSet<&str> {
    rows(&d["extracted"])
        .iter()
        .filter(|t| {
            let k = crate::identity::auto_id(t);
            t["agent"] == "codex"
                && (t["status"] == "hidden"
                    || t["blocked"] == true
                    || t["missing"] == true
                    || !t["continuation"].is_null()
                    || manually_tracked(d, &k)
                    || !d["local"]["flags"][&k].is_null()
                    || !d["local"]["pauses"][&k].is_null())
        })
        .map(|t| text(&t["session"]))
        .collect()
}
fn project(d: &Value, sid: &str) -> Result<Option<String>, ()> {
    let mut names = BTreeSet::new();
    for u in rows(&d["local"]["upkeep"]) {
        if u["kind"] == "project"
            && rows(&u["refs"])
                .iter()
                .any(|r| r["kind"] == "session" && r["agent"] == "codex" && r["id"] == sid)
        {
            if u["state"] != "active" || u["suggested"] == true {
                return Err(());
            }
            names.insert(text(&u["title"]));
        }
    }
    for t in rows(&d["hub"]["tasks"]) {
        let linked = rows(&d["local"]["links"])
            .iter()
            .any(|l| l["agent"] == "codex" && l["session"] == sid && l["task"] == t["id"]);
        if linked || (t["driver_agent"] == "codex" && t["session_ref"] == sid) {
            if t["blocked"] == true
                || manually_tracked(d, text(&t["id"]))
                || !d["local"]["flags"][text(&t["id"])].is_null()
                || !d["local"]["pauses"][text(&t["id"])].is_null()
            {
                return Err(());
            }
            if let Some(p) = rows(&d["hub"]["projects"])
                .iter()
                .find(|p| p["id"] == t["project_id"])
            {
                names.insert(text(&p["name"]));
            }
        }
    }
    names.remove("");
    if names.len() > 1 {
        return Err(());
    }
    Ok(names.first().map(|v| v.to_string()))
}
struct Turn {
    sid: String,
    at: i64,
    ordinal: usize,
    project: Option<String>,
    q: String,
}
struct Work {
    probe: Probe,
    idx: usize,
    ids: Vec<usize>,
}
fn history(d: &Value, since: i64) -> Option<Vec<Turn>> {
    let home = codex::codex_home().ok()?;
    let db = codex::database(&home, "state_").ok()??;
    let root = home.join("sessions");
    let blocked = blocked(d);
    let mut turns = vec![];
    let mut workspace = None;
    let mut budget = 160 * 1024 * 1024;
    for (s, path) in codex::from_db(&db)
        .ok()?
        .into_iter()
        .filter(|(s, _)| {
            !s.hints.child
                && !s.workspace.is_empty()
                && !blocked.contains(s.id.as_str())
                && rows(&d["sessions"]).iter().any(|v| {
                    v["agent"] == "codex" && v["id"] == s.id && v["workspace"] == s.workspace
                })
        })
        .take(24)
    {
        if workspace.as_ref().is_some_and(|w| w != &s.workspace) {
            continue;
        }
        if workspace.is_none()
            && chrono::DateTime::parse_from_rfc3339(&s.updated_at)
                .is_ok_and(|d| d.timestamp_millis() + 1000 < since)
        {
            continue;
        }
        let Ok(project) = project(d, &s.id) else {
            continue;
        };
        let events = codex::recognition_turns(&root, &path, &s.id, &mut budget);
        if workspace.is_none() {
            if !events.iter().any(|(t, q)| *t > since && q.is_some()) {
                continue;
            }
            workspace = Some(s.workspace);
        }
        for (ordinal, (at, q)) in events.into_iter().enumerate() {
            let Some(q) = q else { continue };
            turns.push(Turn {
                sid: s.id.clone(),
                at,
                ordinal,
                q,
                project: project.clone(),
            })
        }
    }
    turns.sort_by_key(|v| std::cmp::Reverse(v.at));
    Some(turns)
}
fn prepare(turns: &[Turn], since: i64) -> Vec<Work> {
    let mut out = vec![];
    for (idx, t) in turns
        .iter()
        .enumerate()
        .take_while(|(_, v)| v.at > since)
        .take(8)
    {
        let eligible: Vec<_> = turns
            .iter()
            .enumerate()
            .filter(|(_, v)| v.at < t.at && (t.project.is_none() || v.project == t.project))
            .take(96)
            .collect();
        let docs: Vec<_> = eligible.iter().map(|(_, v)| v.q.as_str()).collect();
        let adjacent = eligible
            .iter()
            .position(|(_, v)| v.sid == t.sid && t.ordinal + 1 == v.ordinal);
        let ids: Vec<_> = shortlist(&t.q, &docs, adjacent)
            .into_iter()
            .map(|i| eligible[i].0)
            .collect();
        if ids.is_empty() {
            continue;
        }
        let prior = ids
            .iter()
            .map(|&i| {
                let v = &turns[i];
                Prior {
                    text: v.q.clone(),
                    neighbor: v.sid == t.sid && t.ordinal + 1 == v.ordinal,
                    anchored: t.project.is_none() && (v.project.is_some() || v.sid != t.sid),
                }
            })
            .collect();
        out.push(Work {
            probe: Probe::Work {
                current: t.q.clone(),
                prior,
            },
            idx,
            ids,
        });
    }
    out
}
fn suggestion(w: &Work, v: &Vote, turns: &[Turn]) -> Option<Value> {
    if !v.valid(&w.probe) {
        return None;
    }
    let t = &turns[w.idx];
    let follow = v.follow.map(|i| &turns[w.ids[i]]);
    let project = v.project.map(|i| &turns[w.ids[i]]);
    if follow.is_none() && project.is_none() {
        return None;
    }
    if let (Some(a), Some(b)) = (follow, project) {
        if a.project.is_some() && a.project != b.project {
            return None;
        }
    }
    Some(json!({"sid":t.sid,"current":t.q,"at":t.at,
        "follow":follow.map(|v|json!({"sid":v.sid,"text":v.q,"at":v.at})),
        "project":project.map(|v|json!({"sid":v.sid,"text":v.q,"at":v.at,"name":v.project.as_deref().unwrap_or("此前会话中的同一项目")}))}))
}
pub fn annotate(app: &App, d: &mut Value, rules: Vec<Comparison>) {
    let grant = &d["hub"]["recognition"];
    let Some(since) = grant["since"].as_i64() else {
        return;
    };
    let since = (since + 1) * 1000 - 1;
    let turns = history(d, since).unwrap_or_default();
    let work = prepare(&turns, since);
    let mut probes: Vec<_> = rules
        .iter()
        .take(if work.is_empty() { 6 } else { 2 })
        .map(|r| &r.probe)
        .collect();
    let offset = probes.len();
    for w in work.iter().take(6 - offset) {
        probes.push(&w.probe);
        if json!(probes).to_string().len() > 7600 {
            probes.pop();
            break;
        }
    }
    if probes.is_empty() {
        return;
    }
    let Ok(result) = app.hub_request(
        "work-methods",
        Some(&json!({"action":"recognize","grant":grant,"cases":probes})),
    ) else {
        return;
    };
    let mut suggestions = vec![];
    for (i, (value, p)) in rows(&result).iter().zip(probes).enumerate() {
        let Ok(v) = serde_json::from_value::<Vote>(value.clone()) else {
            continue;
        };
        if !v.valid(p) {
            continue;
        }
        if i < offset {
            if v.conflict {
                rules[i].flag(d)
            }
        } else if let Some(hint) = suggestion(&work[i - offset], &v, &turns) {
            suggestions.push(hint)
        }
    }
    d["relations"] = json!(suggestions);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manual_projects_and_time_are_hard_boundaries() {
        let mut turns = vec![];
        for (ordinal, project) in [Some("甲"), Some("乙"), Some("甲"), None]
            .into_iter()
            .enumerate()
        {
            turns.push(Turn {
                sid: "s".into(),
                at: 100 - ordinal as i64,
                q: "核对星河报表".into(),
                ordinal,
                project: project.map(str::to_owned),
            })
        }
        let work = prepare(&turns, 99);
        assert_eq!(work.len(), 1);
        assert_eq!(work[0].ids, vec![2]);
        assert!(suggestion(
            &work[0],
            &Vote {
                project: Some(0),
                ..Vote::default()
            },
            &turns
        )
        .is_none());
        turns[0].project = None;
        let work = prepare(&turns, 99);
        assert!(suggestion(
            &work[0],
            &Vote {
                follow: Some(0),
                project: Some(1),
                conflict: false
            },
            &turns
        )
        .is_none());
        assert!(suggestion(
            &work[0],
            &Vote {
                project: Some(0),
                ..Vote::default()
            },
            &turns
        )
        .is_some());
        assert!(prepare(&turns, 100).is_empty());
    }
}
