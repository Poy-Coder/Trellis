//! Shared native UI and offline replay. Neither titles nor assistant text are
//! inputs. Signals have already passed the source/role checks in work_signals.
pub(crate) use crate::records::{rows as items, text};
#[cfg(test)]
use serde_json::json;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
const DAY: i64 = 86_400_000;
const CHECKS: [&str; 4] = ["backup", "real", "private", "format"];
const INTENTS: [&str; 4] = ["release", "upgrade", "review", "default"];
pub fn stamp(v: &Value) -> i64 {
    chrono::DateTime::parse_from_rfc3339(text(v))
        .map(|t| t.timestamp_millis())
        .unwrap_or(0)
}
fn has(v: &Value, k: &str) -> bool {
    items(&v["flags"]).iter().any(|x| x == k)
}
pub(crate) fn folder(raw: &str) -> Option<String> {
    let path = raw.trim().replace('\\', "/");
    let path = path.trim_end_matches('/');
    let win = path.as_bytes().first()?.is_ascii_alphabetic() && path.get(1..3) == Some(":/");
    let relative = if win {
        &path[3..]
    } else {
        path.strip_prefix('/')?
    };
    let parts: Vec<_> = relative.split('/').collect();
    if parts.iter().any(|s| matches!(*s, "" | "." | ".."))
        || path.chars().any(char::is_control)
        || (parts.len() == 2 && matches!(parts[0].to_lowercase().as_str(), "users" | "home"))
    {
        return None;
    }
    let leaf = parts.last()?.to_lowercase();
    let generic="myagent myagents my-agents my-agent my_agents my_agent agent agents codex dsh claude claude-code opencode workbuddy doubao gemini default workspace workspaces project projects repo repos code src desktop document documents user users public home root tmp temp download downloads file files data logs output inbox test misc chat main general shared 收件箱 桌面 下载 文档 杂项 测试 备忘 待办 待办事项 进度 规划 总结 复盘 文件 记忆 下一步 待确认 待验收 已完成";
    if !(2..=80).contains(&leaf.encode_utf16().count())
        || leaf.trim() != leaf
        || leaf.chars().all(|x| x.is_ascii_digit())
        || leaf.contains(['@', '#', '?', '<', '>', '{', '}', '\u{60}'])
        || generic.split_whitespace().any(|s| s == leaf)
        || [".", "未命名", "新建文件夹", "临时目录", "新建项目"]
            .iter()
            .any(|s| leaf.starts_with(s))
        || [
            "",
            "我的",
            "本地",
            "默认",
            "全部",
            "临时",
            "个人",
            "公共",
            "共享",
            "通用",
            "其他",
            "其它",
            "未分类",
            "未分配",
            "日常",
            "新建",
        ]
        .iter()
        .any(|p| {
            leaf.strip_prefix(p).is_some_and(|s| {
                matches!(
                    s,
                    "" | "项目"
                        | "项目集"
                        | "工作空间"
                        | "工作区"
                        | "工作台"
                        | "任务"
                        | "文件夹"
                        | "资料"
                        | "会话"
                        | "目录"
                        | "工作"
                )
            })
        })
    {
        return None;
    }
    Some(if win {
        path.to_lowercase()
    } else {
        path.to_owned()
    })
}
#[derive(Debug, Default, PartialEq)]
pub struct Round {
    pub session: usize,
    pub start: i64,
    pub last: i64,
    pub requests: Vec<i64>,
    pub intent: &'static str,
    pub status: String,
    pub checks: Vec<&'static str>,
    pub carried: Vec<&'static str>,
    pub hold: bool,
    pub limited: bool,
    pub gate: bool,
    pub muted: bool,
    turn: String,
    probes: usize,
    answer: Option<Value>,
}
impl Round {
    fn receipt(&self) -> Option<&Value> {
        self.answer
            .as_ref()
            .filter(|a| !self.turn.is_empty() && a["turn"] == self.turn)
    }
    pub fn verified(&self) -> bool {
        !self.intent.is_empty()
            && self.status == "end"
            && !self.hold
            && !self.limited
            && !self.gate
            && self
                .receipt()
                .is_some_and(|a| has(a, self.intent) && has(a, "verified") && !has(a, "gap"))
    }
    /// A reusable check needs an explicit request and a matching, complete
    /// verification receipt. It remains separate from human acceptance.
    pub fn evidenced_checks(&self) -> bool {
        !self.muted && self.verified() && !self.checks.is_empty() && self.gaps().is_empty()
    }
    pub fn gaps(&self) -> Vec<&'static str> {
        let mut out = vec![];
        if self.turn.is_empty()
            || self.intent.is_empty()
            || self.status != "end"
            || self.hold
            || self.limited
            || self.requests.is_empty()
        {
            return out;
        }
        if self.gate {
            out.push("有前置条件，需核对是否满足")
        }
        let a = self.receipt().unwrap_or(&Value::Null);
        if !has(a, self.intent) {
            out.push("未找到明确交付回报")
        } else if has(a, "gap") {
            out.push("回报中有未解决事项")
        } else if !has(a, "verified") {
            out.push("未找到验证结论")
        }
        for key in &self.checks {
            if !has(a, key) {
                out.push(match *key {
                    "backup" => "回报未提及备份",
                    "real" => "回报未提及真实任务验证",
                    "private" => "回报未提及公开范围",
                    _ => "回报未提及原格式",
                })
            }
        }
        out
    }
    pub fn watch(&self, state: &str, updated: i64, now: i64) -> Option<Watch> {
        if self.turn.is_empty()
            || self.hold
            || self.limited
            || self.muted
            || self.probes == self.requests.len()
            || self.answer.is_some()
            || !(0..=DAY).contains(&now.saturating_sub(self.last))
        {
            return None;
        }
        if self.status == "interrupted" && state == "idle" {
            return Some(Watch::Interrupted);
        }
        if self.status != "open" || !matches!(state, "active" | "unknown") {
            return None;
        }
        match now.saturating_sub(self.last.max(updated)) {
            900000.. => Some(Watch::Attention),
            600000.. => Some(Watch::Quiet),
            _ => None,
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum Watch {
    Quiet,
    Attention,
    Interrupted,
}

fn split(session: usize, events: &[Value], now: i64, out: &mut Vec<Round>) {
    let mut current: Option<Round> = None;
    for e in events {
        let Some(at) = e["at"]
            .as_i64()
            .filter(|t| *t > 0 && *t <= now.saturating_add(30000))
        else {
            continue;
        };
        if !e["flags"].is_array() {
            continue;
        }
        let (kind, turn) = (text(&e["kind"]), text(&e["turn"]));
        if kind == "start"
            || current
                .as_ref()
                .is_some_and(|r| !turn.is_empty() && !r.turn.is_empty() && r.turn != turn)
            || (kind == "user" && has(e, "switch"))
        {
            if let Some(mut old) = current.take() {
                old.status = "superseded".into();
                if !old.requests.is_empty() {
                    out.push(old)
                }
            }
        }
        if current.is_none() && (kind == "user" || kind == "activity" && !turn.is_empty()) {
            current = Some(Round {
                session,
                start: at,
                last: at,
                turn: turn.into(),
                status: "open".into(),
                ..Default::default()
            })
        }
        let Some(r) = current.as_mut() else { continue };
        if at < r.last && kind != "user" {
            continue;
        }
        r.last = at;
        match kind {
            "user" => {
                r.answer = None;
                r.requests.push(at);
                r.probes += usize::from(has(e, "probe"));
                r.hold |= has(e, "hold");
                r.limited |= has(e, "override");
                r.gate |= has(e, "gate");
                if has(e, "hold") || has(e, "override") {
                    r.checks.clear()
                }
                let mut kinds = INTENTS.into_iter().filter(|k| has(e, k));
                if let Some(next) = kinds.next() {
                    r.limited |=
                        kinds.next().is_some() || (!r.intent.is_empty() && r.intent != next);
                    r.intent = next;
                }
                for key in CHECKS {
                    if has(e, key) && !r.checks.contains(&key) {
                        r.checks.push(key)
                    }
                }
            }
            "answer" => r.answer = Some(e.clone()),
            "waiting" => r.gate = true,
            "interrupted" | "failed" | "end" => {
                r.status = kind.into();
                let done = current.take().unwrap();
                if kind != "end" || !done.requests.is_empty() {
                    out.push(done)
                }
            }
            _ => (),
        }
    }
    if let Some(r) = current {
        out.push(r)
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Group {
    pub session: usize,
    pub closed: usize,
    pub open: usize,
    pub blocked: usize,
    pub updated: i64,
}
pub(crate) fn checklist(agent: &str, source: &str) -> bool {
    matches!(
        (agent, source),
        ("myagents", "会话任务" | "执行计划" | "会话目标")
            | ("dsh", "会话待办" | "团队任务" | "会话目标")
            | ("claude-code", "Claude Code 任务")
            | ("workbuddy", "WorkBuddy 任务")
            | ("doubao", "工作清单")
            | ("codex", "执行计划" | "会话目标")
            | ("opencode" | "gemini" | "gemini-cli", "会话待办")
    )
}
// Row indices stay attached to their snapshot. Building this once keeps
// the immediate-mode desktop from joining every task on every frame.
#[derive(Debug, Default, PartialEq)]
pub struct SessionRow {
    pub index: usize,
    pub pinned: bool,
    pub updated: i64,
    pub background: bool,
    pub routine: bool,
    /// Same-workspace single-message forwards are a display group only.
    /// None is an ordinary row, zero a member, and the newest row has the size.
    pub forwards: Option<usize>,
    pub candidates: Vec<usize>,
    /// Hub task indices for this exact client and session, including manual links.
    pub linked: Vec<usize>,
}
#[derive(Debug, Default, PartialEq)]
pub struct Activity {
    pub agent: String,
    pub count: usize,
    pub active: usize,
    pub last: i64,
}
#[derive(Debug, Default, PartialEq)]
pub struct RunGroup {
    pub agent: String,
    pub kind: String,
    pub count: usize,
    pub failures: usize,
    pub latest: usize,
    pub last: i64,
}
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub routines: Vec<RunGroup>,
    /// Indices into sessions, newest first regardless of pinning.
    pub recent: Vec<usize>,
    pub week: Vec<Activity>,
    pub sessions: Vec<SessionRow>,
    pub rounds: Vec<Round>,
    pub groups: Vec<Group>,
}
pub fn needs_reply(s: &Value) -> bool {
    matches!(
        text(&s["state"]),
        "waiting" | "blocked" | "waiting_for_user"
    ) || !text(&s["question_id"]).is_empty()
}
pub fn is_active(s: &Value) -> bool {
    matches!(text(&s["state"]), "active" | "doing")
}
pub(crate) fn group_runs(
    sessions: &[Value],
    indices: impl IntoIterator<Item = usize>,
) -> Vec<RunGroup> {
    let mut routines = std::collections::BTreeMap::<(&str, &str), RunGroup>::new();
    for i in indices {
        let s = &sessions[i];
        let (agent, key) = (text(&s["agent"]), text(&s["routine"]));
        if key.is_empty() {
            continue;
        }
        let updated = stamp(&s["updated_at"]);
        let g = routines.entry((agent, key)).or_insert_with(|| RunGroup {
            agent: agent.to_owned(),
            kind: key.to_owned(),
            latest: i,
            last: updated,
            ..Default::default()
        });
        g.count += 1;
        g.failures += usize::from(s["state"] == "failed");
        if updated > g.last || updated == g.last && s["state"] == "failed" {
            g.latest = i;
            g.last = updated;
        }
    }
    let mut routines: Vec<_> = routines.into_values().collect();
    routines.sort_by_key(|r| std::cmp::Reverse((sessions[r.latest]["state"] == "failed", r.last)));
    routines
}
pub fn analyze(data: &Value, now: i64) -> Report {
    let sessions = items(&data["sessions"]);
    let mut rows = vec![];
    let mut groups = vec![];
    let mut muted = HashSet::new();
    let pinned: HashSet<_> = items(&data["local"]["marks"])
        .iter()
        .filter(|r| r["pinned"] == true)
        .map(|r| (text(&r["agent"]), text(&r["session"])))
        .collect();
    let hub_tasks = items(&data["hub"]["tasks"]);
    let mut linked: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    let mut task_ids = HashMap::new();
    for (index, t) in hub_tasks.iter().enumerate() {
        if let Some(id) = t["id"].as_str() {
            task_ids.insert(id, index);
        }
        let key = (text(&t["driver_agent"]), text(&t["session_ref"]));
        if !key.0.is_empty() && !key.1.is_empty() {
            linked.entry(key).or_default().push(index);
        }
    }
    for r in items(&data["local"]["links"]) {
        let key = (text(&r["agent"]), text(&r["session"]));
        let indices = linked.entry(key).or_default();
        if let Some(&index) = task_ids.get(text(&r["task"])) {
            if !indices.contains(&index) {
                indices.push(index);
            }
        }
    }
    let mut display = Vec::with_capacity(sessions.len());
    let mut forwards = HashMap::<(&str, &str), Vec<usize>>::new();
    let mut clients = std::collections::BTreeMap::new();
    let mut by_session = HashMap::new();
    for (index, task) in items(&data["extracted"]).iter().enumerate() {
        by_session
            .entry((text(&task["agent"]), text(&task["session"])))
            .or_insert_with(Vec::new)
            .push((index, task));
    }
    for (i, s) in sessions.iter().enumerate() {
        let (agent, id) = (text(&s["agent"]), text(&s["id"]));
        let key = text(&s["routine"]);
        let pin = pinned.contains(&(agent, id));
        // Explicit attention and human links take precedence. Failure counts
        // remain visible on the group's summary even when a job runs hourly.
        let area = text(&s["workspace"]);
        let one_way = s["forwarded"] == true
            && s["messages"] == 1
            && !area.is_empty()
            && matches!(text(&s["state"]), "unknown" | "idle" | "done")
            && !by_session.contains_key(&(agent, id));
        let quiet = (!key.is_empty() || one_way)
            && !pin
            && !linked.contains_key(&(agent, id))
            && !needs_reply(s)
            && !crate::local::upkeep_reference(&data["local"], agent, id, "")
            && !by_session
                .get(&(agent, id))
                .into_iter()
                .flatten()
                .any(|(_, t)| {
                    let k = crate::identity::auto_id(t);
                    t["blocked"] == true
                        || t["reviewed_item"] == true
                        || matches!(text(&t["status"]), "todo" | "doing" | "review")
                        || !data["local"]["flags"][&k].is_null()
                        || !data["local"]["pauses"][&k].is_null()
                        || crate::local::upkeep_reference(&data["local"], agent, "", &k)
                });
        let routine = quiet && !key.is_empty();
        if quiet && one_way && !routine {
            forwards.entry((agent, area)).or_default().push(i);
        }
        if agent == "codex" && key.is_empty() {
            split(i, items(&data["work_signals"][id]), now, &mut rows)
        }
        let mut g = Group {
            session: i,
            ..Default::default()
        };
        let updated = stamp(&s["updated_at"]);
        if !routine && updated > 0 && updated >= now.saturating_sub(7 * DAY) {
            let entry = clients.entry(agent).or_insert_with(|| Activity {
                agent: agent.into(),
                ..Default::default()
            });
            entry.count += 1;
            entry.last = entry.last.max(updated);
            entry.active += usize::from(is_active(s));
        }
        let mut row = SessionRow {
            index: i,
            updated,
            pinned: pin,
            routine,
            forwards: None,
            background: !routine
                && s["child"] == true
                && !pin
                && !linked.contains_key(&(agent, id))
                && !matches!(text(&s["state"]), "active" | "waiting" | "failed"),
            candidates: vec![],
            linked: linked.get(&(agent, id)).cloned().unwrap_or_default(),
        };
        for &(index, t) in by_session.get(&(agent, id)).into_iter().flatten() {
            let key = crate::identity::auto_id(t);
            let marked =
                !data["local"]["flags"][&key].is_null() || !data["local"]["pauses"][&key].is_null();
            let ignore = marked
                || t["missing"] == true
                || !t["continuation"].is_null()
                || hub_core::TaskStatus::canonical(text(&t["status"]))
                    .is_some_and(hub_core::TaskStatus::is_stopped);
            let blocked = t["blocked"] == true || t["conflict"] == true || t["hold"] == true;
            if marked || blocked || matches!(text(&t["status"]), "todo" | "doing" | "review") {
                row.background = false;
            }
            if !ignore
                && t["status"] != "done"
                && t["desk_ref"].is_string()
                && row.candidates.len() < 3
            {
                row.candidates.push(index);
            }
            if ignore || blocked || t["status"] == "done" {
                if let Some(at) = t["topic_order"].as_i64() {
                    muted.insert((i, at));
                }
            }
            if ignore
                || !checklist(agent, text(&t["source"]))
                || !matches!(text(&t["status"]), "done" | "doing" | "todo" | "review")
            {
                continue;
            }
            g.updated = g.updated.max(stamp(&t["updated_at"]));
            if !blocked && t["status"] == "done" {
                g.closed += 1
            } else {
                g.open += 1;
                g.blocked += usize::from(blocked)
            }
        }
        display.push(row);
        if !routine && g.open + g.closed > 0 {
            groups.push(g)
        }
    }
    // At this point the source and display indices still match. Keep every
    // row searchable and use native routing metadata, never a matching title.
    for indices in forwards.into_values().filter(|g| g.len() >= 3) {
        let lead = *indices
            .iter()
            .min_by_key(|&&i| std::cmp::Reverse(display[i].updated))
            .unwrap();
        for &i in &indices {
            display[i].forwards = Some(if i == lead { indices.len() } else { 0 });
        }
    }
    display.sort_by_key(|r| std::cmp::Reverse((r.pinned, r.updated)));
    let mut recent: Vec<_> = (0..display.len()).collect();
    recent.sort_by_key(|&i| std::cmp::Reverse(display[i].updated));
    let mut week: Vec<_> = clients.into_values().collect();
    week.sort_by_key(|a| std::cmp::Reverse((a.count, a.last)));
    groups.sort_by_key(|g| std::cmp::Reverse((g.blocked > 0, g.open > 0, g.updated)));
    rows.sort_by_key(|r| r.start);
    let mut history: HashMap<(String, &str), Vec<usize>> = HashMap::new();
    for i in 0..rows.len() {
        let (before, current) = rows.split_at_mut(i);
        let r = &mut current[0];
        r.muted = r
            .requests
            .iter()
            .any(|at| muted.contains(&(r.session, *at)));
        if r.intent.is_empty() {
            continue;
        }
        let Some(path) = folder(text(&sessions[r.session]["workspace"])) else {
            continue;
        };
        let key = (path, r.intent);
        if r.hold || r.limited || r.muted {
            history.remove(&key);
            continue;
        }
        let prior = history.entry(key).or_default();
        for k in CHECKS {
            if !r.checks.contains(&k)
                && prior.iter().any(|&j| {
                    let p = &before[j];
                    p.last < r.start
                        && r.start - p.last < 30 * DAY
                        && p.checks.contains(&k)
                        && p.receipt().is_some_and(|a| has(a, k))
                })
            {
                r.carried.push(k)
            }
        }
        if r.evidenced_checks() {
            prior.insert(0, i);
            prior.truncate(16)
        }
    }
    let routines = group_runs(
        sessions,
        display.iter().filter(|r| r.routine).map(|r| r.index),
    );
    Report {
        routines,
        recent,
        week,
        sessions: display,
        rounds: rows,
        groups,
    }
}

#[cfg(test)]
#[path = "follow_tests.rs"]
mod tests;
