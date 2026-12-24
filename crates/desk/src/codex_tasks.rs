//! Keep independent requests across turns, even when the same thread has
//! a goal or a plan. A completed chat turn never marks a request as done.
use super::{codex_home, database, tail, Session, EVENT_LIMIT, LIMIT};
use crate::{
    extract::{request_titles, Scopes},
    project_scope::Scope,
    Extracted,
};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{value::RawValue, Value};

const MIB: u64 = 1024 * 1024;
// Preserve a tail for every selected session (20 MiB in total). Spend at
// most another 44 MiB on long user threads, newest first. A single turn's
// tool output can exceed the original 1 MiB and bury the request entirely.
const EXTRA_BYTES: u64 = 44 * MIB;
const REQUEST_LIMIT: usize = 48;

#[path = "work_signals.rs"]
mod signals;
pub(crate) type WorkSignals = std::collections::BTreeMap<String, Vec<signals::Signal>>;

fn task_tail(
    file: &mut std::fs::File,
    rank: usize,
    child: bool,
    extra: &mut u64,
) -> Option<Vec<u8>> {
    let (base, cap) = if rank < 10 {
        (MIB, 16 * MIB)
    } else {
        (MIB / 4, MIB)
    };
    let mut limit = base;
    if !child && *extra > 0 {
        let size = file.metadata().ok()?.len();
        let more = size.min(cap).saturating_sub(base).min(*extra);
        *extra -= more;
        limit += more;
    }
    tail(file, limit).ok()
}

// A turn_complete is already a stable boundary. Waiting another 15 minutes
// hid earlier checks immediately after delivery on large threads.
fn history_ready(s: &Session, now: i64) -> bool {
    !s.hints.child
        && !matches!(s.state.as_str(), "waiting" | "active")
        && (s.state == "done"
            || DateTime::parse_from_rfc3339(&s.updated_at).is_ok_and(|t| now - t.timestamp() > 900))
}

pub(crate) fn tasks(
    sessions: &[Session],
    signals: &mut WorkSignals,
    scopes: &mut Scopes,
) -> Vec<Extracted> {
    let mut selected: Vec<_> = sessions
        .iter()
        .filter(|s| s.agent == "codex" && s.hints.routine.is_none())
        .collect();
    if selected.is_empty() {
        return vec![];
    }
    // The caller can pass sessions from several sources in arbitrary order.
    selected.sort_by_key(|s| (s.hints.child, std::cmp::Reverse(&s.updated_at)));
    let Ok(home) = codex_home() else {
        return vec![];
    };
    let Ok(Some(index)) = database(&home, "state_") else {
        return vec![];
    };
    let goals = database(&home, "goals_").ok().flatten();
    let root = home.join("sessions");
    let mut out = Vec::new();
    let mut extra = EXTRA_BYTES;
    // A long finished run may have megabytes of build output after the last
    // human instruction. Reuse the stamped cache, and never reread this larger
    // window on every heartbeat of an active client.
    let mut history_budget = 256 * MIB;
    let Ok(mut query) = thread_query(&index) else {
        return out;
    };
    for (i, s) in selected.into_iter().take(LIMIT).enumerate() {
        let child = s.hints.child;
        let Ok((path, first)) = query.query_row(rusqlite::params![s.id, !child], |row| {
            let path = row.get::<_, String>(0).unwrap_or_default();
            Ok((path, first_requests(row, s)))
        }) else {
            continue;
        };
        let mut batch = Batch::default();
        if i < EVENT_LIMIT {
            if let Some(file) = super::rollout_path(&root, &path, &s.id) {
                let history_limit = if history_ready(s, Utc::now().timestamp()) {
                    let take = file
                        .metadata()
                        .map_or(0, |m| m.len())
                        .min(80 * MIB)
                        .min(history_budget);
                    history_budget -= take;
                    take
                } else {
                    0
                };
                let before_extra = extra;
                if let Some(result) = crate::file_cache::timed(
                    &file,
                    "codex-tasks",
                    (&s.id, &s.state, &s.updated_at, i, child, extra),
                    || {
                        let mut remaining = extra;
                        let mut f = trellis_local::storage::open_regular(&file).ok()?;
                        let bytes = task_tail(&mut f, i, child, &mut remaining)?;
                        Some((events(s, &bytes), remaining))
                    },
                    |_| crate::file_cache::session_lifetime(s),
                ) {
                    (batch, extra) = result;
                }
                // The larger window already includes the current tail. Parse it
                // as one chronological batch so task identities, rollback and
                // turn/checklist boundaries remain coherent. Do not merge an
                // older set of guessed tasks into a newer set.
                let history = crate::file_cache::cached::<(u64, Batch)>(
                    &file, "codex-history", (&s.id, &s.state)
                );
                let normal_limit = (if i < 10 { MIB } else { MIB / 4 })
                    + before_extra.saturating_sub(extra);
                let prior_limit = history.as_ref().map_or(0, |(n, _)| *n);
                if let Some((_, previous)) = history.filter(|(n, _)| *n >= normal_limit) {
                    batch = previous;
                }
                if history_limit > normal_limit && history_limit > prior_limit {
                    crate::file_cache::discard(&file, "codex-history");
                    if let Some((_, complete)) = crate::file_cache::read(
                        &file,
                        "codex-history",
                        (&s.id, &s.state),
                        || {
                            let mut f = trellis_local::storage::open_regular(&file).ok()?;
                            let bytes = tail(&mut f, history_limit).ok()?;
                            Some((history_limit, events(s, &bytes)))
                        },
                    ) {
                        batch = complete;
                    }
                }
            }
        }
        if let Some(db) = goals.as_ref() {
            // The current row overrides historical events, including a cleared goal.
            batch.goal = indexed_goal(db, s);
        }
        if !child {
            batch.add_first(first.unwrap_or_default());
            batch.mark_unfinished(s);
            batch.merge_topics();
            if !batch.scope.is_empty() || !batch.outline.empty() {
                scopes.insert(s.id.clone(), (batch.scope, batch.outline));
            }
            if !batch.signals.is_empty() {
                signals.insert(s.id.clone(), batch.signals);
            }
            out.extend(batch.requests);
        }
        out.extend(batch.goal);
        out.extend(batch.steps);
    }
    out
}

fn task(s: &Session, kind: &str, name: &str, status: &str, at: DateTime<Utc>) -> Option<Extracted> {
    let title: String = name
        .trim()
        .lines()
        .next()?
        .trim()
        .chars()
        .take(120)
        .collect();
    if title.is_empty() || !crate::extract::safe_text(name) || title.contains("://") {
        return None;
    }
    // The same checklist item keeps its identity across updates and reordering.
    // Never include a raw title or user prompt in the key.
    Some(Extracted {
        agent: "codex".into(),
        session: s.id.clone(),
        key: format!("{kind}-{:016x}", crate::identity::bytes(&title)),
        title,
        status: status.into(),
        blocked: false,
        source: match kind {
            "goal" => "会话目标",
            "plan" => "执行计划",
            _ => "用户请求",
        }
        .into(),
        updated_at: at.to_rfc3339_opts(SecondsFormat::Millis, true),
        topic_order: if kind == "request" {
            at.timestamp_millis().max(1) as u64
        } else {
            0
        },
    })
}

fn goal(s: &Session, title: &str, state: &str, at: DateTime<Utc>) -> Option<Extracted> {
    let (status, blocked) = match state {
        "complete" => ("done", false),
        "active" => ("doing", false),

        "blocked" | "usage_limited" | "budget_limited" | "usageLimited" | "budgetLimited" => {
            ("doing", true)
        }
        other => (crate::lifecycle::explicit_state(other)?, false),
    };
    let mut row = task(s, "goal", title, status, at)?;
    row.blocked = blocked;
    Some(row)
}

fn indexed_goal(db: &Connection, s: &Session) -> Option<Extracted> {
    let sql = "SELECT substr(objective,1,256), status, updated_at_ms FROM thread_goals WHERE thread_id=?1";
    let (title, state, updated): (String, String, i64) = db
        .prepare_cached(sql)
        .ok()?
        .query_row([&s.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .ok()?;
    goal(s, &title, &state, DateTime::from_timestamp_millis(updated)?)
}

fn thread_query(db: &Connection) -> anyhow::Result<rusqlite::Statement<'_>> {
    let fields = super::thread_columns(db)?;
    let visible = fields.visible();
    let path = fields.optional("rollout_path");
    let first = fields.optional("first_user_message");
    let created = super::thread_stamp(&fields, "created_at_ms", "created_at");
    Ok(db.prepare(&format!(
        "SELECT {path}, CASE WHEN ?2 THEN substr({first},1,512) END, {created}
          FROM threads WHERE id=?1 AND {visible}"
    ))?)
}

fn first_requests(row: &rusqlite::Row<'_>, s: &Session) -> Option<Vec<Extracted>> {
    let text: String = row.get(1).ok()?;
    let at = DateTime::from_timestamp_millis(row.get(2).ok()?)?;
    Some(
        request_titles(&local_request(request_body(&text)?))
            .into_iter()
            .filter_map(|title| task(s, "request", &title, "", at))
            .collect(),
    )
}

#[derive(Default, Clone, serde::Serialize)]
struct Batch {
    #[serde(skip)]
    outline: crate::project_outline::Outline,
    scope: Scope,
    signals: Vec<signals::Signal>,
    steps: Vec<Extracted>,
    goal: Option<Extracted>,
    requests: Vec<Extracted>,
    progress: Option<Progress>,
    // The latest direct request in the open turn, or the single request
    // referred to by an explicit "continue" in a subsequent turn.
    current: Option<std::ops::Range<usize>>,
    planned: bool,
    // Only a sole request immediately before the latest complete plan
    // in the same turn can be represented by a differently worded step.
    completed_by_plan: bool,
}

#[derive(Clone, serde::Serialize)]
struct Progress {
    status: &'static str,
    source: &'static str,
    blocked: bool,
    at: DateTime<Utc>,
}

impl Progress {
    fn from_turn(turn: &super::Turn<'_>) -> Option<Self> {
        let (status, source, blocked) = match turn.state {
            "active" => ("doing", "本轮执行中", false),
            "waiting" => ("doing", "等待输入", true),
            "failed" => ("todo", "本轮失败", true),
            "idle" => ("todo", "本轮中断", false),
            _ => return None,
        };
        Some(Self {
            status,
            source,
            blocked,
            at: turn.at,
        })
    }
}

impl Batch {
    fn add_first(&mut self, first: Vec<Extracted>) {
        // Imported databases can have a creation stamp later than the
        // recorded turns. The index fallback cannot outrank a real request.
        let first_event = self.requests.iter().map(|r| r.topic_order).min();
        for mut row in first {
            if let Some(order) = first_event {
                row.topic_order = row.topic_order.min(order.saturating_sub(1));
            }
            if self.requests.iter().all(|r| r.key != row.key) {
                self.requests.push(row);
            }
        }
    }

    // A matching goal or plan supplies the status and stable task key. Its
    // update time is not evidence that the user just changed the subject.
    fn merge_topics(&mut self) {
        let structured = self.goal.iter_mut().chain(&mut self.steps);
        let mut matched = std::collections::HashSet::new();
        for row in structured {
            if let Some(request) = self
                .requests
                .iter()
                .find(|r| r.title == row.title && r.updated_at <= row.updated_at)
            {
                row.topic_order = request.topic_order;
                matched.insert(request.key.clone());
            }
        }
        // Only a single-topic conversation can safely use a differently
        // worded plan as a fallback. Later updates may refer to an old topic.
        if self.completed_by_plan
            && self.requests.len() == 1
            && self.goal.is_none()
            && self
                .steps
                .iter()
                .all(|step| step.topic_order == 0 && step.status == "done")
        {
            if let Some(step) = self.steps.first_mut() {
                step.topic_order = self.requests.remove(0).topic_order;
            }
        }
        self.requests.retain(|r| !matched.contains(&r.key));
    }

    fn mark_unfinished(&mut self, s: &Session) {
        let Some(p) = self.progress.take() else {
            return;
        };
        let structured = || self.goal.iter().chain(&self.steps);
        if let Some(range) = self.current.take().filter(|r| !r.is_empty()) {
            let stamp = p.at.to_rfc3339_opts(SecondsFormat::Millis, true);
            for task in &mut self.requests[range] {
                // An unrelated older goal can still be active. Its status
                // says nothing about the request made in this turn.
                if self.planned
                    || structured().any(|t| t.updated_at > task.updated_at || t.title == task.title)
                {
                    continue;
                }
                task.status = p.status.into();
                task.source = p.source.into();
                task.blocked = p.blocked;
                if stamp > task.updated_at {
                    task.updated_at = stamp.clone();
                }
            }
            return;
        }
        if structured().next().is_some() {
            return;
        }
        // The prompt can be a short follow-up or outside the bounded tail.
        // Keep a single resumable thread instead of promoting old requests.
        let title = "未结束的 Codex 会话";
        if (!self.requests.is_empty() && p.status == "doing" && !p.blocked)
            || self.requests.iter().any(|r| r.title == title)
        {
            return;
        }
        if let Some(mut row) = task(s, "turn", title, p.status, p.at) {
            row.key = "session-title".into();
            row.source = p.source.into();
            row.blocked = p.blocked;
            self.requests.push(row);
        }
    }
}

#[derive(Deserialize)]
struct Record<'a> {
    #[serde(deserialize_with = "crate::source_time::required")]
    timestamp: DateTime<Utc>,
    #[serde(rename = "type")]
    kind: &'a str,
    role: Option<&'a RawValue>,
    #[serde(alias = "threadId")]
    thread_id: Option<&'a str>,
    #[serde(borrow)]
    payload: &'a RawValue,
}

#[derive(Deserialize)]
struct Header<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    name: Option<&'a str>,
    #[serde(alias = "threadId")]
    thread_id: Option<&'a str>,
    #[serde(alias = "turnId")]
    turn_id: Option<&'a str>,
    #[serde(borrow)]
    item: Option<Item<'a>>,
}

#[derive(Deserialize)]
struct Item<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(alias = "threadId")]
    thread_id: Option<&'a str>,
}

// Ignore image data and file metadata. Only the public text parts of a
// verified UserMessage can be passed to the ordinary request filters.
fn user_text(raw: &str, legacy: bool) -> Option<String> {
    user_request(raw, legacy, None)
}

fn user_request(
    raw: &str,
    legacy: bool,
    scope: Option<(&mut Scope, &mut crate::project_outline::Outline, i64)>,
) -> Option<String> {
    #[derive(Deserialize)]
    struct Message {
        message: Option<String>,
        item: Option<Content>,
        role: Option<Value>,
    }
    #[derive(Deserialize)]
    struct Content {
        content: Vec<Part>,
        role: Option<Value>,
    }
    #[derive(Deserialize)]
    struct Part {
        #[serde(rename = "type")]
        kind: String,
        text: Option<String>,
        role: Option<Value>,
    }
    let message = serde_json::from_str::<Message>(raw).ok()?;
    // A contradictory role or mixed item must not supply a directory. Keep
    // the existing display extraction of text parts unchanged.
    let user = |role: &Option<Value>| role.as_ref().is_none_or(|v| v == "user");
    let mut plain = user(&message.role);
    let text = if legacy {
        plain &= message.item.is_none();
        message.message?
    } else {
        let item = message.item?;
        plain &= message.message.is_none()
            && user(&item.role)
            && matches!(&item.content[..], [p] if matches!(p.kind.as_str(), "text" | "Text") && user(&p.role));
        item.content
            .into_iter()
            .filter(|part| matches!(part.kind.as_str(), "text" | "Text"))
            .filter_map(|part| part.text)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let body = request_body(&text)?;
    if let Some((scope, outline, at)) = scope.filter(|_| plain) {
        scope.observe(body);
        // Keep the local evidence and constraints, but omit URLs entirely.
        outline.earlier_at(&local_request(body), at);
    }
    Some(body.to_owned())
}

// Only for local display of verified user records, never for permission or
// model input. Redact the entire URL (including query, fragment, credentials,
// host and path). Preserve natural-language punctuation and reject other
// sensitive material through the existing request filters.
fn local_request(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((at, _)) = rest
        .match_indices("://")
        .find(|(at, _)| {
            let left = rest[..*at].to_ascii_lowercase();
            left.ends_with("https") || left.ends_with("http")
        })
    {
        let scheme = if rest[..at].to_ascii_lowercase().ends_with("https") { 5 } else { 4 };
        let start = at - scheme;
        out.push_str(&rest[..start]);
        let tail = &rest[at + 3..];
        let len = tail.find(|c: char| c.is_whitespace() || "，。；！？、）】》".contains(c))
            .unwrap_or(tail.len());
        out.push_str("〔链接已省略〕");
        rest = &tail[len..];
    }
    out.push_str(rest);
    out
}

fn request_body(text: &str) -> Option<&str> {
    let mut body = text.trim();
    if let Some(files) = body.strip_prefix("# Files mentioned by the user:") {
        body = files
            .split_once("\n## My request:")
            .or_else(|| files.split_once("\n# My request for Codex:"))?
            .1
            .trim();
    }
    (body.len() <= 4096).then_some(body)
}

// Read only after separate desktop opt-in. Keep a gap for filtered turns so
// a pronoun cannot be resolved against a non-adjacent request.
pub(crate) fn recognition_turns(
    root: &std::path::Path,
    path: &str,
    id: &str,
    budget: &mut u64,
) -> Vec<(i64, Option<String>)> {
    let Some(file) = super::rollout_path(root, path, id) else {
        return vec![];
    };
    let size = file
        .metadata()
        .map_or(0, |m| m.len())
        .min(64 * MIB)
        .min(*budget);
    *budget -= size;
    if size == 0 {
        return vec![];
    }
    crate::file_cache::read(&file, "recognition-turns", (id, size), || {
        let bytes = super::rollout_tail(root, path, id, size)?;
        Some(read_turns(&bytes, id))
    })
    .unwrap_or_default()
}
fn read_turns(bytes: &[u8], id: &str) -> Vec<(i64, Option<String>)> {
    let mut out = vec![];
    let mut seen = std::collections::HashSet::new();
    for line in bytes.rsplit(|&v| v == b'\n') {
        if out.len() >= 48 {
            break;
        }
        if line.len() > 512 * 1024 {
            if line[..256].windows(9).any(|v| v == b"event_msg") {
                out.push((0, None))
            }
            continue;
        }
        let Ok(r) = trellis_local::storage::decode_json::<Record>(line) else {
            continue;
        };
        if r.kind != "event_msg" || r.thread_id.is_some_and(|s| s != id) || r.timestamp > Utc::now()
        {
            continue;
        }
        let raw = r.payload.get();
        let Ok(h) = serde_json::from_str::<Header>(raw) else {
            continue;
        };
        if h.thread_id.is_some_and(|s| s != id)
            || h.item
                .as_ref()
                .and_then(|it| it.thread_id)
                .is_some_and(|s| s != id)
        {
            continue;
        }
        if h.kind != "user_message"
            && !(h.kind == "item_completed" && h.item.is_some_and(|i| i.kind == "UserMessage"))
        {
            continue;
        }
        let text = user_text(raw, h.kind == "user_message")
            .map(|v| v.trim().trim_end_matches(['?', '？']).trim().to_owned())
            .filter(|v| {
                crate::extract::ordinary_request(v) && trellis_local::experience::safe_excerpt(v)
            });
        if seen.insert((r.timestamp.timestamp(), text.clone())) {
            out.push((r.timestamp.timestamp_millis(), text))
        }
    }
    out
}
fn resume_request(text: &str) -> bool {
    matches!(
        text.trim()
            .trim_end_matches(['。', '！', '!', '.'])
            .to_ascii_lowercase()
            .as_str(),
        "继续"
            | "继续做"
            | "请继续"
            | "继续执行"
            | "继续刚才的任务"
            | "继续上面的任务"
            | "继续之前的任务"
            | "请继续上面的任务"
            | "请继续之前的任务"
            | "continue"
            | "please continue"
    )
}

fn events(s: &Session, bytes: &[u8]) -> Batch {
    let now = Utc::now();
    let turn = super::latest_turn(&s.id, bytes, now);
    let mut batch = Batch {
        progress: turn.as_ref().and_then(Progress::from_turn),
        ..Batch::default()
    };
    let mut in_turn = batch.progress.is_some();
    let mut terminal_seen = false;
    let mut resume = false;
    let mut previous_end = false;
    let user_thread = !s.hints.child && s.hints.routine.is_none();
    let mut accept_scope = user_thread;
    // Traversing backwards, take just the newest snapshot between distinct
    // user requests. Never resurrect dropped steps from earlier revisions.
    let mut last_plan_at = None;
    let mut older_steps = Vec::new();
    let mut within_plan_turn = false;
    let mut plan_turn = None;
    // A single user turn can be serialized as both user_message and
    // item_completed. Only another actual turn starts a new occurrence.
    let mut occurrences = std::collections::HashMap::<String, (usize, Option<&str>, usize)>::new();
    let mut boundary = 0usize;
    let mut sampled_step = false;
    for line in bytes.rsplit(|&b| b == b'\n') {
        // Large tool output dominates rollout files. Skip it before decoding.
        // An image attachment may precede the UserMessage type field.
        if line.len() > 32 * 1024
            && !std::str::from_utf8(line).is_ok_and(|text| {
                text.contains("\"UserMessage\"") || text.contains("\"user_message\"")
            })
        {
            continue;
        }
        let Ok(record) = trellis_local::storage::decode_json::<Record>(line) else {
            continue;
        };
        let raw = record.payload.get();
        let Ok(h) = serde_json::from_str::<Header>(raw) else {
            continue;
        };
        let is_request = h.kind == "user_message"
            || (h.kind == "item_completed"
                && h.item.as_ref().is_some_and(|i| i.kind == "UserMessage"));
        if (line.len() > 32 * 1024 && !is_request)
            || record.thread_id.is_some_and(|id| id != s.id)
            || h.thread_id.is_some_and(|id| id != s.id)
            || h.item
                .as_ref()
                .and_then(|item| item.thread_id)
                .is_some_and(|id| id != s.id)
            || record.timestamp > now + chrono::Duration::seconds(30)
        {
            continue;
        }
        let at = record.timestamp;
        if user_thread && record.kind == "event_msg" && batch.signals.len() < 192 {
            if let Some(signal) = signals::read(
                &h,
                raw,
                at.timestamp_millis(),
                is_request,
                &mut sampled_step,
            ) {
                batch.signals.push(signal);
            }
        }
        // Do not inspect role=user response items. They also carry environment
        // context, injected instructions, and messages from other agents.
        match (record.kind, h.kind) {
            // Reading backwards, older requests may have been withdrawn.
            ("event_msg", "thread_rolled_back") => accept_scope = false,
            ("event_msg", "task_started" | "turn_started") => {
                within_plan_turn = false;
                if !in_turn {
                    resume = false;
                }
                in_turn = false;
            }
            ("event_msg", "task_complete" | "turn_complete") => {
                boundary += 1;
                within_plan_turn = false;
                previous_end = true;
                in_turn = false;
            }
            ("event_msg", "turn_aborted" | "turn_failed") => {
                // Traversing backwards, the latest interruption belongs to
                // this turn. An earlier one delimits a different request.
                in_turn &= !terminal_seen && turn.as_ref().is_some_and(|t| t.at == at);
                within_plan_turn = false;
                previous_end |= !in_turn;
                terminal_seen = true;
            }
            ("event_msg", "plan_update") | ("response_item", "function_call")
                if last_plan_at != Some(batch.requests.len()) =>
            {
                let from_call = record.kind == "response_item";
                if from_call && h.name != Some("update_plan") {
                    continue;
                }
                let Some(steps) = read_plan(s, raw, from_call, at) else {
                    continue;
                };
                if last_plan_at.is_none() {
                    batch.steps = steps;
                    within_plan_turn = true;
                    plan_turn = h.turn_id;
                } else {
                    older_steps = steps;
                }
                last_plan_at = Some(batch.requests.len());
            }
            ("event_msg", "thread_goal_updated") if batch.goal.is_none() => {
                let Ok(data) = serde_json::from_str::<Value>(raw) else {
                    continue;
                };
                let g = &data["goal"];
                if g["threadId"].as_str().is_some_and(|id| id != s.id) {
                    continue;
                }
                if let (Some(name), Some(status)) = (g["objective"].as_str(), g["status"].as_str())
                {
                    batch.goal = goal(s, name, status, at);
                }
            }
            ("event_msg", "user_message" | "item_completed") if user_thread && is_request => {
                let scope = (accept_scope && record.role.is_none_or(|r| r.get() == r#""user""#))
                    .then_some((&mut batch.scope, &mut batch.outline, at.timestamp_millis()));
                let text = user_request(raw, h.kind == "user_message", scope);
                if batch.requests.len() >= REQUEST_LIMIT {
                    continue;
                }
                let start = batch.requests.len();
                if let Some(text) = text.as_deref() {
                    let public = local_request(text);
                    for title in request_titles(&public) {
                        if batch.requests.len() >= REQUEST_LIMIT {
                            break;
                        }
                        if let Some(row) = task(s, "request", &title, "", at) {
                            if let Some(&(idx, newer_turn, newer_boundary)) =
                                occurrences.get(&row.key)
                            {
                                let distinct = match newer_turn.zip(h.turn_id) {
                                    Some((a, b)) => a != b,
                                    None => newer_boundary != boundary,
                                };
                                if !distinct {
                                    continue;
                                }
                                // Preserve the first occurrence's key and any existing manual
                                // choice. Suffix newer ones by their own immutable turn identity.
                                let previous = &mut batch.requests[idx];
                                let suffix = newer_turn.unwrap_or(&previous.updated_at);
                                previous.key.push_str(&format!(
                                    ":r{:016x}",
                                    crate::identity::bytes(suffix)
                                ));
                            }
                            occurrences.insert(
                                row.key.clone(),
                                (batch.requests.len(), h.turn_id, boundary),
                            );
                            batch.requests.push(row);
                        }
                    }
                }
                let range = start..batch.requests.len();
                // For previous topics retain only explicit progress for a
                // matching request, never a second copy of the checklist.
                if !range.is_empty() {
                    for step in older_steps.drain(..) {
                        if batch.requests[range.clone()]
                            .iter()
                            .any(|r| r.title == step.title)
                            && !batch.steps.iter().any(|r| r.key == step.key)
                        {
                            batch.steps.push(step);
                        }
                    }
                }
                if within_plan_turn {
                    if range.len() == 1 && !plan_turn.zip(h.turn_id).is_some_and(|(a, b)| a != b) {
                        batch.completed_by_plan = true;
                    }
                    within_plan_turn = false;
                }
                if batch.current.is_some() {
                    continue;
                }
                let belongs = !turn
                    .as_ref()
                    .and_then(|t| t.id)
                    .zip(h.turn_id)
                    .is_some_and(|(a, b)| a != b);
                if in_turn && belongs {
                    if range.is_empty() && text.as_deref().is_some_and(resume_request) {
                        resume = true;
                    } else {
                        batch.current = Some(range);
                    }
                } else if resume {
                    // Only an explicit continuation, a real turn boundary and
                    // one unambiguous preceding request can carry progress.
                    if previous_end && range.len() == 1 {
                        batch.current = Some(range);
                    }
                    resume = false;
                }
                if batch.current.is_some() {
                    batch.planned = !batch.steps.is_empty();
                }
            }
            _ => {}
        }
    }
    batch.signals.reverse();
    batch
}

fn read_plan(s: &Session, raw: &str, from_call: bool, at: DateTime<Utc>) -> Option<Vec<Extracted>> {
    let mut data = serde_json::from_str::<Value>(raw).ok()?;
    if from_call {
        data = match data.get_mut("arguments")?.take() {
            Value::String(args) => serde_json::from_str(&args).ok()?,
            args => args,
        };
    }
    let steps = data["plan"].as_array()?;
    let mut rows: Vec<Extracted> = Vec::new();
    for step in steps.iter().take(64) {
        let Some(state) = step["status"]
            .as_str()
            .and_then(crate::extract::checklist_status)
        else {
            continue;
        };
        if let Some(row) = step["step"]
            .as_str()
            .and_then(|t| task(s, "plan", t, state, at))
        {
            if !rows.iter().any(|r| r.key == row.key) {
                rows.push(row)
            }
        }
    }
    Some(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn demo() -> Session {
        super::super::session("abc".into(), "Demo", "", Utc::now())
    }

    #[test]
    fn only_local_public_user_events_can_anchor_a_relation() {
        let events = [
            json!({"type":"user_message","message":"核查跨会话任务状态"}),
            json!({"type":"user_message","message":"不要保存这份私人请求"}),
            json!({"type":"user_message","message":"来自其他线程的消息","thread_id":"elsewhere"}),
            json!({"type":"item_completed","item":{"type":"UserMessage","thread_id":"elsewhere","content":[{"type":"Text","text":"其他会话的任务"}]}}),
            json!({"type":"agent_message","message":"检查清单并发布"}),
        ];
        let bytes = events
            .into_iter()
            .map(|v| row("event_msg", v))
            .collect::<Vec<_>>()
            .join("\n");
        let turns = read_turns(bytes.as_bytes(), "s");
        assert_eq!(turns.len(), 2);
        assert!(turns[0].1.is_none());
        assert_eq!(turns[1].1.as_deref(), Some("核查跨会话任务状态"));
    }
    #[test]
    fn completed_turn_can_reuse_history_immediately() {
        let mut s = demo();
        let now = DateTime::parse_from_rfc3339(&s.updated_at)
            .unwrap()
            .timestamp();
        assert!(!history_ready(&s, now));
        assert!(history_ready(&s, now + 901));
        for state in ["active", "waiting"] {
            s.state = state.into();
            assert!(!history_ready(&s, now + 1000));
        }
        s.state = "done".into();
        assert!(history_ready(&s, now));
        s.hints.child = true;
        assert!(!history_ready(&s, now));
    }

    #[test]
    fn signal_isolation() {
        let mut s = demo();
        s.title = "发布版本".into();
        let lines = [
            json!({"type":"user_message","turn_id":"x","message":"把本机升级一下，先备份"}),
            json!({"type":"user_message","thread_id":"other","message":"发个新版本"}),
            json!({"type":"item_completed","turn_id":"x","item":{"type":"AgentMessage",
                "phase":"final_answer","content":[{"type":"Text","text":"本机已升级，备份验证通过"}]}}),
        ];
        let raw = serde_json::to_string(&follow(&s, &lines).signals).unwrap();
        assert!(
            raw.contains("upgrade")
                && raw.contains("verified")
                && !raw.contains("release")
                && !raw.contains("本机")
        );
        s.hints.child = true;
        assert!(follow(&s, &lines).signals.is_empty());
    }

    // Explicit, local diagnostic for comparing bounded scans with archived evidence.
    // Input is a comma-separated list of thread UUIDs. Output omits text and paths.
    #[test]
    #[ignore = "requires explicit selection of local Codex threads"]
    fn replay_work_signals() {
        let ids = std::env::var("TRELLIS_REPLAY_THREADS").unwrap();
        let home = codex_home().unwrap();
        let conn = database(&home, "state_").unwrap().unwrap();
        let records = super::super::indexed_sessions(&conn, 4096).unwrap();
        let active = super::super::scan().unwrap();
        let mut live = WorkSignals::new();
        let tasks = tasks(&active, &mut live, &mut Scopes::new());
        for (i, id) in ids.split(',').take(32).enumerate() {
            let (s, path) = records.iter().find(|(s, _)| s.id == id).unwrap();
            assert!(!s.hints.child);
            let bytes =
                super::super::rollout_tail(&home.join("sessions"), path, id, 96 * MIB).unwrap();
            let batch = events(s, &bytes);
            let compact = |t: &Extracted| json!([t.topic_order, t.status, t.source]);
            let local: Vec<_> = tasks
                .iter()
                .filter(|t| t.session == id)
                .map(compact)
                .collect();
            println!(
                "REPLAY {}",
                json!({"index":i,"state":active.iter().find(|r|r.id==id).map(|r|&r.state),"all":batch.signals,"live":live.get(id),
                "requests":batch.requests.iter().map(compact).collect::<Vec<_>>(),"local":local})
            );
        }
    }

    fn row(ty: &str, payload: Value) -> String {
        json!({"type":ty,"timestamp":Utc::now(),"payload":payload}).to_string()
    }

    fn follow(s: &Session, payloads: &[Value]) -> Batch {
        let lines = payloads
            .iter()
            .map(|v| row("event_msg", v.clone()))
            .collect::<Vec<_>>()
            .join("\n");
        let mut batch = events(s, lines.as_bytes());
        batch.mark_unfinished(s);
        batch.merge_topics();
        batch
    }

    #[test]
    fn directory_needs_a_live_user_event_and_tracks_followups() {
        let mut s = demo();
        let other = "工作目录：D:/Clients/Orchid";
        s.title = other.into();
        let old = json!({"type":"user_message","message":other});
        let current = json!({"type":"item_completed","item":{"type":"UserMessage",
            "content":[{"type":"Text","text":"项目目录：D:/Clients/Lily"}]}});
        let untrusted = [
            old.clone(),
            json!({"type":"thread_rolled_back","num_turns":1}),
            json!({"type":"agent_message","message":other}),
            json!({"type":"user_message","message":other,"thread_id":"another"}),
            json!({"type":"user_message","message":other,"role":"assistant"}),
            json!({"type":"item_completed","item":{"type":"UserMessage","content":[
                {"type":"Text","text":other},{"type":"ToolResult","text":"ok"}]}}),
        ];
        assert!(follow(&s, &untrusted).scope.is_empty());
        let response = row("response_item", old.clone());
        assert!(events(&s, response.as_bytes()).scope.is_empty());
        let mut live = untrusted.to_vec();
        live.push(current);
        assert!(matches!(follow(&s, &live).scope, Scope::Directory(_)));
        live.push(old);
        assert!(matches!(follow(&s, &live).scope, Scope::Multiple(_)));
        s.hints.child = true;
        assert!(follow(&s, &live).scope.is_empty());
    }

    #[test]
    fn repeat_delivery_in_another_turn_keeps_distinct_identity() {
        let s = demo();
        let first = json!({"type":"user_message","turn_id":"A","message":"发布星河桌面版本"});
        let second = json!({"type":"user_message","turn_id":"B","message":"发布星河桌面版本"});
        let original = follow(&s, std::slice::from_ref(&first));
        let repeated = follow(
            &s,
            &[
                first,
                json!({"type":"task_complete","turn_id":"A"}),
                second.clone(),
                second,
            ],
        );
        assert_eq!(repeated.requests.len(), 2);
        assert_eq!(repeated.requests[1].key, original.requests[0].key);
        assert!(repeated.requests[0].key.contains(":r"));
    }

    #[test]
    fn only_current_request_follows_turn_and_keeps_manual_state_key() {
        let s = demo();
        let mut lines = vec![
            json!({"type":"user_message","message":"撰写春季宣传文章","turn_id":"old"}),
            json!({"type":"task_complete","turn_id":"old"}),
            json!({"type":"task_started","turn_id":"new"}),
            json!({"type":"user_message","message":"制作年度经营报表；整理采购清单","turn_id":"new"}),
        ];
        let active = follow(&s, &lines);
        assert_eq!(active.requests.len(), 3);
        assert_eq!(
            active
                .requests
                .iter()
                .filter(|t| t.status == "doing")
                .count(),
            2
        );
        assert!(active.requests[2].status.is_empty());
        for (signal, status, blocked) in [
            ("request_user_input", "doing", true),
            ("turn_failed", "todo", true),
            ("turn_aborted", "todo", false),
            ("task_complete", "", false),
        ] {
            lines.push(json!({"type":signal,"turn_id":"new"}));
            let b = follow(&s, &lines);
            assert_eq!(b.requests[0].key, active.requests[0].key);
            assert_eq!(b.requests[0].status, status);
            assert_eq!(b.requests[0].blocked, blocked);
            assert!(b.requests[2].status.is_empty());
            lines.pop();
        }
    }

    #[test]
    fn interrupted_followup_recovers_thread_without_promoting_unrelated_work() {
        let mut s = demo();
        s.title = "季度汇报".into();
        let lines = [
            json!({"type":"user_message","turn_id":"old","message":"整理上个月的采购清单"}),
            json!({"type":"item_completed","turn_id":"new","item":{"type":"UserMessage",
                "content":[{"type":"Text","text":"继续"}]}}),
            json!({"type":"turn_aborted","turn_id":"new"}),
            json!({"type":"task_complete","threadId":"other"}),
        ];
        let b = follow(&s, &lines);
        assert_eq!(b.requests.len(), 2);
        assert!(b.requests[0].status.is_empty());
        assert_eq!(b.requests[1].title, "未结束的 Codex 会话");
        assert_eq!(b.requests[1].source, "本轮中断");
        assert_eq!(b.requests[1].key, "session-title");
        s.title = "password=private".into();
        let fallback = follow(&s, &lines[2..]);
        assert_eq!(fallback.requests[0].title, "未结束的 Codex 会话");
    }

    #[test]
    fn plan_is_authoritative_and_a_new_task_can_follow_completion() {
        let s = demo();
        let lines = [
            json!({"type":"task_started","turn_id":"one"}),
            json!({"type":"user_message","message":"整理上个月的采购清单"}),
            json!({"type":"plan_update","plan":[{"step":"整理采购清单","status":"completed"}]}),
            json!({"type":"turn_aborted","turn_id":"one"}),
        ];
        let b = follow(&s, &lines);
        assert!(b.requests.is_empty());
        assert!(b.steps[0].topic_order > 0);
        assert_eq!(b.steps[0].status, "done");
        let older =
            json!({"type":"event_msg","timestamp":"2020-01-01T00:00:00Z","payload":lines[2]});
        let next = row(
            "event_msg",
            json!({"type":"user_message","message":"撰写春季宣传文章"}),
        );
        let stop = row("event_msg", json!({"type":"turn_aborted"}));
        let mut b = events(&s, format!("{older}\n{next}\n{stop}").as_bytes());
        b.mark_unfinished(&s);
        assert_eq!(b.steps[0].status, "done");
        assert_eq!(b.requests[0].status, "todo");
    }

    #[test]
    fn older_unfinished_plan_and_goal_do_not_mask_new_requests() {
        let s = demo();
        let lines = [
            json!({"type":"user_message","message":"起草培训通知"}),
            json!({"type":"user_message","message":"制作年度经营报表"}),
            json!({"type":"plan_update","plan":[{"step":"制作年度经营报表","status":"in_progress"}]}),
            json!({"type":"thread_goal_updated","goal":{"objective":"复核采购清单","status":"active"}}),
            json!({"type":"task_complete","turn_id":"first"}),
            json!({"type":"task_started","turn_id":"second"}),
            json!({"type":"item_completed","turn_id":"second","item":{"type":"UserMessage",
                "content":[{"type":"text","text":"设计春季展会海报"}]}}),
            json!({"type":"turn_aborted","turn_id":"second"}),
        ];
        let b = follow(&s, &lines);
        assert_eq!(b.requests.len(), 2);
        assert_eq!(b.requests[0].title, "设计春季展会海报");
        assert_eq!(b.requests[0].status, "todo");
        assert_eq!(b.requests[0].source, "本轮中断");
        assert_eq!(b.requests[1].title, "起草培训通知");
        assert!(b.requests[1].status.is_empty());
        assert!(b.steps[0].topic_order > 0);
        assert_eq!(b.steps[0].status, "doing");
        assert!(b.steps[0].key.starts_with("plan-"));
        assert_eq!(b.goal.unwrap().topic_order, 0);
    }

    #[test]
    fn a_plan_refresh_cannot_replace_a_more_recent_topic() {
        let s = demo();
        let bytes = [
            json!({"type":"user_message","message":"复核采购清单"}),
            json!({"type":"task_complete"}),
            json!({"type":"user_message","message":"撰写年度总结"}),
            json!({"type":"plan_update","plan":[{"step":"复核采购清单","status":"completed"}]}),
            json!({"type":"thread_goal_updated","goal":{"objective":"归档会议记录","status":"complete"}}),
            json!({"type":"task_complete"}),
        ].into_iter().enumerate().map(|(i,payload)| {
            json!({"type":"event_msg","payload":payload,"timestamp":format!("2020-02-01T00:00:0{i}Z")}).to_string()
        }).collect::<Vec<_>>().join("\n");
        let mut batch = events(&s, bytes.as_bytes());
        batch.add_first(vec![
            task(&s, "request", "准备调研方案", "", Utc::now()).unwrap()
        ]);
        batch.mark_unfinished(&s);
        batch.merge_topics();
        let latest = &batch.requests[0];
        assert_eq!(latest.title, "撰写年度总结");
        assert!(latest.topic_order > batch.steps[0].topic_order);
        assert!(batch.steps[0].topic_order > batch.requests[1].topic_order);
        assert!(batch.requests.iter().all(|r| r.status.is_empty()));
        assert!(batch.steps[0].updated_at > latest.updated_at);
        assert_eq!(batch.steps[0].status, "done");
    }

    #[test]
    fn reworded_old_plan_cannot_consume_a_different_request() {
        let b = follow(
            &demo(),
            &[
                json!({"type":"user_message","message":"复核上个月的采购清单"}),
                json!({"type":"task_complete"}),
                json!({"type":"user_message","message":"撰写年度总结"}),
                json!({"type":"plan_update","plan":[{"step":"复核采购清单","status":"completed"}]}),
                json!({"type":"task_complete"}),
            ],
        );
        assert_eq!(b.requests[0].title, "撰写年度总结");
        assert!(b.requests[0].topic_order > b.steps[0].topic_order);
        assert_eq!(b.steps[0].status, "done");
    }

    #[test]
    fn switching_plans_preserves_only_matching_historical_steps() {
        let s = demo();
        let mut lines = vec![
            json!({"type":"user_message","message":"复核采购清单"}),
            json!({"type":"plan_update","plan":[{"step":"复核采购清单","status":"in_progress"}]}),
            json!({"type":"plan_update","plan":[
                {"step":"整理单据","status":"completed"},
                {"step":"复核采购清单","status":"completed"}
            ]}),
            json!({"type":"task_complete"}),
        ];
        let original = follow(&s, &lines);
        lines.extend([
            json!({"type":"user_message","message":"撰写年度总结"}),
            json!({"type":"plan_update","plan":[{"step":"撰写年度总结","status":"in_progress"}]}),
        ]);
        let b = follow(&s, &lines);
        assert!(b.requests.is_empty());
        assert_eq!(b.steps.len(), 2);
        assert_eq!(b.steps[0].title, "撰写年度总结");
        assert_eq!(b.steps[0].status, "doing");
        assert_eq!(b.steps[1].key, original.steps[1].key);
        assert_eq!(b.steps[1].status, "done");
        assert!(b.steps[1].topic_order > 0);
    }

    #[test]
    fn explicit_resume_reuses_the_last_single_request_not_the_thread_title() {
        let mut s = demo();
        s.title = "起草培训通知".into();
        let mut lines = vec![
            json!({"type":"user_message","message":s.title}),
            json!({"type":"task_complete"}),
            json!({"type":"task_started","turn_id":"second"}),
            json!({"type":"user_message","turn_id":"second","message":"整理季度采购清单"}),
            json!({"type":"task_complete","turn_id":"second"}),
        ];
        let original = follow(&s, &lines);
        lines.extend([
            json!({"type":"task_started","turn_id":"third"}),
            json!({"type":"user_message","turn_id":"third","message":"继续"}),
        ]);
        let b = follow(&s, &lines);
        assert_eq!(b.requests.len(), 2);
        assert_eq!(b.requests[0].key, original.requests[0].key);
        assert_eq!(b.requests[0].title, "整理季度采购清单");
        assert_eq!(b.requests[0].status, "doing");
        assert!(b.requests[1].status.is_empty());
        lines[3]["message"] = json!("整理季度采购清单；撰写年度总结");
        let ambiguous = follow(&s, &lines);
        assert_eq!(ambiguous.requests.len(), 3);
        assert!(ambiguous.requests.iter().all(|r| r.status.is_empty()));
    }

    #[test]
    fn long_tool_output_preserves_the_next_topic_without_keeping_private_data() {
        let s = demo();
        let path = std::env::temp_dir().join(format!("trellis-{}.jsonl", uuid::Uuid::new_v4()));
        let text = [
            row(
                "event_msg",
                json!({"type":"user_message","message":"整理会议纪要"}),
            ),
            row("event_msg", json!({"type":"task_complete"})),
            row(
                "event_msg",
                json!({"type":"user_message","message":"设计展会宣传海报"}),
            ),
            row(
                "response_item",
                json!({"type":"function_call_output","output":"x".repeat(2 * MIB as usize)}),
            ),
            row(
                "response_item",
                json!({"type":"message","role":"user","content":"帮我制作伪造报表"}),
            ),
            row("event_msg", json!({"type":"task_complete"})),
        ]
        .join("\n");
        std::fs::write(&path, &text).unwrap();
        let mut file = std::fs::File::open(&path).unwrap();
        let mut budget = EXTRA_BYTES;
        let bytes = task_tail(&mut file, 0, false, &mut budget).unwrap();
        let batch = events(&s, &bytes);
        let clipped = task_tail(&mut file, 0, true, &mut budget).unwrap();
        drop(file);
        std::fs::remove_file(path).unwrap();
        assert_eq!(budget, EXTRA_BYTES - (text.len() as u64 - MIB));
        assert!(clipped.len() < MIB as usize);
        assert_eq!(batch.requests.len(), 2);
        assert_eq!(batch.requests[0].title, "设计展会宣传海报");
        assert_eq!(batch.requests[1].title, "整理会议纪要");
        assert!(batch
            .requests
            .iter()
            .all(|r| r.status.is_empty() && r.topic_order > 0));
        assert!(batch.progress.is_none());
    }

    #[test]
    fn bounded_history_keeps_safe_named_request_and_no_unconfirmed_completion() {
        let mut s = demo();
        s.state = "done".into();
        let path = std::env::temp_dir().join(format!("trellis-history-{}.jsonl", uuid::Uuid::new_v4()));
        let data = [
            row("event_msg", json!({"type":"user_message","message":"继续核对示例账套，参考 https://example.com/guide?x=not-a-real-value，只做本机，不发布。"})),
            row("response_item",json!({"type":"function_call_output","output":"x".repeat(2 * MIB as usize)})),
            row("event_msg",json!({"type":"task_complete"})),
        ].join("\n");
        std::fs::write(&path, &data).unwrap();
        let mut file=std::fs::File::open(&path).unwrap();
        let small=events(&s,&tail(&mut file,MIB).unwrap());
        assert!(small.requests.is_empty());
        let large=events(&s,&tail(&mut file,4*MIB).unwrap());
        drop(file);
        std::fs::remove_file(path).unwrap();
        assert_eq!(large.requests.len(),1);
        let task=&large.requests[0];
        assert!(task.title.contains("核对示例账套"));
        assert!(task.title.contains("不发布"));
        assert_eq!(task.session,s.id);
        assert!(task.status.is_empty());
        assert!(!serde_json::to_string(&large.requests).unwrap().contains("example.com"));
        s.hints.child=true;
        assert!(events(&s,data.as_bytes()).requests.is_empty());
    }
    #[test]
    fn attachment_headers_and_other_threads_cannot_supply_tasks() {
        let text = "\n# Files mentioned by the user:\r\n## 制作示例表格: C:/tmp/data.png\r\n## My request:\r\n帮我制作季度报表";
        let message = json!({"type":"item_completed","item":{"type":"UserMessage","content":[
            {"type":"Text","text":text},
            {"type":"local_image","data":"x".repeat(96000)}
        ]}});
        let s = demo();
        let b = follow(
            &s,
            &[
                message.clone(),
                json!({"type":"item_completed","item":{"type":"UserMessage","thread_id":"other",
                "content":[{"type":"text","text":"请制作销售报表"}]}}),
            ],
        );
        assert_eq!(b.requests.len(), 1);
        assert_eq!(b.requests[0].title, "制作季度报表");
        assert!(b.requests[0].status.is_empty());
        let mut unsafe_message = message;
        unsafe_message["item"]["content"][1] = json!({"type":"text","text":"password=private"});
        assert!(follow(&s, &[unsafe_message]).requests.is_empty());
    }

    #[test]
    fn latest_plan_is_a_snapshot_and_progress_keeps_identity() {
        let first = row(
            "event_msg",
            json!({"type":"plan_update","plan":[
                {"step":"Draft","status":"pending"},{"step":"Dropped","status":"pending"}
            ]}),
        );
        let last = row(
            "response_item",
            json!({"type":"function_call","name":"update_plan",
            "arguments":json!({"plan":[
                {"step":"Audit","status":"in_progress"},{"step":"Draft","status":"completed"},
                {"step":"Send","status":"pending"},{"step":"api_key: hidden","status":"completed"}
            ]}).to_string()}),
        );
        let s = demo();
        let original = events(&s, first.as_bytes());
        let batch = events(&s, format!("{first}\n{last}\n{{").as_bytes());
        assert_eq!(batch.steps.len(), 3);
        assert_eq!(batch.steps[0].status, "doing");
        assert_eq!(batch.steps[1].status, "done");
        assert_eq!(batch.steps[1].key, original.steps[0].key);
        assert_eq!(batch.steps[2].status, "todo");
    }

    #[test]
    fn multiple_deliverables_and_intermediate_turns_keep_their_keys() {
        let lines = [
            "调研年度采购趋势；制作年度汇报PPT",
            "设计展会邀请函",
            "好的",
            "设计展会邀请函",
        ]
        .map(|s| row("event_msg", json!({"type":"user_message","message":s})));
        let s = demo();
        let rows = events(&s, lines.join("\n").as_bytes()).requests;
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r.status.is_empty()));
        let earlier = events(&s, lines[1].as_bytes());
        assert!(rows.iter().any(|t| t.key == earlier.requests[0].key));
    }

    #[test]
    fn verified_user_only_and_turn_completion_is_not_task_completion() {
        let lines = [
            row(
                "event_msg",
                json!({"type":"item_completed","thread_id":"abc",
                "item":{"type":"UserMessage","content":[{"type":"text","text":"Create a test report"}]}}),
            ),
            row(
                "event_msg",
                json!({"type":"user_message","thread_id":"other","message":"Build another app"}),
            ),
            row(
                "response_item",
                json!({"type":"message","role":"user","content":"Create UserMessage data"}),
            ),
            row(
                "response_item",
                json!({"type":"function_call_output","name":"update_plan",
                "plan":[{"step":"invented","status":"completed"}]}),
            ),
            row("event_msg", json!({"type":"task_complete"})),
        ];
        let b = events(&demo(), lines.join("\n").as_bytes());
        assert!(b.steps.is_empty());
        let request = b.requests.first().unwrap();
        assert_eq!(request.title, "Create a test report");
        assert!(request.status.is_empty());
    }

    #[test]
    fn task_index_supports_ms_only_missing_rollouts_and_excludes_archive() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE threads(id, archived_at, first_user_message, created_at_ms);
            INSERT INTO threads VALUES ('abc',NULL,'Prepare release notes',123456),
            ('gone',1,'Restore deleted files',123457);",
        )
        .unwrap();
        let s = demo();
        let mut q = thread_query(&db).unwrap();
        let run = |id: &str, user: bool, q: &mut rusqlite::Statement<'_>| {
            q.query_row(rusqlite::params![id, user], |r| Ok(first_requests(r, &s)))
        };
        let items = run("abc", true, &mut q).unwrap().unwrap();
        assert_eq!(items[0].updated_at, "1970-01-01T00:02:03.456Z");
        assert!(run("abc", false, &mut q).unwrap().is_none());
        assert!(run("gone", true, &mut q).is_err());
    }

    #[test]
    fn indexed_goal_and_first_request_have_distinct_evidence() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE thread_goals(thread_id, objective, status, updated_at_ms);
            INSERT INTO thread_goals VALUES('abc','Ship release','budget_limited',123000);
            CREATE TABLE threads(id, archived, first_user_message, created_at);
            INSERT INTO threads VALUES ('abc',0,'Prepare release notes',42);",
        )
        .unwrap();
        let s = demo();
        let r = indexed_goal(&db, &s).unwrap();
        assert!(r.blocked);
        assert_ne!(r.status, "done");
        db.execute("UPDATE thread_goals SET status='complete'", [])
            .unwrap();
        let done = indexed_goal(&db, &s).unwrap();
        assert_eq!(r.key, done.key);
        assert_eq!(done.status, "done");
        let first = thread_query(&db)
            .unwrap()
            .query_row(rusqlite::params![s.id, true], |r| Ok(first_requests(r, &s)))
            .unwrap()
            .unwrap()
            .remove(0);
        assert!(first.status.is_empty());
        assert_eq!(first.updated_at, "1970-01-01T00:00:42.000Z");
    }
}
