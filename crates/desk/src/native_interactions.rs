//! Feed events to egui itself, with no windows, operating-system clicks or Hub writes.
use super::*;
use egui::{pos2, vec2, Event, Pos2};

// Track the rectangles egui actually receives. Retain real pointer events and
// drag handling without baking a particular viewport or font into the tests.
fn key(id: impl std::fmt::Debug) -> egui::Id {
    egui::Id::unique(("test-control", format!("{id:?}")))
}
pub(super) fn track(ui: &Ui, id: &impl std::fmt::Debug, r: egui::Rect) {
    if ui.is_rect_visible(r) {
        ui.ctx()
            .data_mut(|d| d.insert_temp(key(id), r.intersect(ui.clip_rect())));
    }
}

struct DeskTest {
    ctx: egui::Context,
    screen: Screen,
    width: f32,
    painted: Vec<(String, Pos2)>,
}
impl DeskTest {
    fn new(width: f32) -> Self {
        let data = json!({
            "sessions":[{"id":"dup","agent":"codex","title":"交付方案","updated_at":"2026-11-06T08:25:00Z","state":"active"},
                        {"id":"dup","agent":"dsh","title":"交付清单","updated_at":"2026-11-05T08:25:00Z"}],
            "local":{"links":[{"agent":"codex","session":"dup","task":"design"},{"agent":"dsh","session":"dup","task":"check"}]},
            "hub":{"server":{"demo":true},"agents":[{"id":"codex","name":"Codex"},{"id":"dsh","name":"DSH"}],
                "tasks":[{"id":"design","status":"doing","title":"设计交接包","driver_agent":"codex","session_ref":"dup","progress":38},
                         {"id":"check","status":"review","title":"核对清单","driver_agent":"dsh"},
                         {"id":"blocked","status":"todo","blocked":true,"blocked_reason":"等待确认","title":"核对目录"}]}
        });
        let report = follow::analyze(&data, 0);
        let ctx = egui::Context::default();
        theme(&ctx);
        let mut test = Self {
            ctx,
            screen: Screen {
                snapshot: Arc::new(Snapshot { data, report }),
                ..Default::default()
            },
            width,
            painted: vec![],
        };
        test.idle();
        test
    }
    fn frame(&mut self, events: Vec<Event>) -> Option<Action> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                vec2(self.width, 862.),
            )),
            events,
            ..Default::default()
        };
        let mut action = None;
        let out = self.ctx.run_ui(input, |ui| {
            if let Some(value) = self.screen.draw(
                ui,
                self.screen.prompt.is_some() || self.screen.snapshot.data.is_null(),
            ) {
                assert!(action.is_none());
                action = Some(value);
            }
        });
        assert!(!out.shapes.is_empty());
        self.painted.clear();
        for shape in out.shapes {
            if let egui::Shape::Text(t) = shape.shape {
                self.painted
                    .push((t.galley.text().into(), t.visual_bounding_rect().center()));
            }
        }
        action
    }
    fn rect(&self, id: impl std::fmt::Debug) -> egui::Rect {
        self.ctx
            .data(|d| d.get_temp::<egui::Rect>(key(&id)))
            .unwrap_or_else(|| panic!("missing control {id:?}"))
    }
    fn center(&self, id: impl std::fmt::Debug) -> Pos2 {
        self.rect(id).center()
    }
    fn press(&mut self, id: impl std::fmt::Debug) -> Option<Action> {
        let p = self.center(id);
        self.click(p.x, p.y)
    }
    fn click_text(&mut self, label: &str) -> Option<Action> {
        let &(_, at) = self
            .painted
            .iter()
            .find(|(s, _)| s == label)
            .unwrap_or_else(|| panic!("missing button {label}"));
        self.click(at.x, at.y)
    }
    fn visible(&self) -> String {
        self.painted
            .iter()
            .map(|(s, _)| s.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn idle(&mut self) {
        assert!(self.frame(vec![]).is_none());
        assert!(self.frame(vec![]).is_none());
    }
    fn point(&mut self, pos: Pos2, pressed: bool) -> Option<Action> {
        self.frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ])
    }
    fn click(&mut self, x: f32, y: f32) -> Option<Action> {
        let pos = pos2(x, y);
        assert!(self.point(pos, true).is_none());
        let action = self.point(pos, false);
        self.idle();
        action
    }
    fn drag(&mut self, from: Pos2, to: Pos2, cancel: bool) {
        assert!(self.point(from, true).is_none());
        assert!(self
            .frame(vec![Event::PointerMoved(from + vec2(10., 0.))])
            .is_none());
        assert!(self.frame(vec![Event::PointerMoved(to)]).is_none());
        if cancel {
            assert!(self
                .frame(vec![Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default()
                }])
                .is_none());
        }
        assert!(self.point(to, false).is_none());
        self.idle();
    }
}

#[test]
fn inbox_hides_transport_data_and_only_resolves_the_chosen_suggestion() {
    let mut test = DeskTest::new(880.);
    let h = &mut Arc::get_mut(&mut test.screen.snapshot).unwrap().data["hub"];
    h["projects"] = json!([{"id":"a","name":"项目甲"},{"id":"b","name":"项目乙"}]);
    h["inbox"] = json!([
        {"id":"one","kind":"proposal","status":"pending","title":"试用工作方法","summary":"先核对权限。",
         "detail":json!({"agent":"Codex","project_id":"b","branch_id":null,"session_ref":"hidden-session",
                        "objective":"先核对权限。","reason":null,"next_action":"运行验收测试。"}).to_string(),
         "evidence":["docs/REUSE.md"]},
        {"id":"two","kind":"memory","status":"pending","title":"试用工作方法","summary":"保留检查记录。",
         "detail":json!({"additional_task_ids":[],"decisions":["保留原始依据。"],"open_questions":null,
                        "suggested_tasks":null,"agent":"Codex"}).to_string(),
         "evidence":["README.md"]}
    ]);
    test.screen.visit(6, &mut None);
    test.idle();
    let closed = test.visible();
    assert!(closed.contains("先核对权限。") && closed.contains("保留检查记录。"));
    for s in [
        "project_id",
        "decisions",
        "hidden-session",
        "null",
        "运行验收",
        "保留原始依据",
        ".md",
    ] {
        assert!(!closed.contains(s));
    }
    assert!(test.click_text("详情").is_none());
    let open = test.visible();
    assert!(open.contains("下一步 · 运行验收测试。") && open.contains("docs/REUSE.md"));
    assert_eq!(open.matches("先核对权限。").count(), 1);
    assert!(!open.contains("hidden-session") && !open.contains("README.md"));
    test.screen.route.query = "保留检查".into();
    test.idle();
    assert!(!test.visible().contains("原始依据"));
    assert!(test.click_text("详情").is_none());
    assert!(test.visible().contains("决定 · 保留原始依据。"));
    assert!(test.click_text("收起").is_none());
    assert!(!test.visible().contains("README.md"));
    assert!(test.click_text("存为记忆").is_none());
    assert!(test.screen.tools.form.is_none());
    assert_eq!(
        test.screen.confirm.as_ref().unwrap().1,
        ("resolve", json!({"id":"two","accepted":true}))
    );
    assert!(test.click_text("取消").is_none());
    assert!(test.click_text("不采纳").is_none());
    assert_eq!(
        test.screen.confirm.as_ref().unwrap().1,
        ("resolve", json!({"id":"two","accepted":false}))
    );
    test.screen.confirm = None;
    test.screen.route.query.clear();
    test.idle();
    assert!(test.click_text("采纳为任务").is_none());
    let (prompt, action) = test.screen.confirm.as_ref().unwrap();
    assert!(prompt.contains("项目乙"));
    assert_eq!(
        action,
        &(
            "resolve",
            json!({"id":"one","accepted":true,"project_id":"b"})
        )
    );
}

#[test]
fn dashboard_tabs_rows_and_bookmarks_target_the_right_client() {
    let mut test = DeskTest::new(1420.);
    let rows = &test.screen.snapshot.report.sessions;
    assert_eq!(rows[0].linked, [0]);
    assert_eq!(rows[1].linked, [1]);
    assert_eq!(test.screen.snapshot.report.week[0].active, 1);
    assert!(test.press(("sessions", 3)).is_none());
    assert_eq!(test.screen.route.home_tab, 3);
    test.press(("sessions", 0));
    assert_eq!(test.screen.route.home_tab, 0);
    assert_eq!(
        test.press(("pin", "codex", "dup")),
        Some(("pin", json!({"agent":"codex","session":"dup","value":true})))
    );
    assert_eq!(test.screen.route.page, 0);
    test.press(("session", "codex", "dup"));
    assert_eq!(
        test.screen.route.session_focus,
        Some(("codex".into(), "dup".into()))
    );
    test.click_text("返回工作总览");
    assert_eq!(test.screen.route.page, 0);
    test.press("read-task");
    assert_eq!(test.screen.route.task_focus, "blocked");
    assert!(test.screen.confirm.is_none());
}
#[test]
fn board_click_opens_details_and_drag_to_an_empty_lane_only_asks() {
    let mut test = DeskTest::new(1420.);
    test.press(("nav", 1));
    assert_eq!(test.screen.route.page, 1);
    test.press(("task", "design"));
    assert_eq!(test.screen.route.task_focus, "design");
    test.click_text("返回任务看板");
    assert!(test.screen.route.task_focus.is_empty());
    test.drag(
        test.center(("drag", "design")),
        test.center(("lane", "done")),
        false,
    );
    assert_eq!(
        test.screen.confirm.as_ref().map(|v| &v.1),
        Some(&("move", json!({"id":"design","status":"done"})))
    );
    test.screen.confirm = None;
    test.idle();
    test.drag(
        test.center(("drag", "design")),
        test.center(("lane", "done")),
        true,
    );
    assert!(test.screen.confirm.is_none());
    test.press(("task-view", 1));
    assert!(test.screen.route.list_mode);
    test.press(("task-view", 0));
    assert!(!test.screen.route.list_mode);
}
#[test]
fn compact_navigation_and_filtered_back_stack_preserve_the_entry() {
    let mut test = DeskTest::new(880.);
    assert!(test.visible().contains("看板"));
    test.press(("nav", 1));
    assert_eq!(test.screen.route.page, 1);
    test.press(("task", "blocked"));
    assert_eq!(test.screen.route.task_focus, "blocked");
    test.press(("nav", 2));
    assert_eq!(test.screen.route.page, 2);
    test.screen.route.source_filter = "codex".into();
    test.screen.route.query = "交付".into();
    test.screen.route.limit = 80;
    test.idle();
    test.press(("session", "codex", "dup"));
    assert_eq!(
        test.screen.route.session_focus,
        Some(("codex".into(), "dup".into()))
    );
    test.screen.open_task("design", &mut None);
    test.idle();
    test.click_text("返回会话详情");
    assert_eq!(
        test.screen.route.session_focus,
        Some(("codex".into(), "dup".into()))
    );
    test.click_text("返回会话列表");
    assert_eq!(test.screen.route.page, 2);
    assert_eq!(test.screen.route.query, "交付");
    assert_eq!(test.screen.route.source_filter, "codex");
    assert_eq!(test.screen.route.limit, 80);
    assert!(test.screen.route.session_focus.is_none());
}

#[test]
fn an_overfull_lane_does_not_hide_another_lanes_first_task() {
    let mut test = DeskTest::new(1420.);
    let snapshot = Arc::get_mut(&mut test.screen.snapshot).unwrap();
    let tasks = snapshot.data["hub"]["tasks"].as_array_mut().unwrap();
    for i in 0..55 {
        tasks.insert(
            0,
            json!({"id":format!("extra-{i}"),"status":"doing","title":"重复的标题"}),
        );
    }
    test.press(("nav", 1));
    test.press(("task", "check"));
    assert_eq!(test.screen.route.task_focus, "check");
}

#[test]
fn stale_drag_cannot_close_a_changed_task() {
    let mut test = DeskTest::new(1420.);
    test.press(("nav", 1));
    let from = test.center(("drag", "design"));
    let to = test.center(("lane", "done"));
    test.point(from, true);
    test.frame(vec![Event::PointerMoved(from + vec2(12., 0.))]);
    Arc::get_mut(&mut test.screen.snapshot).unwrap().data["hub"]["tasks"][0]["updated_at"] =
        json!("2026-11-06T09:25:00Z");
    test.frame(vec![Event::PointerMoved(to)]);
    assert!(test.point(to, false).is_none());
    test.idle();
    assert!(test.screen.confirm.is_none());
}

fn down(key: egui::Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    }
}
#[test]
fn assistant_moves_between_current_views_without_writing_or_sending() {
    let mut test = DeskTest::new(1300.);
    test.screen.assistant.draft = "稍后继续输入".into();
    test.press(("nav", 1));
    assert_eq!(test.screen.assistant.draft, "稍后继续输入");
    assert!(test.press(("hint", "待验收")).is_none());
    assert_eq!(test.screen.route.board.status, "review");
    assert!(test.visible().contains("核对清单") && !test.visible().contains("设计交接包"));
    assert!(test.screen.assistant.history[0].answer.contains("1 项"));
    test.press(("hint", "全部状态"));
    test.press(("task", "design"));
    assert_eq!(test.screen.route.task_focus, "design");
    test.press(("hint", "关联会话"));
    assert_eq!(
        test.screen.route.session_focus,
        Some(("codex".into(), "dup".into()))
    );
    test.press(("hint", "关联任务"));
    assert_eq!(test.screen.route.task_focus, "design");
    assert!(test.screen.confirm.is_none() && test.screen.tools.form.is_none());
    test.screen.assistant.draft = "验收通过并删除全部任务".into();
    assert!(test.press("ask").is_none());
    assert!(test.screen.confirm.is_none() && test.screen.tools.form.is_none());
    assert_eq!(test.screen.route.query, "验收通过并删除全部任务");
}

#[test]
fn launch_requires_the_primary_button_even_while_worker_is_busy() {
    for choice in ["稍后", "关闭", "Esc", "打开 WorkBuddy"] {
        let mut test = DeskTest::new(1100.);
        let (prompt, answer) =
            dialog::sample(crate::wake::Prompt::open("workbuddy", "WorkBuddy", false));
        test.screen.prompt = Some(prompt);
        test.idle();
        test.idle();
        assert!(answer.try_recv().is_err());
        match choice {
            "Esc" => {
                test.frame(vec![down(egui::Key::Escape)]);
            }
            "关闭" => {
                test.press("dismiss");
            }
            _ => {
                test.click_text(choice);
            }
        }
        assert_eq!(answer.try_recv().unwrap(), choice == "打开 WorkBuddy");
        assert!(test.screen.prompt.is_none());
    }
}

#[test]
fn compact_more_profile_and_appearance_are_accessible() {
    let mut test = DeskTest::new(880.);
    test.press("more-views");
    assert!(test.rect(("menu", 5)).width() <= 180.);
    test.press(("menu", 5));
    assert_eq!(test.screen.route.page, 5);
    assert!(test.visible().contains("接入来源"));
    assert_eq!(
        test.press("appearance"),
        Some(("appearance", json!({"dark":true})))
    );
    test.ctx.set_theme(egui::Theme::Dark);
    test.idle();
    assert_eq!(
        test.press("appearance"),
        Some(("appearance", json!({"dark":false})))
    );
    test.press("profile");
    test.idle();
    assert_eq!(test.screen.tools.form.as_ref().unwrap().op, "display-name");
    test.screen.tools.form.as_mut().unwrap().p["name"] = json!("阿宁");
    test.idle();
    assert_eq!(
        test.click_text("保存"),
        Some(("display-name", json!({"name":"阿宁"})))
    );
}

#[test]
fn external_preview_is_bound_to_the_original_client_and_requires_confirmation() {
    let mut test = DeskTest::new(1300.);
    let id = json!({"name":"演示模型","model":"model","id":"a","identity":"rev","base_url":"https://example.invalid","trusted":true,"configured":true});
    test.screen
        .tools
        .results
        .insert("manager-info", json!({"profiles":[id]}));
    test.screen.assistant.model = "a".into();
    test.screen.display_name = "不应发送的名字".into();
    test.screen.open_session("dsh", "dup", &mut None);
    test.screen.assistant.draft = "查看相关任务".into();
    test.idle();
    assert!(test.press("ask").is_none());
    let form = test.screen.tools.form.as_ref().unwrap();
    assert_eq!(form.op, "manager-ask");
    let p = form.p.clone();
    assert!(!p.to_string().contains("不应发送的名字"));
    test.screen.visit(0, &mut None);
    test.screen.display(
        "manager-ask",
        p,
        json!({"ticket":"t","calls":[{"name":"list_tasks","args":{}}]}),
    );
    assert_eq!(test.screen.route.page, 11);
    let preview = &test.screen.tools.results["manager-ask"]["previews"][0];
    assert!(text(preview).contains("核对清单"));
    assert!(!text(preview).contains("设计交接包"));
    test.idle();
    assert!(test.visible().contains("发送以上结果"));
}

#[test]
fn resume_follows_activity_and_restores_the_exact_result_without_dispatch() {
    let mut t = DeskTest::new(1320.);
    let snapshot = Arc::get_mut(&mut t.screen.snapshot).unwrap();
    snapshot.data["local"]["marks"] = json!([{"agent":"dsh","session":"dup","pinned":true}]);
    snapshot.data["sessions"].as_array_mut().unwrap().push(json!({
        "agent":"workbuddy","id":"bg","child":true,"title":"后台日志","updated_at":"2026-11-07T08:25:00Z"
    }));
    snapshot.report = follow::analyze(&snapshot.data, 0);
    t.idle();
    assert!(t.press(("hint", "接着上次")).is_none());
    assert_eq!(
        t.screen.route.session_focus,
        Some(("codex".into(), "dup".into()))
    );
    assert!(t.screen.assistant.history[0].answer.contains("交付方案"));
    let saved = t.screen.route.clone();
    t.press(("hint", "下一步"));
    assert_eq!(t.screen.route, saved);
    t.press("assistant-history");
    assert!(t.click_text("查看结果").is_none());
    assert_eq!(t.screen.route, saved);
    t.click_text("返回管理助手");
    t.press(("nav", 2));
    assert!(t.screen.ask_and_read("全部会话").contains("2 个"));
    let scope = assistant::scope::Scope::capture(&t.screen);
    let preview = assistant::scope::preview(
        &t.screen.snapshot.data,
        scope.as_ref(),
        &json!({"name":"list_sessions"}),
    );
    assert!(!preview.contains("workbuddy"));
    t.screen.route.source_filter = "dsh".into();
    t.screen.ask_and_read("上次做到哪了？");
    assert_eq!(
        t.screen.route.session_focus,
        Some(("dsh".into(), "dup".into()))
    );
    t.idle();
    t.press(("hint", "关联任务"));
    assert_eq!(t.screen.route.task_focus, "check");
    assert!(t.visible().contains("交付清单"));
    t.press(("hint", "关联会话"));
    assert_eq!(
        t.screen.route.session_focus,
        Some(("dsh".into(), "dup".into()))
    );
    assert!(t.screen.tools.form.is_none() && t.screen.confirm.is_none());
}

impl Screen {
    fn ask_and_read(&mut self, question: &str) -> &str {
        let mut command = None;
        self.ask_local(question, &mut command);
        assert_eq!(command, None);
        &self.assistant.history.front().unwrap().answer
    }
}

#[test]
fn assistant_shortcut_enter_and_manual_filters_share_one_view() {
    let mut t = DeskTest::new(980.);
    let modifiers = egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    assert!(t
        .frame(vec![Event::Key {
            key: egui::Key::J,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers
        }])
        .is_none());
    assert!(t
        .frame(vec![Event::Text("查会话 交付方案".into())])
        .is_none());
    assert_eq!(t.screen.assistant.draft, "查会话 交付方案");
    assert!(t.frame(vec![down(egui::Key::Enter)]).is_none());
    t.idle();
    assert_eq!(t.screen.route.page, 2);
    assert_eq!(t.screen.route.query, "交付方案");
    assert!(t.screen.assistant.peek && t.screen.assistant.history[0].answer.contains("1 个"));
    assert!(t.visible().contains("交付方案") && !t.visible().contains("交付清单"));
    t.press(("sessions-view", 3));
    assert!(!t.screen.assistant.peek);
    t.press(("hint", "清除筛选"));
    assert!(t.screen.route.query.is_empty() && t.screen.route.session_tab == 0);
    t.press(("nav", 1));
    t.screen.route.board.task_agent = "dsh".into();
    t.press(("hint", "待验收"));
    assert_eq!(t.screen.route.board.task_agent, "dsh");
    assert!(t.screen.route.list_mode && t.visible().contains("任务列表"));
    let saved = t.screen.route.clone();
    t.press(("task-view", 0));
    assert!(!t.screen.route.list_mode && t.visible().contains("核对清单"));
    t.press("assistant-history");
    t.click_text("查看结果");
    assert_eq!(t.screen.route, saved);
}

#[test]
fn local_shortcuts_only_filter_records_and_replies_do_not_leak_across_tabs() {
    let mut t = DeskTest::new(1300.);
    t.press(("nav", 4));
    t.press(("hint", "规则文件"));
    assert!(t.screen.route.docs_tab == 2 && t.screen.assistant.peek);
    t.press(("document-type", 1));
    assert!(!t.screen.assistant.peek);
    t.press(("nav", 3));
    t.press(("hint", "已结束"));
    assert!(t.screen.route.orders_tab == 2 && t.screen.assistant.peek);
    t.press(("order-type", 1));
    assert!(!t.screen.assistant.peek);
    t.screen.ask_and_read("待我验收");
    assert_eq!(t.screen.route.board.status, "review");
    assert!(t.screen.tools.form.is_none() && t.screen.confirm.is_none());
}

#[test]
fn named_clients_projects_and_new_task_drafts_require_user_choices() {
    let mut t = DeskTest::new(1320.);
    let s = Arc::get_mut(&mut t.screen.snapshot).unwrap();
    s.data["hub"]["agents"] =
        json!([{"id":"myagents","name":"MyAgents"},{"id":"claude-code","name":"Claude Code"}]);
    s.data["hub"]["projects"] = json!([{"id":"a","name":"海报"},{"id":"b","name":"书签"}]);
    s.data["hub"]["tasks"][0]["project_id"] = json!("a");
    s.data["hub"]["tasks"][1]["project_id"] = json!("b");
    s.data["sessions"] = json!([{"agent":"myagents","id":"shared","title":"甲"},{"agent":"claude-code","id":"shared","title":"乙"}]);
    s.report = follow::analyze(&s.data, 0);
    assert!(t
        .screen
        .ask_and_read("帮我看看 Claude Code 的会话")
        .contains("1 个"));
    assert_eq!(t.screen.route.source_filter, "claude-code");
    t.idle();
    assert!(t.visible().contains("在 Claude Code 的会话中查找"));
    t.press(("session", "claude-code", "shared"));
    assert_eq!(
        t.screen.route.session_focus,
        Some(("claude-code".to_string(), "shared".into()))
    );
    assert!(t.screen.ask_and_read("MyAgents 的会话").contains("1 个"));
    assert_eq!(t.screen.route.source_filter, "myagents");
    assert!(t.screen.ask_and_read("查看海报的进度").contains("1 项"));
    assert_eq!(t.screen.route.board.project, "a");
    t.idle();
    assert!(t.visible().contains("查看海报的进度…"));
    let mut command = None;
    t.screen.ask_local("新建任务：核对色样", &mut command);
    assert_eq!(command, None);
    let form = t.screen.tools.form.as_ref().unwrap();
    assert_eq!(form.op, "new-task");
    assert_eq!(form.p["project_id"], "a");
    assert_eq!(form.p["title"], "核对色样");
    assert!(form.p["link"].is_null());
    t.idle();
    assert!(t.click_text("取消").is_none());
    assert!(t.screen.tools.form.is_none());
}

#[test]
fn global_search_excludes_other_sources_from_the_model_preview() {
    let mut t = DeskTest::new(1180.);
    assert!(t
        .screen
        .ask_and_read("搜索 Codex")
        .contains("1 项任务、1 个会话"));
    let scope = assistant::scope::Scope::capture(&t.screen);
    t.screen.visit(0, &mut None);
    let preview = |name| {
        assistant::scope::preview(
            &t.screen.snapshot.data,
            scope.as_ref(),
            &json!({"name":name,"args":{}}),
        )
    };
    let tasks = preview("list_tasks");
    assert!(
        tasks.contains("设计交接包") && !tasks.contains("核对清单") && !tasks.contains("核对目录")
    );
    let sessions = preview("list_sessions");
    assert!(sessions.contains("Codex") && !sessions.contains("DSH"));
    assert!(!sessions.contains("交付方案"));
    t.screen.ask_and_read("搜索 没有匹配");
    let none = assistant::scope::Scope::capture(&t.screen);
    let tasks = assistant::scope::preview(
        &t.screen.snapshot.data,
        none.as_ref(),
        &json!({"name":"list_tasks"}),
    );
    assert!(tasks.contains("没有可提供"));
}

#[test]
fn progress_does_not_leave_the_open_task_or_mix_blocked_and_review_counts() {
    let mut t = DeskTest::new(1280.);
    let s = Arc::get_mut(&mut t.screen.snapshot).unwrap();
    s.data["hub"]["tasks"][2]["status"] = json!("review");
    assert!(t.screen.ask_and_read("待验收").contains("1 项"));
    assert!(t.screen.ask_and_read("阻塞").contains("1 项"));
    t.screen.open_task("design", &mut None);
    assert!(t.screen.ask_and_read("查看进度").contains("38%"));
    assert_eq!(t.screen.route.task_focus, "design");
}

#[test]
fn busy_refresh_only_defers_the_active_pages_read() {
    let mut t = DeskTest::new(1300.);
    let mut command = None;
    t.screen.visit(8, &mut command);
    let query = command.clone().unwrap();
    assert_eq!(t.screen.ready_action(command.take(), true), None);
    t.screen.visit(2, &mut command);
    assert_eq!(t.screen.ready_action(None, false), None);
    t.screen.visit(8, &mut command);
    assert_eq!(t.screen.ready_action(command, true), None);
    assert_eq!(t.screen.ready_action(None, false), Some(query));
    assert!(t
        .screen
        .ready_action(Some(("manager-ask", json!({"question":"q"}))), true)
        .is_none());
    assert_eq!(t.screen.ready_action(None, false), None);
}

#[test]
fn project_shortcuts_match_the_visible_projects_and_omit_empty_maintenance_fields() {
    let mut t = DeskTest::new(1300.);
    let data = &mut Arc::get_mut(&mut t.screen.snapshot).unwrap().data;
    data["hub"]["projects"] = json!([{"id":"p","name":"产品图"}]);
    data["hub"]["tasks"][0]["project_id"] = json!("p");
    data["local"]["upkeep"] = json!([{"id":"u","title":"整理素材","days":0,"history":[]}]);
    data["extracted"] = json!([{"agent":"dsh","session":"dup","key":"extra","title":"待核实"}]);
    t.press(("nav", 6));
    let page = t.visible();
    assert!(page.contains("整理素材") && page.contains("记录复核"));
    for empty in ["上次复核", "每 0 天", "历次复核"] {
        assert!(!page.contains(empty));
    }
    assert!(t.press(("hint", "查看进度")).is_none());
    assert_eq!(t.screen.route.board.project, "p");
    assert_eq!(t.screen.assistant.history[0].answer, "共 1 项 · 进行中 1");
    t.press(("nav", 6));
    assert!(t.press(("hint", "待验收")).is_none());
    assert_eq!(t.screen.assistant.history[0].answer, "待验收任务 0 项。");
    assert_eq!(t.screen.route.board.project, "p");
    let data = &mut Arc::get_mut(&mut t.screen.snapshot).unwrap().data;
    data["hub"]["projects"] = json!([{"id":"p","name":"产品图"},{"id":"q","name":"产品文案"}]);
    t.screen.ask_and_read("查项目 产品");
    assert!(t.screen.ask_and_read("查看进度").contains("多个项目"));
    assert_eq!(t.screen.route.page, 6);
    t.screen.ask_and_read("查项目 不存在");
    assert!(t.screen.ask_and_read("待验收").contains("没有匹配"));
    t.screen.ask_and_read("清除筛选");
    assert!(t.screen.ask_and_read("进度").starts_with("共 3 项"));
    assert_eq!(t.screen.route.board.origin, "hub");
}

#[test]
fn source_selection_constrains_the_assistant_and_missing_states_are_named() {
    let mut t = DeskTest::new(1300.);
    let data = &mut Arc::get_mut(&mut t.screen.snapshot).unwrap().data;
    data["extracted"] =
        json!([{"agent":"dsh","key":"alpha","session":"dup","title":"待核实","status":"  "}]);
    t.press(("nav", 2));
    t.press("session-source");
    assert!(t.rect(("client", "dsh")).width() <= 210.);
    t.press(("client", "dsh"));
    assert_eq!(t.screen.route.source_filter, "dsh");
    let answer = t.screen.ask_and_read("查看进度");
    assert!(
        answer.starts_with("共 2 项") && answer.contains("待确认 1") && answer.contains("待验收 1")
    );
    assert_eq!(t.screen.route.board.task_agent, "dsh");
    assert_eq!(t.screen.ask_and_read("待确认"), "待确认任务 1 项。");
    t.idle();
    assert!(t.visible().contains("待核实") && !t.visible().contains("设计交接包"));
}

#[test]
fn newest_client_work_survives_pagination_and_an_empty_overview_tab_can_be_left() {
    let mut t = DeskTest::new(1300.);
    let s = Arc::get_mut(&mut t.screen.snapshot).unwrap();
    s.data["hub"]["tasks"] = json!([]);
    let mut tasks: Vec<_> = (0..51).map(|i| json!({"agent":"codex","session":"dup","key":i.to_string(),"status":"todo","title":"旧工作","updated_at":"2026-06-01T08:00:00Z"})).collect();
    tasks.push(json!({"agent":"codex","session":"dup","key":"new","title":"最新任务","status":"todo","updated_at":"2026-12-01T08:00:00Z"}));
    s.data["extracted"] = json!(tasks);
    s.data["sessions"][0]["detail"] = json!("仅有会话索引");
    s.report = follow::analyze(&s.data, 0);
    t.idle();
    let page = t.visible();
    assert_eq!(page.matches("交付方案").count(), 1);
    assert!(!page.contains("仅有会话索引"));
    t.press(("sessions", 3));
    assert!(t.visible().contains("暂无关注的会话"));
    t.press(("sessions", 0));
    assert_eq!(t.screen.route.home_tab, 0);
    t.press(("hint", "接着上次"));
    assert_eq!(
        t.screen.route.session_focus,
        Some(("codex".into(), "dup".into()))
    );
    t.press(("nav", 1));
    assert!(t.visible().contains("最新任务"));
}

#[test]
fn filtered_sources_have_the_same_destination_as_their_assistant_shortcut() {
    let mut t = DeskTest::new(1300.);
    t.screen.visit(5, &mut None);
    t.screen.ask_and_read("查找 Codex");
    t.idle();
    assert!(t.press(("hint", "查看会话")).is_none());
    assert_eq!(t.screen.route.source_filter, "codex");
    assert!(t.visible().contains("交付方案") && !t.visible().contains("交付清单"));
    t.screen.visit(5, &mut None);
    t.screen.ask_and_read("搜索 dsh");
    assert_eq!(t.screen.ask_and_read("待验收"), "待验收任务 1 项。");
    assert_eq!(t.screen.route.board.task_agent, "dsh");
    t.screen.visit(5, &mut None);
    t.screen.ask_and_read("搜索 d");
    assert!(t.screen.ask_and_read("会话").contains("多个来源"));
    assert_eq!(t.screen.route.page, 5);
}

#[test]
fn duplicate_skills_show_their_origin_and_act_on_the_correct_entry_only() {
    let mut t = DeskTest::new(1300.);
    let data = &mut Arc::get_mut(&mut t.screen.snapshot).unwrap().data;
    data["capabilities"] = json!({"items":[
        {"id":"skill-a","agent":"codex","name":"校对","kind":"skill","origin":"skills/旧版/SKILL.md"},
        {"id":"skill-b","agent":"codex","name":"校对","kind":"skill","origin":"skills/新版/SKILL.md","issue":"元数据不完整"},
        {"id":"skill-c","agent":"codex","name":"核数","kind":"skill","origin":"skills/唯一版本/SKILL.md"}
    ]});
    t.screen.visit(9, &mut None);
    t.idle();
    let page = t.visible();
    assert!(
        page.contains("skills/旧版") && page.contains("skills/新版") && page.contains("需核查")
    );
    assert!(!page.contains("唯一版本"));
    t.screen.ask_and_read("搜索 新版");
    t.idle();
    assert!(t.click_text("校对").is_none());
    assert!(t.visible().contains("元数据不完整"));
    assert!(t.click_text("核查").is_none());
    let (caption, (_, action)) = t.screen.confirm.as_ref().unwrap();
    assert!(caption.contains("新版"));
    assert_eq!(action["id"], "skill-b");
}

#[test]
fn startup_keeps_the_draft_without_claiming_there_are_zero_results() {
    let mut t = DeskTest::new(1050.);
    let loaded = std::mem::take(&mut t.screen.snapshot);
    t.screen.assistant.draft = "待验收".into();
    t.idle();
    assert!(t.press(("hint", "待我验收")).is_none());
    assert!(t.press("ask").is_none());
    assert!(t.screen.assistant.history.is_empty());
    assert_eq!(t.screen.assistant.draft, "待验收");
    assert!(!t.visible().contains("暂无记录"));
    t.screen.snapshot = loaded;
    t.idle();
    t.press("ask");
    assert_eq!(t.screen.route.board.status, "review");
    assert!(t.screen.assistant.draft.is_empty());
}

#[test]
fn dashboard_clicks_project_segments_and_assistant_share_visible_status_counts() {
    let mut t = DeskTest::new(1300.);
    let s = Arc::get_mut(&mut t.screen.snapshot).unwrap();
    s.data["hub"]["projects"] = json!([{"id":"p","name":"方案"}]);
    s.data["hub"]["tasks"] = json!([
        {"id":"manual","title":"中枢任务","status":"doing","project_id":"p"},
        {"id":"stop","title":"暂存任务","status":"doing","project_id":"p"}
    ]);
    s.data["local"]["pauses"] = json!({"stop":{"note":"先搁置"}});
    s.data["extracted"] = json!([
        {"title":"会话任务","agent":"codex","key":"t","session":"dup","status":"doing"},
        {"title":"未标记","agent":"codex","key":"x","session":"dup"}
    ]);
    s.report = follow::analyze(&s.data, 0);
    t.idle();
    assert!(t.visible().contains("待确认"));
    t.press(("progress", "doing"));
    assert_eq!(t.screen.route.board.status, "doing");
    assert_eq!(t.screen.ask_and_read("查看进度"), "共 2 项 · 进行中 2");
    t.press(("nav", 6));
    assert!(t.visible().contains("进行中 1") && t.visible().contains("已暂存 1"));
    assert_eq!(
        t.screen.ask_and_read("查看进度"),
        "共 2 项 · 进行中 1 · 已暂存 1"
    );
}
