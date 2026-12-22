// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Ask Lucid dock window driven through the area's `ui` against a fake engine answering with
//! bodies captured from the real route (`native/fixtures/lucid-ui/ask_lucid/panel_golden.json`):
//! open and warm-up, the toggles, Esc, the mode buttons and their persisted state, keyboard and
//! pointer placement, the pill with its unread dot and working state, the header figure, plus
//! snapshot evidence and a box audit.

use std::fmt;
use std::sync::Mutex;

use egui::accesskit::Role;
use egui::{Event, Id, Key, Modifiers, PointerButton, Pos2, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::ask_lucid::AskLucid;
use lucid_ui::areas::ask_lucid::dock::{
    DockMode, STORAGE_KEY, Viewport, clamp_right, move_float, parse_dock_state,
    serialize_dock_state,
};
use lucid_ui::areas::ask_lucid::window::{BAR_H, PILL_NAME, WARM_BODY, WARM_PATH};
use lucid_ui::areas::{Area, AreaCtx, Engine, EngineCall, EngineReply, Method, Requests};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use serde_json::Value as Json;

const GOLDEN: &str = include_str!("../../../fixtures/lucid-ui/ask_lucid/panel_golden.json");
const WIDE: Vec2 = Vec2::new(900.0, 700.0);
const NARROW: Vec2 = Vec2::new(360.0, 700.0);
const EVIDENCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");

fn golden(case: &str) -> String {
    serde_json::from_str::<Json>(GOLDEN).expect("golden parses")[case]["body"]
        .as_str()
        .expect("body")
        .to_owned()
}

/// Answers questions with `body`, or holds them until [`Fake::release`] when it is None.
#[derive(Default)]
struct Fake {
    body: Option<String>,
    calls: Mutex<Vec<EngineCall>>,
    held: Mutex<Vec<EngineReply>>,
}

impl fmt::Debug for Fake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fake").finish_non_exhaustive()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let warm = call.path == WARM_PATH;
        self.calls.lock().expect("lock").push(call);
        match &self.body {
            _ if warm => reply(Ok(r#"{"ok":true}"#.to_owned())),
            Some(b) => reply(Ok(b.clone())),
            None => self.held.lock().expect("lock").push(reply),
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

impl Fake {
    fn answering(case: &str) -> Self {
        Self {
            body: Some(golden(case)),
            ..Self::default()
        }
    }

    fn release(&self, body: &str) {
        for r in self.held.lock().expect("lock").drain(..) {
            r(Ok(body.to_owned()));
        }
    }

    fn warms(&self) -> usize {
        self.calls
            .lock()
            .expect("lock")
            .iter()
            .filter(|c| c.path == WARM_PATH)
            .inspect(|c| {
                assert_eq!(c.method, Method::Post, "warm-up is a POST");
                assert_eq!(c.body.as_deref(), Some(WARM_BODY), "warm-up body");
            })
            .count()
    }
}

struct App {
    panel: AskLucid,
    engine: Fake,
    requests: Requests,
    palette: &'static Palette,
    /// Stored dock text put into egui memory before the first frame (a relaunch).
    seed: Option<String>,
}

fn harness_with(
    engine: Fake,
    palette: &'static Palette,
    size: Vec2,
    seed: Option<String>,
) -> Harness<'static, App> {
    let app = App {
        panel: AskLucid::new(),
        engine,
        requests: Requests::default(),
        palette,
        seed,
    };
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut App| {
                theme::apply(ui.ctx(), app.palette);
                if let Some(s) = app.seed.take() {
                    ui.data_mut(|d| d.insert_persisted(Id::unique(STORAGE_KEY), s));
                }
                let ctx = AreaCtx::new(app.palette, &app.requests, &app.engine);
                app.panel.ui(ui, &ctx);
            },
            app,
        );
    h.run();
    h
}

fn harness(engine: Fake) -> Harness<'static, App> {
    harness_with(engine, theme::lucid_dark(), WIDE, None)
}

fn stored(h: &Harness<'_, App>) -> Option<String> {
    h.ctx
        .data_mut(|d| d.get_persisted::<String>(Id::unique(STORAGE_KEY)))
}

fn click(h: &mut Harness<'_, App>, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run();
}

fn ask(h: &mut Harness<'_, App>, text: &str) {
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.run();
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .type_text(text);
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

fn toggle_key(h: &mut Harness<'_, App>) {
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::L);
    h.run();
}

fn center(h: &Harness<'_, App>, role: Role, label: &str) -> Pos2 {
    h.get_by_role_and_label(role, label).rect().center()
}

/// A primary-button drag from `from` to `to` in a few moves.
fn drag(h: &mut Harness<'_, App>, from: Pos2, to: Pos2) {
    drag_with(h, PointerButton::Primary, from, to);
}

/// A drag with `button` from `from` to `to` in a few moves.
fn drag_with(h: &mut Harness<'_, App>, button: PointerButton, from: Pos2, to: Pos2) {
    let ev = |h: &mut Harness<'_, App>, e: Event| {
        h.input_mut().events.push(e);
        h.run();
    };
    ev(h, Event::PointerMoved(from));
    ev(
        h,
        Event::PointerButton {
            pos: from,
            button,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
    );
    for t in [0.25, 0.5, 0.75, 1.0] {
        ev(h, Event::PointerMoved(from + (to - from) * t));
    }
    ev(
        h,
        Event::PointerButton {
            pos: to,
            button,
            pressed: false,
            modifiers: Modifiers::NONE,
        },
    );
}

fn state(h: &Harness<'_, App>) -> lucid_ui::areas::ask_lucid::dock::DockState {
    h.state().panel.dock_state().expect("drawn")
}

#[test]
fn showing_the_area_opens_the_dock_and_warms_once() {
    let h = harness(Fake::answering("answered"));
    assert!(
        h.state().panel.is_dock_open(),
        "the dock opens with the area"
    );
    assert_eq!(h.state().engine.warms(), 1, "one warm-up on open");
    assert_eq!(state(&h).mode, DockMode::Right, "right by default");
    h.get_by_role_and_label(Role::Splitter, "Resize Ask Lucid");
}

#[test]
fn ctrl_shift_l_toggles_and_warms_on_open() {
    let mut h = harness(Fake::answering("answered"));
    toggle_key(&mut h);
    assert!(!h.state().panel.is_dock_open(), "closed");
    assert!(h.query_by_label("Dock right").is_none(), "window gone");
    toggle_key(&mut h);
    assert!(h.state().panel.is_dock_open(), "open again");
    assert_eq!(h.state().engine.warms(), 2, "warm on every open");
}

#[test]
fn chip_toggles_the_dock() {
    let mut h = harness(Fake::answering("answered"));
    click(&mut h, Role::Button, "Ask Lucid");
    assert!(!h.state().panel.is_dock_open(), "chip closes");
    click(&mut h, Role::Button, "Ask Lucid");
    assert!(h.state().panel.is_dock_open(), "chip opens");
}

#[test]
fn escape_in_the_panel_closes_it() {
    let mut h = harness(Fake::answering("answered"));
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().panel.is_dock_open(), "Esc closes Ask Lucid");
}

#[test]
fn edge_handle_focus_takes_alt_arrows_and_escape() {
    let mut h = harness(Fake::answering("answered"));
    h.get_by_role_and_label(Role::Splitter, "Resize Ask Lucid")
        .focus();
    h.run();
    h.key_press_modifiers(Modifiers::ALT | Modifiers::SHIFT, Key::ArrowLeft);
    h.run();
    assert!(
        (state(&h).w - 436.0).abs() < 1e-9,
        "Alt+Shift+Left widens: {}",
        state(&h).w
    );
    h.key_press(Key::Escape);
    h.run();
    assert!(
        !h.state().panel.is_dock_open(),
        "Esc on the edge closes Ask Lucid"
    );
}

#[test]
fn close_button_closes() {
    let mut h = harness(Fake::answering("answered"));
    click(&mut h, Role::Button, "Close Ask Lucid");
    assert!(!h.state().panel.is_dock_open(), "closed");
}

#[test]
fn mode_buttons_persist_and_a_relaunch_restores() {
    let mut h = harness(Fake::answering("answered"));
    assert_eq!(stored(&h), None, "nothing stored before a change");
    click(&mut h, Role::Button, "Dock bottom");
    let s = state(&h);
    assert_eq!(s.mode, DockMode::Bottom, "bottom");
    assert_eq!(
        stored(&h).as_deref(),
        Some(serialize_dock_state(&s).as_str()),
        "persisted"
    );
    let blob = stored(&h);
    let h2 = harness_with(Fake::answering("answered"), theme::lucid_dark(), WIDE, blob);
    assert_eq!(state(&h2).mode, DockMode::Bottom, "relaunch keeps bottom");
    click(&mut h, Role::Button, "Float");
    assert_eq!(state(&h).mode, DockMode::Floating, "floating");
}

#[test]
fn stored_text_reads_through_parse_dock_state() {
    let text = r#"{"v":1,"mode":"right","minimized":false,"w":600,"hb":300,"fx":10,"fy":60,"fw":400,"fh":400,"fp":true}"#;
    let h = harness_with(
        Fake::answering("answered"),
        theme::lucid_dark(),
        WIDE,
        Some(text.to_owned()),
    );
    let want = parse_dock_state(Some(text), Viewport { w: 900.0, h: 700.0 });
    assert_eq!(state(&h), want, "same as the pure parser");
}

#[test]
fn alt_arrows_move_and_resize() {
    let mut h = harness(Fake::answering("answered"));
    // Docked right: Alt+Shift+Left widens by one step.
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.run();
    h.key_press_modifiers(Modifiers::ALT | Modifiers::SHIFT, Key::ArrowLeft);
    h.run();
    assert!(
        (state(&h).w - 436.0).abs() < 1e-9,
        "16 px wider: {}",
        state(&h).w
    );
    click(&mut h, Role::Button, "Float");
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.run();
    let before = state(&h);
    h.key_press_modifiers(Modifiers::ALT, Key::ArrowUp);
    h.run();
    let r = lucid_ui::areas::ask_lucid::dock::Rect {
        x: before.fx,
        y: before.fy,
        w: before.fw,
        h: before.fh,
    };
    let want = move_float(r, 0.0, -16.0, Viewport { w: 900.0, h: 700.0 });
    let s = state(&h);
    assert_eq!(
        (s.fx, s.fy, s.fp),
        (want.x, want.y, true),
        "moved up a step"
    );
    h.key_press_modifiers(Modifiers::ALT | Modifiers::SHIFT, Key::ArrowLeft);
    h.run();
    assert!(
        (state(&h).fw - (s.fw - 16.0)).abs() < 1e-9,
        "narrower by a step"
    );
    assert!(stored(&h).is_some(), "persisted");
}

#[test]
fn edge_drag_resizes_a_right_dock() {
    let mut h = harness(Fake::answering("answered"));
    let at = center(&h, Role::Splitter, "Resize Ask Lucid");
    drag(&mut h, at, at - Vec2::new(100.0, 0.0));
    let vp = Viewport { w: 900.0, h: 700.0 };
    assert!(
        (state(&h).w - clamp_right(Some(520.0), vp)).abs() < 1e-9,
        "wider: {}",
        state(&h).w
    );
    assert!(stored(&h).is_some(), "persisted on release");
}

#[test]
fn a_right_button_drag_does_not_move_or_resize() {
    let mut h = harness(Fake::answering("answered"));
    let before = state(&h);
    let at = center(&h, Role::Splitter, "Resize Ask Lucid");
    drag_with(
        &mut h,
        PointerButton::Secondary,
        at,
        at - Vec2::new(100.0, 0.0),
    );
    let at = center(&h, Role::Image, "Lucid: idle");
    drag_with(
        &mut h,
        PointerButton::Secondary,
        at,
        at - Vec2::new(300.0, -100.0),
    );
    assert_eq!(state(&h), before);
}

#[test]
fn opening_focuses_the_question_field() {
    let mut h = harness(Fake::answering("answered"));
    toggle_key(&mut h);
    toggle_key(&mut h);
    assert!(
        h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
            .is_focused(),
        "Ctrl+Shift+L puts the cursor in the field"
    );
}

#[test]
fn resizing_the_window_while_closed_keeps_the_dock_size() {
    let mut h = harness(Fake::answering("answered"));
    let at = center(&h, Role::Splitter, "Resize Ask Lucid");
    drag(&mut h, at, at - Vec2::new(100.0, 0.0));
    let before = state(&h);
    toggle_key(&mut h);
    h.set_size(NARROW);
    h.run();
    h.set_size(WIDE);
    h.run();
    toggle_key(&mut h);
    assert_eq!(
        state(&h),
        before,
        "a closed dock is not fitted to the window"
    );
}

#[test]
fn header_drag_undocks_then_snaps_back_right() {
    let mut h = harness(Fake::answering("answered"));
    let at = center(&h, Role::Image, "Lucid: idle");
    drag(&mut h, at, at - Vec2::new(300.0, -100.0));
    assert_eq!(
        state(&h).mode,
        DockMode::Floating,
        "pulling the header undocks"
    );
    let at = center(&h, Role::Image, "Lucid: idle");
    drag(&mut h, at, Pos2::new(WIDE.x - 20.0, 300.0));
    assert_eq!(
        state(&h).mode,
        DockMode::Right,
        "released within 48 px of the right edge"
    );
}

#[test]
fn double_click_header_floats() {
    let mut h = harness(Fake::answering("answered"));
    let at = center(&h, Role::Image, "Lucid: idle");
    h.input_mut().events.push(Event::PointerMoved(at));
    for pressed in [true, false, true, false] {
        h.input_mut().events.push(Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    h.run();
    assert_eq!(state(&h).mode, DockMode::Floating, "double click floats");
}

#[test]
fn pill_shows_working_then_unread_and_open_clears_it() {
    let mut h = harness(Fake::default());
    ask(&mut h, "What are my fleet agents doing right now?");
    assert!(h.state().panel.is_working(), "a question is out");
    click(&mut h, Role::Button, "Minimize");
    assert!(state(&h).minimized, "minimized");
    h.get_by_role_and_label(Role::Button, PILL_NAME);
    assert!(h.state().panel.is_working(), "pill shows working");
    assert!(!h.state().panel.pill_unread(), "no dot yet");
    let body = golden("answered");
    h.state().engine.release(&body);
    h.run();
    assert!(h.state().panel.pill_unread(), "answer landed while hidden");
    click(&mut h, Role::Button, PILL_NAME);
    assert!(!state(&h).minimized, "restored");
    // quirk: restore keeps the dot; open (here the shortcut twice) clears it.
    assert!(h.state().panel.pill_unread(), "restore keeps the dot");
    toggle_key(&mut h);
    toggle_key(&mut h);
    assert!(!h.state().panel.pill_unread(), "open clears the dot");
}

#[test]
fn opening_into_the_pill_clears_the_dot_for_good() {
    let mut h = harness(Fake::default());
    ask(&mut h, "Hello");
    click(&mut h, Role::Button, "Minimize");
    h.state().engine.release(&golden("answered"));
    h.run();
    assert!(h.state().panel.pill_unread(), "dot on");
    toggle_key(&mut h);
    toggle_key(&mut h);
    assert!(state(&h).minimized, "opened straight into the pill");
    assert!(
        !h.state().panel.pill_unread(),
        "open cleared the dot and it stays off"
    );
}

#[test]
fn figure_states_follow_the_question() {
    let mut h = harness(Fake::default());
    h.get_by_role_and_label(Role::Image, "Lucid: idle");
    ask(&mut h, "Hello");
    h.get_by_role_and_label(Role::Image, "Lucid: working");
    h.state().engine.release(&golden("answered"));
    h.run();
    h.get_by_role_and_label(Role::Image, "Lucid: answered");
    h.run_steps(110);
    h.get_by_role_and_label(Role::Image, "Lucid: idle");
}

fn evidence(
    row: &str,
    theme_id: &str,
    size: Vec2,
    setup: fn(&mut Harness<'_, App>),
) -> SnapshotResults {
    let palette = theme::palette(theme_id).expect("theme");
    let engine = if matches!(row, "ASK-009" | "ASK-010") {
        Fake::default()
    } else {
        Fake::answering("answered")
    };
    let mut h = harness_with(engine, palette, size, None);
    setup(&mut h);
    let width = if size.x > 500.0 { "wide" } else { "narrow" };
    let name = format!("{row}-after-{theme_id}-{width}");
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(EVIDENCE));
    h.take_snapshot_results()
}

#[test]
fn evidence_snapshots() {
    let mut results = SnapshotResults::new();
    for theme_id in ["lucid-dark", "lucid-light"] {
        for size in [WIDE, NARROW] {
            results.extend(evidence("ASK-001", theme_id, size, |h| {
                ask(h, "What are my fleet agents doing right now?");
            }));
            results.extend(evidence("ASK-007", theme_id, size, |h| {
                click(h, Role::Button, "Float");
            }));
            results.extend(evidence("ASK-009", theme_id, size, |h| {
                ask(h, "What are my fleet agents doing right now?");
                click(h, Role::Button, "Minimize");
                h.state().engine.release(&golden("answered"));
                h.run();
            }));
            results.extend(evidence("ASK-010", theme_id, size, |h| {
                ask(h, "What are my fleet agents doing right now?");
                click(h, Role::Button, "Minimize");
            }));
        }
    }
    results.unwrap();
}

#[test]
fn title_strip_leaves_the_dock_below_it() {
    let h = harness(Fake::answering("answered"));
    let r = h
        .get_by_role_and_label(Role::Splitter, "Resize Ask Lucid")
        .rect();
    assert!(r.top() >= BAR_H - 0.5, "right dock starts under the strip");
}
