// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ask Lucid's float against the rest of the window: a dialog that opens over him is above him,
//! whichever it is; opened over a dialog, he is above it; and he takes the keys when he opens.

use egui::accesskit::Role;
use egui::{Id, Key, Modifiers, Order, Vec2, ViewportEvent, ViewportId};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use lucid_ui::areas::ask_lucid::attach::{PLUS_LABEL, POLICY_PATH};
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
                .position(|l| l.order >= Order::Foreground && l.id == id)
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

/// Allows attachments, so the "+" shows.
#[derive(Debug)]
struct Allows;

impl Engine for Allows {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if call.path == POLICY_PATH {
            reply(Ok(
                r#"{"ok":true,"data":{"enabled":true,"files":10,"bytes":26214400,"retentionDays":7}}"#
                    .to_owned(),
            ));
        }
    }
    fn is_running(&self) -> bool {
        true
    }
}

/// His "+" (the composer has one of the same name).
fn press_plus(h: &mut Harness<'static, Shell>) {
    let all: Vec<_> = h
        .query_all_by_label(PLUS_LABEL)
        .map(|n| n.rect().center())
        .collect();
    let at = all
        .into_iter()
        .find(|at| {
            let layer = h.ctx.layer_id_at(*at);
            layer.is_some_and(|l| l.id == Id::unique("lucid-float"))
        })
        .expect("his +");
    for pressed in [true, false] {
        h.event(egui::Event::PointerMoved(at));
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    h.run_steps(4);
}

/// Real presses: a menu he opens lies over him, docked right, docked at the bottom and floating.
#[test]
fn his_menus_open_over_him_in_every_place() {
    for size in [MIN_SIZE, START_SIZE] {
        for place in ["Dock right", "Dock bottom", "Float"] {
            let mut h = Harness::builder()
                .with_size(Vec2::from(size))
                .build_ui_state(
                    |ui, shell: &mut Shell| shell.ui(ui),
                    Shell::new(Box::new(Allows)),
                );
            h.run_steps(4);
            ask_lucid(&mut h);
            h.get_by_label(place).click();
            h.run_steps(6);

            press_plus(&mut h);
            let items: Vec<_> = h
                .query_all_by_label("Knowledge")
                .map(|n| n.rect().center())
                .collect();
            let item = items
                .into_iter()
                .find(|at| {
                    let layer = h.ctx.layer_id_at(*at);
                    layer.is_some_and(|l| l.id == Id::unique("ask-lucid-plus"))
                })
                .unwrap_or_else(|| panic!("his menu is behind him: {place} {size:?}"));
            let top = h.ctx.layer_id_at(item).map(|l| l.id);
            assert_eq!(top, Some(Id::unique("ask-lucid-plus")), "{place} {size:?}");
            // Shut it and open it again: the second time it is as much in front.
            press_plus(&mut h);
            press_plus(&mut h);
            let top = h.ctx.layer_id_at(item).map(|l| l.id);
            assert_eq!(
                top,
                Some(Id::unique("ask-lucid-plus")),
                "again {place} {size:?}"
            );
            press_plus(&mut h);

            // The right-click menu of his box: "Select all", then what is typed replaces the text.
            let typed = |h: &mut Harness<'static, Shell>, text: &str| {
                h.event(egui::Event::Text(text.to_owned()));
                h.run_steps(3);
            };
            h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
                .click();
            h.run_steps(3);
            typed(&mut h, "how");
            h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
                .click_secondary();
            h.run_steps(4);
            h.get_by_label_contains("Select all").click();
            h.run_steps(4);
            typed(&mut h, "x");
            let value = h
                .get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
                .value();
            assert_eq!(value.as_deref(), Some("x"), "{place} {size:?}");
        }
    }
}

/// Docked right in the smallest window, the chat beside him keeps a message box one can type in, and
/// his own name and status line are whole.
#[test]
fn docked_right_he_leaves_the_chat_its_message_box() {
    let mut h = open(MIN_SIZE);
    ask_lucid(&mut h);
    h.get_by_label("Dock right").click();
    h.run_steps(6);
    let composer = h
        .get_by_role_and_label(Role::MultilineTextInput, "Message the agent")
        .rect();
    assert!(composer.width() >= 250.0, "{composer:?}");
    let title = h
        .query_all_by_label("Ask Lucid")
        .map(|n| n.rect())
        .find(|r| r.left() > composer.right() && r.height() < 24.0);
    assert!(title.is_some_and(|r| r.width() > 60.0), "{title:?}");
    // Docked elsewhere, the sessions panel he put away is back.
    assert!(
        h.query_by_label("Export or import session history")
            .is_none()
    );
    h.get_by_label("Dock bottom").click();
    h.run_steps(6);
    assert!(
        h.query_by_label("Export or import session history")
            .is_some()
    );
}

/// One Escape shuts what is in front: the right-click menu of his box, not him with it.
#[test]
fn escape_shuts_his_menu_and_leaves_him() {
    for size in [MIN_SIZE, START_SIZE] {
        for place in ["Dock right", "Dock bottom", "Float"] {
            let mut h = open(size);
            ask_lucid(&mut h);
            h.get_by_label(place).click();
            h.run_steps(6);
            h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
                .click();
            h.run_steps(3);
            h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
                .click_secondary();
            h.run_steps(4);
            assert!(h.query_by_label_contains("Select all").is_some());
            h.key_press(Key::Escape);
            h.run_steps(4);
            assert!(
                h.query_by_label_contains("Select all").is_none(),
                "{place} {size:?}: the menu stays"
            );
            assert!(
                h.query_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
                    .is_some(),
                "{place} {size:?}: he closed too"
            );
        }
    }
}

/// A dialog opened over him floating shuts on Escape, though he lies on top of it.
#[test]
fn escape_shuts_a_dialog_under_him() {
    for size in [MIN_SIZE, START_SIZE] {
        for area in [AreaId::Providers, AreaId::Settings, AreaId::Vault] {
            let mut h = open(size);
            ask_lucid(&mut h);
            h.get_by_label("Float").click();
            h.run_steps(6);
            h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
                .click();
            h.run_steps(3);
            let nav = h.state().nav().open(area);
            h.state_mut().set_nav(nav);
            h.run_steps(8);
            // As many as he and the dialog are.
            for _ in 0..2 {
                h.key_press(Key::Escape);
                h.run_steps(6);
            }
            assert_eq!(h.state().nav().overlay(), None, "{area:?} {size:?}");
        }
    }
}
