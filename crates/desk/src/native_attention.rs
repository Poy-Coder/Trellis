//! Only human decisions belong in the badge. Build this once from the same
//! state as the board. Nothing here can send messages or change task status.
use super::*;
use crate::identity::hint;
use std::collections::{HashMap, HashSet};
use work::tasks::{priorities, task_rows, Task};

const DAY: i64 = 86_400_000;
const OLD_REVIEW_DAYS: i64 = 14;

// A Hub blocker explicitly waiting for an agent or external condition is not
// a human decision. Missing ownership remains a visible, non-urgent blocker.
fn waiting_elsewhere(raw: &Value) -> bool {
    let waiting = text(&raw["waiting_on"]).trim();
    !waiting.is_empty() && !matches!(waiting.to_lowercase().as_str(), "user" | "用户")
}

fn near_due(due: &str, now: i64) -> bool {
    if let Ok(date) = chrono::NaiveDate::parse_from_str(due, "%Y-%m-%d") {
        // Date-only deadlines refer to a local calendar day, not midnight UTC.
        return chrono::DateTime::<chrono::Utc>::from_timestamp_millis(now)
            .is_some_and(|t| date <= t.with_timezone(&chrono::Local).date_naive());
    }
    chrono::DateTime::parse_from_rfc3339(due)
        .is_ok_and(|t| t.timestamp_millis() <= now.saturating_add(DAY))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Target {
    Task(String),
    Reply(String, String),
    Inbox,
    Order,
    Handoff,
    Experience,
}

#[derive(Clone)]
pub(super) struct Need {
    pub target: Target,
    pub title: String,
    pub label: &'static str,
    pub detail: String,
    pub agent: String,
    pub state: &'static str,
    pub count: usize,
    pub when: i64,
    pub until: i64,
    key: String,
    revision: String,
    source_session: String,
    human: bool,
    due: String,
    priority: String,
    unblocks: bool,
}
impl Need {
    pub fn task_id(&self) -> Option<&str> {
        if let Target::Task(id) = &self.target {
            Some(id)
        } else {
            None
        }
    }
    pub fn paused(&self, now: i64) -> bool {
        self.until > now
    }
    fn urgent(&self, now: i64) -> bool {
        self.human
            && (self.unblocks || self.priority == "urgent" || near_due(&self.due, now))
    }
    pub fn old_review(&self, now: i64) -> bool {
        self.state == "review"
            && self.when > 0
            && now.saturating_sub(self.when) >= OLD_REVIEW_DAYS * DAY
            && !self.urgent(now)
            && self.priority != "high"
    }
    pub fn source_group(&self) -> (&str, &str) {
        (&self.agent, if self.source_session.is_empty() { &self.key } else { &self.source_session })
    }
    fn rank(&self, now: i64) -> (u8, u8, std::cmp::Reverse<i64>) {
        let tier = match self.target {
            Target::Handoff | Target::Experience => 0,
            _ if self.urgent(now) => 0,
            Target::Reply(..) => 1,
            Target::Task(_) if self.state == "blocked" => 2,
            Target::Task(_) | Target::Order => 3,
            Target::Inbox => 4,
        };
        let importance = match self.priority.as_str() {
            "urgent" => 0,
            "high" => 1,
            "low" => 3,
            _ => 2,
        };
        (tier, importance, std::cmp::Reverse(self.when))
    }
    pub fn can_defer(&self) -> bool {
        !matches!(self.target, Target::Handoff | Target::Experience)
    }
    pub fn snooze(&self, now: i64) -> Option<Action> {
        if !self.can_defer() {
            return None;
        }
        let until = if self.paused(now) {
            self.until
        } else {
            now + 24 * 60 * 60 * 1000
        };
        Some((
            "attention",
            json!({"action":if self.paused(now){"restore"}else{"later"},"id":self.key,"signature":self.revision,"until":until}),
        ))
    }
    pub fn glyph(&self) -> Glyph {
        match self.target {
            Target::Handoff | Target::Experience => Glyph::Link,
            Target::Inbox => Glyph::Tray,
            Target::Reply(..) => Glyph::Chat,
            Target::Order => Glyph::Send,
            Target::Task(_) if self.state == "blocked" => Glyph::Alert,
            Target::Task(_) => Glyph::Tasks,
        }
    }
    pub fn open(&self, screen: &mut Screen, send: &mut Option<Action>) {
        screen.assistant.hide();
        match &self.target {
            Target::Task(id) => screen.open_task(id, send),
            Target::Reply(agent, id) => screen.open_session(agent, id, send),
            Target::Inbox => {
                screen.visit(6, send);
                screen.route.query = self.title.clone();
            }
            Target::Order => {
                screen.visit(3, send);
                screen.route.orders_tab = 1;
                screen.route.query = self.title.clone();
            }
            Target::Handoff => screen.open_audit(send),
            Target::Experience => screen.open_questions(send),
        }
    }
}

#[derive(Default)]
pub(super) struct Brief {
    pub needs: Vec<Need>,
    pub runs: usize,
    pub failed: usize,
    pub forwards: usize,
    pub groups: usize,
    pub idle: usize,
    pub checks: usize,
    pub carried: usize,
    pub docs: usize,
    pub caps: usize,
}
// Both the Home focus card and the assistant's "next" use this projection.
// A preference to revisit old work is never a task mutation.
pub(super) struct Focus<'a> {
    pub need: Option<&'a Need>,
    pub task: Option<Task<'a>>,
    pub count: usize,
}
impl Brief {
    pub fn active(&self, now: i64) -> Vec<&Need> {
        let mut active = self.needs.iter()
            .filter(|n| !n.paused(now) && !n.old_review(now))
            .collect::<Vec<_>>();
        active.sort_by(|a, b| a.rank(now).cmp(&b.rank(now)));
        active
    }
    pub fn count(&self, now: i64) -> usize {
        self.active(now).iter().map(|n| n.count).sum()
    }
    pub fn focus<'a>(&'a self, d: &'a Value, now: i64, choice: usize) -> Focus<'a> {
        let active = self.active(now);
        if let Some(need) = active.get(choice % active.len().max(1)).copied() {
            let task = need.task_id().and_then(|id| task_rows(d).find(|t| t.id == id));
            return Focus { need: Some(need), task, count: active.len() };
        }
        let work = priorities(d).into_iter()
            .filter(|t| matches!(t.state(), "doing" | "todo") && t.raw["missing"] != true)
            .filter(|t| !waiting_elsewhere(t.raw) && t.raw["hold"] != true)
            .collect::<Vec<_>>();
        let count = work.len();
        let task = work.into_iter().nth(choice % count.max(1));
        Focus { need: None, task, count }
    }
    pub fn collect(d: &Value, report: &Report) -> Self {
        let h = &d["hub"];
        let reminders = items(&d["local"]["reminders"])
            .iter()
            .map(|v| (text(&v["id"]), v))
            .collect::<HashMap<_, _>>();
        let mut keys = HashSet::new();
        let mut needs = vec![];
        let mut offer = |target: Target,
                         key: String,
                         revision: String,
                         title: &str,
                         caption: &'static str,
                         detail: &str,
                         agent: &str,
                         state: &'static str,
                         when: i64,
                         count: usize,
                         source_session: &str,
                         human: bool,
                         due: &str,
                         priority: &str,
                         unblocks: bool| {
            if count == 0 || !keys.insert(key.clone()) {
                return;
            }
            let until = reminders
                .get(key.as_str())
                .filter(|r| r["signature"] == revision)
                .and_then(|r| r["until"].as_i64())
                .unwrap_or(0);
            needs.push(Need {
                target,
                title: title.to_owned(),
                label: caption,
                detail: detail.to_owned(),
                agent: agent.to_owned(),
                state,
                when,
                count,
                key,
                revision,
                until,
                source_session: source_session.into(),
                human,
                due: due.into(),
                priority: priority.into(),
                unblocks,
            });
        };
        // Approvals may expire. One destination per type, never one entry per
        // heartbeat, duplicate client report or transport retry.
        let handoffs = items(&d["discovery"]["pending"]).len();
        let questions = experience::pending(h) as usize;
        offer(
            Target::Handoff,
            hint(&["handoff"]),
            String::new(),
            "Agent 申请接手工作",
            "待授权",
            "查看申请范围和依据",
            "",
            "waiting",
            0,
            handoffs, "", true, "", "", false,
        );
        offer(
            Target::Experience,
            hint(&["experience"]),
            String::new(),
            "经验问答",
            "待授权",
            "核对提问端、回答端与问题",
            "",
            "waiting",
            0,
            questions, "", true, "", "", false,
        );

        // Dependency evidence names an actual visible, unfinished task. It
        // elevates a prerequisite only when its own state needs human action.
        let live_ids = task_rows(d)
            .filter(|t| !matches!(t.state(), "done" | "hidden" | "abandoned" | "shelved")
                && t.raw["missing"] != true)
            .map(|t| t.id.into_owned())
            .collect::<HashSet<_>>();
        let prerequisites = items(&h["task_dependencies"]).iter()
            .filter(|edge| live_ids.contains(text(&edge["task_id"])))
            .map(|edge| text(&edge["depends_on_task_id"]))
            .collect::<HashSet<_>>();
        let mut addressed = HashMap::new();
        let mut linked = HashMap::new();
        for t in task_rows(d) {
            if t.id.is_empty() || t.raw["missing"] == true {
                continue;
            }
            let updated = stamp(&t.raw["updated_at"]);
            if matches!(
                t.state(),
                "blocked" | "shelved" | "abandoned" | "hidden" | "done"
            ) || t.raw["hold"] == true {
                if !t.sid.is_empty() {
                    linked
                        .entry((t.agent, t.sid))
                        .and_modify(|x: &mut i64| *x = (*x).max(updated))
                        .or_insert(updated);
                }
                addressed.insert(t.id.to_string(), updated);
            }
            if t.raw["hold"] == true && t.raw["conflict"] != true {
                continue;
            }
            let human_block = matches!(
                text(&t.raw["waiting_on"]).trim().to_lowercase().as_str(),
                "user" | "用户"
            );
            let (state, caption, human) = match t.state() {
                "blocked" if waiting_elsewhere(t.raw) => continue,
                "blocked" if human_block => ("blocked", "待决定", true),
                "blocked" => ("blocked", "核对阻塞", false),
                "review" => ("review", "待验收", true),
                "unsure" if t.raw["conflict"] == true => ("unsure", "待确认", true),
                _ => continue,
            };
            let unblocks = prerequisites.contains(t.id.as_ref());
            let revision = hint(&[
                state,
                t.title(),
                t.note(),
                t.agent,
                t.sid,
                text(&t.raw["waiting_on"]),
                text(&t.raw["summary"]),
                text(&t.raw["review_note"]),
                text(&t.raw["due"]),
                text(&t.raw["priority"]),
                if unblocks { "dependency" } else { "" },
            ]);
            offer(
                Target::Task(t.id.to_string()),
                hint(&["decision-task", &t.id]),
                revision,
                t.title(),
                caption,
                t.note(),
                t.agent,
                state,
                updated,
                1,
                t.sid,
                human,
                text(&t.raw["due"]),
                text(&t.raw["priority"]),
                unblocks,
            );
        }
        for row in &report.sessions {
            let s = &d["sessions"][row.index];
            let (a, sid) = (text(&s["agent"]), text(&s["id"]));
            if a.is_empty() || sid.is_empty() || row.routine || !follow::needs_reply(s) {
                continue;
            }
            // Old questions tied to a closed/suspended task or the same
            // blocker should not resurface. Preserve a *new* explicit question.
            let covered = linked
                .get(&(a, sid))
                .into_iter()
                .chain(
                    row.linked
                        .iter()
                        .filter_map(|&i| addressed.get(text(&h["tasks"][i]["id"]))),
                )
                .max();
            if covered.is_some_and(|&at| {
                row.updated <= at
                    || (text(&s["question_id"]).is_empty() && s["state"] != "waiting_for_user")
            }) {
                continue;
            }
            let human = s["state"] == "waiting_for_user"
                || !text(&s["question_id"]).is_empty()
                || matches!(text(&s["detail"]), "等待用户输入" | "等待用户回复" | "会话目标等待确认");
            // A generic source "waiting/blocked" is evidence of waiting, not
            // necessarily a human question. Keep it out of the decision badge.
            if !human {
                continue;
            }
            let name = text(&s["title"]).trim();
            let question = text(&s["question_id"]);
            let version = if question.is_empty() {
                text(&s["updated_at"])
            } else {
                question
            };
            offer(
                Target::Reply(a.into(), sid.into()),
                hint(&["reply", a, sid]),
                hint(&[text(&s["state"]), version, text(&s["detail"])]),
                if name.is_empty() {
                    "查看原会话"
                } else {
                    name
                },
                "待回复",
                text(&s["detail"]),
                a,
                "waiting",
                row.updated,
                1, sid, true, "", "", false,
            );
        }
        for o in items(&h["work_orders"])
            .iter()
            .chain(items(&h["capability_orders"]))
        {
            let id = text(&o["id"]);
            if o["status"] != "review" || id.is_empty() {
                continue;
            }
            let agent = text(&o["target"]["agent"]);
            offer(
                Target::Order,
                hint(&["order", id]),
                hint(&[
                    id,
                    text(&o["revision"]),
                    text(&o["summary"]),
                    text(&o["updated_at"]),
                ]),
                text(&o["target"]["name"]),
                "工单验收",
                text(&o["summary"]),
                agent,
                "review",
                stamp(&o["updated_at"]),
                1, "", true, "", "", false,
            );
        }
        for e in items(&h["inbox"])
            .iter()
            .filter(|e| e["status"] == "pending")
        {
            let id = text(&e["id"]);
            let (name, body) = work::inbox::card_text(e);
            if id.is_empty() || (name.is_empty() && body.is_empty()) {
                continue;
            }
            let label = match text(&e["kind"]) {
                "memory" => "记忆建议",
                "progress" => "进度建议",
                _ => "任务建议",
            };
            offer(
                Target::Inbox,
                hint(&["inbox", id]),
                hint(&[id, name, body, text(&e["created_at"])]),
                if name.is_empty() { body } else { name },
                label,
                body,
                text(&e["agent_id"]),
                "doing",
                stamp(&e["created_at"]),
                1, "", false, "", "", false,
            );
        }
        // Stable collection order for deferred rows; display rank is based
        // on the current clock so a deadline can become due without refresh.
        needs.sort_by(|a, b| a.rank(0).cmp(&b.rank(0)));
        let active =
            |v: &&Value| v["care"]["muted"] != true && !text(&v["care"]["kind"]).is_empty();
        let docs = crate::memory_checks::SOURCES
            .into_iter()
            .flat_map(|path| items(d.pointer(path).unwrap_or(&Value::Null)))
            .filter(active)
            .count();
        let caps = items(&d["capabilities"]["items"])
            .iter()
            .filter(active)
            .filter(|v| v["care"]["kind"] != "listed")
            .count();
        let groups = report
            .sessions
            .iter()
            .filter_map(|r| r.forwards)
            .filter(|&n| n > 1);
        Self {
            needs,
            runs: report.routines.iter().map(|r| r.count).sum(),
            failed: report
                .routines
                .iter()
                .filter(|r| d["sessions"][r.latest]["state"] == "failed")
                .count(),
            forwards: groups.clone().sum(),
            groups: groups.count(),
            idle: d["idle_days"].as_object().map_or(0, |v| v.len()),
            checks: report
                .rounds
                .iter()
                .filter(|r| !r.muted && r.evidenced_checks())
                .count(),
            carried: report
                .rounds
                .iter()
                .filter(|r| !r.muted && !r.hold && !r.limited && !r.carried.is_empty())
                .count(),
            docs,
            caps,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_human_decisions_contribute_and_later_questions_survive() {
        let earlier = "2026-12-19T13:10:00Z";
        let later = "2026-12-19T13:15:00Z";
        let mut d = json!({"hub":{
            "tasks":[
                {"id":"a","driver_agent":"codex","session_ref":"same","blocked":true,"status":"doing","title":"许可","updated_at":earlier},
                {"id":"b","driver_agent":"codex","session_ref":"b","status":"abandoned","updated_at":earlier},
                {"id":"c","driver_agent":"codex","session_ref":"c","status":"shelved","updated_at":earlier},
                {"id":"d","status":"review","missing":true}
            ],
            "inbox":[{"id":"ignored","status":"accepted","title":"处理过的建议"},{"id":"p","title":"建议","status":"pending"}],
            "capability_orders":[{"id":"one","status":"review","target":{"name":"清理"}}],
            "work_orders":[{"id":"one","status":"review","target":{"name":"清理"}}],
            "experience":{"pending":2}
        },
        "discovery":{"pending":[{"id":"r1"}]},
        "sessions":[
            {"agent":"codex","id":"same","state":"blocked","updated_at":earlier},
            {"agent":"dsh","id":"same","state":"waiting_for_user","updated_at":earlier},
            {"agent":"codex","id":"b","state":"waiting","updated_at":earlier},
            {"agent":"codex","id":"c","state":"waiting_for_user","updated_at":earlier},
            {"agent":"myagents","id":"timer","routine":"heartbeat","state":"failed","updated_at":later}
        ]});
        let get = |data: &Value| Brief::collect(data, &follow::analyze(data, 0));
        let first = get(&d);
        assert_eq!(first.count(0), 7);
        assert_eq!(
            first.needs.iter().filter(|n| n.label == "待回复").count(),
            1
        );
        assert!(first
            .needs
            .iter()
            .filter(|n| n.label == "待授权")
            .all(|n| n.snooze(0).is_none()));
        d["sessions"][0]["updated_at"] = json!(later);
        d["sessions"][0]["question_id"] = json!("different");
        assert_eq!(get(&d).count(0), 8);
    }
    #[test]
    fn recent_decisions_and_real_deadlines_precede_historical_reviews_without_mutating_tasks() {
        let now = stamp(&json!("2026-12-22T12:00:00Z"));
        let previous = "2026-07-01T08:00:00Z";
        let fresh = "2026-12-22T10:00:00Z";
        let mut data = json!({
            "hub": {
                "tasks": [
                    {"id":"accepted","status":"done","title":"本机已验收","updated_at":fresh},
                    {"id":"candidate","status":"doing","blocked":true,"waiting_on":"外部服务器",
                        "title":"候选包已构建，未部署","updated_at":fresh,"priority":"urgent"},
                    {"id":"blocked","status":"doing","blocked":true,"waiting_on":"user",
                        "title":"待用户决定阻塞","updated_at":fresh},
                    {"id":"due","status":"review","due":"2026-12-22T16:00:00Z",
                        "title":"今日到期验收","updated_at":previous},
                    {"id":"dependency","status":"review","title":"需验收的前置成果","updated_at":previous},
                    {"id":"dependent","status":"todo","updated_at":fresh},
                    {"id":"paused","status":"review","updated_at":fresh},
                    {"id":"held","status":"unsure","hold":true,"updated_at":fresh},
                    {"id":"user-done","status":"review","updated_at":fresh}
                ],
                "task_dependencies":[{"task_id":"dependent","depends_on_task_id":"dependency"}],
                "inbox":[{"id":"suggestion","status":"pending","title":"新的建议","created_at":fresh},
                         {"id":"suggestion","status":"pending","title":"新的建议","created_at":fresh}]
            },
            "local":{"pauses":{"paused":{"at":1}},"flags":{"user-done":"done"}}
        });
        for i in 0..5 {
            data["hub"]["tasks"].as_array_mut().unwrap().push(json!({
                "id":format!("old-{i}"),"status":"review","title":format!("旧验收 {i}"),
                "driver_agent":"workbuddy","session_ref":"old-session","updated_at":previous
            }));
        }
        let unchanged = data.clone();
        let report = follow::analyze(&data, now);
        let brief = Brief::collect(&data, &report);
        let active = brief.active(now);
        let active_tasks = active.iter().filter_map(|n| n.task_id()).collect::<Vec<_>>();
        assert_eq!(active_tasks.len(), 3);
        assert!(matches!(active_tasks[0], "dependency" | "due"));
        assert!(matches!(active_tasks[1], "dependency" | "due"));
        assert_eq!(active_tasks[2], "blocked");
        assert_eq!(active.last().unwrap().target, Target::Inbox);
        assert_eq!(brief.count(now), 4);
        let old = brief.needs.iter().filter(|n| n.old_review(now)).collect::<Vec<_>>();
        assert_eq!(old.len(), 5);
        assert!(old.iter().all(|n| n.source_group() == ("workbuddy", "old-session")));
        for (i, n) in active.iter().enumerate() {
            let focus = brief.focus(&data, now, i);
            assert!(std::ptr::eq(focus.need.unwrap(), *n));
        }
        assert!(!brief.needs.iter().any(|n| {
            matches!(n.task_id(), Some("candidate" | "accepted" | "held" | "paused" | "user-done"))
        }));
        data["hub"]["tasks"].as_array_mut().unwrap().retain(|t| t["id"] != "blocked");
        let quiet = Brief::collect(&data, &follow::analyze(&data, now));
        assert!(quiet.active(now).iter().all(|n| n.task_id() != Some("blocked")));
        assert_eq!(unchanged["hub"]["tasks"][0]["status"], "done");
        assert_eq!(unchanged["hub"]["tasks"][1]["blocked"], true);
        assert_eq!(unchanged["local"]["flags"]["user-done"], "done");
        assert_eq!(data["hub"]["tasks"][0], unchanged["hub"]["tasks"][0]);
    }

    #[test]
    fn reminders_expire_even_before_next_refresh() {
        let mut d = json!({"hub":{"tasks":[{"id":"a","title":"验收","status":"review"}]}});
        let report = follow::analyze(&d, 0);
        let a = Brief::collect(&d, &report);
        let (_, p) = a.needs[0].snooze(1000).unwrap();
        let until = p["until"].as_i64().unwrap();
        d["local"]["reminders"] = json!([p]);
        let b = Brief::collect(&d, &report);
        assert_eq!(b.count(until - 1), 0);
        assert_eq!(b.count(until), 1);
    }
}
