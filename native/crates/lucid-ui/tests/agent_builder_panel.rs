// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agent Builder as the shell's side panel: the rail and the Fleet's More menu open the same
//! one beside the chat, a second press or X closes it, and its draft stays.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::{AreaId, Engine, EngineCall, EngineError, EngineReply, Method};
use lucid_ui::shell::{MIN_SIZE, Nav, Shell};
use lucid_ui_kit::audit::audit_harness;
use serde_json::json;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
/// `min(900, 70vw)` leaves the chat 580 less the 54 of the rail.
const CHAT_FLOOR: f32 = 526.0;

const SAVED: &str = r#"{"ok":true,"data":{"saved":true}}"#;

/// A workspace with no saved agent unless `listed`. Records the `/api/agent` calls; a save waits
/// while `hold`, a run always does.
#[derive(Clone, Default)]
struct Fake(Rc<RefCell<Seen>>);

#[derive(Default)]
struct Seen {
    lists: usize,
    /// How often the schedules were read, and whether the one there is runs now.
    jobs: usize,
    job_runs: bool,
    /// The id, also its name, and the trust label of the saved agent.
    listed: Option<(&'static str, &'static str)>,
    load_fails: bool,
    saves: Vec<serde_json::Value>,
    hold: bool,
    held: Vec<EngineReply>,
}

/// The saved agent `id`.
fn saved_agent(id: &str) -> serde_json::Value {
    json!({
        "spec_id": id, "spec_version": 2, "name": id, "mode": "built-agent",
        "selfEdit": "individual", "created_at": 1, "updated_at": 1,
        "nodes": [{ "id": "n", "kind": "prompt", "label": "Start", "prompt": "" }],
        "edges": [], "tools": [], "egress": [],
    })
}

impl fmt::Debug for Fake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Fake")
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let answer = match (call.method, call.path.as_str()) {
            (Method::Get, "/api/agent") => {
                let mut seen = self.0.borrow_mut();
                seen.lists += 1;
                let specs: Vec<_> = seen
                    .listed
                    .iter()
                    .map(|(id, label)| json!({ "spec_id": id, "name": id, "trust_label": label }))
                    .collect();
                Ok(json!({ "ok": true, "data": { "specs": specs } }).to_string())
            }
            (Method::Get, path) if path.starts_with("/api/agent?id=") => {
                if self.0.borrow().load_fails {
                    Err(EngineError::Failed("disk".into()))
                } else {
                    let id = path.trim_start_matches("/api/agent?id=");
                    Ok(json!({ "ok": true, "data": { "spec": saved_agent(id) } }).to_string())
                }
            }
            (Method::Get, "/api/jobs") => {
                let mut seen = self.0.borrow_mut();
                seen.jobs += 1;
                let running: &[&str] = if seen.job_runs { &["j1"] } else { &[] };
                let job = json!({
                    "id": "j1", "name": "Nightly triage", "cron": "0 9 * * *", "prompt": "Triage",
                    "target": { "kind": "agent", "cwd": "" }, "armed": true, "history": [],
                });
                Ok(
                    json!({ "ok": true, "data": { "jobs": [job], "running": running } })
                        .to_string(),
                )
            }
            (Method::Post, "/api/agent/run") => {
                self.0.borrow_mut().held.push(reply);
                return;
            }
            (Method::Post, "/api/agent") => {
                let mut seen = self.0.borrow_mut();
                let body = call.body.as_deref().unwrap_or_default();
                seen.saves.push(serde_json::from_str(body).expect("json"));
                if seen.hold {
                    seen.held.push(reply);
                    return;
                }
                Ok(SAVED.to_owned())
            }
            _ => Err(EngineError::NotStarted),
        };
        reply(answer);
    }

    fn is_running(&self) -> bool {
        true
    }
}

type App = Harness<'static, Shell>;

fn shell(size: Vec2) -> (App, Fake) {
    let engine = Fake::default();
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, shell: &mut Shell| shell.ui(ui),
        Shell::new(Box::new(engine.clone())),
    );
    h.run_steps(6);
    (h, engine)
}

fn press(h: &mut App, name: &str) {
    h.get_by_role_and_label(Role::Button, name).click();
    h.run_steps(6);
}

fn lit(h: &App, name: &str) -> bool {
    let button = h.get_by_role_and_label(Role::Button, name);
    button.accesskit_node().toggled() == Some(Toggled::True)
}

fn agent_name(h: &App) -> Option<String> {
    h.get_by_role_and_label(Role::TextInput, "Agent name")
        .value()
}

fn rename(h: &mut App, to: &str) {
    h.get_by_role_and_label(Role::TextInput, "Agent name")
        .set_text_value_accesskit(to);
    h.run_steps(6);
}

#[test]
fn the_rail_button_opens_it_beside_the_chat_and_closes_it() {
    let (mut h, _) = shell(WIDE);
    press(&mut h, "Agent Builder");
    assert_eq!(h.state().nav().main(), AreaId::AgentBuilder);
    assert_eq!(h.state().nav().dock(), None);
    assert!(h.query_by_label("LUCID Fleet").is_none(), "no Fleet dock");
    assert!(lit(&h, "Agent Builder") && !lit(&h, "Conversation"));
    h.get_by_label("Ask the agent anything");
    h.get_by_label("Step Start");
    assert!(h.query_by_label("Expand panel").is_none(), "inspector");
    assert!(h.query_by_label("New session").is_none(), "sessions");

    // The panel pads its content by 14; a rail button ends 7.5 before the chat begins.
    let panel = h.get_by_label("Workflow").rect().left() - 14.0;
    let rail = h.get_by_role_and_label(Role::Button, "Agent Builder");
    let chat = panel - (rail.rect().right() + 7.5);
    assert!((chat - CHAT_FLOOR).abs() <= 2.0, "chat {chat} wide");

    press(&mut h, "Agent Builder");
    assert_eq!(h.state().nav(), Nav::default());
    assert!(h.query_by_label("Step Start").is_none());
    assert!(lit(&h, "Conversation") && !lit(&h, "Agent Builder"));
    h.get_by_label("Expand panel");
}

#[test]
fn it_and_another_side_panel_take_turns() {
    let (mut h, _) = shell(WIDE);
    press(&mut h, "Preview");
    press(&mut h, "Agent Builder");
    assert_eq!(h.state().nav().main(), AreaId::AgentBuilder);
    assert!(!lit(&h, "Preview"));
    press(&mut h, "Preview");
    assert_eq!(h.state().nav().main(), AreaId::Preview);
    assert!(h.query_by_label("Step Start").is_none());
}

#[test]
fn closed_and_opened_again_it_keeps_the_draft() {
    let (mut h, engine) = shell(WIDE);
    press(&mut h, "Agent Builder");
    assert_eq!(agent_name(&h).as_deref(), Some("New agent"));
    rename(&mut h, "Nightly triage");
    press(&mut h, "+ Prompt");
    h.get_by_label("Step New prompt");
    press(&mut h, "Close Agent Builder");
    assert_eq!(h.state().nav(), Nav::default());

    press(&mut h, "Agent Builder");
    assert_eq!(agent_name(&h).as_deref(), Some("Nightly triage"));
    h.get_by_label("Step New prompt");
    assert_eq!(engine.0.borrow().lists, 1, "the draft is not read over");
    press(&mut h, "Save");
    let seen = engine.0.borrow();
    assert_eq!(seen.saves.len(), 1);
    assert_eq!(seen.saves[0]["spec"]["name"], "Nightly triage");
}

#[test]
fn the_schedules_are_read_at_every_opening() {
    let (mut h, engine) = shell(WIDE);
    let tab = |h: &mut App, name: &str| {
        h.get_by_label(name).click();
        h.run_steps(6);
    };
    let reads = |engine: &Fake| engine.0.borrow().jobs;
    engine.0.borrow_mut().job_runs = true;
    press(&mut h, "Agent Builder");
    tab(&mut h, "Schedule this Agent");
    let first = reads(&engine);
    h.run_steps(10);
    assert_eq!(reads(&engine), first, "not while it stays open");

    // The run ends while the other tab shows.
    engine.0.borrow_mut().job_runs = false;
    tab(&mut h, "Workflow");
    tab(&mut h, "Schedule this Agent");
    assert_eq!(reads(&engine), first + 1, "opened by its tab");

    press(&mut h, "Close Agent Builder");
    press(&mut h, "Agent Builder");
    assert_eq!(reads(&engine), first + 2, "the panel opened on it");
    assert_eq!(engine.0.borrow().lists, 1, "the draft is not read over");
}

#[test]
fn a_save_answered_after_it_closed_is_reported() {
    let (mut h, engine) = shell(WIDE);
    press(&mut h, "Agent Builder");
    engine.0.borrow_mut().hold = true;
    press(&mut h, "Save");
    press(&mut h, "Close Agent Builder");
    let said = |h: &App| h.query_all_by_label_contains("Agent saved").count() > 0;
    assert!(!said(&h));
    let held = std::mem::take(&mut engine.0.borrow_mut().held);
    assert_eq!(held.len(), 1);
    for reply in held {
        reply(Ok(SAVED.to_owned()));
    }
    h.run_steps(6);
    assert!(said(&h));
}

/// One agent is listed and fails to load; the retry finds another. The label is the shown one's.
#[test]
fn a_retry_that_brings_another_agent_brings_its_own_trust() {
    for (first, second, flagged) in [
        (("alpha", "quarantined"), ("beta", "trusted"), false),
        (("alpha", "trusted"), ("beta", "quarantined"), true),
    ] {
        let (mut h, engine) = shell(WIDE);
        {
            let mut seen = engine.0.borrow_mut();
            seen.listed = Some(first);
            seen.load_fails = true;
        }
        press(&mut h, "Agent Builder");
        let label = |h: &App| h.query_all_by_label("quarantined").count() > 0;
        assert!(!label(&h), "no agent is shown yet");
        {
            let mut seen = engine.0.borrow_mut();
            seen.listed = Some(second);
            seen.load_fails = false;
        }
        press(&mut h, "Try again");
        assert_eq!(agent_name(&h).as_deref(), Some("beta"));
        assert_eq!(label(&h), flagged, "{second:?}");
    }
}

/// Starts a run and leaves it waiting for its answer.
fn start_run(h: &mut App) {
    press(h, "Agent Builder");
    press(h, "Run");
    h.get_by_role_and_label(Role::MultilineTextInput, "Task for the agent")
        .set_text_value_accesskit("Triage today");
    h.run_steps(6);
    press(h, "Run agent");
}

fn answer(h: &mut App, engine: &Fake, with: &Result<String, EngineError>) {
    let held = std::mem::take(&mut engine.0.borrow_mut().held);
    assert_eq!(held.len(), 1, "one run");
    for reply in held {
        reply(with.clone());
    }
    h.run_steps(6);
}

#[test]
fn a_run_answered_after_it_closed_is_reported() {
    let ok = |data: serde_json::Value| Ok(json!({ "ok": true, "data": data }).to_string());
    for (with, title) in [
        (ok(json!({ "output": "3 issues" })), "Run finished"),
        (
            ok(json!({ "paused": { "runId": "r", "label": "Page on-call" } })),
            "Waiting for your approval",
        ),
        (
            Ok(r#"{"ok":false,"data":{"blocked":true,"reason":"untrusted"}}"#.to_owned()),
            "Run blocked",
        ),
        (ok(json!({ "error": "omp exited 1" })), "Run failed"),
        (Err(EngineError::Failed("gone".into())), "Run failed"),
    ] {
        let (mut h, engine) = shell(WIDE);
        start_run(&mut h);
        press(&mut h, "Close Agent Builder");
        let said = |h: &App| h.query_all_by_label_contains(title).count() > 0;
        assert!(!said(&h), "{title}");
        answer(&mut h, &engine, &with);
        assert!(said(&h), "{title}");
    }
}

#[test]
fn a_run_answered_in_sight_raises_no_toast() {
    let (mut h, engine) = shell(WIDE);
    start_run(&mut h);
    let with = Ok(r#"{"ok":true,"data":{"output":"3 issues"}}"#.to_owned());
    answer(&mut h, &engine, &with);
    h.get_by_label("3 issues");
    assert_eq!(h.query_all_by_label_contains("Run finished").count(), 0);
}

/// In the smallest window the dock reaches over most of the panel, which lies in front of it, also
/// after a press on the dock.
#[test]
fn it_lies_over_the_fleet_dock() {
    let (mut h, _) = shell(NARROW);
    let nav = h.state().nav().open(AreaId::Fleet);
    h.state_mut().set_nav(nav);
    h.run_steps(6);
    press(&mut h, "Agent Builder");
    h.get_by_label("LUCID Fleet").click();
    h.run_steps(6);
    assert_eq!(h.state().nav().dock(), Some(AreaId::Fleet));
    press(&mut h, "Step Start");
    h.get_by_label("Delete node");
}

/// Search presses the rail button, so picking the entry again closes the panel.
#[test]
fn search_opens_it_and_closes_it() {
    let (mut h, _) = shell(WIDE);
    for want in [AreaId::AgentBuilder, AreaId::Chat] {
        h.key_press_modifiers(Modifiers::COMMAND, Key::K);
        h.run_steps(3);
        h.get_by_label("Search views, settings, sessions, agents and commands")
            .type_text("Agent Builder");
        h.run_steps(3);
        h.key_press(Key::Enter);
        h.run_steps(6);
        assert_eq!(h.state().nav().main(), want);
    }
}

/// One builder, one state: what the rail's panel holds is what the Fleet's menu opens.
#[test]
fn the_fleet_menu_opens_the_same_builder() {
    let (mut h, _) = shell(WIDE);
    press(&mut h, "Agent Builder");
    rename(&mut h, "Nightly triage");
    press(&mut h, "Agent Builder");

    let nav = h.state().nav().open(AreaId::Fleet);
    h.state_mut().set_nav(nav);
    h.run_steps(6);
    press(&mut h, "More");
    h.query_all_by_role_and_label(Role::Button, "Agent Builder")
        .max_by(|a, b| a.rect().left().total_cmp(&b.rect().left()))
        .expect("the menu row, right of the rail")
        .click();
    h.run_steps(6);
    assert_eq!(h.state().nav().main(), AreaId::AgentBuilder);
    assert_eq!(h.state().nav().dock(), Some(AreaId::Fleet));
    assert_eq!(agent_name(&h).as_deref(), Some("Nightly triage"));
}

#[test]
fn its_controls_have_room_in_the_widest_and_the_narrowest_panel() {
    for size in [WIDE, NARROW] {
        let (mut h, _) = shell(size);
        press(&mut h, "Agent Builder");
        let report = audit_harness(&h);
        assert!(report.is_clean(), "{size:?} canvas: {report:?}");
        press(&mut h, "Step Start");
        h.get_by_label("Delete node");
        let report = audit_harness(&h);
        assert!(report.is_clean(), "{size:?} step editor: {report:?}");
        press(&mut h, "Schedule this Agent");
        let report = audit_harness(&h);
        assert!(report.is_clean(), "{size:?} schedule: {report:?}");
    }
}
