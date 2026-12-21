//! Capture which records the person is looking at before opening the model
//! editor. These identities stay in the desktop process. A subsequent page
//! change, refresh or same-named session must never enlarge the selection.
use super::*;
use std::collections::HashSet;
use work::tasks::{sessions::linked, task_rows};

#[derive(Default)]
pub(in crate::window) struct Scope {
    tasks: HashSet<String>,
    sessions: HashSet<(String, String)>,
    documents: HashSet<(String, String)>,
    caption: &'static str,
}

impl Scope {
    pub(in crate::window) fn capture(screen: &Screen) -> Option<Self> {
        let snapshot = &screen.snapshot;
        let d = &snapshot.data;
        let q = screen.route.query.trim().to_lowercase();
        let mut scope = Self::default();
        match screen.route.page {
            0 if !q.is_empty() => {
                scope.caption = "当前搜索结果";
                scope
                    .tasks
                    .extend(screen.route.tasks(d, &q).map(|t| t.id.into_owned()));
                for row in screen.route.sessions(snapshot, &q) {
                    scope.add_session(&d["sessions"][row.index]);
                }
            }
            1 if !screen.route.board.project.is_empty() && screen.route.task_focus.is_empty() => {
                // The board is another way to view a project. A shared session
                // must not bring a different project's notes into the preview.
                scope.caption = "当前项目看板";
                scope
                    .tasks
                    .extend(screen.route.tasks(d, &q).map(|t| t.id.into_owned()));
            }
            1 => {
                let focus = &screen.route.task_focus;
                scope.caption = if focus.is_empty() {
                    "当前看板"
                } else {
                    "当前任务"
                };
                for t in screen.route.tasks(d, &q) {
                    if !t.sid.is_empty() && !t.agent.is_empty() {
                        scope
                            .sessions
                            .insert((t.agent.to_owned(), t.sid.to_owned()));
                    }
                    scope.tasks.insert(t.id.into_owned());
                }
                for row in &snapshot.report.sessions {
                    if linked(d, row).any(|t| scope.tasks.contains(t.id.as_ref())) {
                        let s = &d["sessions"][row.index];
                        scope.add_session(s);
                    }
                }
            }
            2 => {
                scope.caption = if screen.route.session_focus.is_some() {
                    "当前会话"
                } else {
                    "当前会话列表"
                };
                for row in screen.route.sessions(snapshot, &q) {
                    let s = &d["sessions"][row.index];
                    scope.add_session(s);
                    scope
                        .tasks
                        .extend(linked(d, row).map(|t| t.id.into_owned()));
                    for &i in &row.candidates {
                        if let Some(t) = items(&d["extracted"]).get(i) {
                            scope.tasks.insert(crate::identity::auto_id(t));
                        }
                    }
                }
            }
            4 => {
                scope.caption = "当前记忆列表";
                for (doc, _, _) in screen.documents(d, &q) {
                    let id = text(&doc["id"]);
                    if !id.is_empty() {
                        scope
                            .documents
                            .insert((text(&doc["source_id"]).into(), id.into()));
                    }
                }
            }
            5 if !q.is_empty() => {
                scope.caption = "当前来源";
                let ids: HashSet<_> = matching_clients(d, &q)
                    .map(|(a, _)| text(&a["id"]))
                    .filter(|id| !id.is_empty())
                    .collect();
                scope.tasks.extend(
                    task_rows(d)
                        .filter(|t| ids.contains(t.agent))
                        .map(|t| t.id.into_owned()),
                );
                for s in items(&d["sessions"])
                    .iter()
                    .filter(|s| ids.contains(text(&s["agent"])))
                {
                    scope.add_session(s);
                }
            }
            6 => {
                scope.caption = "当前项目";
                let ids: HashSet<_> = screen
                    .route
                    .selected_projects(d, &q)
                    .map(|p| text(&p["id"]))
                    .collect();
                // A project can share a source session with unrelated tasks.
                // Only the displayed tasks enter this preview, never all of
                // their directory's sessions or session-level notes.
                scope.tasks.extend(
                    task_rows(d)
                        .filter(|t| t.state() != "hidden" && ids.contains(t.project_id()))
                        .map(|t| t.id.into_owned()),
                );
            }
            _ if !q.is_empty() => scope.caption = "仅本次问题",
            _ => return None,
        }
        Some(scope)
    }
    fn add_session(&mut self, s: &Value) {
        let agent = text(&s["agent"]);
        let id = text(&s["id"]);
        if !agent.is_empty() && !id.is_empty() {
            self.sessions.insert((agent.into(), id.into()));
        }
    }
    pub(super) fn caption(&self) -> &'static str {
        self.caption
    }
}

fn in_period(stamp_ms: i64, period: &str) -> bool {
    if !matches!(period, "today" | "week") {
        return true;
    }
    let Some(time) = chrono::DateTime::from_timestamp_millis(stamp_ms) else {
        return false;
    };
    let days = (chrono::Local::now().date_naive()
        - time.with_timezone(&chrono::Local).date_naive())
    .num_days();
    (0..if period == "week" { 7 } else { 1 }).contains(&days)
}
pub(in crate::window) fn preview(d: &Value, scope: Option<&Scope>, call: &Value) -> String {
    let args = &call["args"];
    let q = text(&args["query"]).to_lowercase();
    let agent = text(&args["agent"]);
    let status = text(&args["status"]);
    let period = text(&args["period"]);
    let allow = |source: &str| {
        agent.is_empty()
            || agent.eq_ignore_ascii_case(source)
            || agent.eq_ignore_ascii_case(client_name(&d["hub"], source))
    };
    let limit = args["limit"].as_u64().unwrap_or(8).clamp(1, 12) as usize;
    let mut rows = Vec::new();
    match text(&call["name"]) {
        "list_sessions" => {
            for s in items(&d["sessions"]) {
                let source = text(&s["agent"]);
                if !allow(source)
                    || scope.is_some_and(|scope| {
                        !scope
                            .sessions
                            .contains(&(source.into(), text(&s["id"]).into()))
                    })
                    || !matches!(status, "" | "all") && status != s["state"]
                    || !match_query(&q, &[text(&s["title"])])
                    || !in_period(stamp(&s["updated_at"]), period)
                {
                    continue;
                }
                let client = client_name(&d["hub"], source);
                let stamp = time(stamp(&s["updated_at"]));
                let status = label(text(&s["state"]));
                rows.push(
                    [client, status, &stamp]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · "),
                );
                if rows.len() == limit {
                    break;
                }
            }
        }
        "search_memory" => {
            for m in items(&d["local"]["notes"])
                .iter()
                .chain(items(&d["hub"]["memory_docs"]))
                .chain(items(&d["feed_docs"]))
            {
                let source = text(&m["source_id"]);
                if !allow(source) || !in_period(stamp(&m["captured_at"]), period) {
                    continue;
                }
                if scope.is_some_and(|v| {
                    !v.documents
                        .contains(&(source.into(), text(&m["id"]).into()))
                        && !v.tasks.contains(text(&m["task"]))
                        && !v
                            .sessions
                            .contains(&(source.into(), text(&m["session"]).into()))
                }) {
                    continue;
                }
                let body = crate::inbox::memory_body(m);
                if let Some(line) = body
                    .lines()
                    .find(|l| crate::delegation::shareable(l, 180) && match_query(&q, &[l]))
                {
                    let client = client_name(&d["hub"], source);
                    rows.push(if client.is_empty() {
                        line.to_owned()
                    } else {
                        format!("{client} · {line}")
                    });
                }
                if rows.len() == limit {
                    break;
                }
            }
        }
        "list_tasks" | "analyze_progress" | "propose_task_change" => {
            if args["kind"] == "plans" {
                return "本次未提供周期计划。".into();
            }
            for t in task_rows(d) {
                if !allow(t.agent)
                    || scope.is_some_and(|v| !v.tasks.contains(t.id.as_ref()))
                    || t.state() == "hidden"
                    || !in_period(stamp(&t.raw["updated_at"]), period)
                    || !crate::delegation::shareable(t.title(), 96)
                    || !match_query(&q, &[t.title()])
                {
                    continue;
                }
                if !match status {
                    "" | "all" => true,
                    "open" => matches!(
                        t.state(),
                        "todo" | "doing" | "review" | "blocked" | "unsure"
                    ),
                    "paused" => t.state() == "shelved",
                    k => k == t.state(),
                } {
                    continue;
                }
                let progress = t.progress().map(|n| format!(" · {n}%")).unwrap_or_default();
                let client = if t.agent.is_empty() {
                    "未分配"
                } else {
                    client_name(&d["hub"], t.agent)
                };
                rows.push(format!(
                    "{} · {} · {}{progress}",
                    t.title(),
                    client,
                    label(t.state())
                ));
                if rows.len() == limit {
                    break;
                }
            }
        }
        _ => return "暂不支持该查询。".into(),
    }
    if rows.is_empty() {
        return "当前范围内没有可提供的匹配记录。".into();
    }
    let mut result = String::from("当前范围内的记录样本，未执行变更。");
    for (i, row) in rows.iter().enumerate() {
        result.push_str(&format!("\n[{}] {row}", i + 1));
    }
    result
}

#[cfg(test)]
#[test]
fn project_preview_is_scoped_to_visible_tasks_and_never_inherits_the_session() {
    let mut screen = Screen::default();
    Arc::get_mut(&mut screen.snapshot).unwrap().data = json!({
        "project_views":[
            {"id":"hint:west","name":"发布","qualifier":"西区","sessions":[0]},
            {"id":"hint:east","name":"发布","qualifier":"东区","sessions":[0]}
        ],
        "sessions":[{"agent":"codex","id":"same"}],
        "extracted":[
            {"agent":"codex","session":"same","key":"w","view_project":"hint:west"},
            {"agent":"codex","session":"same","key":"e","view_project":"hint:east"},
            {"agent":"codex","session":"same","key":"x","view_project":"hint:west","status":"hidden"}
        ]
    });
    screen.route.page = 6;
    screen.route.project_focus = "hint:west".into();
    let scope = Scope::capture(&screen).unwrap();
    let west = crate::identity::auto_id(&screen.snapshot.data["extracted"][0]);
    assert_eq!(scope.tasks, HashSet::from([west]));
    assert!(scope.sessions.is_empty() && scope.documents.is_empty());
    screen.route.query = "东区".into();
    assert!(Scope::capture(&screen).unwrap().tasks.is_empty());
    screen.route.project_focus.clear();
    assert_eq!(Scope::capture(&screen).unwrap().tasks.len(), 1);
    screen.route.project_focus = "hint:gone".into();
    assert!(Scope::capture(&screen).unwrap().tasks.is_empty());
    screen.project_tasks("hint:west", &mut None);
    let board = Scope::capture(&screen).unwrap();
    assert_eq!(scope.tasks, board.tasks);
    assert!(board.sessions.is_empty() && board.documents.is_empty());
}
