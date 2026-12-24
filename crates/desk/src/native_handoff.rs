//! A project page can show many independent jobs. Drafts and grants may
//! only use the selected task's own report and applicable decisions.
use super::*;
use crate::{project_outline as outline, projects::book};
use trellis_local::continuation::{artifact, safe, Brief};

impl Screen {
    pub(in crate::window) fn active_handoff(&self) -> Option<&str> {
        if let Some(f) = self.tools.form.as_ref().filter(|f| f.op == "handoff-copy") {
            return f.p["source"].as_str();
        }
        if let Some((_, ("mcp-access", p))) = &self.confirm {
            return p["id"].as_str();
        }
        let id = &self.tools.current_task;
        (!id.is_empty() && self.route.task_focus == *id).then_some(id)
    }

    pub(in crate::window) fn read_task_context(&self, id: &str) -> Option<Action> {
        let d = &self.snapshot.data;
        if d["hub"]["server"]["demo"] != false {
            return None;
        }
        let task = tasks::task_rows(d).find(|t| t.id == id && t.state() != "hidden")?;
        if task.project_id().is_empty()
            || crate::project_history::task_source(d, task.raw, task.project_id()).is_none()
            || d["view_opened"]["id"] == task.project_id()
            || d["view_opened"]["task"] == id
        {
            return None;
        }
        Some(("state", json!({"read_task":id})))
    }
}

fn allowed(line: &str) -> bool {
    safe(line)
        && crate::extract::public_message(line)
        && !line.ends_with('…')
        && !line.ends_with("...")
}

// A newer report with no shareable content supersedes older information too.
fn report(d: &Value, task: &tasks::Task<'_>, out: &mut Brief) -> bool {
    if !task.raw["id"].is_string() {
        return false;
    }
    let Some(event) = items(&d["hub"]["task_events"])
        .iter()
        .find(|v| v["subject"] == task.id.as_ref() && v["kind"] == "mcp.report_progress")
    else {
        return false;
    };
    add_report(event, out);
    true
}

fn add_report(event: &Value, out: &mut Brief) {
    let Ok(payload) = serde_json::from_str::<Value>(text(&event["detail"])) else {
        return;
    };
    let summary = text(&payload["summary"]);
    if !allowed(summary) {
        return;
    }
    out.report = summary.to_owned();
    if let Some(evidence) = items(&payload["evidence"])
        .iter()
        .filter_map(Value::as_str)
        .find(|e| artifact(e))
    {
        out.artifact = evidence.to_owned();
    }
}

pub(in crate::window) fn supplement(d: &Value, t: &Value) -> Brief {
    let task = tasks::Task::read(d, t);
    let mut out = Brief::default();
    if task.state() == "hidden" {
        return out;
    }
    let has_report = report(d, &task, &mut out);
    if matches!(task.state(), "shelved" | "abandoned") {
        out.restriction = format!("任务已{}，不要继续执行。", label(task.state()));
    }
    let project = task.project_id();
    if project.is_empty() || !t["view_issue"].is_null() {
        return out;
    }
    let Some(p) = items(&d["project_views"])
        .iter()
        .find(|p| p["id"] == project && p["kind"] != "unassigned" && !text(&p["key"]).is_empty())
    else {
        return out;
    };
    let source = crate::project_history::task_source(d, t, project).filter(|s| {
        s["view_reading"]["restricted"] != true && s["view_outline"]["restricted"] != true
    });
    let selected = source.and_then(|s| {
        let mut work = items(&s["view_work"]).iter().filter(|w| {
            let request = text(&w["request"]);
            !request.is_empty()
                && (request == text(&t["title"])
                    || request == text(&t["summary"])
                    || request == text(&t["request"]))
        });
        // A second matching request, even a truncated one, is ambiguous.
        work.next().filter(|w| {
            work.next().is_none() && w["exact"] == true && items(&w["context"]).is_empty()
        })
    });
    let session_key = source
        .filter(|s| {
            selected.is_some()
                && s["view_reading"]["complete"] == true
                && items(&s["view_work"]).len() == 1
        })
        .map(book::key);
    let decisions = items(&d["local"]["tracking"]["book"]["books"][text(&p["key"])]);
    for n in decisions
        .iter()
        .filter(|n| n["kind"] == "decision" && n["retired"].as_i64().unwrap_or(0) == 0)
    {
        let origin = text(&n["source"]);
        if !origin.is_empty() && Some(origin) != session_key.as_deref() {
            continue;
        }
        let (note, why) = (text(&n["note"]), text(&n["reason"]));
        if !allowed(note) || (!why.is_empty() && !allowed(why)) {
            continue;
        }
        if outline::stop(note) {
            if out.restriction.is_empty() {
                out.restriction = note.to_owned();
            }
        } else if out.decision.is_empty() {
            out.decision = note.to_owned();
            out.reason = why.to_owned();
        }
    }
    if out.restriction.is_empty() && source.is_some_and(|s| Screen::request_held(s, task.title())) {
        out.restriction = "原请求有暂停或范围限制，请先核对，勿自行恢复。".into();
    }
    let Some(w) = selected else { return out };
    if out.restriction.is_empty()
        && outline::stop(text(&w["request"]))
        && allowed(text(&w["request"]))
    {
        out.restriction = text(&w["request"]).to_owned();
    }
    if !has_report && allowed(text(&w["answer"])) {
        out.report = text(&w["answer"]).to_owned();
        if artifact(text(&w["artifact"])) {
            out.artifact = text(&w["artifact"]).to_owned();
        }
        if w["later"]["checked"] == true && allowed(text(&w["later"]["description"])) {
            let checked = format!(
                "{}。后续核验通过，{}",
                out.report.trim_end_matches('。'),
                text(&w["later"]["description"])
            );
            if allowed(&checked) {
                out.report = checked;
            }
        } else if allowed(text(&w["pending"])) {
            out.remaining = text(&w["pending"]).to_owned();
        }
    }
    out
}

pub(super) fn draft(d: &Value, t: &Value) -> String {
    let mut result = String::new();
    for (k, caption) in [
        ("title", "任务"),
        ("summary", "目标与现状"),
        ("blocked_reason", "阻塞"),
        ("waiting_on", "正在等待"),
        ("due", "截止日期"),
    ] {
        if let Some(s) = t[k].as_str().filter(|s| allowed(s)) {
            result.push_str(&format!("{caption} · {s}\n"));
        }
    }
    let task = tasks::Task::read(d, t);
    if !text(&t["status"]).is_empty() {
        result.push_str(&format!("当前状态 · {}\n", label(task.state())));
    }
    let supplement = supplement(d, t);
    result.push_str(&supplement.preview());
    if !supplement.restriction.is_empty() {
        result.push_str("下一步 · 先核对限制是否仍然适用，勿自行恢复。\n");
    } else if task.state() == "review" {
        result.push_str("下一步 · 核对上次交付，等待用户验收。\n");
    } else if !matches!(task.state(), "done" | "hidden") {
        let next = text(&t["next_action"]);
        if allowed(next) {
            result.push_str(&format!("下一步 · {next}\n"));
        }
    }
    result.push_str("先核查已有交付和后续记录，说明依据、差异及仍需决定的事项。未获授权请勿发布、删除或代为验收。");
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Value {
        json!({
            "hub":{"tasks":[{"id":"t","title":"核对三季度账单","status":"doing","driver_agent":"codex","session_ref":"s","project_id":"p","view_project":"p"}]},
            "project_views":[{"id":"p","key":"k","kind":"hub"}],
            "sessions":[
                {"id":"s","agent":"dsh","view_project":"p","view_work":[{"request":"核对三季度账单","answer":"另一端的内容"}]},
                {"id":"s","agent":"codex","view_project":"p","view_work":[
                    {"request":"核对三季度账单","exact":true,"answer":"已核对三季度账单。","pending":"尚未提交。","artifact":"季报.xlsx"},
                    {"request":"制作活动海报","answer":"已完成海报。","artifact":"活动图.png"}
                ]}],
            "local":{"tracking":{"book":{"books":{"k":[
                {"kind":"memo","note":"私人笔记"},
                {"kind":"decision","note":"已作废的规则","retired":11},
                {"kind":"decision","note":"限制在另一件工作","source":"other"},
                {"kind":"decision","note":"保留原币种","reason":"避免换算误差"},
                {"kind":"decision","note":"暂停提交财务部"}
            ]}}}}
        })
    }
    #[test]
    fn strict_task_joins_and_only_active_scoped_decisions() {
        let mut d = sample();
        let text = draft(&d, &d["hub"]["tasks"][0]);
        for expected in [
            "保留原币种",
            "避免换算误差",
            "暂停提交财务部",
            "已核对三季度账单",
            "季报.xlsx",
            "尚未提交",
            "勿自行恢复",
        ] {
            assert!(text.contains(expected), "{expected}");
        }
        for unrelated in ["另一端", "另一件", "作废", "私人笔记", "活动图", "海报"]
        {
            assert!(!text.contains(unrelated));
        }
        d["sessions"][1]["view_work"][1]["request"] = json!("核对三季度账单");
        assert!(supplement(&d, &d["hub"]["tasks"][0]).report.is_empty());
        d["hub"]["tasks"][0]["view_issue"] = json!("conflict");
        assert!(!supplement(&d, &d["hub"]["tasks"][0]).valid());
    }
    #[test]
    fn report_uses_own_task_and_never_an_absolute_location() {
        let mut d = sample();
        let report = |id: &str, summary: &str| {
            json!({"kind":"mcp.report_progress","subject":id,
            "detail":json!({"summary":summary,"evidence":["C:/Users/private/资料.pdf","reports/交付.pdf"]}).to_string()})
        };
        d["hub"]["task_events"] = json!([
            report("other", "另一个任务的结果"),
            report("t", "已核对交付清单")
        ]);
        let b = supplement(&d, &d["hub"]["tasks"][0]);
        assert_eq!(b.report, "已核对交付清单");
        assert_eq!(b.artifact, "reports/交付.pdf");
        assert!(!b.preview().contains("private"));
        d["hub"]["task_events"][0] = report("t", "私人材料请勿转发");
        let b = supplement(&d, &d["hub"]["tasks"][0]);
        assert!(b.report.is_empty() && b.artifact.is_empty());
        d["local"]["flags"]["t"] = json!("hidden");
        assert!(!supplement(&d, &d["hub"]["tasks"][0]).valid());
    }

    #[test]
    fn ambiguous_links_steering_and_other_work_do_not_expand_a_grant() {
        let mut d = sample();
        let read = |d: &Value| supplement(d, &d["hub"]["tasks"][0]);
        d["local"]["tracking"]["book"]["books"]["k"][2]["note"] = json!("采用签字版");
        d["local"]["tracking"]["book"]["books"]["k"][2]["source"] =
            json!(book::key(&d["sessions"][1]));
        d["sessions"][1]["view_reading"] = json!({"complete":true});
        assert_eq!(read(&d).decision, "保留原币种");
        d["sessions"][1]["view_work"][0]["exact"] = json!(false);
        assert!(read(&d).report.is_empty());
        d["sessions"][1]["view_work"][0]["exact"] = json!(true);
        d["local"]["links"] = json!([{"task":"t","agent":"dsh","session":"s"}]);
        assert!(read(&d).report.is_empty());
        d["hub"]["tasks"][0]["driver_agent"] = Value::Null;
        d["hub"]["tasks"][0]["session_ref"] = Value::Null;
        d["local"]["links"][0]["agent"] = json!("codex");
        assert_eq!(read(&d).report, "已核对三季度账单。");
        d["sessions"][1]["view_work"].as_array_mut().unwrap().pop();
        assert_eq!(read(&d).decision, "采用签字版");
        d["sessions"][1]["view_reading"]["restricted"] = json!(true);
        assert!(read(&d).report.is_empty());
        assert_eq!(read(&d).decision, "保留原币种");
    }
}
