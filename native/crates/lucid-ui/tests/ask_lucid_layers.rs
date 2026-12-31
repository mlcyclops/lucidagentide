// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ask Lucid's float against the rest of the window: a dialog that opens over him is above him,
//! whichever it is; opened over a dialog, he is above it; and he takes the keys when he opens.

use egui::accesskit::Role;
use egui::{Id, Key, Modifiers, Order, Vec2, ViewportEvent, ViewportId};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use lucid_ui::areas::{AreaId, Engine, EngineCall, EngineReply};
use lucid_ui::shell::{MIN_SIZE, START_SIZE, Shell};

/// Answers only what "Export history" asks first; other dialogs show their loading state.
#[derive(Debug)]
struct Mute;

impl Engine for Mute {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if call.path == "/api/sessions/transfer" {
            reply(Ok(
                r#"{"project":"lucid","sessions":3,"lanes":[]}"#.to_owned()
            ));
        }
    }
    fn is_running(&self) -> bool {
        true
    }
}

fn open(size: [f32; 2]) -> Harness<'static, Shell> {
    let mut h = Harness::builder()
        .with_size(Vec2::from(size))
        .build_ui_state(
            |ui, shell: &mut Shell| shell.ui(ui),
            Shell::new(Box::new(Mute)),
        );
    h.run_steps(4);
    h
}

fn ask_lucid(h: &mut Harness<'static, Shell>) {
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::L);
    h.run_steps(6);
}

/// The press on his title bar chip: what is typed next is his.
#[test]
fn the_chip_opens_him_with_the_keyboard_in_his_box() {
    for size in [MIN_SIZE, START_SIZE] {
        let mut h = open(size);
        h.get_by_label("Ask Lucid").click();
        h.run_steps(6);
        h.event(egui::Event::Text("how".to_owned()));
        h.run_steps(3);
        assert!(
            h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
                .is_focused(),
            "{size:?}"
        );
        assert!(h.query_all_by_value("how").count() > 0, "{size:?}");
    }
}

/// Where the float and the topmost dialog stand in egui's order, the higher the nearer.
fn places(h: &Harness<'static, Shell>) -> (usize, usize) {
    h.ctx.memory(|m| {
        let order: Vec<_> = m.layer_ids().collect();
        let at = |id: Id| {
            order
                .iter()
                .position(|l| l.order == Order::Foreground && l.id == id)
        };
        let dialog = m.top_modal_layer().expect("a dialog is up");
        (
            at(Id::unique("lucid-float")).expect("Ask Lucid is up"),
            at(dialog.id).expect("in the order"),
        )
    })
}

type Opener = fn(&mut Harness<'static, Shell>);

fn about(h: &mut Harness<'static, Shell>) {
    h.get_by_label("About").click();
}

/// Run a goal loop (`/goal`), a dialog the conversation draws.
fn goal_form(h: &mut Harness<'static, Shell>) {
    let box_ = h.get_by_role_and_label(Role::MultilineTextInput, "Message the agent");
    box_.focus();
    h.run_steps(3);
    h.event(egui::Event::Text("/goal".to_owned()));
    h.run_steps(4);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

fn close_question(h: &mut Harness<'static, Shell>) {
    h.state_mut().set_working_agents(1);
    h.input_mut()
        .viewports
        .entry(ViewportId::ROOT)
        .or_default()
        .events
        .push(ViewportEvent::Close);
}

/// Kit dialogs and plain modals alike: the shell decides by egui's modal layer, so one rule
/// covers all of them.
#[test]
fn a_dialog_that_opens_over_him_lies_over_him() {
    let dialogs: [(&str, Opener); 3] = [
        ("About", about),
        ("goal form", goal_form),
        ("close question", close_question),
    ];
    for (name, opener) in dialogs {
        let mut h = open(START_SIZE);
        ask_lucid(&mut h);
        opener(&mut h);
        h.run_steps(8);
        let top = h.ctx.memory(egui::Memory::top_modal_layer).map(|l| l.id);
        assert!(
            top.is_some_and(|id| id != Id::unique("lucid-overlay")),
            "{name} did not open"
        );
        let (float, dialog) = places(&h);
        assert!(dialog > float, "{name}: {dialog} under {float}");
    }
}

/// P-ASKLUCID.3: summoned over a dialog, or over Settings opened after him, he is on top.
#[test]
fn opened_over_a_dialog_or_beside_settings_he_is_on_top() {
    let mut h = open(START_SIZE);
    about(&mut h);
    h.run_steps(4);
    ask_lucid(&mut h);
    let (float, dialog) = places(&h);
    assert!(float > dialog, "over About: {float} {dialog}");

    let mut h = open(START_SIZE);
    ask_lucid(&mut h);
    let nav = h.state().nav().open(AreaId::Settings);
    h.state_mut().set_nav(nav);
    h.run_steps(8);
    let (float, overlay) = places(&h);
    assert!(float > overlay, "over Settings: {float} {overlay}");
}
