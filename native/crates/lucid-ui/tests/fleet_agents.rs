// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Fleet area's Agents rail against a fake engine answering the real route shapes
//! (`native/fixtures/lucid-ui/fleet/`): snapshot evidence and a box audit in Lucid Dark and Lucid
//! Light, wide and narrow, for the list, the hover module and the add popout, plus the flows.

use std::sync::{Arc, Mutex};

use egui::{Id, Key, Modifiers, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, Method, Requests, fleet,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);

const STATUS: &str = include_str!("../../../fixtures/lucid-ui/fleet/status_populated.json");
const STATUS_EMPTY: &str = include_str!("../../../fixtures/lucid-ui/fleet/status_empty.json");
const BOARDS: &str = include_str!("../../../fixtures/lucid-ui/fleet/boards_none.json");
const WORKSPACE: &str = include_str!("../../../fixtures/lucid-ui/fleet/agents/workspace.json");
const BUSY: &str = include_str!("../../../fixtures/lucid-ui/fleet/agents/busy.json");
const WORKSPACE_MORE: &str = r#"{"ok":true,"data":{"current":"/home/alex/projects/api","recent":[{"path":"/home/alex/books"},{"path":"/home/alex/projects/api"},{"path":"/home/alex/projects/web"},{"path":"/home/work/api"},{"path":"/home/alex/notes"}]}}"#;
const IDLE: &str = r#"{"ok":true,"data":{"busy":null,"sessionId":"s-1"}}"#;
const SPAWN_OK: &str = r#"{"ok":true,"data":{"ok":true,"lane":{"id":"lane-new","name":"web"}}}"#;
const SPAWN_REFUSED: &str =
    include_str!("../../../fixtures/lucid-ui/fleet/agents/spawn_refused.json");
/// `/api/agents/folder` after a Move of the api Agent.
const FOLDER_MOVED: &str = r#"{"ok":true,"data":{"path":"/home/alex/projects/api-moved","mode":"move","files":[],"unchanged":[],"worktrees":null,"removedOld":true,"mainMoved":false,"jobsMoved":0,"sessionsMoved":0}}"#;

/// Answers each route from a fixed table, synchronously, and records every call.
struct FakeEngine {
    status: &'static str,
    calls: Arc<Mutex<Vec<EngineCall>>>,
    /// While true, status polls wait here unanswered.
    hold_status: bool,
    held: Mutex<Vec<EngineReply>>,
    /// What `GET /api/workspace` answers.
    workspace: &'static str,
    /// Main answers idle instead of mid-turn.
    main_idle: bool,
    /// A spawn answers with a new lane instead of a refusal.
    spawn_ok: bool,
}

impl std::fmt::Debug for FakeEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FakeEngine")
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.calls.lock().expect("lock").push(call.clone());
        if self.hold_status && call.path == "/api/fleet/status" {
            self.held.lock().expect("lock").push(reply);
            return;
        }
        let body = match (call.method, call.path.as_str()) {
            (Method::Get, "/api/fleet/status") => self.status,
            (Method::Get, "/api/fleet/boards") => BOARDS,
            (Method::Get, "/api/workspace") => self.workspace,
            (Method::Get, "/api/session/busy") if self.main_idle => IDLE,
            (Method::Get, "/api/session/busy") => BUSY,
            (Method::Post, "/api/fleet/spawn") if self.spawn_ok => SPAWN_OK,
            (Method::Post, "/api/fleet/spawn") => SPAWN_REFUSED,
            (Method::Post, "/api/agents/folder") => FOLDER_MOVED,
            // The engine answers a bad path with the workspace it kept.
            (Method::Post, "/api/workspace") => WORKSPACE,
            (_, other) => {
                reply(Err(EngineError::Failed(format!("unexpected {other}"))));
                return;
            }
        };
        reply(Ok(body.to_owned()));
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
    engine: FakeEngine,
    palette: &'static Palette,
    applied: bool,
    toasts: Vec<String>,
}

/// The Fleet area with the rail flipped to Agents.
fn harness(theme_id: &str, size: Vec2) -> Harness<'static, State> {
    harness_on(theme_id, size, STATUS)
}

/// [`harness`] over the given fleet status.
fn harness_on(theme_id: &str, size: Vec2, status: &'static str) -> Harness<'static, State> {
    harness_with(theme_id, size, status, Hold::No)
}

/// Whether status polls wait unanswered.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hold {
    No,
    Status,
}

fn harness_with(
    theme_id: &str,
    size: Vec2,
    status: &'static str,
    hold: Hold,
) -> Harness<'static, State> {
    let palette = theme::palette(theme_id).expect("theme");
    let state = State {
        area: fleet::area_at(clock),
        engine: FakeEngine {
            status,
            calls: Arc::default(),
            hold_status: hold == Hold::Status,
            held: Mutex::default(),
            workspace: WORKSPACE,
            main_idle: false,
            spawn_ok: false,
        },
        palette,
        applied: false,
        toasts: Vec::new(),
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut State| {
            let requests = Requests::default();
            if !s.applied {
                theme::apply(ui.ctx(), s.palette);
                s.applied = true;
            }
            let ctx = AreaCtx::new(s.palette, &requests, &s.engine);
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
    h.run_steps(2);
    h.get_by_label("Show Agents").click();
    h.run_steps(4);
    h
}

fn stored_doc(h: &Harness<'_, State>) -> String {
    h.ctx
        .data_mut(|d| d.get_persisted::<String>(Id::unique("lucid.agents.v1")))
        .unwrap_or_default()
}

/// The rail's node labelled `name` (the grid may show the same text further left).
fn tile<'a>(h: &'a Harness<'static, State>, name: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_label(name)
        .max_by(|a, b| a.rect().left().total_cmp(&b.rect().left()))
        .unwrap_or_else(|| panic!("no node {name}"))
}

fn evidence(row: &str, theme_id: &str, tag: &str, open: fn(&mut Harness<'static, State>)) {
    let size = if tag == "wide" { WIDE } else { NARROW };
    let name = format!("FLEET-{row}-after-{theme_id}-{tag}");
    // The list shot shows lane Agents; the popouts sit over the grid, so their shots run with
    // no lanes to keep grid controls from under them (the audit flags any overlap).
    let status = if row == "295" { STATUS } else { STATUS_EMPTY };
    let mut h = harness_on(theme_id, size, status);
    open(&mut h);
    h.run_steps(3);
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
}

fn list(_: &mut Harness<'static, State>) {}

fn module(h: &mut Harness<'static, State>) {
    tile(h, "projects/api").click();
}

fn add(h: &mut Harness<'static, State>) {
    h.get_by_label("Add a folder as an Agent").click();
}

fn add_kind(h: &mut Harness<'static, State>) {
    add(h);
    h.run_steps(2);
    h.get_by_label("Folder path").focus();
    h.run_steps(1);
    h.get_by_label("Folder path").type_text("/home/alex/books");
    h.run_steps(2);
    h.get_by_label("Use this folder").click();
    h.run_steps(2);
    h.get_by_label("Analyze documents").click();
}

macro_rules! shots {
    ($($test:ident: $row:literal, $theme:literal, $tag:literal, $open:ident;)*) => {
        $(#[test]
        fn $test() {
            evidence($row, $theme, $tag, $open);
        })*
    };
}

shots! {
    agents_list_lucid_dark_wide: "295", "lucid-dark", "wide", list;
    agents_list_lucid_dark_narrow: "295", "lucid-dark", "narrow", list;
    agents_list_lucid_light_wide: "295", "lucid-light", "wide", list;
    agents_list_lucid_light_narrow: "295", "lucid-light", "narrow", list;
    agents_module_lucid_dark_wide: "311", "lucid-dark", "wide", module;
    agents_module_lucid_dark_narrow: "311", "lucid-dark", "narrow", module;
    agents_module_lucid_light_wide: "311", "lucid-light", "wide", module;
    agents_module_lucid_light_narrow: "311", "lucid-light", "narrow", module;
    agents_add_lucid_dark_wide: "307", "lucid-dark", "wide", add;
    agents_add_lucid_dark_narrow: "307", "lucid-dark", "narrow", add;
    agents_add_lucid_light_wide: "307", "lucid-light", "wide", add;
    agents_add_lucid_light_narrow: "307", "lucid-light", "narrow", add;
    agents_add_kind_lucid_dark_wide: "308", "lucid-dark", "wide", add_kind;
    agents_add_kind_lucid_dark_narrow: "308", "lucid-dark", "narrow", add_kind;
    agents_add_kind_lucid_light_wide: "308", "lucid-light", "wide", add_kind;
    agents_add_kind_lucid_light_narrow: "308", "lucid-light", "narrow", add_kind;
}

#[test]
fn agents_list_merges_sources_and_remembers_the_view() {
    let h = harness("lucid-dark", WIDE);
    // Main's folder first, the recents, then lane folders; equal basenames get parent hints.
    for name in [
        "projects/api",
        "web",
        "work/api",
        "notes",
        "docs",
        "db",
        "tools",
        "e2e",
    ] {
        tile(&h, name);
    }
    let doc = stored_doc(&h);
    assert!(
        doc.starts_with(r#"{"v":1,"agents":[{"id":"/home/alex/projects/api""#),
        "{doc}"
    );
    let view = h
        .ctx
        .data_mut(|d| d.get_persisted::<String>(Id::unique("lucid.rail.view")));
    assert_eq!(view.as_deref(), Some("agents"));
    let calls = h.state().engine.calls.lock().expect("lock").clone();
    assert!(calls.iter().any(|c| c.path == "/api/workspace"));
    assert!(calls.iter().any(|c| c.path == "/api/session/busy"));
}

#[test]
fn agents_module_says_who_is_typing() {
    let mut h = harness("lucid-dark", WIDE);
    module(&mut h);
    h.run_steps(2);
    h.get_by_label("Typing \u{b7} Main composer");
    h.get_by_label("Activate");
    h.get_by_label("Take over main composer");
}

#[test]
fn agents_add_flow_puts_a_named_agent_on_the_rail() {
    let mut h = harness_on("lucid-dark", WIDE, STATUS_EMPTY);
    add_kind(&mut h);
    h.run_steps(2);
    h.get_by_label("Add agent").click();
    h.run_steps(3);
    assert!(
        h.state()
            .toasts
            .iter()
            .any(|t| t == "books is on your rail")
    );
    let doc = stored_doc(&h);
    assert!(
        doc.contains(r#""path":"/home/alex/books","name":null,"#)
            && doc.contains(r#""purpose":"docs""#),
        "{doc}"
    );
    assert!(h.query_by_label("Add an Agent").is_none());
}

#[test]
fn agents_remove_hides_and_undo_restores() {
    let mut h = harness("lucid-dark", WIDE);
    tile(&h, "web").click();
    h.run_steps(2);
    h.get_by_label("Remove from rail").click();
    h.run_steps(2);
    h.get_by_label("Yes").click();
    h.run_steps(3);
    assert_eq!(
        h.query_all_by_label("web")
            .filter(|n| n.rect().left() > 1000.0)
            .count(),
        0
    );
    assert!(h.state().toasts.iter().any(|t| t == "Agent removed"));
    assert!(stored_doc(&h).contains(r#""hidden":["/home/alex/projects/web"]"#));
    h.get_by_label("Undo").click();
    h.run_steps(3);
    tile(&h, "web");
    assert!(stored_doc(&h).contains(r#""hidden":[]"#));
}

#[test]
fn agents_activate_refusal_reopens_the_module_with_the_reason() {
    let mut h = harness("lucid-dark", WIDE);
    module(&mut h);
    h.run_steps(2);
    h.get_by_label("Start new Fleet session").click();
    // The user moves on before the refusal lands.
    pointer_away(&h);
    h.run_steps(4);
    let calls = h.state().engine.calls.lock().expect("lock").clone();
    let spawn = calls
        .iter()
        .find(|c| c.path == "/api/fleet/spawn")
        .expect("spawned");
    assert_eq!(
        spawn.body.as_deref(),
        Some(r#"{"cwd":"/home/alex/projects/api","name":"projects/api"}"#)
    );
    assert!(
        h.state()
            .toasts
            .iter()
            .any(|t| t == "Starting projects/api in the Fleet")
    );
    h.run_steps(6);
    h.get_by_label("The engine is at its agent limit right now.");
}

#[test]
fn agents_alt_arrow_reorders_and_rename_saves() {
    let mut h = harness("lucid-dark", WIDE);
    tile(&h, "projects/api").focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::ALT, Key::ArrowDown);
    h.run_steps(3);
    let doc = stored_doc(&h);
    assert!(
        doc.starts_with(r#"{"v":1,"agents":[{"id":"/home/alex/projects/web""#),
        "{doc}"
    );
    assert!(
        doc.ends_with(r#""manual":true,"main":"/home/alex/projects/api"}"#),
        "{doc}"
    );

    tile(&h, "notes").click();
    h.run_steps(2);
    h.get_by_label("Rename").click();
    h.run_steps(2);
    h.get_by_label("Agent name").type_text(" box");
    h.key_press(Key::Enter);
    h.run_steps(3);
    tile(&h, "notes box");
}

#[test]
fn agents_take_over_while_main_is_busy_asks_first() {
    let mut h = harness("lucid-dark", WIDE);
    tile(&h, "web").click();
    h.run_steps(2);
    // A click on a tile opens its module with Activate already open.
    h.get_by_label("Take over main composer").click();
    h.run_steps(3);
    h.get_by_label("Main is still working");
    let moved = |h: &Harness<'static, State>| {
        h.state()
            .engine
            .calls
            .lock()
            .expect("lock")
            .iter()
            .any(|c| c.method == Method::Post && c.path == "/api/workspace")
    };
    assert!(!moved(&h), "nothing moves before the answer");
    h.get_by_label("Move it now").click();
    h.run_steps(3);
    assert!(moved(&h));
    assert!(h.query_by_label("Main is still working").is_none());
}

#[test]
fn agents_change_folder_opens_the_folder_form() {
    let mut h = harness("lucid-dark", WIDE);
    module(&mut h);
    h.run_steps(2);
    h.get_by_label("Change folder").click();
    h.run_steps(3);
    h.get_by_label("Point here").click();
    h.run_steps(2);
    h.get_by_label("Choose the new folder first.");
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(h.query_by_label("Point here").is_none());
}

#[test]
fn agents_folder_move_relocates_the_agent() {
    let mut h = harness("lucid-dark", WIDE);
    module(&mut h);
    h.run_steps(2);
    h.get_by_label("Change folder").click();
    h.run_steps(3);
    h.get_by_label("Move").click();
    h.run_steps(2);
    let field = "New folder (LUCID makes it)";
    h.query_all_by_label(field).last().expect("field").focus();
    h.run_steps(1);
    h.query_all_by_label(field)
        .last()
        .expect("field")
        .type_text("/home/alex/projects/api-moved");
    h.run_steps(2);
    h.get_all_by_label("Move").last().expect("go").click();
    h.run_steps(2);
    h.get_all_by_label("Move").last().expect("confirm").click();
    h.run_steps(4);
    let doc = stored_doc(&h);
    let doc: serde_json::Value = serde_json::from_str(&doc).expect("doc");
    let ids: Vec<&str> = doc["agents"]
        .as_array()
        .expect("agents")
        .iter()
        .filter_map(|a| a["id"].as_str())
        .collect();
    assert!(ids.contains(&"/home/alex/projects/api-moved"), "{ids:?}");
    assert!(
        !ids.contains(&"/home/alex/projects/api"),
        "a move repoints: {ids:?}"
    );
    assert!(
        h.query_by_label_contains("Moved.").is_some(),
        "the result shows"
    );
}

/// Moves the pointer over the grid, away from the rail and any popout.
fn pointer_away(h: &Harness<'static, State>) {
    h.event(egui::Event::PointerMoved(egui::pos2(60.0, 500.0)));
}

#[test]
fn agents_keyboard_open_module_stays_while_pointer_is_elsewhere() {
    let mut h = harness_on("lucid-dark", WIDE, STATUS_EMPTY);
    pointer_away(&h);
    h.run_steps(1);
    tile(&h, "web").focus();
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(6);
    h.get_by_label("Remove from rail");
}

#[test]
fn agents_escape_in_rename_discards_the_edit() {
    let mut h = harness_on("lucid-dark", WIDE, STATUS_EMPTY);
    tile(&h, "notes").click();
    h.run_steps(2);
    h.get_by_label("Rename").click();
    h.run_steps(2);
    h.get_by_label("Agent name").type_text(" box");
    h.run_steps(1);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("notes box").is_none());
    assert!(!stored_doc(&h).contains("notes box"));
    tile(&h, "notes");
}

#[test]
fn agents_merge_waits_for_the_first_fleet_poll() {
    // The status poll has not answered yet; the workspace has.
    let mut h2 = harness_with("lucid-dark", WIDE, STATUS, Hold::Status);
    assert_eq!(stored_doc(&h2), "", "merged before the fleet answered");
    let held: Vec<EngineReply> = std::mem::take(&mut *h2.state().engine.held.lock().expect("lock"));
    for r in held {
        r(Ok(STATUS.to_owned()));
    }
    h2.state_mut().engine.hold_status = false;
    h2.run_steps(4);
    let doc = stored_doc(&h2);
    // Lane-only folders sit after Main and the recents, not at the top.
    let at = |p: &str| doc.find(p).unwrap_or_else(|| panic!("{p} in {doc}"));
    assert!(
        at("/home/alex/notes") < at("/home/alex/projects/db"),
        "{doc}"
    );
    assert!(
        doc.starts_with(r#"{"v":1,"agents":[{"id":"/home/alex/projects/api""#),
        "{doc}"
    );
}

fn posted(h: &Harness<'static, State>, path: &str) -> bool {
    let calls = h.state().engine.calls.lock().expect("lock");
    calls
        .iter()
        .any(|c| c.method == Method::Post && c.path == path)
}

/// Opens the module of `name` with the Activate choices.
fn activate_menu(h: &mut Harness<'static, State>, name: &str) {
    tile(h, name).click();
    h.run_steps(2);
}

#[test]
fn agents_take_over_main_folder_does_not_restart_main() {
    let mut h = harness_on("lucid-dark", WIDE, STATUS_EMPTY);
    activate_menu(&mut h, "projects/api");
    h.get_by_label("Take over main composer").click();
    h.run_steps(3);
    assert!(!posted(&h, "/api/workspace"));
    assert!(
        h.state()
            .toasts
            .iter()
            .any(|t| t == "Main is already in projects/api")
    );
}

#[test]
fn agents_take_over_asks_while_main_is_mid_turn() {
    let mut h = harness_on("lucid-dark", WIDE, STATUS_EMPTY);
    activate_menu(&mut h, "web");
    h.get_by_label("Take over main composer").click();
    h.run_steps(3);
    assert!(!posted(&h, "/api/workspace"));
    h.get_by_label("Main is still working");
}

#[test]
fn agents_take_over_that_left_main_in_place_reports_failure() {
    let mut h = harness_on("lucid-dark", WIDE, STATUS_EMPTY);
    h.state_mut().engine.main_idle = true;
    h.run_steps(14);
    activate_menu(&mut h, "web");
    h.get_by_label("Take over main composer").click();
    h.run_steps(3);
    assert!(posted(&h, "/api/workspace"));
    h.get_by_label("Main did not move to this folder.");
}

#[test]
fn agents_fleet_session_shows_the_new_lane_and_world_is_not_offered() {
    let mut h = harness_on("lucid-dark", WIDE, STATUS);
    h.state_mut().engine.spawn_ok = true;
    h.get_by_label("Minimize (Esc, agents keep running)")
        .click();
    h.run_steps(2);
    h.get_by_label("Restore the fleet panel");
    activate_menu(&mut h, "web");
    assert!(h.query_by_label("Agent World session").is_none());
    h.get_by_label("Start new Fleet session").click();
    h.run_steps(3);
    assert!(
        h.query_by_label("Restore the fleet panel").is_none(),
        "the dock opened"
    );
}

#[test]
fn agents_focus_follows_the_folder_when_one_is_added_above() {
    let mut h = harness_on("lucid-dark", WIDE, STATUS_EMPTY);
    tile(&h, "web").focus();
    h.run_steps(2);
    // A new recent folder enters at the top while "web" keeps the focus.
    h.state_mut().engine.workspace = WORKSPACE_MORE;
    h.run_steps(14);
    assert!(stored_doc(&h).starts_with(r#"{"v":1,"agents":[{"id":"/home/alex/books""#));
    // Alt+Down moves web, not the Agent that now sits in its old slot.
    h.key_press_modifiers(Modifiers::ALT, Key::ArrowDown);
    h.run_steps(3);
    let doc = stored_doc(&h);
    let at = |p: &str| doc.find(p).unwrap_or_else(|| panic!("{p} in {doc}"));
    assert!(
        at("/home/alex/projects/web") > at("/home/work/api"),
        "{doc}"
    );
    assert!(
        doc.starts_with(r#"{"v":1,"agents":[{"id":"/home/alex/books""#),
        "{doc}"
    );
}
