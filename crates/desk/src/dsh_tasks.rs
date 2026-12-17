//! Structured DSH task snapshots take precedence over the human prompt previews.
use super::{LastTurn, Projection, Row};
use crate::{
    extract::{request_titles, safe_text},
    Extracted, Session,
};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct TaskRows {
    todos: Row<Vec<Todo>>,
    agent_team: Row<Board>,
    goal: Row<Goal>,
    turn_outline: Row<Outline>,
    subagent: Row,
}

#[derive(Deserialize)]
struct Todo {
    content: String,
    status: String,
}

#[derive(Deserialize, Default)]
struct Board {
    id: Option<String>,
    #[serde(default)]
    tasks: Vec<TeamTask>,
}

#[derive(Deserialize)]
struct TeamTask {
    id: String,
    subject: String,
    status: String,
    #[serde(default, rename = "blockedBy")]
    blocked_by: Vec<String>,
}

#[derive(Deserialize, Default)]
struct Goal {
    current: Option<Current>,
    failure: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct Current {
    goal: Objective,
    #[serde(rename = "updatedAt")]
    updated_at: i64,
}

#[derive(Deserialize)]
struct Objective {
    id: String,
    objective: String,
    phase: String,
}

#[derive(Deserialize, Default)]
struct Outline {
    #[serde(default)]
    turns: Vec<Preview>,
}

// DSH turnOutline stores the first user-originated text preview per turn
// (at most 50 UTF-16 code units). A reply is never a new task. Retain only
// the task ID in a completion receipt, never the reply or a tool event.
#[derive(Deserialize)]
struct Preview {
    seq: u64,
    prompt: String,
    turn: Option<u64>,
    #[serde(default, rename = "response", deserialize_with = "receipt")]
    receipt: Option<String>,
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
        if last.turn != Some(turn.number) || !project_close_request(&last.prompt) {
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
    bytes: &[u8],
    session: &mut Session,
    turn: Option<LastTurn>,
    hub: &Value,
    out: &mut Vec<Extracted>,
) {
    let Ok(projection) = serde_json::from_slice::<Projection<TaskRows>>(bytes) else {
        return;
    };
    let rows = projection.record.rows;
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
    let digest = value.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    format!("{kind}-{digest:016x}")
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
        "completed" | "complete" => "done",
        "pending" | "paused" => "todo",
        "in_progress" | "active" | "blocked" => "doing",
        _ => "",
    }
}

// A snapshot may contain only the individual steps of the original request.
// Use its subject and the opening prompt as exclusions, never as evidence of
// the state of a later request. Keep dates and qualifiers (e.g. 三月 vs 四月).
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
    let outputs = "文章 论文 稿件 文稿 初稿 宣传稿 新闻稿 发言稿 讲话稿 演讲稿 脚本 文案 提纲 总结 纪要 推文 公众号稿
        报表 报告 汇报 简报 周报 月报 年报 材料 清单 表格 数据表 台账 演示文稿 幻灯片 ppt pptx
        海报 插图 封面 图标 logo 方案 计划书 策划案 邮件 合同 通知 函件 邀请函 教案 课件 建议书 申请书 日程表 计划";
    let specific = match action {
        Some("调研" | "调查" | "研究") => subject.chars().count() >= 4,
        Some(_) => outputs.split_whitespace().any(|suffix| {
            subject
                .strip_suffix(suffix)
                .is_some_and(|topic| topic.chars().count() >= 2)
        }),
        None => false,
    };
    let dependent = "这个 那个 这份 那份 这篇 那篇 上面 上述 前面 之前 刚才 原来 原有 同样 同一
        继续 重新 修改 补充 一版 一遍 为什么 怎么 如何 能否 是不是";
    let independent = specific
        && !dependent
            .split_whitespace()
            .any(|word| subject.contains(word));
    (subject, independent)
}

fn same_subject(a: &str, b: &str) -> bool {
    a == b || (a.chars().count().min(b.chars().count()) >= 3 && (a.contains(b) || b.contains(a)))
}

impl TaskRows {
    fn extract(self, session: &Session, out: &mut Vec<Extracted>, closed: bool) {
        let mut keys = HashSet::new();
        let mut add = |key: String,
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

        let mut subjects: Vec<_> = team
            .iter()
            .map(|t| &t.subject)
            .chain(todos.iter().map(|t| &t.content))
            .chain(goal.iter().map(|g| &g.goal.objective))
            .map(|text| delivery(text).0)
            .collect();
        let structured = !subjects.is_empty();
        let mut titles = HashSet::new();
        let turns = self.turn_outline.val.unwrap_or_default().turns;
        // DSH does not record creation turns for todos. Skip the initial brief
        // and never infer a new deliverable from a cut-off or incomplete turn.
        let opening = turns
            .iter()
            .find(|t| !t.prompt.trim().is_empty())
            .map(|t| t.seq);
        for turn in turns {
            if turn.prompt.encode_utf16().take(51).count() > 50
                || (structured
                    && (turn.prompt.trim_end().ends_with(['…', '？', '?'])
                        || turn.prompt.trim_end().ends_with("...")))
            {
                continue;
            }
            for (n, label) in request_titles(&turn.prompt).into_iter().enumerate() {
                if structured {
                    let (subject, independent) = delivery(&label);
                    if Some(turn.seq) == opening {
                        subjects.push(subject);
                        continue;
                    }
                    if !independent || subjects.iter().any(|s| same_subject(&subject, s)) {
                        continue;
                    }
                    subjects.push(subject);
                }
                if titles.insert(label.to_lowercase()) {
                    add(
                        if n == 0 {
                            format!("turn-{}", turn.seq)
                        } else {
                            format!("turn-{}-{n}", turn.seq)
                        },
                        &label,
                        "",
                        false,
                        "用户请求",
                        None,
                    );
                }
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
