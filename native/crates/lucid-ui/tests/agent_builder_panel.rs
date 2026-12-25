// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agent Builder as the shell's side panel: the rail and the Fleet's More menu open the same
//! one beside the chat, a second press or X closes it, and its draft stays.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use egui::Vec2;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::{AreaId, Engine, EngineCall, EngineError, EngineReply, Method};
use lucid_ui::shell::{MIN_SIZE, Nav, Shell};
use lucid_ui_kit::audit::audit_harness;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
/// `min(900, 70vw)` leaves the chat 580 less the 54 of the rail.
const CHAT_FLOOR: f32 = 526.0;

const SAVED: &str = r#"{"ok":true,"data":{"saved":true}}"#;

/// A workspace with no saved agent. Records the `/api/agent` calls; a save waits while `hold`.
#[derive(Clone, Default)]
struct Fake(Rc<RefCell<Seen>>);

#[derive(Default)]
struct Seen {
    lists: usize,
    saves: Vec<serde_json::Value>,
    hold: bool,
    held: Vec<EngineReply>,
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
                self.0.borrow_mut().lists += 1;
                Ok(r#"{"ok":true,"data":{"specs":[]}}"#.to_owned())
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
