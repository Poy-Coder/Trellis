//! Feed events to egui itself, with no windows, operating-system clicks or Hub writes.
use super::*;
use egui::{pos2, vec2, Event, Pos2};

struct DeskTest {
    ctx: egui::Context,
    screen: Screen,
    width: f32,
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
            if let Some(value) = self.screen.draw(ui, false) {
                assert!(action.is_none());
                action = Some(value);
            }
        });
        assert!(!out.shapes.is_empty());
        action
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
fn dashboard_tabs_rows_and_bookmarks_target_the_right_client() {
    let mut test = DeskTest::new(1420.);
    let rows = &test.screen.snapshot.report.sessions;
    assert_eq!(rows[0].linked, [0]);
    assert_eq!(rows[1].linked, [1]);
    assert_eq!(test.screen.snapshot.report.week[0].active, 1);
    assert!(test.click(930., 332.).is_none());
    assert_eq!(test.screen.home_tab, 3);
    test.click(726., 332.);
    assert_eq!(test.screen.home_tab, 0);
    assert_eq!(
        test.click(963., 400.),
        Some(("pin", json!({"agent":"codex","session":"dup","value":true})))
    );
    assert_eq!(test.screen.page, 0);
    test.click(424., 400.);
    assert_eq!(
        test.screen.session_focus,
        Some(("codex".into(), "dup".into()))
    );
    test.click(295., 169.);
    assert_eq!(test.screen.page, 0);
    test.click(400., 210.);
    assert_eq!(test.screen.task_focus, "blocked");
    assert!(test.screen.confirm.is_none());
}
#[test]
fn board_click_opens_details_and_drag_to_an_empty_lane_only_asks() {
    let mut test = DeskTest::new(1420.);
    test.click(102., 154.);
    assert_eq!(test.screen.page, 1);
    test.click(650., 350.);
    assert_eq!(test.screen.task_focus, "design");
    test.click(300., 168.);
    assert!(test.screen.task_focus.is_empty());
    test.drag(pos2(568., 288.), pos2(1215., 395.), false);
    assert_eq!(
        test.screen.confirm.as_ref().map(|v| &v.1),
        Some(&("move", json!({"id":"design","status":"done"})))
    );
    test.screen.confirm = None;
    test.idle();
    test.drag(pos2(568., 288.), pos2(1215., 395.), true);
    assert!(test.screen.confirm.is_none());
    test.click(1350., 116.);
    assert!(test.screen.list_mode);
    test.click(1290., 116.);
    assert!(!test.screen.list_mode);
}
#[test]
fn compact_navigation_and_filtered_back_stack_preserve_the_entry() {
    let mut test = DeskTest::new(880.);
    assert!(test.screen.small_nav);
    test.click(33., 154.);
    assert_eq!(test.screen.page, 1);
    test.click(158., 350.);
    assert_eq!(test.screen.task_focus, "blocked");
    test.click(33., 186.);
    assert_eq!(test.screen.page, 2);
    test.screen.source_filter = "codex".into();
    test.screen.query = "交付".into();
    test.screen.limit = 80;
    test.idle();
    test.click(215., 191.);
    assert_eq!(
        test.screen.session_focus,
        Some(("codex".into(), "dup".into()))
    );
    test.screen.open_task("design", &mut None);
    test.idle();
    test.click(135., 169.);
    assert_eq!(
        test.screen.session_focus,
        Some(("codex".into(), "dup".into()))
    );
    test.click(135., 169.);
    assert_eq!(test.screen.page, 2);
    assert_eq!(test.screen.query, "交付");
    assert_eq!(test.screen.source_filter, "codex");
    assert_eq!(test.screen.limit, 80);
    assert!(test.screen.session_focus.is_none());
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
    test.click(102., 154.);
    test.click(965., 350.);
    assert_eq!(test.screen.task_focus, "check");
}

#[test]
fn stale_drag_cannot_close_a_changed_task() {
    let mut test = DeskTest::new(1420.);
    test.click(102., 154.);
    let from = pos2(568., 288.);
    let to = pos2(1215., 395.);
    test.point(from, true);
    test.frame(vec![Event::PointerMoved(from + vec2(12., 0.))]);
    Arc::get_mut(&mut test.screen.snapshot).unwrap().data["hub"]["tasks"][0]["updated_at"] =
        json!("2026-11-06T09:25:00Z");
    test.frame(vec![Event::PointerMoved(to)]);
    assert!(test.point(to, false).is_none());
    test.idle();
    assert!(test.screen.confirm.is_none());
}
