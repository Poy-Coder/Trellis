//! Only user input and explicit shortcuts reach this router. It can change
//! the visible page, filter or draft, never a task, authorization or client.
use super::*;
use work::tasks::{
    sessions::{linked, recent, related_sessions, session_title},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum View<'a> {
    Page(usize),
    Tasks(&'static str),
    Sessions(usize),
    Recent,
    Next,
    Related,
    Progress,
    Project,
    Resume,
    Documents(usize),
    Orders(usize),
    Search(Option<usize>, &'a str),
    Clear,
}
use View::*;

fn request_text(s: &str) -> &str {
    let s = s.trim().trim_end_matches(['?', '？', '。', '！', '!']);
    let s = s.strip_prefix("请").unwrap_or(s).trim_start();
    s.strip_prefix("帮我").unwrap_or(s).trim_start()
}

fn subject(s: &str) -> &str {
    ["打开", "查看", "看看", "查一下"]
        .into_iter()
        .find_map(|p| s.strip_prefix(p))
        .unwrap_or(s)
        .trim()
}

enum Target<'a> {
    Client(&'a str),
    Project(&'a str),
}

fn project_sessions<'a>(d: &'a Value, p: &'a Value) -> impl Iterator<Item = usize> + 'a {
    let len = items(&d["sessions"]).len();
    items(&p["sessions"])
        .iter()
        .filter_map(|v| usize::try_from(v.as_u64()?).ok())
        .filter(move |i| *i < len)
}

/// Only resolve complete, unambiguous local names. In particular a project
/// can share its name with a client. Fallback is a literal search.
fn named_query<'a>(d: &'a Value, noun: &str) -> Option<(Target<'a>, View<'static>)> {
    let (name, jump) = [
        ("待验收的任务", Tasks("review")),
        ("待验收", Tasks("review")),
        ("阻塞的任务", Tasks("blocked")),
        ("阻塞", Tasks("blocked")),
        ("会话", Sessions(0)),
        ("项目上次做到哪了", Resume),
        ("上次做到哪里了", Resume),
        ("上次做到哪了", Resume),
        ("项目做到哪了", Resume),
        ("做到哪了", Resume),
        ("项目下一步", Resume),
        ("下一步", Resume),
        ("项目进展", Resume),
        ("项目进度", Progress),
        ("进度", Progress),
        ("任务", Tasks("")),
    ]
    .into_iter()
    .find_map(|(suffix, jump)| Some((noun.strip_suffix(suffix)?.trim_end(), jump)))?;
    let name = name.strip_suffix("的").unwrap_or(name).trim();
    if name.is_empty() {
        return None;
    }
    let clients = matching_clients(d, "").filter_map(|(a, _)| {
        let id = text(&a["id"]);
        (!id.is_empty()
            && (id.eq_ignore_ascii_case(name) || text(&a["name"]).eq_ignore_ascii_case(name)))
        .then_some(Target::Client(id))
    });
    let projects = matching_projects(d, "").filter_map(|p| {
        let id = text(&p["id"]);
        let qualified = name.split_once('·').is_some_and(|(base, suffix)| {
            !suffix.trim().is_empty()
                && text(&p["name"]).eq_ignore_ascii_case(base.trim())
                && text(&p["qualifier"]).eq_ignore_ascii_case(suffix.trim())
        });
        (!id.is_empty() && (text(&p["name"]).eq_ignore_ascii_case(name) || qualified))
            .then_some(Target::Project(id))
    });
    let mut candidates = clients.chain(projects);
    let one = candidates.next()?;
    if jump == Resume && matches!(one, Target::Client(_)) {
        return None;
    }
    let jump = if matches!(one, Target::Project(_)) && matches!(jump, Sessions(_)) {
        Project
    } else {
        jump
    };
    candidates.next().is_none().then_some((one, jump))
}

impl Screen {
    pub(super) fn shortcuts(&self) -> [(&'static str, View<'static>); 2] {
        if !self.route.task_focus.is_empty() {
            return [("下一步", Next), ("关联会话", Related)];
        }
        if self.route.session_focus.is_some() {
            return [("关联任务", Related), ("下一步", Next)];
        }
        if !self.route.query.is_empty() {
            let other = match self.route.page {
                0 | 2 => ("接着上次", Recent),
                1 => ("查看进度", Progress),
                4 => ("我的笔记", Documents(1)),
                5 => ("查看会话", Sessions(0)),
                6 => ("查看进度", Progress),
                _ => ("工作总览", Page(0)),
            };
            return [("清除筛选", Clear), other];
        }
        match self.route.page {
            0 => [("接着上次", Recent), ("待我验收", Tasks("review"))],
            1 if !self.route.board.status.is_empty() => {
                [("全部状态", Tasks("")), ("查看进度", Progress)]
            }
            1 => [("待验收", Tasks("review")), ("看阻塞", Tasks("blocked"))],
            2 if self.route.session_tab != 0 => [("全部会话", Sessions(0)), ("接着上次", Recent)],
            2 => [("执行中", Sessions(1)), ("已关注", Sessions(3))],
            3 if self.route.orders_tab != 3 => [("经验问答", Orders(3)), ("已结束", Orders(2))],
            3 => [("进行中的工单", Orders(1)), ("已结束", Orders(2))],
            4 => [("我的笔记", Documents(1)), ("规则文件", Documents(2))],
            5 => [("全部会话", Sessions(0)), ("文件映射", Page(10))],
            6 => [("查看进度", Progress), ("待验收", Tasks("review"))],
            7 => [("待验收", Tasks("review")), ("派单记录", Page(3))],
            8 => [("历史复盘", Page(12)), ("记忆与规则", Page(4))],
            9 => [("接入来源", Page(5)), ("派单记录", Page(3))],
            10 => [("接入来源", Page(5)), ("查询足迹", Page(13))],
            11 => [("待我验收", Tasks("review")), ("接着上次", Recent)],
            12 => [("工作方法", Page(8)), ("已完成", Tasks("done"))],
            LEARN => [("工作方法", Page(8)), ("技能与插件", Page(9))],
            CLEAN => [("全部交付物", Page(7)), ("派单记录", Page(3))],
            _ => [("记忆与规则", Page(4)), ("接入来源", Page(5))],
        }
    }
    fn intent<'a>(&self, raw: &'a str) -> View<'a> {
        let q = request_text(raw);
        if let Some((_, jump)) = self.shortcuts().into_iter().find(|(name, _)| q == *name) {
            return jump;
        }
        let noun = subject(q);
        match noun {
            "接着上次那个项目做"
            | "接着上次的项目做"
            | "接着上次的项目"
            | "接着上个项目"
            | "继续上个项目"
            | "继续上次那个项目"
            | "这个项目做到哪了"
            | "项目做到哪了"
            | "这个项目的进度"
            | "这个项目的下一步" => Resume,
            "接着上次"
            | "继续上次"
            | "上次做到哪了"
            | "上次做到哪里了"
            | "最近做了什么"
            | "继续上次的工作" => Recent,
            "接着做" | "继续工作" | "下一步" | "我该做什么" | "接下来做什么" => {
                Next
            }
            "关联任务" | "关联会话"
                if self.route.session_focus.is_some() || !self.route.task_focus.is_empty() =>
            {
                Related
            }
            "工作进度" | "项目进度" | "任务进度" | "进度" | "进展如何" | "进度怎么样"
            | "当前进度" => Progress,
            "待验收"
            | "待我验收"
            | "需要我验收的任务"
            | "哪些任务待验收"
            | "有哪些待验收的任务" => Tasks("review"),
            "阻塞" | "阻塞任务" | "已阻塞" | "有哪些阻塞" | "看阻塞" | "哪些任务被阻塞了" => {
                Tasks("blocked")
            }
            "待确认" | "待确认的任务" => Tasks("unsure"),
            "待办" | "待办任务" => Tasks("todo"),
            "进行中" | "进行中的任务" => Tasks("doing"),
            "已完成" | "已完成的任务" => Tasks("done"),
            "已搁置" | "搁置" | "搁置的任务" | "已搁置的任务" | "已暂存" => {
                Tasks("shelved")
            }
            "已放弃" | "放弃的任务" | "已放弃的任务" => Tasks("abandoned"),
            "久未推进" | "很久没动的任务" | "30天未更新" | "30 天未更新" => {
                Tasks("quiet")
            }
            "全部任务" | "看板" | "任务" => Tasks(""),
            "工作" | "当前工作" | "需要我处理" => Page(0),
            "积累" | "经验" | "可复用" | "已有经验" => Page(LEARN),
            "清理"
            | "清理建议"
            | "可以清理什么"
            | "哪些文件可以清理"
            | "过时的记忆"
            | "清理重复文件" => Page(CLEAN),
            "技能" | "插件" | "技能与插件" => Page(9),
            "自动运行" | "自动化" | "自动心跳" | "定时任务" | "自动检查" => {
                Sessions(4)
            }
            "待回复" | "哪些会话需要我回复" => Sessions(5),
            "项目" | "收件箱" | "待处理建议" => Page(6),
            "全部会话" | "最近会话" | "会话" => Sessions(0),
            "经验问答" | "工作问答" | "待授权的问答" | "谁在请教" => Orders(3),
            "进行中的工单" | "未完成的工单" => Orders(1),
            "已结束的工单" | "已完成的工单" => Orders(2),
            "执行中的会话" | "执行中" => Sessions(1),
            "已关注" | "我关注的会话" | "关注的会话" => Sessions(3),
            "笔记" | "我的笔记" => Documents(1),
            "记忆" => Documents(0),
            "规则" | "规则文件" => Documents(2),
            "清空筛选" | "清除筛选" | "重置筛选" => Clear,
            _ => {
                if let Some(page) = PAGES.iter().position(|name| noun == *name) {
                    return Page(page);
                }
                for (prefix, page) in [
                    ("查任务", Some(1)),
                    ("查会话", Some(2)),
                    ("查记忆", Some(4)),
                    ("查项目", Some(6)),
                    ("搜索", None),
                    ("查找", None),
                ] {
                    if let Some(word) = q.strip_prefix(prefix) {
                        let word = word.trim_start_matches([' ', ':', '：']);
                        if !word.is_empty() {
                            return Search(page, word);
                        }
                    }
                }
                Search(None, raw.trim())
            }
        }
    }
    pub(in crate::window) fn ask_local(&mut self, question: &str, send: &mut Option<Action>) {
        let input = request_text(question);
        let snapshot = self.snapshot.clone();
        let d = &snapshot.data;
        if let Some(name) = ["新建任务", "创建任务"]
            .into_iter()
            .find_map(|prefix| input.strip_prefix(prefix))
        {
            if name.is_empty() || name.starts_with([' ', ':', '：']) {
                self.draft_task(
                    &d["hub"],
                    Value::Null,
                    name.trim_start_matches([' ', ':', '：']),
                );
                self.assistant.peek = false;
                self.assistant.hide();
                return;
            }
        }
        let before = self.route.clone();
        let mut jump = self.intent(question);
        if let Search(None, _) = jump {
            let noun = subject(input);
            let named = named_query(d, noun).or_else(|| {
                let name = ["接着做", "继续做", "接着", "继续"]
                    .iter()
                    .find_map(|prefix| noun.strip_prefix(prefix))?
                    .trim();
                let name = name.trim_end_matches('做').trim_end_matches("项目").trim();
                named_query(d, &format!("{name}的下一步"))
            });
            if let Some((target, action)) = named {
                if let Target::Project(id) = target {
                    if matches!(action, Progress | Resume)
                        && items(&d["project_views"]).iter().any(|p| {
                            p["id"] == id && p["kind"].is_string() && p["kind"] != "unassigned"
                        })
                    {
                        self.open_project(id, send);
                        jump = Resume;
                    } else {
                        jump = action;
                        self.apply_target(target, action, send);
                    }
                } else {
                    jump = action;
                    self.apply_target(target, action, send);
                }
            }
        }
        self.run_local(question, jump, before, send)
    }
    pub(super) fn follow_local(
        &mut self,
        question: &str,
        jump: View<'_>,
        send: &mut Option<Action>,
    ) {
        self.run_local(question, jump, self.route.clone(), send);
    }
    fn run_local(
        &mut self,
        question: &str,
        jump: View<'_>,
        before: Route,
        send: &mut Option<Action>,
    ) {
        let answer = self.local_result(jump, send);
        self.assistant
            .push(question, &answer, "本机", Some(self.route.clone()));
        if self.route.page == 6
            && !self.route.project_focus.is_empty()
            && matches!(jump, Progress | Next | Recent | Resume)
            && send.as_ref().is_some_and(|(op, p)| {
                *op == "state" && p["read_project"] == self.route.project_focus
            })
        {
            self.assistant.reading_project = Some(self.route.project_focus.clone());
        }
        if self.assistant.open {
            if self.route == before {
                self.assistant.open_chat(false);
            } else {
                self.assistant.hide();
            }
        }
    }
    pub(in crate::window) fn project_answer_ready(&mut self) {
        let d = &self.snapshot.data;
        let Some(id) = self
            .assistant
            .reading_project
            .as_ref()
            .filter(|id| d["view_opened"]["id"] == id.as_str())
        else {
            return;
        };
        if let Some(p) = items(&d["project_views"])
            .iter()
            .find(|p| p["id"] == id.as_str())
        {
            if let Some(turn) = self
                .assistant
                .history
                .front_mut()
                .filter(|t| t.result.as_ref().is_some_and(|r| r.project_focus == *id))
            {
                turn.answer = Self::project_answer(d, p).unwrap_or_else(|| {
                    format!("{} · 现有记录不足以核实项目进展。", project_label(p))
                });
            }
        }
        self.assistant.reading_project = None;
    }
    fn apply_target(&mut self, target: Target<'_>, jump: View<'_>, send: &mut Option<Action>) {
        match target {
            Target::Project(id) if jump == Project => self.open_project(id, send),
            Target::Project(id) => self.project_tasks(id, send),
            Target::Client(id) if matches!(jump, Sessions(_)) => self.show_source(id, send),
            Target::Client(id) => {
                self.filter_tasks("", false, send);
                self.route.board.task_agent = id.to_owned();
            }
        }
    }
    // Keep queries in the same scope as a click in the lower pane. When the
    // text matches multiple names we leave the visible choices in place.
    fn carry_selection(
        &mut self,
        d: &Value,
        jump: View<'_>,
        send: &mut Option<Action>,
    ) -> Option<&'static str> {
        let board = matches!(jump, Progress | Tasks(_));
        match self.route.page {
            5 if (board || matches!(jump, Sessions(_))) && !self.route.query.trim().is_empty() => {
                let q = self.route.query.trim().to_lowercase();
                let mut sources = matching_clients(d, &q);
                let Some((source, _)) = sources.next() else {
                    return Some("没有匹配的来源。");
                };
                if sources.next().is_some() {
                    return Some("匹配了多个来源，请点选一个来源。");
                }
                self.apply_target(Target::Client(text(&source["id"])), jump, send);
            }
            6 if board || jump == Next => {
                let q = self.route.query.trim().to_lowercase();
                let (project, multiple) = {
                    let mut projects = self.route.selected_projects(d, &q);
                    let Some(project) = projects.next() else {
                        return Some("当前筛选下没有匹配的项目。");
                    };
                    (project, projects.next().is_some())
                };
                if !multiple {
                    self.project_tasks(text(&project["id"]), send);
                } else if q.is_empty() {
                    self.filter_tasks("", false, send);
                    if project["kind"].is_null() {
                        self.route.board.origin = "hub".into();
                    }
                } else {
                    return Some("匹配了多个项目，请点选一个项目。");
                }
            }
            2 if board
                && self.route.session_focus.is_none()
                && !self.route.source_filter.is_empty() =>
            {
                let agent = std::mem::take(&mut self.route.source_filter);
                self.apply_target(Target::Client(&agent), jump, send);
            }
            0 if !self.route.query.is_empty() && matches!(jump, Tasks(_)) => {
                let query = std::mem::take(&mut self.route.query);
                self.filter_tasks("", false, send);
                self.route.query = query;
            }
            _ => {}
        }
        None
    }
    fn local_result(&mut self, jump: View<'_>, send: &mut Option<Action>) -> String {
        let snapshot = self.snapshot.clone();
        let d = &snapshot.data;
        if matches!(jump, Resume | Next | Progress | Recent)
            && self.route.task_focus.is_empty()
            && self.route.session_focus.is_none()
        {
            let candidate = if self.route.page == 6
                && (!self.route.project_focus.is_empty() || !self.route.query.is_empty())
            {
                let q = self.route.query.trim().to_lowercase();
                let mut projects = self.route.selected_projects(d, &q);
                let first = projects.next();
                if projects.next().is_some() {
                    return "匹配了多个项目，请点选一个项目。".into();
                }
                first
            } else if jump == Resume {
                let mut recent: Vec<_> = items(&d["project_views"])
                    .iter()
                    .filter(|p| {
                        p["kind"] != "unassigned"
                            && p["updated"].as_i64().unwrap_or(0) > 0
                            && !items(&p["sessions"]).is_empty()
                    })
                    .collect();
                recent.sort_by_key(|p| std::cmp::Reverse(p["updated"].as_i64()));
                if recent.len() >= 2 && recent[0]["updated"] == recent[1]["updated"] {
                    return "有多个同时更新的项目，我没法确定你指哪一个。".into();
                }
                recent.first().copied()
            } else {
                None
            };
            if let Some(p) =
                candidate.filter(|p| p["kind"].is_string() && p["kind"] != "unassigned")
            {
                if self.route.project_focus != text(&p["id"]) {
                    self.open_project(text(&p["id"]), send);
                }
                if d["view_opened"]["id"] != p["id"] && self.project_readable() {
                    *send = self.page_read();
                }
                return Self::project_answer(d, p)
                    .unwrap_or_else(|| format!("{} · 暂无可核实的进展。", project_label(p)));
            }
        }
        if let Some(message) = self.carry_selection(d, jump, send) {
            return message.into();
        }
        match jump {
            Resume => "没有找到能唯一定位的项目。可以按项目名查看进度。".into(),
            Project => {
                let Some(p) = self.route.selected_projects(d, "").next() else {
                    return "当前项目已不可见。".into();
                };
                let n = project_sessions(d, p).count();
                format!("{} · 关联会话 {n} 个。", project_label(p))
            }
            Page(page) => {
                self.visit(page, send);
                if page == 6 {
                    let found = project_matches(d, "");
                    let n = items(&d["hub"]["inbox"])
                        .iter()
                        .filter(|e| e["status"] == "pending")
                        .count();
                    format!("{found}，收件箱有 {n} 条建议待处理。")
                } else if page == CLEAN {
                    let issues = items(&d["capabilities"]["items"])
                        .iter()
                        .filter(|e| {
                            !matches!(text(&e["care"]["kind"]), "" | "listed")
                                && e["care"]["muted"] != true
                        })
                        .count();
                    let docs = crate::memory_checks::SOURCES
                        .iter()
                        .flat_map(|p| items(d.pointer(p).unwrap_or(&Value::Null)))
                        .filter(|v| v["care"].is_object() && v["care"]["muted"] != true)
                        .count();
                    format!("发现 {docs} 条记忆或规则提示，{issues} 项能力需核查。文件按来源盘点，只展示建议。")
                } else if page == LEARN {
                    let proven = items(&d["capabilities"]["items"])
                        .iter()
                        .filter(|e| e["care"]["reusable"] == true)
                        .count();
                    let checks = snapshot
                        .report
                        .rounds
                        .iter()
                        .filter(|r| r.evidenced_checks())
                        .count();
                    format!("找到 {checks} 条带明确检查结果的原端回报，{proven} 项能力有可对应的成功记录。")
                } else {
                    format!("已打开{}。", PAGES[page])
                }
            }
            Tasks(state) => {
                let board = self.route.page == 1 && self.route.task_focus.is_empty();
                self.filter_tasks(state, board, send);
                let q = self.route.query.trim().to_lowercase();
                let n = self.route.tasks(d, &q).count();
                let name = if state.is_empty() {
                    "符合条件的"
                } else {
                    label(state)
                };
                format!("{name}任务 {n} 项。")
            }
            Sessions(tab) => {
                if self.route.page != 2 {
                    self.visit(2, send);
                }
                self.clear_details();
                self.route.session_tab = tab;
                self.route.routine_group = None;
                self.route.limit = 0;
                let q = self.route.query.trim().to_lowercase();
                let n = self.route.sessions(&snapshot, &q).count();
                if tab == 4 && q.is_empty() {
                    let groups = &snapshot.report.routines;
                    let count = groups
                        .iter()
                        .filter(|g| {
                            self.route.source_filter.is_empty()
                                || self.route.source_filter == g.agent
                        })
                        .count();
                    return format!(
                        "自动运行 {n} 次，归为 {count} 组。需回复的记录仍在日常会话中。"
                    );
                }
                format!(
                    "{}会话 {n} 个。",
                    [
                        "全部",
                        "执行中",
                        "关联任务的",
                        "已关注",
                        "自动运行",
                        "待回复"
                    ][tab]
                )
            }
            Progress => self.progress_in_view(&snapshot, send),
            Recent => self.last_session(&snapshot, send),
            Next | Related => self.follow_work(&snapshot, jump == Related, send),
            Documents(tab) => {
                if self.route.page != 4 {
                    self.visit(4, send);
                }
                self.route.docs_tab = tab;
                self.route.limit = 0;
                let count = self
                    .documents(d, &self.route.query.trim().to_lowercase())
                    .count();
                format!(
                    "{} {count} 条。",
                    ["记忆与规则", "本机笔记", "规则文件"][tab]
                )
            }
            Orders(3) => {
                self.open_questions(send);
                experience::summary(&d["hub"])
            }
            Orders(tab) => {
                if self.route.page != 3 {
                    self.visit(3, send);
                }
                self.route.orders_tab = tab;
                self.route.limit = 0;
                format!(
                    "正在查看{}工单。",
                    if tab == 1 {
                        "进行中的"
                    } else {
                        "已结束的"
                    }
                )
            }
            Clear => {
                if self.route.page == 1 {
                    self.filter_tasks("", false, send);
                } else {
                    self.visit(self.route.page, send);
                }
                self.route.docs_tab = 0;
                self.route.orders_tab = 0;
                "已清除筛选。".into()
            }
            Search(target, query) => {
                let page = target.unwrap_or(if matches!(self.route.page, 10 | 11) {
                    0
                } else {
                    self.route.page
                });
                if page != self.route.page {
                    if page == 1 {
                        self.filter_tasks("", false, send);
                    } else {
                        self.visit(page, send);
                    }
                }
                self.clear_details();
                self.route.query = query.to_owned();
                self.route.limit = 0;
                let q = query.trim().to_lowercase();
                match page {
                    0 => format!(
                        "找到 {} 项任务、{} 个会话。",
                        self.route.tasks(d, &q).count(),
                        self.route.sessions(&snapshot, &q).count()
                    ),
                    1 => format!("找到 {} 项任务。", self.route.tasks(d, &q).count()),
                    2 => format!(
                        "找到 {} 个会话。",
                        self.route.sessions(&snapshot, &q).count()
                    ),
                    4 => format!("找到 {} 条记录。", self.documents(d, &q).count()),
                    6 => format!("{}。", project_matches(d, &q)),
                    _ => format!("已在{}中搜索「{}」。", PAGES[page], query),
                }
            }
        }
    }
    fn progress_in_view(&mut self, snapshot: &Snapshot, send: &mut Option<Action>) -> String {
        let d = &snapshot.data;
        let q = self.route.query.trim().to_lowercase();
        if !self.route.task_focus.is_empty() {
            let Some(t) = self.route.tasks(d, &q).next() else {
                return "当前任务已不可见。".into();
            };
            let percent = t.progress().map(|p| format!(" · {p}%")).unwrap_or_default();
            return format!("{} · {}{percent}", t.title(), label(t.state()));
        }
        if self.route.session_focus.is_some() {
            let Some(row) = self.route.sessions(snapshot, &q).next() else {
                return "这条会话已不可见。".into();
            };
            return progress(linked(d, row));
        }
        match self.route.page {
            0 if !q.is_empty() => (),
            1 => (),
            _ => self.filter_tasks("", false, send),
        }
        progress(self.route.tasks(d, &self.route.query.trim().to_lowercase()))
    }
    fn follow_work(
        &mut self,
        snapshot: &Snapshot,
        related: bool,
        send: &mut Option<Action>,
    ) -> String {
        let d = &snapshot.data;
        if self.route.session_focus.is_some() {
            let Some(row) = self.route.sessions(snapshot, "").next() else {
                return "这条会话已不在当前记录中。".into();
            };
            let mut tasks = linked(d, row);
            let Some(first) = tasks.next() else {
                return "这条会话暂时没有关联任务。".into();
            };
            if tasks.next().is_some() {
                return "这条会话关联了多项任务，可在下方分别查看。".into();
            }
            if related {
                self.open_task(&first.id, send);
            }
            return next_step(first.title(), first.note());
        }
        if !self.route.task_focus.is_empty() {
            let task = self.route.tasks(d, "").next();
            let Some(task) = task else {
                return "当前任务已不可见。".into();
            };
            if related {
                let mut sessions = related_sessions(snapshot, &task);
                let Some(session) = sessions.next() else {
                    return "暂时没有可打开的关联会话。".into();
                };
                if sessions.next().is_some() {
                    return "这项任务关联了多个会话，可在下方选择。".into();
                }
                let agent = text(&session["agent"]);
                self.open_session(agent, text(&session["id"]), send);
                return format!("已打开 {} 的关联会话。", client_name(&d["hub"], agent));
            }
            return next_step(task.title(), task.note());
        }
        if self.route.page == 2 {
            return self.last_session(snapshot, send);
        }
        if self.route.page == 1 || self.route.page == 0 && !self.route.query.is_empty() {
            let q = self.route.query.trim().to_lowercase();
            let next = self
                .route
                .tasks(d, &q)
                .filter_map(|t| Some((t.rank()?, t)))
                .min_by_key(|(rank, _)| *rank)
                .map(|(_, t)| t);
            if let Some(t) = next {
                self.open_task(&t.id, send);
                return next_step(t.title(), t.note());
            }
            if self.route.page == 0 {
                return self.last_session(snapshot, send);
            }
            return "当前筛选下暂无可接续的任务。".into();
        }
        let focus = snapshot.brief.focus(d, chrono::Utc::now().timestamp_millis(), self.choice);
        if let Some(n) = focus.need {
            n.open(self, send);
            return next_step(&n.title, &n.detail);
        }
        if let Some(t) = focus.task {
            self.open_task(&t.id, send);
            return next_step(t.title(), t.note());
        }
        self.last_session(snapshot, send)
    }
    fn last_session(&mut self, snapshot: &Snapshot, send: &mut Option<Action>) -> String {
        let route = &self.route;
        let d = &snapshot.data;
        let in_project = route.page == 6
            || route.page == 1 && !route.board.project.is_empty() && route.task_focus.is_empty();
        let row = if in_project {
            let q = if route.page == 6 {
                route.query.trim().to_lowercase()
            } else {
                String::new()
            };
            let ids: std::collections::HashSet<_> = route
                .selected_projects(d, &q)
                .filter(|p| route.page == 6 || p["id"] == route.board.project)
                .flat_map(|p| project_sessions(d, p))
                .collect();
            recent(snapshot, 0).find(|row| ids.contains(&row.index))
        } else if route.page == 2 || route.page == 0 && !route.query.is_empty() {
            route
                .sessions(snapshot, &route.query.trim().to_lowercase())
                .filter(|r| !r.routine || route.session_focus.is_some())
                .max_by_key(|r| r.updated)
        } else {
            recent(snapshot, if route.page == 0 { route.home_tab } else { 0 }).next()
        };
        let Some(row) = row else {
            return "当前范围内还没有可接续的会话。".into();
        };
        let s = &d["sessions"][row.index];
        let agent = text(&s["agent"]);
        let id = text(&s["id"]);
        if route.session_focus.is_none() {
            self.open_session(agent, id, send);
        }
        if !in_project {
            let mut tasks = linked(d, row);
            if let Some(t) = tasks.next() {
                if tasks.next().is_none() && !t.note().is_empty() {
                    return next_step(t.title(), t.note());
                }
            }
        }
        format!("{} · {}", client_name(&d["hub"], agent), session_title(s))
    }
}
fn progress<'a>(tasks: impl Iterator<Item = work::tasks::Task<'a>>) -> String {
    let counts = work::tasks::state_totals(tasks);
    let n: usize = counts.iter().map(|(_, count)| count).sum();
    let mut summary = format!("共 {n} 项");
    for (state, k) in counts {
        summary.push_str(&format!(" · {} {k}", label(state)));
    }
    summary
}
fn project_matches(d: &Value, q: &str) -> String {
    let (projects, pending) = project_listing(d, q);
    match (projects.len(), pending.is_some()) {
        (0, true) => "找到未归类记录".to_owned(),
        (n, true) => format!("找到 {n} 个项目，另有未归类记录"),
        (n, false) => format!("找到 {n} 个项目"),
    }
}

fn next_step(title: &str, note: &str) -> String {
    if note.is_empty() {
        format!("「{title}」还没有记录下一步。")
    } else {
        format!("{title} · {note}")
    }
}

#[cfg(test)]
#[test]
fn assistant_resumes_a_whole_project_and_refreshes_only_the_matching_answer() {
    let mut screen = Screen::default();
    let mut d = json!({"hub":{"server":{"demo":false}},
    "project_views":[{"id":"p","name":"冬季展览","kind":"folder","updated":200,"sessions":[0,1]},
                     {"id":"q","name":"春季展览","kind":"folder","updated":150,"sessions":[2]}],
    "sessions":[
        {"id":"a","agent":"codex","title":"标题不能当成工作进展","view_project":"p",
         "view_outline":{"story":[{"at":18,"line":"项目目标是让所有展台无障碍通行。"},{"at":20,"line":"先停采购油漆。"}],"hold":true}},
        {"id":"b","agent":"dsh","view_project":"p"},
        {"id":"a","agent":"dsh","view_project":"q","view_outline":{"story":[{"line":"先停其他项目"}]}}
    ]});
    Arc::get_mut(&mut screen.snapshot).unwrap().data = d.clone();
    let mut send = None;
    screen.ask_local("接着上次那个项目做", &mut send);
    assert_eq!(screen.route.project_focus, "p");
    assert_eq!(send.as_ref().unwrap().1["read_project"], "p");
    d["view_opened"] = json!({"id":"p"});
    d["sessions"][0]["view_work"] = json!([
        {"at":30,"request":"请交接展台平面图","reported":40,"answer":"已完成设计。","pending":"只剩上传。",
        "artifact":"展台图.pdf","later":{"agent":"dsh","session":"b","at":50,"checked":true,"description":"回下载核验一致"}},
        {"at":60,"request":"制作宣传折页","reported":70,"answer":"宣传折页已生成。","pending":"尚未印刷。"}]);
    Arc::get_mut(&mut screen.snapshot).unwrap().data = d.clone();
    screen.project_answer_ready();
    for query in [
        "冬季展览的进度",
        "查看进度",
        "上次做到哪了",
        "下一步",
        "冬季展览项目下一步",
        "继续做冬季展览项目",
    ] {
        let answer = screen.assistant.history[0].answer.clone();
        assert_eq!(
            answer,
            Screen::project_answer(&d, &d["project_views"][0]).unwrap()
        );
        for wanted in [
            "无障碍通行",
            "展台图.pdf",
            "回下载核验一致",
            "尚未印刷",
            "先停采购油漆",
            "建议下一步",
        ] {
            assert!(answer.contains(wanted), "{wanted}");
        }
        for wrong in ["只剩上传", "其他项目", "标题不能"] {
            assert!(!answer.contains(wrong));
        }
        screen.ask_local(query, &mut None);
    }
    assert_eq!(screen.route.project_focus, "p");
    screen.ask_local("查看冬季展览任务", &mut None);
    let answer = screen.assistant.history[0].answer.clone();
    screen.project_answer_ready();
    assert_eq!(screen.assistant.history[0].answer, answer);
}

#[cfg(test)]
#[test]
fn local_project_queries_use_qualified_names_and_keep_the_focused_project() {
    let d = json!({
        "project_views":[
            {"id":"hint:a","name":"方案","qualifier":"甲","sessions":[0,9,-1]},
            {"id":"hint:b","name":"方案","qualifier":"乙"},
            {"id":"hint:c","name":"Codex"}
        ],
        "hub":{"agents":[{"name":"Codex","id":"codex"}]},
        "sessions":[{"agent":"codex","id":"s"}],
        "extracted":[
            {"key":"a","view_project":"hint:a","status":"doing"},
            {"key":"b","view_project":"hint:b","status":"review"}
        ]
    });
    assert!(named_query(&d, "方案的进度").is_none());
    assert!(named_query(&d, "Codex 的会话").is_none());
    assert!(matches!(
        named_query(&d, "方案 · 甲的会话"),
        Some((Target::Project("hint:a"), Project))
    ));
    assert_eq!(project_sessions(&d, &d["project_views"][0]).count(), 1);
    let mut screen = Screen::default();
    Arc::get_mut(&mut screen.snapshot).unwrap().data = d;
    screen.route.page = 6;
    screen.route.project_focus = "hint:a".into();
    screen.ask_local("查看进度", &mut None);
    assert_eq!(screen.route.board.project, "hint:a");
    assert_eq!(screen.assistant.history[0].answer, "共 1 项 · 进行中 1");
    screen.ask_local("查看方案 · 乙的待验收", &mut None);
    assert_eq!(screen.route.board.project, "hint:b");
    assert_eq!(screen.route.board.status, "review");
}
