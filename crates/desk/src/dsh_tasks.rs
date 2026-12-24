//! Structured DSH task snapshots take precedence over the human prompt previews.
use super::{LastTurn, Rows as TaskRows};
use crate::{
    extract::{request_titles, safe_text},
    Extracted, Session,
};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Item {
    id: String,
    subject: String,
    content: String,
    pub(super) status: String,
    pub(super) blocked_by: Vec<String>,
}
#[derive(Deserialize, Default)]
pub(super) struct Board {
    id: Option<String>,
    #[serde(default)]
    pub(super) tasks: Vec<Item>,
}

#[derive(Deserialize, Default)]
pub(super) struct Goal {
    pub(super) current: Option<Current>,
    pub(super) failure: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
pub(super) struct Current {
    pub(super) goal: Objective,
    #[serde(rename = "updatedAt")]
    pub(super) updated_at: i64,
}

#[derive(Deserialize)]
pub(super) struct Objective {
    #[serde(default)]
    id: String,
    #[serde(default)]
    objective: String,
    pub(super) phase: String,
}

#[derive(Deserialize, Default)]
pub(super) struct Outline {
    #[serde(default)]
    turns: Vec<Preview>,
}

// DSH turnOutline stores the first user-originated text preview per turn
// (at most 50 UTF-16 code units). A reply is never a new task. Retain only
// the task ID in a completion receipt, never the reply or a tool event.
#[derive(Deserialize)]
struct Preview {
    #[serde(default)]
    seq: u64,
    prompt: Option<String>,
    turn: Option<u64>,
    #[serde(default, rename = "response", deserialize_with = "receipt")]
    receipt: Option<String>,
}

impl Outline {
    pub(super) fn clipped(self, last: u64) -> Option<Vec<(u64, String)>> {
        if self.turns.len() as u64 != last || last > 4096 {
            return None;
        }
        let mut result = Vec::new();
        for (i, turn) in self.turns.into_iter().enumerate() {
            if turn.turn != Some(i as u64 + 1) {
                return None;
            }
            let text = turn.prompt.unwrap_or_default();
            result.push((turn.seq, text.trim_end_matches('…').to_owned()));
        }
        Some(result)
    }
}

fn receipt<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let value = Value::deserialize(d)?;
    let Some(reply) = value.as_str().filter(|s| s.len() <= 1024) else {
        return Ok(None);
    };
    let first = reply
        .trim_start_matches([' ', '*'])
        .split(['。', '\n'])
        .next()
        .unwrap_or("");
    if !(first.starts_with("已") || first.starts_with("项目已") || first.starts_with("任务已"))
        || !["标记为已完成", "标为已完成", "已结项", "移到「已完成」"]
            .iter()
            .any(|s| first.contains(s))
        || [
            "未能",
            "失败",
            "无法",
            "尚未",
            "不能",
            "没有",
            "尝试",
            "待验收",
        ]
        .iter()
        .any(|s| first.contains(s))
    {
        return Ok(None);
    }
    let mut ids = reply
        .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'))
        .filter(|s| {
            s.len() == 10 && s.starts_with("t-") && s[2..].bytes().all(|b| b.is_ascii_hexdigit())
        });
    let id = ids.next();
    Ok(id
        .filter(|id| ids.all(|other| other == *id))
        .map(str::to_owned))
}

fn project_close_request(prompt: &str) -> bool {
    let text: String = prompt.chars().filter(|c| !c.is_whitespace()).collect();
    let mut s = text.trim_end_matches(['。', '！', '!', '.']);
    for prefixes in [
        &["请", "麻烦"][..],
        &["帮我"],
        &["把", "将"],
        &["这个", "当前", "该", "本"],
    ] {
        if let Some(rest) = prefixes.iter().find_map(|p| s.strip_prefix(p)) {
            s = rest;
        }
    }
    matches!(
        s,
        "项目标记为已完成"
            | "项目标记为完成"
            | "项目标为已完成"
            | "项目标为完成"
            | "项目结项"
            | "项目已完成"
            | "结束这个项目"
            | "标记项目为已完成"
            | "标记项目为完成"
    )
}

impl TaskRows {
    // A DSH lead may finish the project in Trellis without updating its native
    // team checklist. Require a project-wide instruction AND the matching Hub
    // transition in that exact closed turn. An idle agent is not evidence.
    fn closed_project<'a>(
        &'a self,
        session: &Session,
        turn: Option<LastTurn>,
        hub: &Value,
    ) -> Option<&'a str> {
        let turn = turn?;
        let team = self.agent_team.val.as_ref()?;
        if !matches!(session.state.as_str(), "idle" | "done")
            || self
                .subagent
                .val
                .as_ref()
                .is_some_and(|v| v["identity"].is_object())
            || team.id.as_deref()? != session.id
            || !team
                .tasks
                .iter()
                .any(|t| matches!(status(&t.status), "doing" | "todo"))
        {
            return None;
        }
        let last = self.turn_outline.val.as_ref()?.turns.last()?;
        if last.turn != Some(turn.number) || !project_close_request(last.prompt.as_deref()?) {
            return None;
        }
        let id = last.receipt.as_deref()?;
        let task = hub["tasks"].as_array()?.iter().find(|t| t["id"] == id)?;
        if task["driver_agent"] != "dsh" || task["status"] != "done" || task["blocked"] == true {
            return None;
        }
        let at = DateTime::parse_from_rfc3339(task["updated_at"].as_str()?)
            .ok()?
            .timestamp_millis();
        // Hub timestamps can be rounded down to whole seconds.
        (at <= turn.end_ms && at.saturating_add(999) >= turn.prompt_ms).then_some(id)
    }
}

pub(super) fn read_board(
    rows: TaskRows,
    session: &mut Session,
    turn: Option<LastTurn>,
    hub: &Value,
    out: &mut Vec<Extracted>,
) {
    if !session.hints.child {
        if let Some(outline) = &rows.turn_outline.val {
            // An exactly full projection can end halfway through a path.
            for text in outline
                .turns
                .iter()
                .filter_map(|turn| turn.prompt.as_deref())
            {
                if text.encode_utf16().count() < 50 && !text.ends_with('…') {
                    session.hints.scope.observe(text);
                    session.hints.outline.see(text);
                } else {
                    session.hints.outline.clipped = true;
                }
            }
        }
    }
    let closed = rows.closed_project(session, turn, hub);
    if let Some(id) = closed {
        session.detail = format!("项目已结项（Hub {id}） · DSH 原始记录 · {}", session.detail);
        session.state = "done".into();
    }
    let is_closed = closed.is_some();
    rows.extract(session, out, is_closed);
}

// DSH todo/write replaces the complete list and assigns no item IDs. Hide
// raw text from keys while keeping identity across reorder and status changes.
fn key(kind: &str, value: &str) -> String {
    format!("{kind}-{}", crate::identity::fnv_id(value))
}

fn title(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if !safe_text(raw) || raw.starts_with(['<', '{', '[']) || raw.contains("://") {
        return None;
    }
    let line = raw
        .lines()
        .next()?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = line.chars();
    let mut label: String = chars.by_ref().take(84).collect();
    if chars.next().is_some() {
        label.push('…');
    }
    (!label.is_empty()).then_some(label)
}

fn status(raw: &str) -> &'static str {
    match raw {
        "complete" => "done",
        "active" | "blocked" => "doing",
        other => crate::extract::checklist_status(other).unwrap_or(""),
    }
}

// Compare a request to a checklist item without requiring a particular kind
// of output. Keep dates and qualifiers (e.g. 三月 vs 四月).
fn delivery(label: &str) -> (String, bool) {
    let compact = label
        .split(['，', ',', '。', '；', ';'])
        .find(|s| {
            !matches!(
                s.trim(),
                "另外" | "还有" | "顺便" | "新任务" | "接下来" | "然后"
            )
        })
        .unwrap_or_default()
        .to_lowercase()
        .replace(|c: char| !c.is_alphanumeric(), "");
    let mut task = compact.as_str();
    let prefixes = "另一个任务 新任务 接下来 另外 另请 顺便 同时 然后 还有 还要 再 麻烦你 麻烦 帮我 帮忙 请你 请 需要你 我需要 我想 我要 为我 给我";
    while let Some(rest) = prefixes
        .split_whitespace()
        .find_map(|p| task.strip_prefix(p))
    {
        task = rest;
    }
    let verbs = "撰写 编写 起草 草拟 拟定 拟写 写 制作 生成 编制 创建 做 设计 绘制 准备 整理 汇总 编排 策划 调研 调查 研究";
    let action = verbs.split_whitespace().find(|v| task.starts_with(v));
    let mut subject = &task[action.map_or(0, str::len)..];
    for words in [
        "一下",
        "一篇 一份 一套 一个 一张 一封 一款 篇 份 个 张 封",
        "关于",
    ] {
        if let Some(rest) = words
            .split_whitespace()
            .find_map(|p| subject.strip_prefix(p))
        {
            subject = rest;
        }
    }
    let subject = subject.replace('的', "");
    // request_titles already requires a request or deliverable. In a session
    // with a plan, asking for just another format can refer to existing work.
    let specific = !subject.is_empty()
        && !matches!(
            subject.as_str(),
            "ppt" | "pptx" | "word" | "excel" | "pdf" | "幻灯片"
        );
    let dependent = "这个 那个 这份 那份 这篇 那篇 上面 上述 前面 之前 刚才 原来 原有 同样 同一
        继续 重新 一版 一遍 为什么 怎么 如何 能否 是不是";
    let independent = specific
        && !dependent
            .split_whitespace()
            .any(|word| subject.contains(word));
    (subject, independent)
}

fn same_subject(item: &str, request: &str) -> bool {
    // A step may be "年度汇报 PPT 排版" for a request for "年度汇报 PPT".
    // The reverse is unsafe: "翻译年度汇报 PPT" can be a separate task.
    item == request || (request.chars().count() >= 3 && item.contains(request))
}

impl TaskRows {
    fn extract(self, session: &Session, out: &mut Vec<Extracted>, closed: bool) {
        let start = out.len();
        let mut keys = HashSet::new();
        let mut add = |out: &mut Vec<Extracted>,
                       key: String,
                       text: &str,
                       raw: &str,
                       blocked: bool,
                       source: &str,
                       timestamp: Option<i64>| {
            let Some(title) = title(text) else {
                return;
            };
            if !keys.insert(key.clone()) {
                return;
            }
            let updated_at = timestamp
                .and_then(DateTime::<Utc>::from_timestamp_millis)
                .map(|t| t.to_rfc3339_opts(SecondsFormat::Millis, true))
                .unwrap_or_else(|| session.updated_at.clone());
            out.push(Extracted {
                agent: "dsh".into(),
                session: session.id.clone(),
                key,
                title,
                status: status(raw).into(),
                blocked,
                source: source.into(),
                updated_at,
                topic_order: 0,
            });
        };

        let team = self.agent_team.val.unwrap_or_default().tasks;
        let done: HashSet<_> = team
            .iter()
            .filter(|t| t.status == "completed")
            .map(|t| t.id.as_str())
            .collect();
        for item in &team {
            if item.status == "deleted" || item.id.is_empty() {
                continue;
            }
            let blocked = !closed
                && item.status != "completed"
                && item.blocked_by.iter().any(|id| !done.contains(id.as_str()));
            let (raw, source) = match (closed, status(&item.status)) {
                (true, "doing") => ("completed", "项目结项（原进行中）"),
                (true, "todo") => ("completed", "项目结项（原待办）"),
                _ => (item.status.as_str(), "团队任务"),
            };
            add(
                out,
                key("team", &item.id),
                &item.subject,
                raw,
                blocked,
                source,
                None,
            );
        }
        let todos = self.todos.val.unwrap_or_default();
        for item in &todos {
            add(
                out,
                key("todo", item.content.trim()),
                &item.content,
                &item.status,
                false,
                "会话待办",
                None,
            );
        }
        let goal = self
            .goal
            .val
            .filter(|g| g.failure.is_none())
            .and_then(|g| g.current);
        if let Some(current) = &goal {
            let g = &current.goal;
            add(
                out,
                key("goal", &g.id),
                &g.objective,
                &g.phase,
                g.phase == "blocked",
                "会话目标",
                Some(current.updated_at),
            );
        }
        if self.subagent.val.is_some_and(|v| v["identity"].is_object()) {
            return;
        }

        let subjects: Vec<_> = out[start..]
            .iter()
            .map(|item| delivery(&item.title).0)
            .collect();
        let structured = !subjects.is_empty();
        let mut turns = self.turn_outline.val.unwrap_or_default().turns;
        turns.sort_by_key(|t| t.seq);
        let mut opening = None;
        let mut requests = Vec::new();
        for turn in turns {
            let Some(prompt) = turn
                .prompt
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
            else {
                continue;
            };
            opening.get_or_insert(turn.seq);
            if prompt.encode_utf16().take(51).count() > 50
                || project_close_request(prompt)
                || (structured && (prompt.ends_with(['…', '？', '?']) || prompt.ends_with("...")))
            {
                continue;
            }
            for (n, label) in request_titles(prompt).into_iter().enumerate() {
                let (subject, independent) = delivery(&label);
                if !structured || independent {
                    requests.push((turn.seq, n, label, subject));
                }
            }
        }
        // DSH only keeps the latest checklist. Usually it represents the
        // opening brief, but a later request may have replaced it entirely.
        let later: HashSet<_> = requests
            .iter()
            .filter(|(seq, _, _, _)| Some(*seq) != opening)
            .map(|(_, _, _, subject)| subject)
            .collect();
        let replaced = subjects.iter().all(|subject| later.contains(subject));
        let mut represented = HashSet::new();
        let mut seen = HashMap::<String, usize>::new();
        for (seq, n, label, subject) in requests {
            // The projection's seq, not a timestamp assigned to the session
            // as a whole, is evidence of the order of these requests.
            let order = seq.saturating_add(1);
            if let Some(i) = subjects
                .iter()
                .position(|s| s == &subject)
                .or_else(|| subjects.iter().position(|s| same_subject(s, &subject)))
            {
                out[start + i].topic_order = order;
                continue;
            }
            if structured && !replaced && Some(seq) == opening && n == 0 {
                represented.insert(subject);
                continue;
            }
            if represented.contains(&subject) {
                continue;
            }
            // A return to an earlier topic should keep its local flags and
            // notes. A new title gets the same stable turn key as before.
            let fingerprint = if structured {
                subject
            } else {
                label.to_lowercase()
            };
            if let Some(&i) = seen.get(&fingerprint) {
                out[i].topic_order = order;
                continue;
            }
            let id = if n == 0 {
                format!("turn-{seq}")
            } else {
                format!("turn-{seq}-{n}")
            };
            let i = out.len();
            add(out, id, &label, "", false, "用户请求", None);
            if let Some(row) = out.get_mut(i) {
                row.topic_order = order;
                seen.insert(fingerprint, i);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn extract(rows: Value) -> Vec<Extracted> {
        let rows: TaskRows = serde_json::from_value(rows).unwrap();
        let session = Session {
            agent: "dsh".into(),
            id: "session-demo".into(),
            title: "demo".into(),
            workspace: String::new(),
            updated_at: "2026-12-17T01:02:03Z".into(),
            state: "idle".into(),
            detail: String::new(),
            messages: None,
            hints: Default::default(),
        };
        let mut out = Vec::new();
        rows.extract(&session, &mut out, false);
        out
    }

    #[test]
    fn explicit_tasks_and_dependency_state_take_precedence() {
        let tasks = extract(json!({
            "agentTeam":{"val":{"tasks":[
                {"id":"1","subject":"设计","status":"completed"},
                {"id":"2","subject":"开发","status":"in_progress","blockedBy":["1"]},
                {"id":"3","subject":"验收","status":"pending","blockedBy":["2"]},
                {"id":"4","subject":"已删除","status":"deleted"}
            ]}},
            "todos":{"val":[{"content":"测试","status":"completed"},{"content":"API_KEY=private","status":"pending"}]},
            "goal":{"val":{"current":{"updatedAt":5000,"goal":{"id":"goal-id","objective":"交付新版","phase":"blocked"}}}},
            "turnOutline":{"val":{"turns":[{"seq":1,"prompt":"帮我实现桌面程序"}]}}
        }));
        assert_eq!(tasks.len(), 5);
        assert_eq!(tasks[0].status, "done");
        assert_eq!(tasks[1].status, "doing");
        assert!(!tasks[1].blocked);
        assert!(tasks[2].blocked);
        assert_eq!(tasks[3].status, "done");
        assert!(tasks[4].blocked);
        assert_eq!(tasks[4].updated_at, "1970-01-01T00:00:05.000Z");
    }

    #[test]
    fn later_deliverables_are_unconfirmed_and_do_not_repeat_the_plan() {
        let rows = json!({
            "agentTeam":{"val":{"tasks":[
                {"id":"1","subject":"汇总三月销售报表","status":"completed"}
            ]}},
            "todos":{"val":[{"content":"年度汇报 PPT 排版","status":"in_progress"}]},
            "goal":{"val":{"current":{"updatedAt":5000,"goal":{"id":"g","objective":"完善秋季活动方案","phase":"completed"}}}},
            "turnOutline":{"val":{"turns":[
                {"seq":1,"prompt":"帮我撰写运营分析报告"},
                {"seq":2,"prompt":"再写一份运营分析报告"},
                {"seq":3,"prompt":"请制作一份年度汇报PPT"},
                {"seq":4,"prompt":"请编制三月销售报表；编制四月销售报表"},
                {"seq":5,"prompt":"另外，请帮我起草秋季活动方案"},
                {"seq":6,"prompt":"再帮我写一篇关于数字营销的文章"},
                {"seq":7,"prompt":"撰写数字营销文章"},
                {"seq":8,"prompt":"调研海外零售市场；设计招聘海报"}
            ]}}
        });
        let tasks = extract(rows);
        assert_eq!(tasks.len(), 7);
        assert_eq!(tasks[0].status, "done");
        assert_eq!(tasks[1].status, "doing");
        assert_eq!(tasks[2].status, "done");
        let added = &tasks[3..];
        assert_eq!(
            added.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(),
            ["turn-4-1", "turn-6", "turn-8", "turn-8-1"]
        );
        assert!(added
            .iter()
            .all(|t| t.source == "用户请求" && t.status.is_empty() && !t.blocked));
        assert_eq!(added[2].topic_order, added[3].topic_order);
        assert!(added[2].topic_order > added[1].topic_order);
        assert!(added[1].topic_order > added[0].topic_order);
    }

    #[test]
    fn a_stale_plan_does_not_hide_later_unrelated_requests() {
        let tasks = extract(json!({
            "todos":{"val":[{"content":"编制季度销售报表","status":"completed"}]},
            "turnOutline":{"val":{"turns":[
                {"seq":0,"prompt":"帮我编制季度销售报表"},
                {"seq":130,"prompt":"部署个人主页到服务器"},
                {"seq":60,"prompt":"检查办公室网络故障"},
                {"seq":145,"prompt":"请继续"},
                {"seq":148,"prompt":"再改一下"},
                {"seq":150,"prompt":null,"response":"请整理别的文件"}
            ]}}
        }));
        assert_eq!(tasks.len(), 3);
        assert_eq!(tasks[0].status, "done");
        assert_eq!(tasks[0].topic_order, 1);
        assert_eq!(tasks[1].key, "turn-60");
        assert_eq!(tasks[2].key, "turn-130");
        assert_eq!(tasks[2].title, "部署个人主页到服务器");
        assert!(tasks[1..].iter().all(|t| t.status.is_empty()));
        assert!(tasks[2].topic_order > tasks[1].topic_order);
    }

    #[test]
    fn latest_checklist_can_correspond_to_a_later_topic() {
        let tasks = extract(json!({
            "todos":{"val":[
                {"content":"检查办公室网络故障","status":"in_progress"},
                {"content":"部署个人主页到服务器","status":"pending"}
            ]},
            "turnOutline":{"val":{"turns":[
                {"seq":4,"prompt":"制作迎新活动海报"},
                {"seq":10,"prompt":"检查办公室网络故障；部署个人主页到服务器"}
            ]}}
        }));
        assert_eq!(tasks.len(), 3);
        assert_eq!(tasks[0].status, "doing");
        assert_eq!(tasks[0].topic_order, 11);
        assert_eq!(tasks[1].status, "todo");
        assert_eq!(tasks[1].topic_order, 11);
        assert_eq!(tasks[2].key, "turn-4");
        assert_eq!(tasks[2].title, "制作迎新活动海报");
        assert!(tasks[2].status.is_empty());
        assert!(tasks[0].topic_order > tasks[2].topic_order);
    }

    #[test]
    fn returning_to_a_prior_request_keeps_its_key_and_renews_the_topic() {
        let tasks = extract(json!({"turnOutline":{"val":{"turns":[
            {"seq":3,"prompt":"调研苏州周末路线"},
            {"seq":8,"prompt":"检查家中服务器状态"},
            {"seq":10,"prompt":"调研苏州周末路线"},
            {"seq":12,"prompt":"谢谢"}
        ]}}}));
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].key, "turn-3");
        assert_eq!(tasks[0].topic_order, 11);
        assert!(tasks[0].topic_order > tasks[1].topic_order);
    }

    #[test]
    fn structured_sessions_reject_edits_ambiguous_prompts_and_child_instructions() {
        let mut rows = json!({
            "todos":{"val":[{"content":"拟定采购计划","status":"pending"}]},
            "turnOutline":{"val":{"turns":[
                {"seq":1,"prompt":"整理供应链报表"},
                {"seq":2,"prompt":"请继续写上面的文章"},
                {"seq":3,"prompt":"这份报表改成蓝色"},
                {"seq":4,"prompt":"顺便做个PPT"},
                {"seq":5,"prompt":"写一篇市场文章；密码=1234"},
                {"seq":6,"prompt":"帮我整理客户报表，备注…"},
                {"seq":7,"prompt":"请帮我做年度盘点报告？"},
                {"seq":8,"prompt":"请帮我整理之前的访谈纪要"},
                {"seq":9,"prompt":"谢谢","response":"制作产品海报"},
                {"seq":10,"prompt":"再做一版市场报告"},
                {"seq":11,"prompt":"调研一下怎么做年度汇报"},
                {"seq":12,"prompt":"制作市场推广海报..."}
            ]}}
        });
        assert_eq!(extract(rows.clone()).len(), 1);
        rows["turnOutline"]["val"]["turns"][1]["prompt"] = json!("帮我起草培训通知");
        assert_eq!(extract(rows.clone()).len(), 2);
        rows["subagent"] = json!({"val":{"identity":{"mode":"worker"}}});
        let tasks = extract(rows);
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].source, "会话待办");
    }

    #[test]
    fn preserve_first_request_key_when_splitting_an_office_list() {
        let tasks = extract(json!({"turnOutline":{"val":{"turns":[
            {"seq":7,"prompt":"整理周报；起草会议纪要；设计海报"},
            {"seq":10,"prompt":"请继续"}
        ]}}}));
        assert_eq!(tasks.len(), 3);
        assert_eq!(tasks[0].key, "turn-7");
        assert_eq!(tasks[2].key, "turn-7-2");
        assert!(tasks.iter().all(|t| t.status.is_empty()));
    }

    #[test]
    fn user_fallback_drops_chat_repeats_and_subagent_instructions() {
        let mut rows = json!({"turnOutline":{"val":{"turns":[
            {"seq":1,"prompt":"谢谢","response":"请帮我创建项目"},
            {"seq":5,"prompt":"帮我实现桌面程序"},
            {"seq":6,"prompt":"帮我实现桌面程序"},
            {"seq":7,"prompt":"请帮我检查授权密码"},
            {"seq":9,"prompt":"整理这次的测试报告"}
        ]}}});
        let tasks = extract(rows.clone());
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].key, "turn-5");
        assert!(tasks.iter().all(|t| t.status.is_empty()));
        rows["subagent"] = json!({"val":{"identity":{"mode":"worker"}}});
        assert!(extract(rows).is_empty());
    }
}
