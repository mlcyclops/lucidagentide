// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The fleet activate slice against a fake engine: spin-up walkers over starting lane cards,
//! the Take over busy confirm and the Change folder form, each with snapshot evidence and a box
//! audit in Lucid Dark and Lucid Light, wide and narrow.

mod unlocked;

use std::sync::{Arc, Mutex};

use egui::{Key, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::fleet::activate::folder::{FolderForm, FolderMode, FolderOutcome};
use lucid_ui::areas::fleet::activate::takeover::{BusyChoice, busy_sheet};
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, MemPrefs, Method, Requests, fleet,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);

const STARTING: &str =
    include_str!("../../../fixtures/lucid-ui/fleet/activate/status_starting.json");
const BOARDS_NONE: &str = include_str!("../../../fixtures/lucid-ui/fleet/boards_none.json");
const T_EMPTY: &str = include_str!("../../../fixtures/lucid-ui/fleet/lane/transcript_empty.json");
const BUSY_MOVE: &str = r#"{"ok":false,"error":"Stop the Fleet lane in this folder first (api-server), then move it."}"#;
const DONE_COPY: &str = r#"{"ok":true,"data":{"path":"/home/alex/projects/api-copy","mode":"copy","files":["AGENTS.md"],"unchanged":[],"worktrees":"dropped","removedOld":false,"mainMoved":false,"jobsMoved":0,"sessionsMoved":0}}"#;
const PROGRESS: &str = r#"{"ok":true,"data":[{"from":"/home/alex/projects/api/","to":"/x","mode":"copy","phase":"copying","files":1234,"bytes":5000000,"totalFiles":98765,"totalBytes":3221225472,"cancellable":true}]}"#;

/// How the engine answers Stop on a folder change.
#[derive(Debug, Default, Clone, Copy)]
enum Cancel {
    #[default]
    Taken,
    /// It had nothing it could stop.
    Refused,
    /// The request failed.
    Offline,
}

/// Answers from a table; a POST to the folder route never answers while `hold` is set.
#[derive(Debug, Default)]
struct FakeEngine {
    folder_reply: Option<&'static str>,
    hold: bool,
    cancel: Cancel,
    asked: Arc<Mutex<Vec<(Method, String, String)>>>,
}

impl Engine for FakeEngine {
    /// A lane watch that stays silent; the live turn has its own tests in `fleet_lane.rs`.
    fn stream(&self, _: lucid_ui::areas::StreamCall) -> lucid_ui::areas::EngineStream {
        lucid_ui::areas::EngineStream::new().0
    }

    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.asked.lock().expect("lock").push((
            call.method,
            call.path.clone(),
            call.body.clone().unwrap_or_default(),
        ));
        let body = match call.path.as_str() {
            "/api/fleet/status" => Some(STARTING),
            "/api/fleet/boards" => Some(BOARDS_NONE),
            "/api/agents/folder/progress" => Some(PROGRESS),
            "/api/agents/folder/cancel" => match self.cancel {
                Cancel::Taken => Some(r#"{"ok":true,"data":{"cancelled":true}}"#),
                Cancel::Refused => Some(r#"{"ok":true,"data":{"cancelled":false}}"#),
                Cancel::Offline => None,
            },
            // Held: the change is still running, so no answer comes.
            "/api/agents/folder" if self.hold => return,
            "/api/agents/folder" => self.folder_reply,
            p if p.starts_with("/api/fleet/transcript") => Some(T_EMPTY),
            p if unlocked::settings(p).is_some() => unlocked::settings(p),
            other => panic!("unexpected call {other}"),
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

#[derive(Debug)]
enum Screen {
    Grid(Box<dyn Area>),
    Sheet(Option<BusyChoice>),
    /// A rail item takes focus first; the sheet shows from the next frame on.
    RailThenSheet(bool, Option<BusyChoice>),
    Folder(Box<FolderForm>, FolderOutcome),
}

/// A fixed wall clock (epoch ms), so the quiet chip and other ages stay put.
fn clock() -> f64 {
    1_766_300_430_000.0
}

struct State {
    screen: Screen,
    engine: FakeEngine,
    prefs: MemPrefs,
    palette: &'static Palette,
    applied: bool,
}

fn harness(
    theme_id: &str,
    size: Vec2,
    screen: Screen,
    engine: FakeEngine,
) -> Harness<'static, State> {
    let palette = theme::palette(theme_id).expect("theme");
    let state = State {
        screen,
        engine,
        prefs: MemPrefs::default(),
        palette,
        applied: false,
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
                    match &mut s.screen {
                        Screen::Grid(a) => a.ui(ui, &ctx),
                        Screen::Sheet(got) => {
                            ui.set_max_width(560.0);
                            if let Some(c) =
                                busy_sheet(ui, s.palette, "web-frontend", "api-gateway")
                            {
                                *got = Some(c);
                            }
                        }
                        Screen::RailThenSheet(shown, got) => {
                            let item = ui.button("Rail item");
                            if !*shown {
                                item.request_focus();
                                *shown = true;
                            } else if let Some(c) =
                                busy_sheet(ui, s.palette, "web-frontend", "api-gateway")
                            {
                                *got = Some(c);
                            }
                        }
                        Screen::Folder(f, out) => {
                            ui.set_max_width(420.0);
                            if f.ui(ui, &ctx) == FolderOutcome::Closed {
                                *out = FolderOutcome::Closed;
                            }
                        }
                    }
                });
        },
        state,
    );
    h.run_steps(6);
    h
}

fn folder() -> Screen {
    Screen::Folder(
        Box::new(FolderForm::new("/home/alex/projects/api", "api-server")),
        FolderOutcome::Open,
    )
}

fn snap(h: &mut Harness<'static, State>, row: &str, theme_id: &str, tag: &str) {
    let name = format!("FLEET-{row}-after-{theme_id}-{tag}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
}

fn size(tag: &str) -> Vec2 {
    if tag == "wide" { WIDE } else { NARROW }
}

fn walker(t: &str, tag: &str) {
    let mut h = harness(
        t,
        size(tag),
        Screen::Grid(fleet::area_at(clock)),
        FakeEngine::default(),
    );
    assert!(
        h.query_by_label("Ada is getting ready for some work")
            .is_some(),
        "the first line shows"
    );
    snap(&mut h, "472", t, tag);
}

fn sheet(t: &str, tag: &str) {
    let mut h = harness(t, size(tag), Screen::Sheet(None), FakeEngine::default());
    snap(&mut h, "484", t, tag);
}

fn form(t: &str, tag: &str) {
    let mut h = harness(t, size(tag), folder(), FakeEngine::default());
    snap(&mut h, "631", t, tag);
}

/// One snapshot per harness and test, as the kittest results want.
macro_rules! evidence {
    ($($name:ident: $f:ident($t:literal, $tag:literal);)*) => {$(
        #[test]
        fn $name() {
            $f($t, $tag);
        }
    )*};
}

evidence! {
    spinup_lucid_dark_wide: walker("lucid-dark", "wide");
    spinup_lucid_dark_narrow: walker("lucid-dark", "narrow");
    spinup_lucid_light_wide: walker("lucid-light", "wide");
    spinup_lucid_light_narrow: walker("lucid-light", "narrow");
    takeover_sheet_lucid_dark_wide: sheet("lucid-dark", "wide");
    takeover_sheet_lucid_dark_narrow: sheet("lucid-dark", "narrow");
    takeover_sheet_lucid_light_wide: sheet("lucid-light", "wide");
    takeover_sheet_lucid_light_narrow: sheet("lucid-light", "narrow");
    folder_form_lucid_dark_wide: form("lucid-dark", "wide");
    folder_form_lucid_dark_narrow: form("lucid-dark", "narrow");
    folder_form_lucid_light_wide: form("lucid-light", "wide");
    folder_form_lucid_light_narrow: form("lucid-light", "narrow");
}

/// Where every picture is, the walkers' and the icons'.
fn pictures(h: &Harness<'static, State>) -> Vec<egui::Rect> {
    fn walk(shape: &egui::Shape, out: &mut Vec<egui::Rect>) {
        match shape {
            egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => {
                out.push(shape.visual_bounding_rect());
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for c in &h.output().shapes {
        walk(&c.shape, &mut out);
    }
    out
}

#[test]
fn walkers_stand_still_in_performance_mode_minimal() {
    let mut h = harness(
        "lucid-dark",
        WIDE,
        Screen::Grid(fleet::area_at(clock)),
        FakeEngine::default(),
    );
    // The harness starts with reduced motion.
    h.ctx.all_styles_mut(|s| s.animation_time = 0.1);
    h.run_steps(4);
    let walking = pictures(&h);
    h.run_steps(4);
    assert_ne!(pictures(&h), walking, "they walk");
    h.state_mut().prefs =
        MemPrefs::from_entries([("lucid.perfMode".to_owned(), "minimal".to_owned())].into());
    h.run_steps(4);
    let standing = pictures(&h);
    for _ in 0..10 {
        h.run_steps(4);
        assert_eq!(pictures(&h), standing);
    }
}

#[test]
fn folder_form_running_lucid_dark_wide() {
    // The running state: the engine's progress line and Stop.
    let engine = FakeEngine {
        hold: true,
        ..FakeEngine::default()
    };
    let mut h = harness("lucid-dark", WIDE, folder(), engine);
    if let Screen::Folder(f, _) = &mut h.state_mut().screen {
        f.set(FolderMode::Copy, "/home/alex/projects/api-copy");
    }
    h.run_steps(6);
    h.get_all_by_label("Copy").last().expect("go").click();
    h.run_steps(6);
    assert!(
        h.query_by_label("Copying 1,234 of 98,765 files (4.8 MB of 3.0 GB)...")
            .is_some()
    );
    snap(&mut h, "634", "lucid-dark", "wide");
}

#[test]
fn takeover_sheet_keys() {
    let mut h = harness(
        "lucid-dark",
        WIDE,
        Screen::Sheet(None),
        FakeEngine::default(),
    );
    h.key_press(Key::Enter);
    h.run_steps(6);
    assert!(matches!(
        h.state().screen,
        Screen::Sheet(Some(BusyChoice::After))
    ));
    let mut h = harness(
        "lucid-dark",
        WIDE,
        Screen::Sheet(None),
        FakeEngine::default(),
    );
    h.key_press(Key::Escape);
    h.run_steps(6);
    assert!(matches!(
        h.state().screen,
        Screen::Sheet(Some(BusyChoice::Stay))
    ));
    let mut h = harness(
        "lucid-dark",
        WIDE,
        Screen::Sheet(None),
        FakeEngine::default(),
    );
    h.get_by_label("Move it now").click();
    h.run_steps(6);
    assert!(matches!(
        h.state().screen,
        Screen::Sheet(Some(BusyChoice::Now))
    ));
}

#[test]
fn folder_form_posts_and_shows_engine_words() {
    // Empty folder: nothing is sent.
    let mut h = harness("lucid-dark", WIDE, folder(), FakeEngine::default());
    h.get_by_label("Point here").click();
    h.run_steps(6);
    assert!(h.query_by_label("Choose the new folder first.").is_some());
    // A Move asks first, then the engine's refusal shows as it came.
    let engine = FakeEngine {
        folder_reply: Some(BUSY_MOVE),
        ..FakeEngine::default()
    };
    let mut h = harness("lucid-dark", WIDE, folder(), engine);
    if let Screen::Folder(f, _) = &mut h.state_mut().screen {
        f.set(FolderMode::Move, "/srv/api");
    }
    h.run_steps(6);
    h.get_all_by_label("Move").last().expect("go").click();
    h.run_steps(6);
    assert!(h.query_by_label("Remove old folder?").is_some());
    h.get_all_by_label("Move").last().expect("confirm").click();
    h.run_steps(6);
    assert!(
        h.query_by_label("Stop the Fleet lane in this folder first (api-server), then move it.")
            .is_some()
    );
    let asked = h.state().engine.asked.lock().expect("lock").clone();
    let post = asked
        .iter()
        .find(|a| a.1 == "/api/agents/folder")
        .expect("posted");
    let body: serde_json::Value = serde_json::from_str(&post.2).expect("json");
    assert_eq!(
        body,
        serde_json::json!({"from":"/home/alex/projects/api","to":"/srv/api","mode":"move","rewrite":true})
    );
    // Success: the result line; no reply at all: the bridge's no-answer sentence.
    let engine = FakeEngine {
        folder_reply: Some(DONE_COPY),
        ..FakeEngine::default()
    };
    let mut h = harness("lucid-dark", WIDE, folder(), engine);
    if let Screen::Folder(f, _) = &mut h.state_mut().screen {
        f.set(FolderMode::Copy, "/home/alex/projects/api-copy");
    }
    h.get_by_label("Update the folder's path in its AGENTS.md, CLAUDE.md and skills")
        .click();
    h.run_steps(6);
    h.get_all_by_label("Copy").last().expect("go").click();
    h.run_steps(6);
    assert!(h.query_by_label("Copied. The copy is this new Agent; the old folder is unchanged. Updated its path in 1 file: AGENTS.md.").is_some());
    let mut h = harness("lucid-dark", WIDE, folder(), FakeEngine::default());
    if let Screen::Folder(f, _) = &mut h.state_mut().screen {
        f.set(FolderMode::Point, "/x");
    }
    h.get_by_label("Point here").click();
    h.run_steps(6);
    assert!(
        h.query_by_label("The engine did not answer. Try again in a moment.")
            .is_some()
    );
    // Esc closes the idle form.
    h.key_press(Key::Escape);
    h.run_steps(6);
    assert!(matches!(
        h.state().screen,
        Screen::Folder(_, FolderOutcome::Closed)
    ));
}

#[test]
fn folder_stop_posts_cancel_while_cancellable() {
    let engine = FakeEngine {
        hold: true,
        ..FakeEngine::default()
    };
    let mut h = harness("lucid-dark", WIDE, folder(), engine);
    if let Screen::Folder(f, _) = &mut h.state_mut().screen {
        f.set(FolderMode::Copy, "/y");
    }
    h.run_steps(6);
    h.get_all_by_label("Copy").last().expect("go").click();
    for _ in 0..3 {
        h.step();
    }
    h.get_by_label("Stop").click();
    h.run_steps(6);
    let asked = h.state().engine.asked.lock().expect("lock").clone();
    let cancel = asked
        .iter()
        .find(|a| a.1 == "/api/agents/folder/cancel")
        .expect("cancel");
    assert_eq!(cancel.2, r#"{"from":"/home/alex/projects/api"}"#);
}

#[test]
fn folder_stop_can_be_pressed_again_when_it_was_not_taken() {
    for (cancel, posts) in [
        (Cancel::Refused, 2),
        (Cancel::Offline, 2),
        // A Stop that was taken stays disabled until the change answers.
        (Cancel::Taken, 1),
    ] {
        let engine = FakeEngine {
            hold: true,
            cancel,
            ..FakeEngine::default()
        };
        let mut h = harness("lucid-dark", WIDE, folder(), engine);
        if let Screen::Folder(f, _) = &mut h.state_mut().screen {
            f.set(FolderMode::Copy, "/y");
        }
        h.run_steps(6);
        h.get_all_by_label("Copy").last().expect("go").click();
        h.run_steps(6);
        for _ in 0..2 {
            h.get_by_label("Stop").click();
            h.run_steps(6);
        }
        let asked = h.state().engine.asked.lock().expect("lock").clone();
        let sent = asked
            .iter()
            .filter(|a| a.1 == "/api/agents/folder/cancel")
            .count();
        assert_eq!(sent, posts, "{cancel:?}");
    }
}

#[test]
fn folder_progress_shows_for_a_path_with_double_separators() {
    // The engine reports the folder as `/home/alex/projects/api/`.
    let screen = Screen::Folder(
        Box::new(FolderForm::new("/home/alex//projects/api", "api-server")),
        FolderOutcome::Open,
    );
    let engine = FakeEngine {
        hold: true,
        ..FakeEngine::default()
    };
    let mut h = harness("lucid-dark", WIDE, screen, engine);
    if let Screen::Folder(f, _) = &mut h.state_mut().screen {
        f.set(FolderMode::Copy, "/y");
    }
    h.run_steps(6);
    h.get_all_by_label("Copy").last().expect("go").click();
    h.run_steps(6);
    h.get_by_label("Copying 1,234 of 98,765 files (4.8 MB of 3.0 GB)...");
    h.get_by_label("Stop");
}

#[test]
fn takeover_sheet_takes_focus_from_the_rail() {
    let mut h = harness(
        "lucid-dark",
        WIDE,
        Screen::RailThenSheet(false, None),
        FakeEngine::default(),
    );
    h.key_press(Key::Enter);
    h.run_steps(6);
    assert!(
        matches!(
            h.state().screen,
            Screen::RailThenSheet(_, Some(BusyChoice::After))
        ),
        "Enter answers the sheet, not the rail item that held focus"
    );
}

#[test]
fn folder_enter_in_field_presses_go() {
    let mut h = harness("lucid-dark", WIDE, folder(), FakeEngine::default());
    if let Screen::Folder(f, _) = &mut h.state_mut().screen {
        f.set(FolderMode::Point, "/x");
    }
    h.run_steps(6);
    h.key_press(Key::Enter);
    h.run_steps(6);
    let asked = h.state().engine.asked.lock().expect("lock").clone();
    assert!(
        asked.iter().any(|a| a.1 == "/api/agents/folder"),
        "{asked:?}"
    );
}

#[test]
fn folder_edited_path_needs_a_new_confirm() {
    let mut h = harness("lucid-dark", WIDE, folder(), FakeEngine::default());
    if let Screen::Folder(f, _) = &mut h.state_mut().screen {
        f.set(FolderMode::Move, "/srv/a");
    }
    h.run_steps(6);
    h.get_all_by_label("Move").last().expect("go").click();
    h.run_steps(6);
    assert!(
        h.query_by_label("Remove old folder?").is_some(),
        "asks first"
    );
    h.get_all_by_label("New folder (LUCID makes it)")
        .last()
        .expect("field")
        .focus();
    h.run_steps(2);
    h.key_press(Key::End);
    h.get_all_by_label("New folder (LUCID makes it)")
        .last()
        .expect("field")
        .type_text("b");
    h.run_steps(6);
    assert!(
        h.query_by_label("Remove old folder?").is_none(),
        "the edit drops the confirm"
    );
    let asked = h.state().engine.asked.lock().expect("lock").clone();
    assert!(
        !asked.iter().any(|a| a.1 == "/api/agents/folder"),
        "{asked:?}"
    );
}
