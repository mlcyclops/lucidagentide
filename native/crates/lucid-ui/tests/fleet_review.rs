// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Review changes (`lane_review_panel.ts`) against a fake engine answering the real route shapes
//! (`native/fixtures/lucid-ui/fleet/review/`): snapshot evidence and a box audit in Lucid Dark and
//! Lucid Light, wide and narrow, then the note, send, persistence and keyboard behavior.

mod double_press;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::{Key, Modifiers, Vec2};
use egui_kittest::kittest::NodeT;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, Method, Requests, fleet,
};
use lucid_ui_kit::audit::{AuditReport, MIN_GAP, audit_boxes, collect_boxes};
use lucid_ui_kit::theme::{self, Palette};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);

const STATUS: &str = include_str!("../../../fixtures/lucid-ui/fleet/status_populated.json");
const BOARDS: &str = include_str!("../../../fixtures/lucid-ui/fleet/boards_none.json");
const REVIEW: &str = include_str!("../../../fixtures/lucid-ui/fleet/review/review_populated.json");
const REVIEW_EMPTY: &str =
    include_str!("../../../fixtures/lucid-ui/fleet/review/review_empty.json");
const REVIEW_REFUSED: &str =
    include_str!("../../../fixtures/lucid-ui/fleet/review/review_refused.json");
const PREFS: &str = include_str!("../../../fixtures/lucid-ui/fleet/review/prefs_notes.json");
const PREFS_NONE: &str = r#"{"ok":true,"data":{"prefs":{}}}"#;
const SENT: &str = r#"{"ok":true,"data":{"ok":true,"queued":1,"notes":2}}"#;
const BLOCKED: &str = r#"{"ok":true,"data":{"ok":false,"reason":"Blocked by the scanner!  "}}"#;

const CHANGES: &str = "Review and commit this agent's changes";
const PLUS: &str = "Add a note on this line";

/// Answers from a route table (path without query, method) and records every call.
#[derive(Default)]
struct FakeEngine {
    routes: Mutex<HashMap<(&'static str, &'static str), &'static str>>,
    calls: Mutex<Vec<(Method, String, Option<String>)>>,
    /// Paths whose answers wait for [`FakeEngine::release`], to land out of order.
    hold: Mutex<Vec<&'static str>>,
    held: Mutex<Vec<(String, EngineReply)>>,
}

impl Engine for FakeEngine {
    /// A lane watch that stays silent; the live turn has its own tests in `fleet_lane.rs`.
    fn stream(&self, _: lucid_ui::areas::StreamCall) -> lucid_ui::areas::EngineStream {
        lucid_ui::areas::EngineStream::new().0
    }

    fn call(&self, call: EngineCall, reply: EngineReply) {
        let path = call.path.split('?').next().unwrap_or_default().to_owned();
        let m = if call.method == Method::Get {
            "GET"
        } else {
            "POST"
        };
        let body = self
            .routes
            .lock()
            .expect("lock")
            .iter()
            .find(|((p, mm), _)| *p == path && *mm == m)
            .map(|(_, b)| (*b).to_owned());
        self.calls
            .lock()
            .expect("lock")
            .push((call.method, call.path, call.body));
        if self.hold.lock().expect("lock").iter().any(|p| *p == path) {
            self.held
                .lock()
                .expect("lock")
                .push((body.unwrap_or_default(), reply));
            return;
        }
        reply(body.ok_or(EngineError::Failed("offline".into())));
    }

    fn is_running(&self) -> bool {
        true
    }
}

impl std::fmt::Debug for FakeEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FakeEngine")
    }
}

impl FakeEngine {
    /// Answers the `i`th held call now.
    fn release(&self, i: usize) {
        let (body, reply) = self.held.lock().expect("lock").remove(i);
        reply(Ok(body));
    }

    fn set(&self, path: &'static str, method: &'static str, body: &'static str) {
        self.routes
            .lock()
            .expect("lock")
            .insert((path, method), body);
    }

    fn posts(&self, path: &str) -> Vec<String> {
        self.calls
            .lock()
            .expect("lock")
            .iter()
            .filter(|(m, p, _)| *m == Method::Post && p == path)
            .filter_map(|(_, _, b)| b.clone())
            .collect()
    }

    fn gets(&self, prefix: &str) -> Vec<String> {
        self.calls
            .lock()
            .expect("lock")
            .iter()
            .filter(|(m, p, _)| *m == Method::Get && p.starts_with(prefix))
            .map(|(_, p, _)| p.clone())
            .collect()
    }
}

/// A fixed wall clock (epoch ms), so the quiet chip and other ages stay put.
fn clock() -> f64 {
    1_766_300_430_000.0
}

struct State {
    area: Box<dyn Area>,
    engine: Arc<FakeEngine>,
    palette: &'static Palette,
    applied: bool,
    toasts: Vec<String>,
}

fn harness(
    theme_id: &str,
    size: Vec2,
    review: &'static str,
    prefs: &'static str,
) -> Harness<'static, State> {
    let engine = Arc::new(FakeEngine::default());
    engine.set("/api/fleet/status", "GET", STATUS);
    engine.set("/api/fleet/boards", "GET", BOARDS);
    engine.set("/api/fleet/review", "GET", review);
    engine.set("/api/ui/prefs", "GET", prefs);
    engine.set("/api/ui/prefs", "POST", PREFS_NONE);
    let state = State {
        area: fleet::area_at(clock),
        engine,
        palette: theme::palette(theme_id).expect("theme"),
        applied: false,
        toasts: Vec::new(),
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
            let ctx = AreaCtx::new(s.palette, &requests, s.engine.as_ref());
            egui::Frame::new()
                .fill(s.palette.color("bg-1").unwrap_or_default())
                .inner_margin(12)
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    s.area.ui(ui, &ctx);
                });
            s.toasts
                .extend(requests.take_toasts().into_iter().map(|t| t.title));
        },
        state,
    );
    h.run();
    h
}

/// A harness with lane-1's review open.
fn opened(
    theme_id: &str,
    size: Vec2,
    review: &'static str,
    prefs: &'static str,
) -> Harness<'static, State> {
    let mut h = harness(theme_id, size, review, prefs);
    h.get_all_by_label(CHANGES).next().expect("a card").click();
    h.run();
    h
}

/// The box audit over the dialog alone: the grid behind the modal backdrop cannot be reached,
/// but its accesskit nodes stay in the tree.
fn audit_dialog(h: &Harness<'_, State>) -> AuditReport {
    let dialog = h
        .root()
        .children_recursive()
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Dialog)
        .expect("the dialog");
    let inside: Vec<egui::Rect> = dialog
        .children_recursive()
        .filter(|n| n.accesskit_node().bounding_box().is_some())
        .map(|n| n.rect())
        .collect();
    let boxes = collect_boxes(h);
    let keep: Vec<bool> = boxes.iter().map(|b| inside.contains(&b.rect)).collect();
    let mut at = Vec::with_capacity(boxes.len());
    let mut n = 0;
    for k in &keep {
        at.push(n);
        n += usize::from(*k);
    }
    let kept: Vec<_> = boxes
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(b, _)| {
            let mut b = b.clone();
            b.parent = b.parent.filter(|p| keep[*p]).map(|p| at[p]);
            b
        })
        .collect();
    audit_boxes(&kept, MIN_GAP)
}

fn evidence(row: &str, theme_id: &str, tag: &str, review: &'static str) {
    let size = if tag == "wide" { WIDE } else { NARROW };
    let name = format!("FLEET-{row}-after-{theme_id}-{tag}");
    let mut h = opened(theme_id, size, review, PREFS);
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
    let report = audit_dialog(&h);
    assert!(report.is_clean(), "{name}: {report}");
}

#[test]
fn review_populated_lucid_dark_wide() {
    evidence("773", "lucid-dark", "wide", REVIEW);
}

#[test]
fn review_populated_lucid_dark_narrow() {
    evidence("773", "lucid-dark", "narrow", REVIEW);
}

#[test]
fn review_populated_lucid_light_wide() {
    evidence("773", "lucid-light", "wide", REVIEW);
}

#[test]
fn review_populated_lucid_light_narrow() {
    evidence("773", "lucid-light", "narrow", REVIEW);
}

#[test]
fn review_empty_lucid_dark_wide() {
    evidence("777", "lucid-dark", "wide", REVIEW_EMPTY);
}

#[test]
fn review_empty_lucid_dark_narrow() {
    evidence("777", "lucid-dark", "narrow", REVIEW_EMPTY);
}

#[test]
fn review_empty_lucid_light_wide() {
    evidence("777", "lucid-light", "wide", REVIEW_EMPTY);
}

#[test]
fn review_empty_lucid_light_narrow() {
    evidence("777", "lucid-light", "narrow", REVIEW_EMPTY);
}

#[test]
fn review_error_lucid_dark_wide() {
    evidence("775", "lucid-dark", "wide", REVIEW_REFUSED);
}

#[test]
fn review_error_lucid_dark_narrow() {
    evidence("775", "lucid-dark", "narrow", REVIEW_REFUSED);
}

#[test]
fn review_error_lucid_light_wide() {
    evidence("775", "lucid-light", "wide", REVIEW_REFUSED);
}

#[test]
fn review_error_lucid_light_narrow() {
    evidence("775", "lucid-light", "narrow", REVIEW_REFUSED);
}

#[test]
fn review_opens_from_the_card_and_reads_the_lane() {
    let h = opened("lucid-dark", WIDE, REVIEW, PREFS);
    let e = &h.state().engine;
    assert_eq!(
        e.gets("/api/fleet/review"),
        ["/api/fleet/review?laneId=lane-1"]
    );
    h.get_by_label("Review changes");
    h.get_by_label("3 files: changes since it branched from main (1a2b3c4).");
    h.get_by_label("Binary file, not shown.");
    h.get_by_label("+3 -2");
    // The restored note still matches; the one whose lines are gone is removed and said so.
    h.get_by_label("src/app.ts:2-3");
    h.get_by_label("1 note no longer matches the changes and was removed.");
    h.get_by_label("Send 1 note to agent");
}

#[test]
fn review_notes_of_gone_lanes_are_pruned_once_read() {
    let h = opened("lucid-dark", WIDE, REVIEW, PREFS);
    let last = h
        .state()
        .engine
        .posts("/api/ui/prefs")
        .pop()
        .expect("saved");
    assert!(!last.contains("lane-gone"), "{last}");
    assert!(!last.contains("a note whose lines are gone"), "{last}");
    assert!(last.contains("Why does b exist?"), "{last}");
}

#[test]
fn review_reports_no_answer_and_engine_reasons() {
    let h = opened("lucid-dark", WIDE, "not json", PREFS_NONE);
    h.get_by_label("The engine did not answer. Press Reload to try again.");
    let h = opened("lucid-dark", WIDE, REVIEW_REFUSED, PREFS_NONE);
    h.get_by_label("unknown agent \"lane-1\"");
    let h = opened("lucid-dark", WIDE, REVIEW_EMPTY, PREFS_NONE);
    h.get_by_label("This agent has not changed anything yet.");
    h.get_by_label("No notes yet.");
}

#[test]
fn review_reload_reads_again_and_keeps_notes() {
    let mut h = opened("lucid-dark", WIDE, REVIEW, PREFS);
    h.get_by_label("Reload").click();
    h.run();
    assert_eq!(h.state().engine.gets("/api/fleet/review").len(), 2);
    h.get_by_label("src/app.ts:2-3");
}

#[test]
fn review_esc_closes_and_focus_returns_to_the_opener() {
    let mut h = opened("lucid-dark", WIDE, REVIEW, PREFS_NONE);
    h.key_press(Key::Escape);
    h.run();
    assert!(h.query_by_label("Review changes").is_none());
    let opener = h.get_all_by_label(CHANGES).next().expect("card");
    assert!(opener.is_focused());
}

#[test]
fn review_close_button_closes() {
    let mut h = opened("lucid-dark", WIDE, REVIEW, PREFS_NONE);
    h.get_by_label("Close the review").click();
    h.run();
    assert!(h.query_by_label("Review changes").is_none());
}

#[test]
fn review_plus_writes_a_note_enter_saves_and_it_is_stored() {
    let mut h = opened("lucid-dark", WIDE, REVIEW, PREFS_NONE);
    h.get_all_by_label(PLUS).next().expect("plus").click();
    h.run();
    h.get_by_label("src/app.ts:1");
    // An empty note is refused.
    h.get_by_label("Save note").click();
    h.run();
    h.get_by_label("Write the note first, or press Esc to cancel.");
    h.get_by_label("Note for the agent").focus();
    h.run();
    h.get_by_label("Note for the agent")
        .type_text("Keep this import");
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.get_by_label("Keep this import");
    h.get_by_label("Send 1 note to agent");
    let saved = h
        .state()
        .engine
        .posts("/api/ui/prefs")
        .pop()
        .expect("saved");
    assert!(
        saved.contains("Keep this import") && saved.contains("lane-1"),
        "{saved}"
    );
}

#[test]
fn review_esc_cancels_the_box_then_clears_the_selection_then_closes() {
    let mut h = opened("lucid-dark", WIDE, REVIEW, PREFS_NONE);
    h.get_all_by_label(PLUS).next().expect("plus").click();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert!(
        h.query_by_label("Note for the agent").is_none(),
        "box closed"
    );
    h.key_press(Key::C);
    h.run();
    h.get_by_label("Note for the agent");
    h.key_press(Key::Escape);
    h.run();
    h.key_press(Key::Escape);
    h.run();
    h.get_by_label("Review changes");
    h.key_press(Key::Escape);
    h.run();
    assert!(h.query_by_label("Review changes").is_none());
}

#[test]
fn review_arrow_keys_walk_the_gutter_and_enter_notes_that_line() {
    let mut h = opened("lucid-dark", WIDE, REVIEW, PREFS_NONE);
    h.get_all_by_label(PLUS).next().expect("plus").focus();
    h.run();
    h.key_press(Key::ArrowDown);
    h.run();
    h.key_press(Key::ArrowDown);
    h.run();
    h.key_press_modifiers(Modifiers::NONE, Key::Enter);
    h.run();
    h.get_by_label("src/app.ts:2");
}

#[test]
fn review_edit_and_delete_a_note() {
    let mut h = opened("lucid-dark", WIDE, REVIEW, PREFS);
    h.get_by_label("Edit").click();
    h.run();
    h.get_by_label("Edit the note")
        .type_text(" Please explain.");
    h.run();
    h.get_by_label("Save").click();
    h.run();
    h.get_by_label("Why does b exist? It is never exported. Please explain.");
    h.get_by_label("Delete").click();
    h.run();
    h.get_by_label("No notes yet.");
    h.get_by_label("Send 0 notes to agent");
}

#[test]
fn review_send_failure_keeps_notes_and_retries_with_the_same_stage() {
    let mut h = opened("lucid-dark", WIDE, REVIEW, PREFS);
    h.state()
        .engine
        .set("/api/fleet/review/send", "POST", BLOCKED);
    h.get_by_label("Send 1 note to agent").click();
    h.run();
    h.get_by_label("Not sent: Blocked by the scanner. Your notes are kept.");
    h.get_by_label("Send 1 note to agent").click();
    h.run();
    let sent = h.state().engine.posts("/api/fleet/review/send");
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0], sent[1], "same batch, same stage id");
    let v: serde_json::Value = serde_json::from_str(&sent[0]).expect("json");
    assert_eq!(v["laneId"], "lane-1");
    assert_eq!(v["notes"][0]["path"], "src/app.ts");
    assert_eq!(v["notes"][0]["rows"][0]["new"], 2);
    assert_eq!(v["stageId"].as_str().map(str::len), Some(32));
}

#[test]
fn review_send_success_closes_toasts_and_forgets_the_notes() {
    let mut h = opened("lucid-dark", WIDE, REVIEW, PREFS);
    h.state().engine.set("/api/fleet/review/send", "POST", SENT);
    h.get_by_label("Send 1 note to agent").click();
    h.run();
    assert!(h.query_by_label("Review changes").is_none());
    assert_eq!(h.state().toasts, ["Sent 1 note to api-server"]);
    let saved = h
        .state()
        .engine
        .posts("/api/ui/prefs")
        .pop()
        .expect("saved");
    assert!(saved.contains(r#""value":null"#), "{saved}");
}

#[test]
fn review_tab_stays_inside_the_dialog() {
    let mut h = opened("lucid-dark", WIDE, REVIEW, PREFS);
    for _ in 0..30 {
        h.key_press(Key::Tab);
        h.run();
        assert!(
            h.query_all_by_label(CHANGES).all(|n| !n.is_focused()),
            "focus left the dialog"
        );
    }
}

#[test]
fn review_failed_prefs_read_never_drops_stored_notes() {
    let mut h = harness("lucid-dark", WIDE, REVIEW, "not json");
    h.get_all_by_label(CHANGES).next().expect("a card").click();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert!(
        h.state().engine.posts("/api/ui/prefs").is_empty(),
        "nothing is saved before the stored notes are read"
    );
    h.state().engine.set("/api/ui/prefs", "GET", PREFS);
    h.get_all_by_label(CHANGES).next().expect("a card").click();
    h.run();
    h.get_by_label("src/app.ts:2-3");
    let saved = h
        .state()
        .engine
        .posts("/api/ui/prefs")
        .pop()
        .expect("saved");
    assert!(saved.contains("Why does b exist?"), "{saved}");
}

#[test]
fn review_shift_enter_adds_a_line_instead_of_saving() {
    let mut h = opened("lucid-dark", WIDE, REVIEW, PREFS_NONE);
    h.get_all_by_label(PLUS).next().expect("plus").click();
    h.run();
    h.get_by_label("Note for the agent").focus();
    h.run();
    h.get_by_label("Note for the agent").type_text("first");
    h.run();
    h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    h.run();
    h.get_by_label("Note for the agent");
    h.get_by_label("Send 0 notes to agent");
}

#[test]
fn review_answers_land_with_their_own_lane() {
    let mut h = opened("lucid-dark", WIDE, REVIEW, PREFS);
    h.state()
        .engine
        .hold
        .lock()
        .expect("lock")
        .push("/api/fleet/review/send");
    h.state().engine.set("/api/fleet/review/send", "POST", SENT);
    // Lane 1 sends its note, the dialog closes, lane 2 writes and sends one.
    h.get_by_label("Send 1 note to agent").click();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    h.get_all_by_label(CHANGES).nth(1).expect("lane 2").click();
    h.run();
    h.get_all_by_label(PLUS).next().expect("plus").click();
    h.run();
    h.get_by_label("Note for the agent").focus();
    h.run();
    h.get_by_label("Note for the agent")
        .type_text("lane two note");
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.get_by_label("Send 1 note to agent").click();
    h.run();
    // Lane 1's answer lands: lane 2's note stays and lane 2 is still sending.
    h.state().engine.release(0);
    h.run();
    assert_eq!(h.state().toasts, ["Sent 1 note to api-server"]);
    h.get_by_label("lane two note");
    h.get_by_label("Sending...");
    h.state().engine.release(0);
    h.run();
    assert_eq!(h.state().toasts.len(), 2);
    assert!(h.query_by_label("lane two note").is_none());
}

#[test]
fn review_an_older_read_landing_last_never_leaves_the_dialog_loading() {
    let mut h = harness("lucid-dark", WIDE, REVIEW, PREFS_NONE);
    h.state()
        .engine
        .hold
        .lock()
        .expect("lock")
        .push("/api/fleet/review");
    h.get_all_by_label(CHANGES).next().expect("lane 1").click();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    h.get_all_by_label(CHANGES).nth(1).expect("lane 2").click();
    h.run();
    h.get_by_label("Reading the agent's changes...");
    // Lane 2's answer first, then the closed lane 1's.
    h.state().engine.release(1);
    h.state().engine.release(0);
    h.run();
    h.get_by_label("3 files: changes since it branched from main (1a2b3c4).");
}

/// The notes close up when one is deleted.
#[test]
fn a_second_press_takes_no_second_note() {
    let note = |text: &str| {
        let row = r#"{\"kind\":\"add\",\"old\":null,\"new\":2,\"text\":\"const a = 2;\"}"#;
        format!(r#"{{\"path\":\"src/app.ts\",\"rows\":[{row}],\"text\":\"{text}\"}},"#)
    };
    let first = r#"\"lane\":\"lane-1\",\"notes\":["#;
    let more = format!("{first}{}{}", note("second"), note("third"));
    let prefs = PREFS.replace(first, &more);
    assert_ne!(prefs, PREFS);
    let mut h = opened("lucid-dark", WIDE, REVIEW, prefs.leak());
    let all = h.query_all_by_label("Delete").count();
    assert!(all >= 3, "{all}");
    double_press::one_each(&mut h, "Delete", move |h| {
        all - h.query_all_by_label("Delete").count()
    });
}
