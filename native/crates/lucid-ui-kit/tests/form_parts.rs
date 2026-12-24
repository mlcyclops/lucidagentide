// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The settings form parts under real input: what a press does, what a screen reader is told, and
//! that long words stay inside the width they were given.

use egui::accesskit::{Role, Toggled};
use egui::{Ui, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui_kit::look::enable;
use lucid_ui_kit::parts::form::{Span, check, choice, note_link, select, toggle};
use lucid_ui_kit::parts::{Button, NoteTone, section};
use lucid_ui_kit::theme::{apply, lucid_dark};

const LONG: &str = "A choice whose words are far longer than the narrow picker they are shown in";

fn harness<'a, S: 'a>(state: S, draw: impl Fn(&mut Ui, &mut S) + 'a) -> Harness<'a, S> {
    let mut h = Harness::builder()
        .with_size(Vec2::new(420.0, 240.0))
        .build_ui_state(
            move |ui, s: &mut S| {
                apply(ui.ctx(), lucid_dark());
                draw(ui, s);
            },
            state,
        );
    enable(&h.ctx);
    h.run();
    h
}

fn toggled<S>(h: &Harness<'_, S>, role: Role, name: &str) -> bool {
    h.get_by_role_and_label(role, name)
        .accesskit_node()
        .toggled()
        == Some(Toggled::True)
}

#[test]
fn a_press_on_the_words_of_a_switch_turns_it() {
    let mut h = harness((false, false), |ui, (a, b)| {
        toggle(ui, a, "CUI lockdown", &[Span::T(" - only gov models")]);
        check(ui, b, "External", "This endpoint is on the public internet");
    });
    assert!(!toggled(&h, Role::CheckBox, "CUI lockdown"));
    h.get_by_label_contains("only gov models").click();
    h.run();
    assert_eq!(*h.state(), (true, false));
    assert!(toggled(&h, Role::CheckBox, "CUI lockdown"));
    // The keyboard does the same.
    h.get_by_role_and_label(Role::CheckBox, "External").focus();
    h.key_press(egui::Key::Space);
    h.run();
    assert_eq!(*h.state(), (true, true));
}

#[test]
fn a_choice_is_a_radio_button_and_reports_the_press() {
    let mut h = harness(0_usize, |ui, at| {
        for (i, name) in ["Local", "Cloud"].iter().enumerate() {
            if choice(ui, *at == i, name, &[]).clicked() {
                *at = i;
            }
        }
    });
    assert!(toggled(&h, Role::RadioButton, "Local"));
    h.get_by_role_and_label(Role::RadioButton, "Cloud").click();
    h.run();
    assert_eq!(*h.state(), 1);
    assert!(!toggled(&h, Role::RadioButton, "Local"));
}

#[test]
fn a_select_keeps_its_width_with_a_long_choice() {
    let mut h = harness((), |ui, ()| {
        let out = select(ui, "pick", 140.0, LONG, |_| ());
        ui.ctx()
            .accesskit_node_builder(out.response.id, |n| n.set_label("Auth"));
    });
    h.run();
    let w = h.get_by_role(Role::ComboBox).rect().width();
    assert!((w - 140.0).abs() <= 1.0, "{w}");
}

#[test]
fn the_link_of_a_note_and_a_button_without_words_are_named_and_pressed() {
    let mut h = harness((false, false), |ui, (link, bin)| {
        let words = [Span::T("Keys stay on this machine.")];
        *link |= note_link(ui, NoteTone::Plain, "info", &words, "Open the guide").clicked();
        let trash = Button::new("Remove this account").icon("trash");
        *bin |= ui.add(trash.glyph(egui::vec2(6.0, 3.0))).clicked();
    });
    h.get_by_role_and_label(Role::Button, "Open the guide")
        .click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Remove this account")
        .click();
    h.run();
    assert_eq!(*h.state(), (true, true));
}

#[test]
fn a_sections_name_carries_its_count() {
    let mut h = harness(false, |ui, open| {
        section(ui, "Gov datasets", "1/2 selected", open, |ui| {
            ui.label("inside");
        });
    });
    assert!(h.query_by_label("inside").is_none());
    h.get_by_role_and_label(Role::Button, "Gov datasets 1/2 selected")
        .click();
    h.run();
    h.get_by_label("inside");
}
