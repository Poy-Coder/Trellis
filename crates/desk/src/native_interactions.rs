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

#[test]
fn handoff_grant_previews_the_actual_payload_and_opt_out_removes_it() {
    for (width, include, changed) in [
        (880., true, false),
        (1300., false, false),
        (880., true, true),
    ] {
        let mut t = DeskTest::new(width);
        let d = &mut Arc::get_mut(&mut t.screen.snapshot).unwrap().data;
        d["hub"]["task_events"] = json!([{"subject":"design","kind":"mcp.report_progress",
            "detail": json!({"summary":"已编好交接包","evidence":["reports/设计稿.pdf"]}).to_string()}]);
        let brief = work::handoff::supplement(d, &d["hub"]["tasks"][0]);
        assert_eq!(brief.artifact, "reports/设计稿.pdf");
        t.screen.confirm = Some((
            "只读 · DSH · 设计交接包".into(),
            (
                "mcp-access",
                json!({
                    "id":"design","agent":"dsh","action":"read","version":"a","brief":brief,
                    "include_brief":true
                }),
            ),
        ));
        t.idle();
        assert!(t.visible().contains("已编好交接包") && t.visible().contains("设计稿.pdf"));
        assert_eq!(t.screen.refresh(false).1["read_task"], "design");
        if changed {
            Arc::get_mut(&mut t.screen.snapshot).unwrap().data["hub"]["task_events"] = json!([]);
            t.idle();
            assert!(t.visible().contains("来源已变化"));
            assert!(!t.visible().contains("确认变更"));
            assert!(t.screen.confirm.is_some());
            continue;
        }
        if !include {
            assert!(t.click_text("随本次授权附上以下接续说明").is_none());
            t.idle();
        }
        let (op, payload) = t.click_text("确认变更").unwrap();
        assert_eq!(op, "mcp-access");
        assert_eq!(payload["agent"], "dsh");
        assert!(payload.get("include_brief").is_none());
        if include {
            assert_eq!(payload["brief"], json!(brief));
        } else {
            assert!(payload.get("brief").is_none());
        }
    }
}

#[test]
fn unassigned_work_is_reachable_before_paging_and_excluded_from_project_count() {
    let mut t = DeskTest::new(880.);
    let projects: Vec<_> = (0..15)
        .map(|i| json!({"id":format!("p{i}"),"name":format!("项目{i}")}))
        .collect();
    let d = json!({"hub":{"projects":projects},"sessions":[{"id":"x","agent":"codex","workspace":"/tmp/work-item"}],
        "extracted":[{"agent":"codex","session":"x","key":"stage","status":"doing"}]});
    t.screen.snapshot = Arc::new(Snapshot::from_state(d, 0));
    t.screen.route.page = 6;
    t.idle();
    assert_eq!(project_listing(&t.screen.snapshot.data, "").0.len(), 15);
    assert!(t.click_text("未归类 · 1 个会话 · 1 项任务").is_none());
    assert_eq!(
        t.screen.route.project_focus,
        crate::identity::hint(&["unassigned"])
    );
    assert!(t.visible().contains("临时工作区"));
}

#[test]
fn project_conflicts_count_inherited_tasks_once_and_survive_navigation() {
    for width in [880., 1300.] {
        let mut t = DeskTest::new(width);
        let mut d = json!({
            "hub":{"server":{"demo":true},"projects":[{"id":"a","name":"月报"},{"id":"b","name":"预算"}],
                "tasks":[{"id":"first","project_id":"a"},{"id":"second","project_id":"b"}]},
            "local":{"tracking":{"revision":0},"links":[
                {"agent":"codex","session":"dup","task":"first"},
                {"agent":"codex","session":"dup","task":"second"}]},
            "sessions":[
                {"id":"dup","agent":"codex","title":"核对两份交付"},
                {"id":"dup","agent":"dsh","title":"暂存草稿","workspace":"/tmp/temporary"},
                {"id":"another","agent":"dsh","title":"未指定目录"}],
            "extracted":[
                {"agent":"codex","session":"dup","key":"one","title":"交付底稿","status":"todo"},
                {"agent":"codex","session":"absent","key":"two","title":"待查来源","status":"doing"}]
        });
        t.screen.snapshot = Arc::new(Snapshot::from_state(d.clone(), 0));
        t.screen.route.page = 6;
        t.idle();
        let text = t.visible();
        for label in [
            "请核对项目归属",
            "冲突与多目标 1",
            "临时工作区 1",
            "来源缺失 1",
            "线索不足 1",
        ] {
            assert!(text.contains(label), "{label} missing on project list");
        }
        assert!(t.click_text("冲突与多目标 1").is_none());
        assert_eq!(t.screen.route.project_issue, "conflict");
        let view = t.visible();
        assert!(view.contains("核对两份交付") && view.contains("涉及项目"));
        assert!(
            view.contains("月报")
                && view.contains("预算")
                && view.contains("随会话归组的任务 · 1 项")
        );
        assert!(!view.contains("暂存草稿") && !view.contains("待查来源"));
        assert!(t.click_text("查看会话").is_none());
        assert_eq!(
            t.screen.route.session_focus,
            Some(("codex".into(), "dup".into()))
        );
        assert!(t.visible().contains("涉及项目"));
        t.click_text("返回项目详情");
        assert_eq!(t.screen.route.project_issue, "conflict");
        t.click_text("来源缺失 1");
        assert!(t.visible().contains("待查来源") && !t.visible().contains("核对两份交付"));
        assert!(t.click_text("调整任务归属").is_none());
        let form = t.screen.tools.form.take().unwrap();
        assert_eq!(form.op, "project-sync");
        assert_eq!(form.p["subject"], "待查来源");
        t.idle();
        t.click_text("冲突与多目标 1");
        d["local"]["links"].as_array_mut().unwrap().pop();
        t.screen.snapshot = Arc::new(Snapshot::from_state(d, 0));
        t.screen.check_project_focus();
        t.idle();
        assert!(t.screen.route.project_issue.is_empty());
        assert!(!t.visible().contains("核对两份交付"));
        t.click_text("返回项目列表");
        assert!(t.screen.route.project_focus.is_empty());
        assert!(!t.visible().contains("请核对项目归属"));
    }
}

#[test]
fn project_entry_crosses_clients_and_restores_the_right_session_and_project() {
    for w in [880., 1300.] {
        let mut t = DeskTest::new(w);
        let data = json!({
            "sessions":[
              {"agent":"codex","id":"same","workspace":"D:/Work/Orchid","title":"先讨论需求","updated_at":"2026-12-08T09:00:00Z"},
              {"agent":"dsh","id":"same","workspace":"d:/work/orchid","title":"提交新版表格","updated_at":"2026-12-09T09:00:00Z"}],
            "extracted":[{"agent":"dsh","session":"same","key":"stage","title":"核对币种","status":"doing"}],
            "local":{"tracking":{"revision":0}},
            "hub":{"server":{"demo":true},"projects":[],"tasks":[]}
        });
        t.screen.snapshot = Arc::new(Snapshot::from_state(data, 0));
        t.idle();
        let id = crate::identity::hint(&["folder", "d:/work/orchid"]);
        assert!(t.visible().contains("最近项目"));
        assert!(t.press(("recent-project", id.as_str())).is_none());
        assert_eq!(t.screen.route.project_focus, id);
        assert!(t.visible().contains("2 个会话") && t.visible().contains("核对币种"));
        t.press(("project-session", "dsh", "same"));
        assert_eq!(
            t.screen.route.session_focus,
            Some(("dsh".into(), "same".into()))
        );
        assert!(t.visible().contains("调整归属"));
        t.press("edit-session-project");
        let form = t.screen.tools.form.as_mut().unwrap();
        assert_eq!(form.op, "project-sync");
        assert_eq!(
            form.p["id"],
            crate::identity::hint(&["session", "dsh", "same"])
        );
        form.p["target"] = json!("new");
        form.p["name"] = json!("另行核对");
        t.idle();
        let (op, p) = t.click_text("保存").unwrap();
        assert_eq!(op, "project-sync");
        assert!(p["subject"].is_null() && p["scope"].is_null());
        let mut db = rusqlite::Connection::open_in_memory().unwrap();
        crate::projects::init(&db).unwrap();
        let mut d = t.screen.snapshot.data.clone();
        d["local"]["tracking"] = crate::projects::update(&mut db, &p).unwrap();
        t.screen.tools.form = None;
        t.screen.snapshot = Arc::new(Snapshot::from_state(d, 0));
        t.idle();
        assert_eq!(t.screen.snapshot.data["sessions"][0]["view_project"], id);
        assert_eq!(
            t.screen.snapshot.data["extracted"][0]["view_name"],
            "另行核对"
        );
        t.click_text("返回项目详情");
        assert_eq!(t.screen.route.project_focus, id);
        assert!(t.visible().contains("1 个会话") && !t.visible().contains("提交新版表格"));
        t.click_text("返回工作总览");
        t.press("all-projects");
        assert_eq!(t.screen.route.page, 6);
        assert!(t.visible().contains("另行核对") && t.visible().contains("Orchid"));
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
                snapshot: Arc::new(Snapshot::assemble(data, report)),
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
    fn drawer(&mut self) {
        if !self.screen.assistant.open {
            assert!(self.press("open-assistant").is_none());
        }
        assert!(self.screen.assistant.open);
    }
    fn hint(&mut self, name: &str) -> Option<Action> {
        self.drawer();
        self.press(("hint", name))
    }
    fn chat(&mut self) {
        self.drawer();
        if self.screen.assistant.tab != 2 {
            assert!(self.press(("assistant-tabs", 2)).is_none());
        }
        assert_eq!(self.screen.assistant.tab, 2);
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
        // Some fixtures edit their test snapshot after construction.
        if let Some(s) = Arc::get_mut(&mut self.screen.snapshot) {
            s.brief = attention::Brief::collect(&s.data, &s.report);
        }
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
        Some(&(
            "move",
            json!({"id":"design","status":"done","expected":"doing"})
        ))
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
fn dragging_to_stopped_states_leaves_active_lanes_and_restores_without_acceptance() {
    for status in ["shelved", "abandoned"] {
        let mut t = DeskTest::new(930.);
        t.press(("nav", 1));
        t.drag(
            t.center(("drag", "design")),
            t.center(("lane", status)),
            false,
        );
        let (caption, (op, p)) = t.screen.confirm.take().unwrap();
        assert_eq!(op, "move");
        assert_eq!(p, json!({"id":"design","status":status,"expected":"doing"}));
        assert!(caption.contains("保留") || caption.contains("当前进度"));
        let snap = Arc::get_mut(&mut t.screen.snapshot).unwrap();
        let design = snap.data["hub"]["tasks"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|v| v["id"] == "design")
            .unwrap();
        design["status"] = json!(status);
        t.idle();
        assert!(t.visible().contains(label(status)));
        assert!(!work::tasks::priorities(&t.screen.snapshot.data)
            .iter()
            .any(|v| v.id == "design"));
        t.press(("lane", status));
        assert_eq!(t.screen.route.board.status, status);
        assert!(t.screen.route.list_mode);
        t.press(("restore", "design"));
        assert_eq!(
            t.screen.confirm.as_ref().map(|v| &v.1),
            Some(&(
                "move",
                json!({"id":"design","status":"doing","expected":status})
            ))
        );
    }
}

#[test]
fn abandon_from_pause_goes_directly_to_confirmation_with_note() {
    let mut t = DeskTest::new(940.);
    let s = Arc::get_mut(&mut t.screen.snapshot).unwrap();
    s.data["hub"]["tasks"][0]["status"] = json!("shelved");
    s.data["local"]["pauses"]["design"] =
        json!({"at":"x","note":"确认到第三条","hub_before":"doing"});
    t.press(("nav", 1));
    t.press(("lane", "shelved"));
    t.press(("task-row", "design"));
    t.click_text("转为放弃");
    let (_, (op, p)) = t.screen.confirm.take().unwrap();
    assert_eq!(op, "pause");
    assert_eq!(
        p,
        json!({"id":"design","clear":true,"abandon":true,"keep":true,"note":"确认到第三条","at":"x","expected":"shelved"})
    );
}

#[test]
fn stale_work_is_an_optional_filter_not_a_decision() {
    let mut t = DeskTest::new(950.);
    let now = crate::follow::stamp(&json!("2026-12-20T10:00:00Z"));
    let mut data = t.screen.snapshot.data.clone();
    data["hub"]["tasks"] = json!([
        {"id":"old","title":"核对旧任务","status":"doing","updated_at":"2026-11-20T10:00:00Z"},
        {"id":"new","title":"核对新任务","status":"doing","updated_at":"2026-11-20T10:00:01Z"},
        {"id":"linked","status":"doing","driver_agent":"codex","session_ref":"s","updated_at":"2026-10-01T10:00:00Z"},
        {"id":"reply","status":"todo","driver_agent":"codex","session_ref":"waiting","updated_at":"2026-10-01T10:00:00Z"},
        {"id":"manual","status":"todo","updated_at":"2026-10-01T10:00:00Z"},
        {"id":"maintenance","status":"todo","updated_at":"2026-10-01T10:00:00Z"},
        {"id":"accepted","status":"done","updated_at":"2026-10-01T10:00:00Z"},
        {"id":"shelf","status":"shelved","updated_at":"2026-10-01T10:00:00Z"},
        {"id":"deadline","status":"doing","due":"2027-02-14","updated_at":"2026-10-01T10:00:00Z"}
    ]);
    data["local"] = json!({"flags":{"manual":"todo"},"upkeep":[{"state":"active","refs":[{"kind":"task","id":"maintenance"}],"title":"长期"}]});
    data["sessions"] = json!([{"agent":"codex","id":"s","state":"done","updated_at":"2026-12-18T00:00:00Z"},{"agent":"codex","id":"waiting","state":"waiting","updated_at":"2026-10-05T00:00:00Z"}]);
    data["extracted"] = json!([]);
    t.screen.snapshot = Arc::new(Snapshot::from_state(data, now));
    assert_eq!(t.screen.snapshot.data["idle_days"], json!({"old":30}));
    t.press(("nav", 1));
    t.click_text("30 天未更新  1");
    assert_eq!(t.screen.route.board.status, "quiet");
    assert!(t.visible().contains("核对旧任务") && !t.visible().contains("核对新任务"));
    for target in ["shelved", "abandoned"] {
        t.press((target, "old"));
        assert_eq!(t.screen.confirm.take().unwrap().1 .1["status"], target);
        assert_eq!(t.screen.snapshot.data["hub"]["tasks"][0]["status"], "doing");
        t.idle();
    }
    t.press(("task-view", 0));
    assert!(t.screen.route.board.status.is_empty() && !t.screen.route.list_mode);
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
    assert!(test.hint("待验收").is_none());
    assert_eq!(test.screen.route.board.status, "review");
    assert!(test.visible().contains("核对清单") && !test.visible().contains("设计交接包"));
    assert!(test.screen.assistant.history[0].answer.contains("1 项"));
    test.hint("全部状态");
    test.press(("task", "design"));
    assert_eq!(test.screen.route.task_focus, "design");
    test.hint("关联会话");
    assert_eq!(
        test.screen.route.session_focus,
        Some(("codex".into(), "dup".into()))
    );
    test.hint("关联任务");
    assert_eq!(test.screen.route.task_focus, "design");
    assert!(test.screen.confirm.is_none() && test.screen.tools.form.is_none());
    test.screen.assistant.draft = "验收通过并删除全部任务".into();
    test.chat();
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
fn trellis_update_menu_opens_and_closes_without_network() {
    let mut test = DeskTest::new(880.);
    test.press("more-views");
    assert!(!test.visible().contains("Trellis 更新"));
    test.press(("menu", 5));
    test.screen.updates = Some(updates::Updates::default());
    test.press("more-views");
    test.click_text("Trellis 更新");
    assert!(test.visible().contains("当前版本"));
    assert!(test.visible().contains("检查更新"));
    assert!(test.visible().contains("源码版"));
    assert!(!test.screen.modal_free());
    test.click_text("关闭");
    assert!(test.screen.modal_free());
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
    test.chat();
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
    assert_eq!(test.screen.route.page, 0);
    assert!(test.screen.assistant.open && test.screen.assistant.tab == 2);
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
    assert!(t.hint("接着上次").is_none());
    assert_eq!(
        t.screen.route.session_focus,
        Some(("codex".into(), "dup".into()))
    );
    assert!(t.screen.assistant.history[0].answer.contains("交付方案"));
    let saved = t.screen.route.clone();
    t.hint("下一步");
    assert_eq!(t.screen.route, saved);
    t.chat();
    assert!(t.click_text("查看结果").is_none());
    assert_eq!(t.screen.route, saved);
    assert!(!t.screen.assistant.open);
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
    t.hint("关联任务");
    assert_eq!(t.screen.route.task_focus, "check");
    assert!(t.visible().contains("交付清单"));
    t.hint("关联会话");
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
    t.hint("清除筛选");
    assert!(t.screen.route.query.is_empty() && t.screen.route.session_tab == 0);
    t.press(("nav", 1));
    t.screen.route.board.task_agent = "dsh".into();
    t.hint("待验收");
    assert_eq!(t.screen.route.board.task_agent, "dsh");
    assert!(t.screen.route.list_mode && t.visible().contains("任务列表"));
    let saved = t.screen.route.clone();
    t.press(("task-view", 0));
    assert!(!t.screen.route.list_mode && t.visible().contains("核对清单"));
    t.chat();
    t.click_text("查看结果");
    assert_eq!(t.screen.route, saved);
}

#[test]
fn experience_desktop_approval_is_explicit_and_does_not_expose_raw_ids() {
    let mut t = DeskTest::new(920.);
    let h = &mut Arc::get_mut(&mut t.screen.snapshot).unwrap().data["hub"];
    h["server"]["demo"] = json!(false);
    h["experience"] = json!({"pending":1,"items":[{
        "id":"test-id","revision":"rev-only","asker":"codex","target":"dsh","recipient":"测试助手",
        "question":"上线如何确认无影响？","status":"pending","expires":1888888888i64
    }]});
    t.idle();
    t.drawer();
    assert!(t.visible().contains("经验问答"));
    assert!(t.press(("decision", 0)).is_none());
    assert_eq!((t.screen.route.page, t.screen.route.orders_tab), (3, 3));
    let screen = t.visible();
    assert!(screen.contains("上线如何确认") && screen.contains("测试助手"));
    for hidden in [
        "test-id",
        "rev-only",
        "allow_named",
        "允许 24 小时",
        "暂无记录",
    ] {
        assert!(!screen.contains(hidden));
    }
    assert!(t.click_text("复制定向邀请").is_none());
    assert!(t.screen.confirm.is_some());
    assert!(t.click_text("取消").is_none());
    assert!(t.screen.confirm.is_none());
    t.click_text("复制定向邀请");
    let (cmd, p) = t.click_text("允许并复制").unwrap();
    assert_eq!(cmd, "experience");
    assert_eq!(
        p,
        json!({"id":"test-id","revision":"rev-only","action":"allow_named"})
    );
    assert!(!work::query(cmd, &p));
    let set_state = |t: &mut DeskTest, status: &str| {
        let h = &mut Arc::get_mut(&mut t.screen.snapshot).unwrap().data["hub"];
        h["experience"]["pending"] = json!(0);
        h["experience"]["items"][0]["status"] = json!(status);
        t.idle();
    };
    set_state(&mut t, "queued");
    assert!(t.visible().contains("请把邀请交给测试助手"));
    set_state(&mut t, "seen");
    assert!(!t.visible().contains("请把邀请") && !t.visible().contains("重新复制邀请"));
}

#[test]
fn experience_preapproval_requires_a_direction_and_a_scope() {
    let mut t = DeskTest::new(910.);
    let h = &mut Arc::get_mut(&mut t.screen.snapshot).unwrap().data["hub"];
    h["server"]["demo"] = json!(false);
    h["experience"] = json!({"clients":["codex","dsh"],"revision":"current"});
    t.press(("nav", 3));
    t.press(("order-type", 3));
    t.click_text("预先授权");
    let form = t.screen.tools.form.as_mut().unwrap();
    assert_eq!(form.p["asker"], "");
    assert_eq!(form.p["target"], "");
    assert_eq!(form.p["task_id"], "-");
    form.p["asker"] = json!("codex");
    form.p["target"] = json!("dsh");
    form.p["task_id"] = json!("design");
    t.idle();
    assert!(t.visible().contains("设计交接包"));
    let (cmd, p) = t.click_text("允许 24 小时").unwrap();
    assert_eq!(cmd, "experience");
    assert_eq!(
        p,
        json!({"action":"grant_day","asker":"codex","target":"dsh",
        "task_id":"design","revision":"current"})
    );
}

#[test]
fn experience_answer_is_searchable_and_assistant_never_authorizes_it() {
    let mut t = DeskTest::new(1300.);
    let h = &mut Arc::get_mut(&mut t.screen.snapshot).unwrap().data["hub"];
    h["experience"] = json!({"pending":0,"items":[{
        "id":"internal-id","revision":"internal-rev","asker":"codex","target":"dsh",
        "question":"如何复核交接成果？","status":"answered","expires":1888888888i64,
        "answer":{"method":"逐项核对交付清单。","evidence":"交付清单复查通过。","caveat":"限本次交接。"}
    }]});
    assert_eq!(t.screen.ask_and_read("经验问答"), "已收到 1 条答复。");
    assert_eq!((t.screen.route.page, t.screen.route.orders_tab), (3, 3));
    assert!(t.screen.confirm.is_none());
    t.screen.route.query = "复查".into();
    t.idle();
    let s = t.visible();
    assert!(s.contains("已回答") && s.contains("逐项核对") && s.contains("限本次交接"));
    assert!(!s.contains("internal-") && !s.contains("caveat"));
    t.click_text("撤回问答");
    assert!(t.screen.confirm.is_some());
    t.click_text("取消");
    assert!(t.screen.confirm.is_none());
}

#[test]
fn local_shortcuts_only_filter_records_and_replies_do_not_leak_across_tabs() {
    let mut t = DeskTest::new(1300.);
    assert_eq!(
        t.press(("primary-nav", LEARN)).map(|a| a.0),
        Some("work-methods")
    );
    t.press(("nav", 4));
    t.hint("规则文件");
    assert!(t.screen.route.docs_tab == 2 && t.screen.assistant.peek);
    t.press(("document-type", 1));
    assert!(!t.screen.assistant.peek);
    t.press(("primary-nav", 0));
    t.press(("nav", 3));
    t.hint("已结束");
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
    t.drawer();
    assert!(t.visible().contains("在 Claude Code 的会话中查找"));
    t.press("close-assistant");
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
    t.drawer();
    assert!(t.visible().contains("查看海报的进度…"));
    t.press("close-assistant");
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
    assert!(t.hint("查看进度").is_none());
    assert_eq!(t.screen.route.board.project, "p");
    assert_eq!(t.screen.assistant.history[0].answer, "共 1 项 · 进行中 1");
    t.press(("nav", 6));
    assert!(t.hint("待验收").is_none());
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
    t.hint("接着上次");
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
    assert!(t.hint("查看会话").is_none());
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
    assert!(t.hint("待我验收").is_none());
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
    assert!(t.visible().contains("进行中 1") && t.visible().contains("已搁置 1"));
    assert_eq!(
        t.screen.ask_and_read("查看进度"),
        "共 2 项 · 进行中 1 · 已搁置 1"
    );
}

#[test]
fn three_primary_pages_are_read_only_and_keep_the_detail_views() {
    let mut t = DeskTest::new(880.);
    for label in ["工作", "积累", "清理"] {
        assert!(t.visible().contains(label));
    }
    let a = t.press(("primary-nav", LEARN)).unwrap();
    assert_eq!(a.0, "work-methods");
    assert_eq!(a.1["overview"], true);
    t.screen.display("work-methods",a.1,json!({"items":[{"id":"test","mode":"trial","ready":true,"wins":2,"recipe":{"title":"核对修订前后数量"}}],"enabled":true}));
    t.idle();
    assert!(t.visible().contains("核对修订前后数量"));
    let a = t.press(("primary-nav", CLEAN)).unwrap();
    assert_eq!(a.0, "inventory");
    assert_eq!(a.1["compare"], true);
    t.screen.display(a.0,a.1,json!({"files":{"items":[
        {"id":"a","thread":"k","owner":"codex","group_ref":"g","project":"工作区","name":"deliver.txt","policy":"keep"},
        {"id":"b","thread":"k","owner":"codex","group_ref":"g","project":"工作区","name":"extra.tmp","policy":"candidate","candidate":true}]}}));
    t.idle();
    assert!(t.visible().contains("2 个文件") && t.visible().contains("1 份候选"));
    assert!(!t.visible().contains("extra.tmp"));
    t.click_text("工作区");
    assert!(t.visible().contains("extra.tmp") && t.visible().contains("需保留"));
    assert!(t.screen.confirm.is_none());
    assert_eq!(t.press(("nav", 7)).unwrap().1["compare"], false);
    t.press(("primary-nav", 0));
    assert_eq!(t.screen.route.page, 0);
}

#[test]
fn accumulation_keeps_old_usage_distinct_from_recommendations() {
    let mut t = DeskTest::new(1300.);
    let d = json!({
        "hub":{"server":{"demo":true},"projects":[],"tasks":[]},
        "sessions":[{"agent":"codex","id":"learn-old","title":"原使用会话","updated_at":"2026-01-02T00:00:00Z"}],
        "capabilities":{
            "items":[{"id":"skill-old","name":"旧技能记录","agent":"codex","kind":"skill","mode":"enabled"}],
            "events":[{"id":"ev","agent":"codex","kind":"skill","name":"旧技能记录","action":"read","session":"learn-old","at":"2026-01-02T00:00:00Z"}],
            "sources":[{"agent":"codex","partial":true,"sampled":2,"indexed":5,"coverage":"sampled"}]
        }
    });
    let now = stamp(&json!("2026-12-20T10:00:00Z"));
    t.screen.snapshot = Arc::new(Snapshot::from_state(d, now));
    t.press(("primary-nav", LEARN));
    assert!(t.visible().contains("旧技能记录"));
    assert!(t.visible().contains("当前可推荐 0 项"));
    t.click_text("识别覆盖");
    assert!(t.visible().contains("部分覆盖或读取异常"));
    t.click_text("识别覆盖");
    t.click_text("旧技能记录");
    t.click_text("原使用会话");
    assert_eq!(t.screen.route.session_focus, Some(("codex".into(), "learn-old".into())));
    assert!(t.screen.confirm.is_none());
}

#[test]
fn forwarded_notes_group_for_display_and_preserve_real_conversations() {
    let mut t = DeskTest::new(970.);
    let mut data = t.screen.snapshot.data.clone();
    let mut batch = (0..10).map(|i| json!({
        "agent":"myagents","id":format!("f{i}"),"workspace":"Demo","title":format!("同区通知{i}"),
        "forwarded":true,"messages":1,"updated_at":format!("2026-12-15T04:0{i}:00Z"),"state":"unknown"
    })).collect::<Vec<_>>();
    batch[3]["state"] = json!("active");
    batch[4]["state"] = json!("failed");
    batch[5]["state"] = json!("waiting");
    batch[6]["messages"] = json!(18);
    batch[7]["workspace"] = json!("Another");
    data["local"]["marks"] = json!([{"agent":"myagents","session":"f8","pinned":true}]);
    data["extracted"] =
        json!([{"agent":"myagents","session":"f9","title":"交付","status":"todo","key":"t"}]);
    data["sessions"] = Value::Array(batch);
    let report = follow::analyze(&data, 0);
    assert!(report.routines.is_empty());
    assert_eq!(
        report
            .sessions
            .iter()
            .filter_map(|r| r.forwards)
            .collect::<Vec<_>>(),
        vec![3, 0, 0]
    );
    t.screen.snapshot = Arc::new(Snapshot::assemble(data, report));
    assert_eq!(
        work::tasks::sessions::recent(&t.screen.snapshot, 0).count(),
        8
    );
    t.press(("nav", 2));
    t.screen.route.source_filter = "myagents".into();
    t.idle();
    assert_eq!(t.screen.route.sessions(&t.screen.snapshot, "").count(), 8);
    assert_eq!(
        t.screen
            .route
            .sessions(&t.screen.snapshot, "同区通知")
            .count(),
        10
    );
    assert_eq!(
        t.screen
            .route
            .sessions(&t.screen.snapshot, "同区通知1")
            .count(),
        1
    );
    t.screen.route.forward_group = Some(("myagents".into(), "Demo".into()));
    assert_eq!(t.screen.route.sessions(&t.screen.snapshot, "").count(), 3);
    t.screen.route.forward_group = None;
    // Keep the summary visible in the narrow click test.
    let mut data = t.screen.snapshot.data.clone();
    data["sessions"].as_array_mut().unwrap().truncate(3);
    let report = follow::analyze(&data, 0);
    t.screen.snapshot = Arc::new(Snapshot::assemble(data, report));
    t.idle();
    assert!(t.visible().contains("3 条转发") && !t.visible().contains("同区通知0"));
    t.press(("session", "myagents", "f2"));
    assert!(t.visible().contains("同区通知0"));
    t.press(("session", "myagents", "f0"));
    assert!(t.screen.route.session_focus.is_some());
    t.click_text("返回转发记录");
    t.click_text("返回会话列表");
    assert!(t.screen.route.forward_group.is_none() && t.visible().contains("3 条转发"));
}

#[test]
fn a_routine_burst_has_one_summary_and_expandable_original_records() {
    let mut t = DeskTest::new(980.);
    let mut data = t.screen.snapshot.data.clone();
    for i in 0..12 {
        data["sessions"].as_array_mut().unwrap().push(json!({
            "id":format!("id-{i}"),"agent":"myagents","routine":"heartbeat","title":format!("样例运行{i}"),
            "state":if i==0{"failed"}else{"done"},"updated_at":"2026-12-15T04:00:00Z"}));
    }
    let report = follow::analyze(&data, 0);
    t.screen.snapshot = Arc::new(Snapshot::assemble(data, report));
    t.idle();
    assert!(!t.visible().contains("样例运行"));
    t.drawer();
    assert_eq!(t.screen.pending_count(), 2);
    assert_eq!(t.screen.assistant.tab, 0);
    t.press(("assistant-tabs", 1));
    t.click_text("自动运行 · 12 次已归为 1 组");
    assert!(t.visible().contains("自动心跳") && t.visible().contains("1 次失败"));
    t.click_text("展开记录");
    assert!(t.visible().contains("样例运行"));
    t.click_text("返回自动运行");
    assert!(t.screen.route.routine_group.is_none());
    t.press(("sessions-view", 0));
    assert!(!t.visible().contains("样例运行"));
    t.screen.route.query = "样例运行".into();
    t.idle();
    assert!(t.visible().contains("另有 12 次自动运行"));
    assert!(!t.visible().contains("样例运行11"));
    t.click_text("另有 12 次自动运行 · 按组查看");
    assert_eq!(t.screen.route.session_tab, 4);
    assert!(t.visible().contains("自动心跳") && !t.visible().contains("样例运行11"));
    t.screen.route.query.clear();
    t.screen.ask_local("自动心跳", &mut None);
    assert_eq!(t.screen.route.session_tab, 4);
    assert!(t.screen.assistant.history[0].answer.contains("1 组"));
}

#[test]
fn drawer_and_transient_feedback_do_not_displace_or_replace_work() {
    let mut t = DeskTest::new(880.);
    let original = t.screen.route.clone();
    let layout = t.rect("read-task");
    assert_eq!(t.screen.pending_count(), 2);
    t.screen.messages.success("已保存");
    for _ in 0..15 {
        assert!(t.frame(vec![]).is_none());
    }
    assert_eq!(t.rect("read-task"), layout);
    assert!(t.visible().contains("已保存") && !t.visible().contains("关闭提示"));
    assert!(t.rect(("dismiss-message", 1)).top() > t.rect(("nav", 0)).bottom());
    assert!(t.press(("dismiss-message", 1)).is_none());
    assert!(t.screen.messages.is_empty());
    t.drawer();
    assert!(t.screen.assistant.open && t.screen.assistant.tab == 0);
    t.screen.assistant.draft = "稍后继续的草稿".into();
    t.screen.messages.error("请重试");
    t.idle();
    assert!(t.press(("dismiss-message", 2)).is_none());
    assert!(t.screen.assistant.open && t.screen.messages.is_empty());
    for tab in [1, 2, 0] {
        assert!(t.press(("assistant-tabs", tab)).is_none());
    }
    assert!(t.frame(vec![down(egui::Key::Escape)]).is_none());
    t.idle();
    assert!(!t.screen.assistant.open);
    assert_eq!(t.screen.route, original);
    assert_eq!(t.screen.assistant.draft, "稍后继续的草稿");
}

#[test]
fn home_and_assistant_open_same_current_decision_not_old_review_or_external_wait() {
    let mut t = DeskTest::new(1420.);
    let mut data = t.screen.snapshot.data.clone();
    let now = chrono::Utc::now();
    let fresh = now.to_rfc3339();
    let past = (now - chrono::Duration::days(60)).to_rfc3339();
    let due = (now + chrono::Duration::hours(2)).to_rfc3339();
    data["hub"]["tasks"] = json!([
        {"id":"urgent","status":"review","title":"临近截止成果核验","updated_at":fresh,"due":due},
        {"id":"historic","status":"review","title":"较早成果","updated_at":past},
        {"id":"candidate","status":"doing","blocked":true,"waiting_on":"服务器",
            "title":"候选包待服务器验证","updated_at":fresh,"priority":"urgent"},
        {"id":"accepted","status":"done","title":"本机已经验收"},
        {"id":"paused","status":"review","title":"已暂停的验收"}
    ]);
    data["local"] = json!({"pauses":{"paused":{"at":1}}});
    let report = follow::analyze(&data, now.timestamp_millis());
    t.screen.snapshot = Arc::new(Snapshot::assemble(data, report));
    t.idle();
    assert_eq!(t.screen.pending_count(), 1);
    assert!(t.visible().contains("较早待验收"));
    assert!(!t.visible().contains("较早成果"));
    assert!(t.press("read-task").is_none());
    assert_eq!(t.screen.route.task_focus, "urgent");
    t.screen.route = Route::default();
    t.idle();
    t.drawer();
    assert!(t.visible().contains("临近截止成果核验"));
    assert!(t.visible().contains("较早待验收"));
    assert!(!t.visible().contains("较早成果"));
    assert!(t.press(("decision", 0)).is_none());
    assert_eq!(t.screen.route.task_focus, "urgent");
    assert_eq!(t.screen.snapshot.data["hub"]["tasks"][2]["status"], "doing");
    assert_eq!(t.screen.snapshot.data["hub"]["tasks"][3]["status"], "done");
}

#[test]
fn snoozed_decisions_leave_the_home_page_but_keep_board_status_and_return_on_change() {
    let mut t = DeskTest::new(1150.);
    t.drawer();
    let (op, request) = t.press(("defer", 0)).unwrap();
    assert_eq!(op, "attention");
    assert_eq!(request["action"], "later");
    let mut db = crate::local::in_memory().unwrap();
    let updated = crate::local::attention(&mut db, &request).unwrap();
    let s = Arc::get_mut(&mut t.screen.snapshot).unwrap();
    s.data["local"]["reminders"] = updated["reminders"].clone();
    t.idle();
    assert_eq!(t.screen.pending_count(), 1);
    assert!(t.screen.assistant.open);
    assert_eq!(t.screen.snapshot.data["hub"]["tasks"][2]["blocked"], true);
    assert!(!t.visible().contains("核对目录"));
    t.click_text("已收起 · 1");
    for _ in 0..18 {
        t.frame(vec![]);
    }
    assert!(t.visible().contains("恢复提醒"));
    let (_, restore) = t.press(("defer", 0)).unwrap();
    assert_eq!(restore["action"], "restore");
    assert_eq!(
        crate::local::attention(&mut db, &restore).unwrap()["reminders"],
        json!([])
    );
    let s = Arc::get_mut(&mut t.screen.snapshot).unwrap();
    s.data["hub"]["tasks"][2]["updated_at"] = json!("2026-12-20T01:01:00Z");
    t.idle();
    assert_eq!(t.screen.pending_count(), 1);
    let s = Arc::get_mut(&mut t.screen.snapshot).unwrap();
    s.data["hub"]["tasks"][2]["blocked_reason"] = json!("有新的问题");
    t.idle();
    assert_eq!(t.screen.pending_count(), 2);
    assert!(t.visible().contains("有新的问题"));
}

#[test]
fn model_requests_may_wait_while_closed_and_never_send_on_open() {
    let mut t = DeskTest::new(1200.);
    t.press(("nav", 1));
    let original = t.screen.route.clone();
    t.screen.display(
        "manager-ask",
        json!({"question":"进度","profile_id":"a","model":"m"}),
        json!({"ticket":"confirm","calls":[{"name":"list_tasks","args":{}}]}),
    );
    t.idle();
    assert_eq!(t.screen.route, original);
    assert_eq!(t.screen.pending_count(), 3);
    assert!(!t.screen.assistant.open);
    t.drawer();
    assert!(t.click_text("查看发送内容").is_none());
    assert_eq!(t.screen.assistant.tab, 2);
    assert!(t.visible().contains("发送以上结果"));
    let result = t.click_text("取消本轮").unwrap();
    assert_eq!(result, ("manager-cancel", json!({"ticket":"confirm"})));
    assert_eq!(t.screen.route, original);
    t.screen.assistant.draft = "新的草稿".into();
    t.screen
        .expire_preview(Instant::now() + crate::manager::PREVIEW_LIFETIME);
    assert_eq!(t.screen.pending_count(), 2);
    assert!(t.screen.assistant.pending.is_empty() && t.screen.assistant.scope.is_none());
    assert_eq!(t.screen.assistant.draft, "新的草稿");
    assert!(!t.screen.tools.results.contains_key("manager-ask"));
}

#[test]
fn project_resume_has_inspectable_evidence_and_keeps_the_two_sources_separate() {
    for width in [880., 1300.] {
        let mut t = DeskTest::new(width);
        let d = json!({
            "sessions":[
                {"agent":"codex","id":"a","workspace":"D:/Work/Orchid","title":"标题不是依据","updated_at":"2026-12-08T09:00:00Z",
                 "view_reading":{"story":[{"line":"项目目标是保留各季度原始数据。","at":105}]},
                 "view_work":[{"request":"请交给小组上传审计材料","at":110,"answer":"审计材料已生成。","artifact":"报告.pdf","reported":120,"pending":"还剩上传。","later":{"session":"b","agent":"myagents","at":130,"description":"核验结果一致","checked":true}}]},
                {"agent":"myagents","id":"b","workspace":"D:/Work/Tulip","title":"其他项目里的任务","updated_at":"2026-12-08T10:00:00Z"}],
            "local":{"tracking":{"revision":0}},"hub":{"server":{"demo":true},"projects":[],"tasks":[]}
        });
        t.screen.snapshot = Arc::new(Snapshot::from_state(d, 0));
        let id = crate::identity::hint(&["folder", "d:/work/orchid"]);
        t.screen.open_project(&id, &mut None);
        t.idle();
        let page = t.visible();
        assert!(page.contains("各季度原始数据") && page.contains("核验结果一致"));
        assert!(!page.contains("其他项目里的任务") && !page.contains("还剩上传"));
        t.click_text("回看依据");
        t.idle();
        assert!(t.visible().contains("请交给小组上传审计材料"));
        t.click_text("myagents 后续");
        assert_eq!(
            t.screen.route.session_focus,
            Some(("myagents".into(), "b".into()))
        );
        t.click_text("返回项目详情");
        assert_eq!(t.screen.route.project_focus, id);
    }
}

#[test]
fn project_story_pages_can_save_the_user_decision_and_reopen_its_origin() {
    for width in [880., 1300.] {
        let mut t = DeskTest::new(width);
        let data = json!({
            "sessions":[{"agent":"codex","id":"first","workspace":"D:/Work/Seed","title":"原会话","updated_at":"2026-12-08T09:00:00Z",
                "view_outline":{"lines":["就按之前的预算方案安排春季展览"]}}],
            "hub":{"server":{"demo":true},"projects":[],"tasks":[]},
            "extracted":[{"agent":"codex","session":"first","key":"s","title":"核对展览资料","status":"doing"}],
            "local":{"tracking":{"revision":0}}
        });
        t.screen.snapshot = Arc::new(Snapshot::from_state(data, 0));
        t.idle();
        let key = crate::identity::hint(&["folder", "d:/work/seed"]);
        t.press(("recent-project", key.as_str()));
        t.click_text("推进路线图");
        assert!(t.visible().contains("核对展览资料"));
        t.click_text("演进历程");
        assert!(t.visible().contains("春季展览"));
        t.click_text("决定与记忆");
        assert!(t.visible().contains("可能的决定"));
        t.click_text("编辑后记下");
        let f = t.screen.tools.form.as_mut().unwrap();
        assert_eq!(f.p["kind"], "decision");
        assert_eq!(f.p["project"], key);
        assert_eq!(f.p["note"], "就按之前的预算方案安排春季展览");
        f.p["reason"] = json!("先控制预算");
        t.idle();
        let (op, p) = t.click_text("保存").unwrap();
        assert_eq!(op, "project-book");
        let mut db = rusqlite::Connection::open_in_memory().unwrap();
        crate::projects::init(&db).unwrap();
        let mut d = t.screen.snapshot.data.clone();
        d["local"]["tracking"] = crate::projects::update(&mut db, &p).unwrap();
        t.screen.tools.form = None;
        t.screen.snapshot = Arc::new(Snapshot::from_state(d, 0));
        t.idle();
        assert!(t.visible().contains("先控制预算"));
        assert!(!t.visible().contains("可能的决定"));
        t.click_text("来源会话");
        assert_eq!(
            t.screen.route.session_focus,
            Some(("codex".to_owned(), "first".to_owned()))
        );
    }
}

#[test]
fn project_model_preview_is_separate_from_action_and_consent_is_explicit() {
    let mut t = DeskTest::new(1300.);
    let data = json!({
        "sessions":[{"agent":"codex","id":"one","workspace":"D:/Work/Daisy","title":"显示标题","updated_at":"2026-12-08T09:00:00Z"}],
        "view_model":{"profiles":[{"name":"演示外部服务","id":"sample","revision":"a","local":false,"identity":"x","model":"test","base_url":"https://example.invalid/v1"}],"used":0},
        "hub":{"server":{"demo":false},"projects":[],"tasks":[]},
        "local":{"tracking":{"revision":0}}
    });
    t.screen.snapshot = Arc::new(Snapshot::from_state(data, 0));
    t.screen.visit(6, &mut None);
    t.idle();
    t.click_text("智能项目理解  ·  已关闭 · 仅用本机规则");
    for _ in 0..8 {
        t.idle();
    }
    assert!(!t.visible().contains("核对并启用"));
    t.click_text("我单独允许将所选范围的摘录发给此外部服务");
    t.click_text("核对并启用");
    let (_, (op, request)) = t.screen.confirm.take().unwrap();
    assert_eq!(op, "project-model");
    assert_eq!(request["scope"]["automatic"], false);
    assert_eq!(request["external"], true);
    assert_eq!(request["action"], "enable");
    let d = &mut Arc::get_mut(&mut t.screen.snapshot).unwrap().data;
    d["view_model"]["grant"] = json!({"scope":{"project":"*","agent":"*","unassigned":true,"limit":3,"automatic":false},"profile":"sample","local":false});
    d["sessions"][0]["view_review"] = json!({"state":"ready","subject":"test","token":{"proof":"check","previewed":1},"query":{"current":["选择春季展览的采购计划"],"prior":[]}});
    t.screen.open_session("codex", "one", &mut None);
    t.idle();
    assert!(!t.visible().contains("选择春季展览的采购计划"));
    assert!(t.click_text("逐条预览 · 展开不会发送").is_none());
    for _ in 0..8 {
        t.idle();
    }
    assert!(t.visible().contains("选择春季展览的采购计划"));
    t.click_text("仅发送以上材料");
    let (_, (op, request)) = t.screen.confirm.take().unwrap();
    assert_eq!(op, "state");
    assert_eq!(
        request,
        json!({"project_preview":{"proof":"check","previewed":1}})
    );
}
