// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Fleet grid's read side against a fake engine that answers the real route shapes
//! (`native/fixtures/lucid-ui/fleet/`): snapshot evidence and a box audit in Lucid Dark and
//! Lucid Light, wide and narrow, for the populated, empty and offline states.

use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, MemPrefs, Method, Requests, fleet,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);

const POPULATED: &str = include_str!("../../../fixtures/lucid-ui/fleet/status_populated.json");
const EMPTY: &str = include_str!("../../../fixtures/lucid-ui/fleet/status_empty.json");
const BOARDS_TWO: &str = include_str!("../../../fixtures/lucid-ui/fleet/boards_two.json");
const BOARDS_ONLY_OPS: &str = r#"{"ok":true,"data":{"v":1,"next":3,"boards":[{"id":"b2","name":"Ops","agents":[],"layout":"side"}],"everything":{"layout":"side"}}}"#;
const BOARDS_NONE: &str = include_str!("../../../fixtures/lucid-ui/fleet/boards_none.json");

/// Answers each GET from a fixed table, synchronously, and records the paths asked.
#[derive(Debug)]
struct FakeEngine {
    status: Option<&'static str>,
    boards: &'static str,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Engine for FakeEngine {
    /// A lane watch that stays silent; the live turn has its own tests in `fleet_lane.rs`.
    fn stream(&self, _: lucid_ui::areas::StreamCall) -> lucid_ui::areas::EngineStream {
        lucid_ui::areas::EngineStream::new().0
    }

    fn call(&self, call: EngineCall, reply: EngineReply) {
        assert_eq!(call.method, Method::Get, "the read side only reads");
        self.asked.lock().expect("lock").push(call.path.clone());
        let body = match call.path.as_str() {
            "/api/fleet/status" => self.status,
            "/api/fleet/boards" => Some(self.boards),
            _ => None,
        };
        reply(
            body.map(str::to_owned)
                .ok_or(EngineError::Failed("offline".into())),
        );
    }

    fn is_running(&self) -> bool {
        true
    }
}

/// A fixed wall clock (epoch ms), so the quiet chip and other ages stay put.
fn clock() -> f64 {
    1_766_300_430_000.0
}

struct State {
    area: Box<dyn Area>,
    prefs: MemPrefs,
    engine: FakeEngine,
    palette: &'static Palette,
    applied: bool,
    /// Another area is shown: the fleet area is not drawn.
    hidden: bool,
}

fn harness(
    theme_id: &str,
    size: Vec2,
    status: Option<&'static str>,
    boards: &'static str,
) -> Harness<'static, State> {
    let palette = theme::palette(theme_id).expect("theme");
    let state = State {
        area: fleet::area_at(clock),
        // The tab row is open, as for someone who made boards here before.
        prefs: MemPrefs::from_entries(
            [("lucid.fleetBoardsOpen".to_owned(), "1".to_owned())].into(),
        ),
        engine: FakeEngine {
            status,
            boards,
            asked: Arc::default(),
        },
        palette,
        applied: false,
        hidden: false,
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut State| {
            let requests = Requests::default();
            if !lucid_ui_kit::look::enabled(ui.ctx()) {
                lucid_ui_kit::look::enable(ui.ctx());
                ui.ctx().request_repaint();
                return;
            }
            if !s.applied {
                theme::apply(ui.ctx(), s.palette);
                s.applied = true;
            }
            let ctx = AreaCtx::new(s.palette, &requests, &s.engine).with_prefs(&s.prefs);
            egui::Frame::new()
                .fill(s.palette.color("bg-1").unwrap_or_default())
                .inner_margin(12)
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    if !s.hidden {
                        s.area.ui(ui, &ctx);
                    }
                });
        },
        state,
    );
    h.run();
    h
}

fn evidence(
    row: &str,
    theme_id: &str,
    tag: &str,
    status: Option<&'static str>,
    boards: &'static str,
) {
    let size = if tag == "wide" { WIDE } else { NARROW };
    let name = format!("FLEET-{row}-after-{theme_id}-{tag}");
    let mut h = harness(theme_id, size, status, boards);
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
}

#[test]
fn fleet_populated_lucid_dark_wide() {
    evidence("001", "lucid-dark", "wide", Some(POPULATED), BOARDS_TWO);
}

#[test]
fn fleet_populated_lucid_dark_narrow() {
    evidence("001", "lucid-dark", "narrow", Some(POPULATED), BOARDS_TWO);
}

#[test]
fn fleet_populated_lucid_light_wide() {
    evidence("001", "lucid-light", "wide", Some(POPULATED), BOARDS_TWO);
}

#[test]
fn fleet_populated_lucid_light_narrow() {
    evidence("001", "lucid-light", "narrow", Some(POPULATED), BOARDS_TWO);
}

#[test]
fn fleet_empty_lucid_dark_wide() {
    evidence("019", "lucid-dark", "wide", Some(EMPTY), BOARDS_NONE);
}

#[test]
fn fleet_empty_lucid_dark_narrow() {
    evidence("019", "lucid-dark", "narrow", Some(EMPTY), BOARDS_NONE);
}

#[test]
fn fleet_empty_lucid_light_wide() {
    evidence("019", "lucid-light", "wide", Some(EMPTY), BOARDS_NONE);
}

#[test]
fn fleet_empty_lucid_light_narrow() {
    evidence("019", "lucid-light", "narrow", Some(EMPTY), BOARDS_NONE);
}

#[test]
fn fleet_offline_lucid_dark_wide() {
    evidence("017", "lucid-dark", "wide", None, BOARDS_NONE);
}

#[test]
fn fleet_offline_lucid_dark_narrow() {
    evidence("017", "lucid-dark", "narrow", None, BOARDS_NONE);
}

#[test]
fn fleet_offline_lucid_light_wide() {
    evidence("017", "lucid-light", "wide", None, BOARDS_NONE);
}

#[test]
fn fleet_offline_lucid_light_narrow() {
    evidence("017", "lucid-light", "narrow", None, BOARDS_NONE);
}

#[test]
fn fleet_polls_both_routes_once_per_interval() {
    let mut h = harness("lucid-dark", WIDE, Some(POPULATED), BOARDS_NONE);
    let asked = || h.state().engine.asked.lock().expect("lock").clone();
    let routes = |a: Vec<String>| -> Vec<String> {
        a.into_iter()
            .filter(|p| p == "/api/fleet/boards" || p == "/api/fleet/status")
            .collect()
    };
    assert_eq!(routes(asked()), ["/api/fleet/boards", "/api/fleet/status"]);
    // 40 steps of 0.25 s are 10 s: four status polls (2.5 s) and at most one boards read
    // (10 s), never one per frame.
    for _ in 0..40 {
        h.step();
    }
    let asked = h.state().engine.asked.lock().expect("lock").clone();
    let n = |p: &str| asked.iter().filter(|a| *a == p).count();
    assert_eq!(n("/api/fleet/status"), 1 + 4, "{asked:?}");
    assert!(n("/api/fleet/boards") <= 2, "{asked:?}");
}

#[test]
fn fleet_gone_board_falls_back_to_everything() {
    let mut h = harness("lucid-dark", WIDE, Some(POPULATED), BOARDS_TWO);
    h.get_by_label("Backend").click();
    h.run();
    assert_eq!(h.query_all_by_label("Send to this agent").count(), 2);
    h.state_mut().engine.boards = BOARDS_ONLY_OPS;
    // Boards are read every 10 s; each step is 0.25 s.
    for _ in 0..41 {
        h.step();
    }
    assert!(h.query_by_label("Backend").is_none(), "boards reloaded");
    assert_eq!(h.query_all_by_label("Send to this agent").count(), 6);
}

#[test]
fn fleet_comes_back_online_after_offline() {
    // The engine fails first, then answers: the next poll clears "fleet offline".
    let mut h = harness("lucid-dark", WIDE, None, BOARDS_NONE);
    h.get_by_label("fleet offline");
    h.state_mut().engine.status = Some(POPULATED);
    for _ in 0..11 {
        h.step();
    }
    assert!(h.query_by_label("fleet offline").is_none());
    h.get_by_label("6 agents");
}

#[test]
fn fleet_cards_and_needs_count() {
    let h = harness("lucid-dark", WIDE, Some(POPULATED), BOARDS_TWO);
    // One send per lane, each named; the approval buttons show disabled.
    assert_eq!(h.query_all_by_label("Send to this agent").count(), 6);
    assert_eq!(h.get_all_by_label("Allow").count(), 1);
    // needs-approval and likely-stuck need you; awaiting-input does not.
    h.get_by_label("Next that needs you (2)");
    h.get_by_label("CPU");
    h.get_by_label("6 agents");
    h.get_by_label("12s/30s");
}

#[test]
fn fleet_board_tab_filters_and_says_when_empty() {
    let mut h = harness("lucid-dark", WIDE, Some(POPULATED), BOARDS_TWO);
    h.get_by_label("Backend").click();
    h.run();
    assert_eq!(h.query_all_by_label("Send to this agent").count(), 2);
    h.get_by_label("Ops").click();
    h.run();
    assert_eq!(h.query_all_by_label("Send to this agent").count(), 0);
    h.get_by_label("No agents on this board yet. Open Everything and use the board button on an agent's card, or start a new agent while this board is shown.");
    let report = audit_harness(&h);
    assert!(report.is_clean(), "board-empty: {report:?}");
    h.snapshot_options(
        "FLEET-020-after-lucid-dark-wide",
        &SnapshotOptions::new().output_path(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../docs/parity/evidence"
        )),
    );
}

#[test]
fn fleet_offline_keeps_header_only() {
    let h = harness("lucid-dark", WIDE, None, BOARDS_NONE);
    h.get_by_label("fleet offline");
    assert!(h.query_by_label("Send to this agent").is_none());
    assert!(
        h.query_by_label_contains("No agents yet").is_none(),
        "the TS paints no empty text when the first poll fails"
    );
}

#[test]
fn fleet_board_keeps_grid_order() {
    // Backend lists lane-4 before lane-1; the grid order (engine order) wins.
    let mut h = harness("lucid-dark", WIDE, Some(POPULATED), BOARDS_TWO);
    h.get_by_label("Backend").click();
    h.run();
    let api = h.get_by_label("api-server").rect();
    let mig = h.get_by_label("migrations").rect();
    assert!(api.left() < mig.left(), "lane-1 first: {api:?} {mig:?}");
}

#[test]
fn fleet_return_shows_no_stale_cards() {
    let mut h = harness("lucid-dark", WIDE, Some(POPULATED), BOARDS_NONE);
    assert_eq!(h.query_all_by_label("Send to this agent").count(), 6);
    h.state_mut().hidden = true;
    h.state_mut().engine.status = None;
    for _ in 0..40 {
        h.step();
    }
    h.state_mut().hidden = false;
    h.step();
    h.get_by_label("fleet offline");
    assert_eq!(h.query_all_by_label("Send to this agent").count(), 0);
}
