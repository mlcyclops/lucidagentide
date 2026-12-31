// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A question that must be answered, here the full-auto risk note over the model picker, keeps the keyboard:
//! Tab stays on its controls and no shortcut opens a panel over it.

use std::fmt;

use egui::accesskit::Role;
use egui::{Key, Modifiers, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::{AreaId, Engine, EngineCall, EngineError, EngineReply};
use lucid_ui::shell::{MIN_SIZE, Shell};
use serde_json::json;

const TITLE: &str = "Enable full auto-mode?";

struct Fake;

impl fmt::Debug for Fake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Fake")
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if call.path == "/api/modes" {
            let body = json!({ "ok": true, "data": {
                "ui": "agent",
                "fullAuto": { "allowed": true, "accepted": false, "guests": true },
            } });
            reply(Ok(body.to_string()));
        } else if call.path == "/api/session/busy" {
            let body = json!({ "ok": true, "data": { "busy": null, "sessionId": null } });
            reply(Ok(body.to_string()));
        } else {
            reply(Err(EngineError::NotStarted));
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

fn settle(h: &mut Harness<'static, Shell>) {
    h.run_steps(30);
}

fn open_note(size: Vec2) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(Fake));
    shell.set_theme("lucid-dark");
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(1.0 / 30.0)
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
    settle(&mut h);
    h.get_all_by_label_contains("Model: ")
        .next()
        .expect("chip")
        .click_accesskit();
    settle(&mut h);
    h.get_by_role_and_label(Role::RadioButton, "Agent").click();
    settle(&mut h);
    h.get_by_label_contains("Full auto: ").click_accesskit();
    settle(&mut h);
    h.get_by_role_and_label(Role::Dialog, TITLE);
    h
}

/// The focused control, and whether it is one of the note's.
#[expect(
    clippy::redundant_closure_for_method_calls,
    reason = "the method path is not general over the lifetime"
)]
fn focus(h: &Harness<'static, Shell>) -> (String, bool) {
    let Some(node) = h.query(egui_kittest::kittest::By::new().predicate(|n| n.is_focused())) else {
        return ("nothing".into(), false);
    };
    let name = node.accesskit_node().label().unwrap_or_default();
    let mut up = Some(node);
    while let Some(n) = up {
        let a = n.accesskit_node();
        if a.role() == Role::Dialog && a.label().as_deref() == Some(TITLE) {
            return (name, true);
        }
        up = n.parent();
    }
    (name, false)
}

fn walk(h: &mut Harness<'static, Shell>, modifiers: Modifiers) {
    for press in 0..12 {
        h.key_press_modifiers(modifiers, Key::Tab);
        settle(h);
        let (name, inside) = focus(h);
        assert!(inside, "Tab {press} ({modifiers:?}) went to {name:?}");
    }
}

fn keeps_the_keyboard(size: Vec2) {
    let mut h = open_note(size);
    walk(&mut h, Modifiers::NONE);
    walk(&mut h, Modifiers::SHIFT);
    for (modifiers, key) in [(Modifiers::COMMAND, Key::K), (Modifiers::NONE, Key::Slash)] {
        h.key_press_modifiers(modifiers, key);
        settle(&mut h);
        walk(&mut h, Modifiers::NONE);
    }
    h.get_by_role_and_label(Role::Dialog, TITLE);
}

/// Neither the shortcut nor a press where its title bar chip stands opens Ask Lucid over the note.
fn nothing_opens_over_it(size: Vec2) {
    let mut h = open_note(size);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::L);
    settle(&mut h);
    assert_ne!(h.state().floating(), Some(AreaId::AskLucid), "shortcut");
    h.get_by_label("Ask Lucid").click();
    settle(&mut h);
    assert_ne!(h.state().floating(), Some(AreaId::AskLucid), "chip");
}

#[test]
fn risk_note_keeps_the_keyboard_narrow() {
    keeps_the_keyboard(vec2(MIN_SIZE[0], MIN_SIZE[1]));
}

#[test]
fn risk_note_keeps_the_keyboard_wide() {
    keeps_the_keyboard(vec2(1320.0, 860.0));
}

#[test]
fn nothing_opens_over_the_risk_note_narrow() {
    nothing_opens_over_it(vec2(MIN_SIZE[0], MIN_SIZE[1]));
}

#[test]
fn nothing_opens_over_the_risk_note_wide() {
    nothing_opens_over_it(vec2(1320.0, 860.0));
}
