//! Only human decisions belong in the badge. Build this once from the same
//! state as the board. Nothing here can send messages or change task status.
use super::*;
use crate::identity::hint;
use std::collections::{HashMap, HashSet};
use work::tasks::task_rows;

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
impl Brief {
    pub fn count(&self, now: i64) -> usize {
        self.needs
            .iter()
            .filter(|n| !n.paused(now))
            .map(|n| n.count)
            .sum()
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
                         count: usize| {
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
            handoffs,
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
            questions,
        );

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
            ) {
                if !t.sid.is_empty() {
                    linked
                        .entry((t.agent, t.sid))
                        .and_modify(|x: &mut i64| *x = (*x).max(updated))
                        .or_insert(updated);
                }
                addressed.insert(t.id.to_string(), updated);
            }
            let (state, caption) = match t.state() {
                "blocked" => ("blocked", "待决定"),
                "review" => ("review", "待验收"),
                "unsure" if t.raw["conflict"] == true || t.raw["hold"] == true => {
                    ("unsure", "待确认")
                }
                _ => continue,
            };
            let revision = hint(&[
                state,
                t.title(),
                t.note(),
                t.agent,
                t.sid,
                text(&t.raw["waiting_on"]),
                text(&t.raw["summary"]),
                text(&t.raw["review_note"]),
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
                stamp(&t.raw["updated_at"]),
                1,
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
                1,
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
                1,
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
                1,
            );
        }
        needs.sort_by_key(|n| {
            (
                match n.target {
                    Target::Handoff | Target::Experience => 0,
                    Target::Reply(..) => 1,
                    Target::Task(_) if n.state == "blocked" => 2,
                    Target::Task(_) | Target::Order => 3,
                    Target::Inbox => 4,
                },
                std::cmp::Reverse(n.when),
            )
        });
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
