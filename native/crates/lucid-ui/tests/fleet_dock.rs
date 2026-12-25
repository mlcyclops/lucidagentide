// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Fleet dock chrome and boards writes against a fake engine that answers the real route
//! shapes: minimize to the pill and Esc, the layout presets, board create, rename, move, delete,
//! card Boards and group menus, "Next that needs you" and prune. Snapshot evidence and a box
//! audit in Lucid Dark and Lucid Light, wide and narrow.

mod unlocked;

mod double_press;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use egui::{Key, Vec2};
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, MemPrefs, Method, Requests,
    UiPrefs as _, fleet,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);

const POPULATED: &str = include_str!("../../../fixtures/lucid-ui/fleet/status_populated.json");
const BOARDS_TWO: &str = include_str!("../../../fixtures/lucid-ui/fleet/boards_two.json");
const GRID4: &str = include_str!("../../../fixtures/lucid-ui/fleet/dock/boards_grid4.json");
const FOCUS: &str = include_str!("../../../fixtures/lucid-ui/fleet/dock/boards_focus.json");
const FREE: &str = include_str!("../../../fixtures/lucid-ui/fleet/dock/boards_free.json");
const THREE: &str = include_str!("../../../fixtures/lucid-ui/fleet/dock/boards_three.json");
const GONE: &str = include_str!("../../../fixtures/lucid-ui/fleet/dock/boards_gone.json");
const T_EMPTY: &str = include_str!("../../../fixtures/lucid-ui/fleet/lane/transcript_empty.json");

const BOARDS_OPEN: &str = "lucid.fleetBoardsOpen";

/// A fixed wall clock (epoch ms), so the quiet chip and other ages stay put.
fn clock() -> f64 {
    1_766_300_430_000.0
}

/// Answers each GET from a fixed table and each POST with `post_reply` (`None` refuses), and
/// records every POST.
#[derive(Debug)]
struct FakeEngine {
    boards: String,
    post_reply: Option<String>,
    posts: Arc<Mutex<Vec<(String, String)>>>,
    /// Status reads never answer (a hung engine).
    status_hangs: bool,
    /// A status body other than `POPULATED`.
    status: Option<String>,
    /// Status reads asked so far.
    status_asks: std::sync::atomic::AtomicUsize,
}

impl Engine for FakeEngine {
    /// A lane watch that stays silent; the live turn has its own tests in `fleet_lane.rs`.
    fn stream(&self, _: lucid_ui::areas::StreamCall) -> lucid_ui::areas::EngineStream {
        lucid_ui::areas::EngineStream::new().0
    }

    fn call(&self, call: EngineCall, reply: EngineReply) {
        let body = match (call.method, call.path.as_str()) {
            (Method::Get, "/api/fleet/status") if self.status_hangs => return,
            (Method::Get, "/api/fleet/status") => {
                self.status_asks
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Some(self.status.clone().unwrap_or_else(|| POPULATED.to_owned()))
            }
            (Method::Get, "/api/fleet/boards") => Some(self.boards.clone()),
            (Method::Get, p) if p.starts_with("/api/fleet/transcript") => Some(T_EMPTY.to_owned()),
            (Method::Post, path) if path.starts_with("/api/fleet/boards/") => {
                let body = call.body.clone().unwrap_or_default();
                self.posts
                    .lock()
                    .expect("lock")
                    .push((call.path.clone(), body));
                self.post_reply.clone()
            }
            (Method::Get, p) if unlocked::settings(p).is_some() => {
                unlocked::settings(p).map(str::to_owned)
            }
            other => panic!("unexpected call {other:?}"),
        };
        reply(body.ok_or(EngineError::Failed("refused".into())));
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct State {
    area: Box<dyn Area>,
    engine: FakeEngine,
    requests: Requests,
    prefs: MemPrefs,
    toasts: Vec<String>,
    palette: &'static Palette,
    applied: bool,
}

fn harness(theme_id: &str, size: Vec2, boards: &str) -> Harness<'static, State> {
    harness_dt(theme_id, size, boards, 0.25)
}

/// A harness whose frames are `step_dt` seconds apart (egui counts a double click within 0.3 s).
fn harness_dt(theme_id: &str, size: Vec2, boards: &str, step_dt: f32) -> Harness<'static, State> {
    // The tab row is open, as for someone who made boards here before.
    let kept = [(BOARDS_OPEN.to_owned(), "1".to_owned())].into();
    let mut h = harness_kept(theme_id, size, boards, step_dt, kept, None);
    h.run();
    h
}

/// A harness over a preferences store holding `kept`, before its first settled frame.
fn harness_kept(
    theme_id: &str,
    size: Vec2,
    boards: &str,
    step_dt: f32,
    kept: BTreeMap<String, String>,
    status: Option<&str>,
) -> Harness<'static, State> {
    let palette = theme::palette(theme_id).expect("theme");
    let state = State {
        area: fleet::area_at(clock),
        engine: FakeEngine {
            boards: boards.to_owned(),
            post_reply: Some(boards.to_owned()),
            posts: Arc::default(),
            status_hangs: false,
            status: status.map(str::to_owned),
            status_asks: std::sync::atomic::AtomicUsize::new(0),
        },
        requests: Requests::default(),
        prefs: MemPrefs::from_entries(kept),
        toasts: Vec::new(),
        palette,
        applied: false,
    };
    Harness::builder()
        .with_size(size)
        // A board switch re-measures its rows and fitted cards a pass each.
        .with_max_steps(8)
        .with_step_dt(step_dt)
        .build_ui_state(
            |ui, s: &mut State| {
                if !lucid_ui_kit::look::enabled(ui.ctx()) {
                    lucid_ui_kit::look::enable(ui.ctx());
                    ui.ctx().request_repaint();
                    return;
                }
                if !s.applied {
                    theme::apply(ui.ctx(), s.palette);
                    s.applied = true;
                }
                let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine).with_prefs(&s.prefs);
                egui::Frame::new()
                    .fill(s.palette.color("bg-1").unwrap_or_default())
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        s.area.ui(ui, &ctx);
                    });
                s.toasts.extend(
                    s.requests
                        .take_toasts()
                        .into_iter()
                        .map(|t| format!("{}: {}", t.title, t.desc)),
                );
            },
            state,
        )
}

/// The body as a value: key order depends on which `serde_json` features the build unifies.
fn post(path: &str, body: &str) -> (String, serde_json::Value) {
    (path.to_owned(), serde_json::from_str(body).expect("json"))
}

fn posts(h: &Harness<'_, State>) -> Vec<(String, serde_json::Value)> {
    let sent = h.state().engine.posts.lock().expect("lock");
    sent.iter().map(|(path, body)| post(path, body)).collect()
}

type Setup = fn(&mut Harness<'static, State>);

fn evidence(row: &str, theme_id: &str, tag: &str, boards: &'static str, setup: Setup) {
    let size = if tag == "wide" { WIDE } else { NARROW };
    let mut h = harness(theme_id, size, boards);
    setup(&mut h);
    h.run();
    still(row, theme_id, tag, h);
}

/// Audits the settled frame's boxes and writes or compares its still.
fn still(row: &str, theme_id: &str, tag: &str, mut h: Harness<'static, State>) {
    let name = format!("FLEET-{row}-after-{theme_id}-{tag}");
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
}

/// Four snapshot tests (dark and light, wide and narrow) for one row.
macro_rules! evidence_tests {
    ($module:ident, $row:literal, $boards:expr, $setup:expr) => {
        mod $module {
            use super::*;
            #[test]
            fn lucid_dark_wide() {
                evidence($row, "lucid-dark", "wide", $boards, $setup);
            }
            #[test]
            fn lucid_dark_narrow() {
                evidence($row, "lucid-dark", "narrow", $boards, $setup);
            }
            #[test]
            fn lucid_light_wide() {
                evidence($row, "lucid-light", "wide", $boards, $setup);
            }
            #[test]
            fn lucid_light_narrow() {
                evidence($row, "lucid-light", "narrow", $boards, $setup);
            }
        }
    };
}

fn minimize(h: &mut Harness<'static, State>) {
    h.get_by_label("Minimize (Esc, agents keep running)")
        .click();
}

fn none(_: &mut Harness<'static, State>) {}

/// Menus are snapshot over the empty Ops board, so no card sits under the floating menu.
fn show_ops(h: &mut Harness<'static, State>) {
    h.get_by_label("Ops").click();
    h.run();
}

fn open_more(h: &mut Harness<'static, State>) {
    show_ops(h);
    h.get_by_label("More").click();
}

fn open_board_menu(h: &mut Harness<'static, State>) {
    show_ops(h);
    h.get_by_label("Board options: Backend").click();
}

fn open_confirm(h: &mut Harness<'static, State>) {
    open_board_menu(h);
    h.run();
    h.get_by_label("Delete").click();
}

fn make_group(h: &mut Harness<'static, State>) {
    h.get_all_by_label("Group").next().expect("chip").click();
    h.run();
    h.get_by_label("New group").click();
    h.run();
    h.get_by_label("New group").type_text("core");
    h.run();
    h.key_press(Key::Enter);
}

evidence_tests!(pill, "010", BOARDS_TWO, minimize);
evidence_tests!(grid_four, "028", GRID4, none);
evidence_tests!(focus_one, "029", FOCUS, none);
evidence_tests!(free, "030", FREE, none);
evidence_tests!(more_menu, "860", BOARDS_TWO, open_more);
evidence_tests!(board_menu, "039", BOARDS_TWO, open_board_menu);
evidence_tests!(delete_confirm, "042", BOARDS_TWO, open_confirm);
evidence_tests!(group_divider, "054", BOARDS_TWO, make_group);

#[test]
fn fleet_dock_minimize_esc_and_restore() {
    let mut h = harness("lucid-dark", WIDE, BOARDS_TWO);
    minimize(&mut h);
    h.run();
    assert!(
        h.query_by_label("Send to this agent").is_none(),
        "the dock is the pill"
    );
    h.get_by_label("Restore the fleet panel").click();
    h.run();
    assert_eq!(h.query_all_by_label("Send to this agent").count(), 6);
    h.key_press(Key::Escape);
    h.run();
    h.get_by_label("Restore the fleet panel");
}

#[test]
fn fleet_dock_esc_closes_a_menu_before_the_dock() {
    let mut h = harness("lucid-dark", WIDE, BOARDS_TWO);
    open_board_menu(&mut h);
    h.run();
    h.get_by_label("Move left");
    h.key_press(Key::Escape);
    h.run();
    assert!(h.query_by_label("Move left").is_none(), "the menu closed");
    assert!(
        h.query_by_label("Restore the fleet panel").is_none(),
        "the dock stayed"
    );
}

#[test]
fn fleet_dock_layout_preset_posts_like_the_bridge() {
    let mut h = harness("lucid-dark", WIDE, BOARDS_TWO);
    open_more(&mut h);
    h.run();
    h.get_by_label_contains("Grid of four").click();
    h.run();
    assert_eq!(
        posts(&h),
        [post(
            "/api/fleet/boards/layout",
            r#"{"focus":"rs:node9:t1","id":"b2","layout":"grid4"}"#
        )]
    );
}

#[test]
fn fleet_dock_new_board_then_rename_and_refuse_a_duplicate() {
    let mut h = harness("lucid-dark", WIDE, BOARDS_TWO);
    h.state_mut().engine.post_reply = Some(THREE.to_owned());
    h.get_by_label("+ Board").click();
    h.run();
    assert_eq!(
        posts(&h),
        [post("/api/fleet/boards/create", r#"{"name":"Board 1"}"#)]
    );
    // The new board shows, its name ready to type over.
    let field = h.get_by_label("Board name");
    assert!(field.is_focused());
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.get_by_label("Board name").type_text("ops");
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(
        posts(&h).len(),
        1,
        "a duplicate name is caught before the engine"
    );
    assert_eq!(
        h.state().toasts,
        ["Board not renamed: Another board already has that name."]
    );
}

#[test]
fn fleet_dock_rename_by_double_click_posts() {
    let mut h = harness_dt("lucid-dark", WIDE, BOARDS_TWO, 1.0 / 60.0);
    h.get_by_label("Backend").click();
    h.get_by_label("Backend").click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.get_by_label("Board name").type_text("Core");
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(
        posts(&h),
        [post(
            "/api/fleet/boards/rename",
            r#"{"id":"b1","name":"Core"}"#
        )]
    );
}

#[test]
fn fleet_dock_move_and_delete_with_confirm() {
    let mut h = harness("lucid-dark", WIDE, BOARDS_TWO);
    open_board_menu(&mut h);
    h.run();
    h.get_by_label("Move right").click();
    h.run();
    open_confirm(&mut h);
    h.run();
    h.get_by_label("Delete board").click();
    h.run();
    assert_eq!(
        posts(&h),
        [
            post("/api/fleet/boards/move", r#"{"id":"b1","to":1}"#),
            post("/api/fleet/boards/remove", r#"{"id":"b1"}"#),
        ]
    );
}

#[test]
fn fleet_dock_refused_change_toasts() {
    let mut h = harness("lucid-dark", WIDE, BOARDS_TWO);
    h.state_mut().engine.post_reply = None;
    open_board_menu(&mut h);
    h.run();
    h.get_by_label("Move right").click();
    h.run();
    assert_eq!(
        h.state().toasts,
        [
            "The board was not moved: The engine did not take the change. The boards reload in a moment."
        ]
    );
}

#[test]
fn fleet_dock_card_boards_menu_adds_an_agent() {
    let mut h = harness("lucid-dark", WIDE, BOARDS_TWO);
    // lane-1 is on Backend, so its menu offers Ops and a new board.
    h.get_all_by_label("Boards for this agent")
        .next()
        .expect("button")
        .click();
    h.run();
    assert!(h.query_by_label("Add to board: Backend").is_none());
    h.get_by_label("Add to board: Ops").click();
    h.run();
    assert_eq!(
        posts(&h),
        [post(
            "/api/fleet/boards/agents",
            r#"{"add":["lane-1"],"id":"b2"}"#
        )]
    );
}

#[test]
fn fleet_dock_groups_collapse_and_disband() {
    let mut h = harness("lucid-dark", WIDE, BOARDS_TWO);
    make_group(&mut h);
    h.run();
    h.get_by_label("core");
    h.get_by_label("Collapse core").click();
    h.run();
    assert_eq!(
        h.query_all_by_label("Send to this agent").count(),
        5,
        "the card folds away"
    );
    h.get_by_label("Disband group core").click();
    h.run();
    assert!(h.query_by_label("Expand core").is_none());
    assert_eq!(h.query_all_by_label("Send to this agent").count(), 6);
}

#[test]
fn fleet_dock_next_that_needs_you_switches_board() {
    let mut h = harness("lucid-dark", WIDE, BOARDS_TWO);
    h.get_by_label("Ops").click();
    h.run();
    assert_eq!(h.query_all_by_label("Send to this agent").count(), 0);
    h.get_by_label("Next that needs you (2)").click();
    h.run();
    assert!(
        h.query_all_by_label("Send to this agent").count() > 0,
        "the walk left Ops"
    );
}

#[test]
fn fleet_dock_focus_strip_click_brings_an_agent_up() {
    let mut h = harness("lucid-dark", WIDE, FOCUS);
    assert_eq!(h.query_all_by_label("Send to this agent").count(), 1);
    h.get_by_label("Bring up api-server").click();
    h.run();
    assert_eq!(
        posts(&h),
        [post(
            "/api/fleet/boards/layout",
            r#"{"focus":"lane-1","id":"all","layout":"focus"}"#
        )]
    );
}

#[test]
fn fleet_dock_prunes_gone_agents_once() {
    let mut h = harness("lucid-dark", WIDE, GONE);
    let want = post(
        "/api/fleet/boards/prune",
        r#"{"live":["lane-1","lane-2","lane-3","lane-4","lane-5","lane-6","rs:node9:t1"]}"#,
    );
    assert_eq!(posts(&h), std::slice::from_ref(&want));
    for _ in 0..20 {
        h.step();
    }
    assert_eq!(posts(&h), [want], "at most once a minute");
}

#[test]
fn fleet_dock_board_limit_disables_add() {
    let board = r#"{"id":"bN","name":"BN","agents":[],"layout":"side"}"#;
    let many = (0..24)
        .map(|i| board.replace('N', &i.to_string()))
        .collect::<Vec<_>>()
        .join(",");
    let json = format!(
        r#"{{"ok":true,"data":{{"v":1,"next":25,"boards":[{many}],"everything":{{"layout":"side"}}}}}}"#
    );
    let mut h = harness("lucid-dark", WIDE, &json);
    h.run();
    assert!(h.get_by_label("+ Board").accesskit_node().is_disabled());
}

#[test]
fn fleet_dock_focus_grip_drag_never_reorders_later() {
    const FOCUS_API: &str =
        include_str!("../../../fixtures/lucid-ui/fleet/dock/boards_focus_api.json");
    let mut h = harness("lucid-dark", WIDE, FOCUS_API);
    // Drag the large card's grip (migrations, lane-4) in Focus one and let go.
    let from = h.get_by_label("Drag to reorder").rect().center();
    h.hover_at(from);
    h.drag_at(from);
    h.step();
    h.hover_at(from + egui::vec2(60.0, 40.0));
    h.step();
    h.drop_at(from + egui::vec2(60.0, 40.0));
    h.run();
    // A later, unrelated click (a tab, above the grid: "make it first") moves nothing.
    h.get_by_label("Backend").click();
    h.run();
    let api = h.get_by_label("api-server").rect().left();
    let db = h.get_by_label("migrations").rect().left();
    assert!(api < db, "api-server still leads: {api} vs {db}");
}

#[test]
fn fleet_dock_never_prunes_with_a_stale_status() {
    let mut h = harness("lucid-dark", WIDE, GONE);
    assert_eq!(posts(&h).len(), 1, "the first answered status prunes");
    // Status reads stop answering; a minute later the last list is stale and nothing is sent.
    h.state_mut().engine.status_hangs = true;
    for _ in 0..260 {
        h.step();
    }
    assert_eq!(posts(&h).len(), 1, "{:?}", posts(&h));
}

#[test]
fn fleet_dock_a_held_enter_on_disband_frees_one_group() {
    let mut h = harness("lucid-dark", WIDE, BOARDS_TWO);
    make_group(&mut h);
    h.run();
    h.get_all_by_label("Group").nth(1).expect("chip").click();
    h.run();
    h.get_by_label("New group").click();
    h.run();
    h.get_by_label("New group").type_text("ops");
    h.key_press(Key::Enter);
    h.run();
    h.get_by_label("Disband group core").focus();
    h.run();
    h.key_down(Key::Enter);
    h.run();
    double_press::enter_repeat(&h);
    h.run();
    h.key_up(Key::Enter);
    assert!(h.query_by_label("Disband group core").is_none());
    h.get_by_label("Disband group ops");
}

#[test]
fn fleet_dock_focus_one_folded_headings_sit_in_the_strip() {
    let mut h = harness("lucid-dark", WIDE, BOARDS_TWO);
    make_group(&mut h);
    h.run();
    h.get_by_label("Collapse core").click();
    h.run();
    // Switch to Focus one; the engine answers with docs large.
    h.state_mut().engine.post_reply = Some(FOCUS.to_owned());
    h.state_mut().engine.boards = FOCUS.to_owned();
    h.get_by_label("More").click();
    h.run();
    h.get_by_label("Focus one").click();
    h.run();
    // The folded heading takes no height from the large card: it sits in the strip beside it.
    let card = h.get_by_label("Drag to reorder").rect();
    let head = h.get_by_label("Expand core").rect();
    assert!(head.left() > card.left() + 400.0, "{head:?} vs {card:?}");
}

#[test]
fn fleet_dock_click_lands_on_the_frame_a_card_resizes() {
    use std::sync::atomic::Ordering;
    let mut h = harness("lucid-dark", WIDE, BOARDS_TWO);
    let asks = |h: &Harness<'_, State>| h.state().engine.status_asks.load(Ordering::Relaxed);
    // Find a frame a status read lands on; the next lands exactly 10 frames (2.5 s) later.
    let seen = asks(&h);
    while asks(&h) == seen {
        h.step();
    }
    let at = h
        .get_all_by_label("Boards for this agent")
        .nth(2)
        .expect("third card")
        .rect()
        .center();
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.hover_at(at);
    for _ in 0..8 {
        h.step();
    }
    h.event(button(true));
    h.step();
    // The next read grows the web card (an approval appears), so the cards re-measure on the
    // frame that carries the release. The control under the pointer must still get the click.
    let mut st: serde_json::Value = serde_json::from_str(POPULATED).expect("json");
    st["data"]["lanes"][1]["status"] = "needs-approval".into();
    st["data"]["lanes"][1]["pendingApproval"] =
        serde_json::json!({"summary": "Run: npm test", "kind": "bash"});
    h.state_mut().engine.status = Some(st.to_string());
    let before = asks(&h);
    h.event(button(false));
    h.step();
    assert_eq!(
        asks(&h),
        before + 1,
        "the status read landed on the release frame"
    );
    // The guard itself: the click frame ran one pass, re-measure deferred to a repaint.
    let out = &h.output().platform_output;
    assert_eq!(
        out.num_completed_passes, 1,
        "{:?}",
        out.request_discard_reasons
    );
    h.run();
    assert!(
        h.query_all_by_label_contains("Add to board").count() > 0,
        "the Boards menu opened"
    );
}

const LAYOUT: &str = "lucid.fleetLayout.v1";
const GROUPS: &str = "lucid.fleetGroups.v1";
const BOARD: &str = "lucid.fleetBoard.v1";
const BY_REPO: &str = "lucid.fleetByRepo";

fn kept(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// The next launch over what `h` left behind.
fn restart(h: &Harness<'static, State>) -> Harness<'static, State> {
    restart_on(h, BOARDS_TWO)
}

fn restart_on(h: &Harness<'static, State>, boards: &str) -> Harness<'static, State> {
    let mut next = harness_kept(
        "lucid-dark",
        WIDE,
        boards,
        0.25,
        h.state().prefs.entries(),
        None,
    );
    next.run();
    next
}

#[test]
fn fleet_memory_board_group_and_fold_survive_a_restart() {
    let mut h = harness("lucid-dark", WIDE, BOARDS_TWO);
    h.get_by_label("Backend").click();
    h.run();
    make_group(&mut h);
    h.run();
    h.get_by_label("Collapse core").click();
    h.run();

    let next = restart(&h);
    next.get_by_label("Expand core");
    assert_eq!(
        next.query_all_by_label("Send to this agent").count(),
        1,
        "Backend holds two agents and one is folded away"
    );
}

#[test]
fn fleet_memory_group_by_repo_survives_a_restart() {
    let mut h = harness("lucid-dark", WIDE, BOARDS_TWO);
    open_more(&mut h);
    h.run();
    h.get_by_label("Group by repo").click();
    h.run();
    let mut next = restart(&h);
    next.get_by_label("More").click();
    next.run();
    assert_eq!(
        next.get_by_label("Group by repo")
            .accesskit_node()
            .toggled(),
        Some(egui::accesskit::Toggled::True)
    );
}

#[test]
fn fleet_memory_tab_row_starts_shut_and_remembers_opening() {
    let mut h = harness_kept("lucid-dark", WIDE, BOARDS_TWO, 0.25, BTreeMap::new(), None);
    h.run();
    assert!(h.query_by_label("Backend").is_none(), "a fresh profile");
    h.get_by_label("Show boards").click();
    h.run();
    restart(&h).get_by_label("Backend");
}

#[test]
fn fleet_memory_shut_handle_names_the_board_and_flags_another() {
    let mut h = harness_kept(
        "lucid-dark",
        WIDE,
        BOARDS_TWO,
        0.25,
        kept(&[(BOARD, "b2")]),
        None,
    );
    h.run();
    let handle = h.get_by_label("Show boards").rect();
    h.hover_at(handle.center());
    for _ in 0..8 {
        h.step();
    }
    h.get_by_label_contains("Showing Ops. An agent on another board needs you.");
    // The dot sits right after the handle.
    h.hover_at(handle.right_center() + egui::vec2(11.0, 0.0));
    for _ in 0..8 {
        h.step();
    }
    h.get_by_label("An agent on another board needs you");
}

#[test]
fn fleet_memory_card_order_is_restored_and_a_drag_is_kept() {
    let order = r#"{"order":["lane-4","lane-1"],"size":{}}"#;
    let mut h = harness_kept(
        "lucid-dark",
        WIDE,
        BOARDS_TWO,
        0.25,
        kept(&[(LAYOUT, order)]),
        None,
    );
    h.run();
    let left = |h: &Harness<'static, State>, name: &str| h.get_by_label(name).rect().min;
    let (db, api) = (left(&h, "migrations"), left(&h, "api-server"));
    assert!((db.y, db.x) < (api.y, api.x), "{db:?} leads {api:?}");

    let from = h
        .get_all_by_label("Drag to reorder")
        .next()
        .expect("grip")
        .rect()
        .center();
    let to = egui::pos2(api.x + 40.0, api.y + 60.0);
    h.hover_at(from);
    h.drag_at(from);
    h.step();
    h.hover_at(to);
    h.step();
    h.drop_at(to);
    h.run();
    let saved = h.state().prefs.get(LAYOUT).expect("layout kept");
    let at = |id: &str| saved.find(id).expect("lane in the order");
    assert!(at("lane-1") < at("lane-4"), "{saved}");
    let next = restart(&h);
    let (db, api) = (left(&next, "migrations"), left(&next, "api-server"));
    assert!((api.y, api.x) < (db.y, db.x), "{api:?} leads {db:?}");
}

fn left_top(h: &Harness<'static, State>, name: &str) -> egui::Pos2 {
    h.get_by_label(name).rect().min
}

/// How far right of `migrations` the card after it starts.
fn pitch(h: &Harness<'static, State>) -> f32 {
    left_top(h, "api-server").x - left_top(h, "migrations").x
}

fn seeded(boards: &str, entries: &[(&str, &str)]) -> Harness<'static, State> {
    let mut h = harness_kept("lucid-dark", WIDE, boards, 0.25, kept(entries), None);
    h.run();
    h
}

/// Drags the `migrations` card's east edge, which lies left of its neighbour, `by` px right.
fn drag_east_edge(h: &mut Harness<'static, State>, by: f32) {
    let at = left_top(h, "api-server");
    let edge = (0..60_u8)
        .map(|i| egui::pos2(at.x - f32::from(i), at.y + 60.0))
        .find(|p| {
            h.hover_at(*p);
            h.step();
            h.step();
            h.output().platform_output.cursor_icon == egui::CursorIcon::ResizeHorizontal
        })
        .expect("east edge");
    let to = edge + egui::vec2(by, 0.0);
    h.drag_at(edge);
    h.step();
    h.hover_at(to);
    h.step();
    h.drop_at(to);
    h.run();
}

#[test]
fn fleet_memory_free_card_size_is_restored_and_a_drag_is_kept() {
    let mut h = seeded(
        FREE,
        &[(LAYOUT, r#"{"order":["lane-4","lane-1"],"size":{}}"#)],
    );
    let before = pitch(&h);
    drag_east_edge(&mut h, 120.0);
    let dragged = pitch(&h);
    assert!(dragged > before + 50.0, "{before} then {dragged}");
    let next = restart_on(&h, FREE);
    assert!(
        (pitch(&next) - dragged).abs() < 1.0,
        "{dragged} then {}",
        pitch(&next)
    );

    let plain = pitch(&seeded(
        FREE,
        &[(LAYOUT, r#"{"order":["lane-4","lane-1"],"size":{}}"#)],
    ));
    let sized = r#"{"order":["lane-4","lane-1"],"size":{"lane-4":{"w":610,"h":300}}}"#;
    let wide = pitch(&seeded(FREE, &[(LAYOUT, sized)]));
    assert!(wide > 600.0 && wide > plain + 100.0, "{plain} then {wide}");
}

#[test]
fn fleet_memory_side_by_side_share_is_restored_and_a_drag_is_kept() {
    let backend = |layout| seeded(BOARDS_TWO, &[(BOARD, "b1"), (LAYOUT, layout)]);
    let mut h = backend(r#"{"order":["lane-4","lane-1"],"size":{}}"#);
    let even = pitch(&h);
    let uneven = r#"{"order":["lane-4","lane-1"],"size":{},"fit":{"lane-4":{"fw":1.5,"fh":1}}}"#;
    assert!(pitch(&backend(uneven)) > even + 50.0);

    drag_east_edge(&mut h, 120.0);
    let dragged = pitch(&h);
    assert!(dragged > even + 50.0, "{even} then {dragged}");
    let next = restart_on(&h, BOARDS_TWO);
    assert!(
        (pitch(&next) - dragged).abs() < 1.0,
        "{dragged} then {}",
        pitch(&next)
    );
}

const GONE_AND_EMPTY: &str =
    r#"{"groups":["core","empty"],"byLane":{"lane-4":"core","gone":"core"},"collapsed":{}}"#;

/// Folds `core` over a status of lanes that are or are not still coming back, and returns what
/// the store then holds.
fn folded_groups(restoring: &serde_json::Value) -> serde_json::Value {
    let mut status: serde_json::Value = serde_json::from_str(POPULATED).expect("json");
    status["data"]["restoring"] = restoring.clone();
    let mut h = harness_kept(
        "lucid-dark",
        WIDE,
        BOARDS_TWO,
        0.25,
        kept(&[(GROUPS, GONE_AND_EMPTY)]),
        Some(&status.to_string()),
    );
    h.run();
    h.get_by_label("Collapse core").click();
    h.run();
    serde_json::from_str(&h.state().prefs.get(GROUPS).expect("groups")).expect("json")
}

#[test]
fn fleet_memory_a_group_change_prunes_gone_lanes_and_keeps_empty_groups() {
    assert_eq!(
        folded_groups(&false.into()),
        serde_json::json!({"groups": ["core", "empty"], "byLane": {"lane-4": "core"}, "collapsed": {"core": true}})
    );
    assert_eq!(
        folded_groups(&true.into())["byLane"],
        serde_json::json!({"lane-4": "core", "gone": "core"}),
        "no lane is gone while lanes are still coming back"
    );
}

#[test]
fn fleet_memory_restoring_lanes_join_the_order_without_dropping_any() {
    let order = r#"{"order":["gone","lane-4"],"size":{}}"#;
    let mut status: serde_json::Value = serde_json::from_str(POPULATED).expect("json");
    status["data"]["restoring"] = true.into();
    let mut h = harness_kept(
        "lucid-dark",
        WIDE,
        BOARDS_TWO,
        0.25,
        kept(&[(LAYOUT, order)]),
        Some(&status.to_string()),
    );
    h.run();
    let saved: serde_json::Value =
        serde_json::from_str(&h.state().prefs.get(LAYOUT).expect("layout")).expect("json");
    assert_eq!(
        saved["order"],
        serde_json::json!([
            "gone", "lane-4", "lane-1", "lane-2", "lane-3", "lane-5", "lane-6"
        ])
    );
}

#[test]
fn fleet_memory_restoring_lanes_do_not_erase_the_order_or_groups() {
    let order = r#"{"order":["lane-4","lane-1"],"size":{}}"#;
    let groups = r#"{"groups":["core"],"byLane":{"lane-4":"core"},"collapsed":{}}"#;
    let mut h = harness_kept(
        "lucid-dark",
        WIDE,
        BOARDS_TWO,
        0.25,
        kept(&[(LAYOUT, order), (GROUPS, groups)]),
        Some(r#"{"ok":true,"data":{"lanes":[],"restoring":true}}"#),
    );
    h.run();
    assert_eq!(h.state().prefs.get(LAYOUT).as_deref(), Some(order));
    assert_eq!(h.state().prefs.get(GROUPS).as_deref(), Some(groups));
}

#[test]
fn fleet_memory_corrupt_store_opens_the_plain_grid() {
    let bad = kept(&[
        (LAYOUT, "{"),
        (GROUPS, "[1]"),
        (BOARD, "gone"),
        (BY_REPO, "yes"),
        (BOARDS_OPEN, "1"),
    ]);
    let mut h = harness_kept("lucid-dark", WIDE, BOARDS_TWO, 0.25, bad, None);
    h.run();
    assert_eq!(h.query_all_by_label("Send to this agent").count(), 6);
    assert_eq!(
        h.state().prefs.get(BOARD).as_deref(),
        Some("all"),
        "a board that is gone falls back, as `setBoards` does"
    );
}

/// The first frame after a restart: the Backend board, its group and its card order.
mod restored {
    use super::*;

    fn shot(theme_id: &str, tag: &str) {
        let size = if tag == "wide" { WIDE } else { NARROW };
        let kept = kept(&[
            (BOARDS_OPEN, "1"),
            (BOARD, "b1"),
            (LAYOUT, r#"{"order":["lane-4","lane-1"],"size":{}}"#),
            (
                GROUPS,
                r#"{"groups":["core"],"byLane":{"lane-4":"core"},"collapsed":{}}"#,
            ),
        ]);
        let mut h = harness_kept(theme_id, size, BOARDS_TWO, 0.25, kept, None);
        h.run();
        still("759", theme_id, tag, h);
    }

    #[test]
    fn lucid_dark_wide() {
        shot("lucid-dark", "wide");
    }
    #[test]
    fn lucid_dark_narrow() {
        shot("lucid-dark", "narrow");
    }
    #[test]
    fn lucid_light_wide() {
        shot("lucid-light", "wide");
    }
    #[test]
    fn lucid_light_narrow() {
        shot("lucid-light", "narrow");
    }
}

/// A fresh profile with boards: only the handle shows.
mod tabs_shut {
    use super::*;

    fn shot(theme_id: &str, tag: &str) {
        let size = if tag == "wide" { WIDE } else { NARROW };
        let mut h = harness_kept(theme_id, size, BOARDS_TWO, 0.25, BTreeMap::new(), None);
        h.run();
        still("035", theme_id, tag, h);
    }

    #[test]
    fn lucid_dark_wide() {
        shot("lucid-dark", "wide");
    }
    #[test]
    fn lucid_dark_narrow() {
        shot("lucid-dark", "narrow");
    }
    #[test]
    fn lucid_light_wide() {
        shot("lucid-light", "wide");
    }
    #[test]
    fn lucid_light_narrow() {
        shot("lucid-light", "narrow");
    }
}

/// "Group by repo" as the store left it: one heading per codebase.
mod by_repo {
    use super::*;

    fn shot(theme_id: &str, tag: &str) {
        let size = if tag == "wide" { WIDE } else { NARROW };
        let kept = kept(&[(BOARDS_OPEN, "1"), (BY_REPO, "1")]);
        let mut h = harness_kept(theme_id, size, BOARDS_TWO, 0.25, kept, None);
        h.run();
        still("031", theme_id, tag, h);
    }

    #[test]
    fn lucid_dark_wide() {
        shot("lucid-dark", "wide");
    }
    #[test]
    fn lucid_dark_narrow() {
        shot("lucid-dark", "narrow");
    }
    #[test]
    fn lucid_light_wide() {
        shot("lucid-light", "wide");
    }
    #[test]
    fn lucid_light_narrow() {
        shot("lucid-light", "narrow");
    }
}

/// The next group's heading moves up when a group is disbanded.
#[test]
fn a_double_click_on_disband_frees_one_group() {
    let mut h = harness("lucid-dark", WIDE, BOARDS_TWO);
    make_group(&mut h);
    h.run();
    h.get_all_by_label("Group").nth(1).expect("chip").click();
    h.run();
    h.get_by_label("New group").click();
    h.run();
    h.get_by_label("New group").type_text("ops");
    h.key_press(Key::Enter);
    h.run();
    let groups =
        |h: &Harness<'static, State>| h.query_all_by_label_contains("Disband group").count();
    assert_eq!(groups(&h), 2);
    let first = h.query_all_by_label_contains("Disband group").next();
    let at = first.expect("a group").rect().center();
    double_press::double_click(&mut h, at);
    assert_eq!(groups(&h), 1);
}
