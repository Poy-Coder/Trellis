//! Readers establish authorship and turn boundaries only. Subject matter
//! and the extraction algorithm are independent of the source client.
use super::*;
use crate::follow::{items, stamp, text};
use std::collections::HashSet;
use trellis_local::experience::Lesson;

#[derive(Default)]
struct Turns {
    seen: usize,
    cards: Vec<Lesson>,
}
impl Turns {
    fn pair(&mut self, u: &str, a: &str) {
        if u.trim().is_empty() || a.trim().is_empty() || self.seen >= 48 {
            return;
        }
        self.seen += 1;
        if let Some(card) = Lesson::extract(u, a) {
            if !self.cards.contains(&card) {
                self.cards.push(card);
            }
        }
    }
    fn adjacent(&mut self, rows: Vec<(bool, String)>) {
        // A missing or filtered request must break the chain.
        for pair in rows.windows(2).rev() {
            if pair[0].0 && !pair[1].0 {
                self.pair(&pair[0].1, &pair[1].1);
            }
        }
    }
}
impl PublicText for Turns {
    fn add(&mut self, _: Speaker, _: &str) {}
    fn outline(&mut self, u: Option<&str>, a: Option<&str>) {
        if let (Some(u), Some(a)) = (u, a) {
            self.pair(u, a);
        }
    }
}

#[derive(Default)]
struct PublicBlocks(HashMap<String, (Speaker, String)>);
impl PublicText for PublicBlocks {
    fn add(&mut self, _: Speaker, _: &str) {}
    fn identified(&mut self, id: &str, who: Speaker, s: &str) {
        let (_, body) = self.0.entry(id.to_string()).or_insert((who, String::new()));
        if !body.is_empty() {
            body.push('\n')
        }
        body.push_str(s);
    }
}
fn myagents_turns(data: &[u8], id: &str, out: &mut Turns) {
    let mut lines = data.split(|b| *b == b'\n').filter(|l| !l.is_empty());
    let Some(head) = lines
        .next()
        .and_then(|l| storage::decode_json::<Value>(l).ok())
    else {
        return;
    };
    if head["sessionId"] != id || head["version"] != 2 || head["kind"] != "session-transcript" {
        return;
    }
    let Some(mut revision) = head["baseRevision"].as_i64() else {
        return;
    };
    let mut roots = HashMap::new();
    let mut owners = HashMap::new();
    let mut answers = vec![];
    let mut unique = HashSet::new();
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Op<'a> {
        kind: &'a str,
        turn: Option<&'a RawValue>,
        message: Option<&'a RawValue>,
        subagent_tool_id: Option<&'a RawValue>,
    }
    #[derive(Deserialize)]
    struct Batch<'a> {
        #[serde(rename = "fromRevision")]
        first: i64,
        revision: i64,
        #[serde(borrow)]
        operations: Vec<Op<'a>>,
    }
    #[derive(Deserialize)]
    struct Row<'a> {
        #[serde(borrow)]
        batch: Batch<'a>,
    }
    for line in lines {
        let Ok(row) = storage::decode_json::<Row>(line) else {
            return;
        };
        let b = row.batch;
        if revision.checked_add(1) != Some(b.first) || b.revision < b.first {
            return;
        }
        revision = b.revision;
        for op in b.operations {
            if op.subagent_tool_id.is_some() {
                continue;
            }
            if op.kind == "turn-update" {
                let Some(t) = op
                    .turn
                    .and_then(|r| serde_json::from_str::<Value>(r.get()).ok())
                else {
                    return;
                };
                let (Some(tid), Some(uid)) = (t["id"].as_str(), t["rootUserMessageId"].as_str())
                else {
                    return;
                };
                roots.insert(tid.to_owned(), (uid.to_owned(), t["status"] == "complete"));
            } else if op.kind == "message-create" {
                let Some(m) = op
                    .message
                    .and_then(|r| serde_json::from_str::<Value>(r.get()).ok())
                else {
                    return;
                };
                let (Some(tid), Some(mid)) = (m["turnId"].as_str(), m["id"].as_str()) else {
                    return;
                };
                if !unique.insert(mid.to_string()) {
                    return;
                }
                if m["role"] == "user" {
                    owners.insert(mid.to_string(), tid.to_string());
                }
                if m["role"] == "assistant" {
                    answers.push((tid.to_string(), mid.to_string()));
                }
            }
        }
    }
    let mut blocks = PublicBlocks::default();
    myagent_events(data, &mut blocks);
    let mut used = HashSet::new();
    for (tid, aid) in answers.iter().rev() {
        if !used.insert(tid) {
            continue;
        }
        let Some((uid, true)) = roots.get(tid) else {
            continue;
        };
        if owners.get(uid) != Some(tid) {
            continue;
        }
        if let (Some((User, u)), Some((Assistant, a))) = (blocks.0.get(uid), blocks.0.get(aid)) {
            out.pair(u, a);
        }
    }
}
fn codex_turns(data: &[u8], id: &str, out: &mut Turns) {
    // Only final answers, never progress messages, tool output or role-like
    // text from response_item. A join requires the same explicit turn ID.
    let mut users = HashMap::<String, String>::new();
    let mut answers = HashMap::<String, String>::new();
    let mut ends = vec![];
    let mut current = String::new();
    for line in data.split(|b| *b == b'\n') {
        if line.len() > 512 * 1024 || !line.windows(9).any(|w| w == b"event_msg") {
            continue;
        }
        let Ok(record) = storage::decode_json::<Event>(line) else {
            continue;
        };
        if record.kind != "event_msg" || record.thread_id.is_some_and(|t| t != id) {
            continue;
        }
        let Some(raw) = record.payload else { continue };
        let Ok(p) = serde_json::from_str::<Value>(raw.get()) else {
            continue;
        };
        let item = &p["item"];
        if [&p, item].iter().any(|v| {
            v["thread_id"]
                .as_str()
                .or(v["threadId"].as_str())
                .is_some_and(|s| s != id)
        }) {
            continue;
        }
        let kind = text(&p["type"]);
        let tid = p["turn_id"].as_str().or(p["turnId"].as_str());
        if matches!(kind, "task_started" | "turn_started") {
            current = tid.unwrap_or_default().to_string();
            continue;
        }
        let key = tid.unwrap_or(&current).to_owned();
        if key.is_empty() {
            continue;
        }
        match kind {
            "user_message" => {
                users.insert(key, text(&p["message"]).to_owned());
            }
            "item_completed" => {
                let s = items(&item["content"])
                    .iter()
                    .filter(|part| matches!(text(&part["type"]), "Text" | "text"))
                    .map(|part| text(&part["text"]))
                    .collect::<Vec<_>>()
                    .join("\n");
                match text(&item["type"]) {
                    "UserMessage" => {
                        users.insert(key, s);
                    }
                    "AgentMessage" if item["phase"] == "final_answer" => {
                        answers.insert(key, s);
                    }
                    _ => {}
                }
            }
            "agent_message" if p["phase"] == "final_answer" => {
                answers.insert(key, text(&p["message"]).to_owned());
            }
            "turn_complete" | "task_complete" => {
                if let Some(a) = p["last_agent_message"].as_str() {
                    answers.insert(key.clone(), a.to_string());
                }
                if let (Some(u), Some(a)) = (users.remove(&key), answers.remove(&key)) {
                    ends.push((u, a));
                }
                current.clear();
            }
            "turn_aborted" | "turn_failed" | "error" => {
                users.remove(&key);
                answers.remove(&key);
                current.clear();
            }
            _ => {}
        }
    }
    for (u, a) in ends.iter().rev() {
        out.pair(u, a);
    }
}
#[cfg(test)]
pub(crate) fn check_later_requests(d: &Value, blocked: &HashSet<(&str, &str)>, material: &[Value]) {
    let Some(path) = std::env::var_os("TRELLIS_METHOD_CASES") else {
        return;
    };
    let samples: Vec<Value> = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let mut keywords = vec![];
    for sample in &samples {
        let anchor = text(&sample["anchor"]);
        if anchor.is_empty() {
            continue;
        }
        let Some(day) = material
            .iter()
            .filter(|r| r["kind"] == "lesson" && text(&r["facts"]["evidence"]).contains(anchor))
            .map(|r| text(&r["day"]))
            .filter(|s| s.len() == 10)
            .max()
        else {
            continue;
        };
        keywords.push((day, text(&sample["recipe"]["keyword"])));
    }
    // Use only dated public user events after the source session's last
    // update day. No titles, same-day evidence, answers, tool text or model.
    let Some((root, files)) = index_codex() else {
        return;
    };
    let (mut sessions, mut requests, mut later, mut matches) = (0, 0, 0, 0);
    for s in items(&d["sessions"])
        .iter()
        .filter(|s| s["agent"] == "codex")
    {
        let id = text(&s["id"]);
        if blocked.contains(&("codex", id)) {
            continue;
        }
        let Some(file) = files.get(id) else { continue };
        let Some(bytes) = codex::rollout_tail(&root, file, id, 4 * 1024 * 1024) else {
            continue;
        };
        sessions += 1;
        let mut seen = HashSet::new();
        for line in bytes.split(|b| *b == b'\n') {
            if line.len() > 512 * 1024 || !line.windows(9).any(|b| b == b"event_msg") {
                continue;
            }
            let Ok(r) = storage::decode_json::<Event>(line) else {
                continue;
            };
            if r.kind != "event_msg" || r.thread_id.is_some_and(|t| t != id) {
                continue;
            }
            let Some(at) = r
                .timestamp
                .and_then(|v| chrono::DateTime::parse_from_rfc3339(v).ok())
            else {
                continue;
            };
            let Some(p) = r
                .payload
                .and_then(|v| serde_json::from_str::<Value>(v.get()).ok())
            else {
                continue;
            };
            let item = &p["item"];
            if [&p, item].iter().any(|v| {
                v["thread_id"]
                    .as_str()
                    .or(v["threadId"].as_str())
                    .is_some_and(|t| t != id)
            }) {
                continue;
            }
            let raw = match text(&p["type"]) {
                "user_message" => text(&p["message"]).to_owned(),
                "item_completed" if item["type"] == "UserMessage" => items(&item["content"])
                    .iter()
                    .filter(|part| matches!(text(&part["type"]), "Text" | "text"))
                    .map(|part| text(&part["text"]))
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => continue,
            };
            let q = raw.trim();
            if !trellis_local::experience::safe_excerpt(q)
                || !seen.insert((at.date_naive(), q.to_owned()))
            {
                continue;
            }
            requests += 1;
            let day = at.date_naive().to_string();
            let candidates: Vec<_> = keywords
                .iter()
                .filter(|(date, _)| *date < day.as_str())
                .map(|(_, key)| key.to_string())
                .collect();
            if candidates.is_empty() {
                continue;
            }
            later += 1;
            if candidates.iter().any(|k| q.contains(k))
                || trellis_local::association::suggest(q, &candidates).is_some()
            {
                matches += 1;
            }
        }
    }
    println!("chronological materials={} sessions={sessions} safe_requests={requests} later_requests={later} matched_requests={matches}",keywords.len());
}
fn index_codex() -> Option<(std::path::PathBuf, HashMap<String, String>)> {
    let home = codex::codex_home().ok()?;
    let root = home.join("sessions");
    if !regular_path(&home, true) || !regular_path(&root, true) {
        return None;
    }
    let db = codex::database(&home, "state_").ok()??;
    let ids = codex::from_db(&db)
        .ok()?
        .into_iter()
        .filter(|(s, _)| !s.hints.child)
        .map(|(s, p)| (s.id, p))
        .collect();
    Some((root, ids))
}
pub(crate) fn collect(d: &Value, scopes: &[Value], blocked: &HashSet<(&str, &str)>) -> Vec<Value> {
    let allowed = |agent: &str| {
        scopes.iter().any(|p| {
            p["extract"] == true
                && p["reuse"] == true
                && (p["scope"] == "shared" || p["scope"] == "own" && p["agent"] == agent)
        })
    };
    let mut sessions: Vec<_> = items(&d["sessions"])
        .iter()
        .filter(|s| {
            let (a, id) = (text(&s["agent"]), text(&s["id"]));
            allowed(a)
                && !blocked.contains(&(a, id))
                && !id.is_empty()
                && id.len() <= 256
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                && !crate::records::is_task_reference(s)
        })
        .collect();
    sessions.sort_by_cached_key(|s| std::cmp::Reverse(stamp(&s["updated_at"])));
    let has = |a: &str| sessions.iter().any(|s| s["agent"] == a);
    let cx = has("codex").then(index_codex).flatten();
    let my = has("myagents").then(MyAgentIndex::for_reuse).flatten();
    let mut counts = HashMap::new();
    let mut my_budget = 96 * 1024 * 1024;
    const MY_LIMIT: u64 = 8 * 1024 * 1024;
    let mut results = vec![];
    let mut seen = HashSet::new();
    for s in sessions {
        let (a, id) = (text(&s["agent"]), text(&s["id"]));
        let n = counts.entry(a).or_insert(0);
        if *n >= 40 {
            continue;
        }
        let mut turns = Turns::default();
        match a {
            "codex" => {
                let Some((root, paths)) = &cx else { continue };
                let Some(path) = paths.get(id) else { continue };
                *n += 1;
                let Some((total, cards)) =
                    crate::file_cache::read(std::path::Path::new(path), "lesson-cx", id, || {
                        let data = codex::rollout_tail(root, path, id, 4 * 1024 * 1024)?;
                        let mut t = Turns::default();
                        codex_turns(&data, id, &mut t);
                        Some((t.seen, t.cards))
                    })
                else {
                    continue;
                };
                turns = Turns { seen: total, cards };
            }
            "myagents" => {
                let Some(index) = &my else { continue };
                if index.access(id) != Access::Desktop {
                    continue;
                }
                let path = index.root.join(format!("{id}.jsonl"));
                let Some(size) = path
                    .metadata()
                    .ok()
                    .map(|m| m.len())
                    .filter(|&n| n <= MY_LIMIT && n <= my_budget)
                else {
                    continue;
                };
                my_budget -= size;
                *n += 1;
                let Some((total, cards)) = crate::file_cache::read(&path, "lesson-my", id, || {
                    let mut data = vec![];
                    myagents::open_v2(&index.root, id)?
                        .take(MY_LIMIT + 1)
                        .read_to_end(&mut data)
                        .ok()?;
                    if data.len() as u64 != size {
                        return None;
                    }
                    let mut t = Turns::default();
                    myagents_turns(&data, id, &mut t);
                    Some((t.seen, t.cards))
                }) else {
                    continue;
                };
                turns = Turns { seen: total, cards };
            }
            "dsh" => {
                *n += 1;
                read_dsh(id, &mut turns);
            }
            "claude-code" => {
                *n += 1;
                turns.adjacent(
                    crate::claude::review_lines(id)
                        .into_iter()
                        .map(|(u, t, _)| (u, t))
                        .collect(),
                );
            }
            "workbuddy" => {
                *n += 1;
                turns.adjacent(crate::workbuddy::lesson_messages(id));
            }
            "doubao" => {
                *n += 1;
                turns.adjacent(crate::doubao::lesson_messages(id));
            }
            _ => continue,
        }
        let day = chrono::DateTime::parse_from_rfc3339(text(&s["updated_at"]))
            .map(|t| t.date_naive().to_string())
            .unwrap_or_default();
        let mut rows = vec![];
        for card in turns.cards.into_iter().take(4) {
            let facts = json!(card);
            let entry = crate::delegation::hash(json!(["lesson", a, id, facts]));
            if seen.insert((a, crate::delegation::hash(facts.clone()))) {
                rows.push(json!({"entry":entry,"source":a,"kind":"lesson","caption":card.request,"facts":facts,"day":day}));
            }
        }
        results.push(json!({"source":a,"pairs":turns.seen,"rows":rows}));
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn join_only_completed_matching_turns() {
        let run = |tid: &str, phase: &str, end: &str| {
            let events = [
                json!({"type":"user_message","turn_id":"x","message":"核对不同单位的报价"}),
                json!({"type":"agent_message","turn_id":tid,"phase":phase,"message":"已将各家报价统一换算成相同单位。复核后各项小计和总价一致。"}),
                json!({"type":end,"turn_id":"x"}),
            ];
            let data = events
                .into_iter()
                .map(|p| json!({"type":"event_msg","payload":p}).to_string())
                .collect::<Vec<_>>()
                .join("\n");
            let mut t = Turns::default();
            codex_turns(data.as_bytes(), "s", &mut t);
            t.cards.len()
        };
        assert_eq!(run("x", "final_answer", "task_complete"), 1);
        assert_eq!(run("x", "commentary", "task_complete"), 0);
        assert_eq!(run("z", "final_answer", "task_complete"), 0);
        assert_eq!(run("x", "final_answer", "turn_aborted"), 0);
    }
}
