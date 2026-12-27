// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `egui_kittest` checks of the widgets through the accesskit tree.

use egui::accesskit::Role;
use egui::{Key, Rect, TextStyle, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::palette_rank::Rankable;
use super::{
    CommandPalette, icon_button, one_line_label, secret_field_hint, text_field, text_field_hint,
};

#[test]
fn icon_button_exposes_its_name_in_the_accesskit_tree() {
    let mut h = Harness::new_ui(|ui| {
        icon_button(ui, "+", "New session|Start a fresh conversation");
    });
    h.run();
    assert!(
        h.query_by_label("New session").is_some(),
        "the tip title is the accessible name"
    );
    assert!(h.query_by_label("+").is_none(), "the glyph is not the name");
}

const LONG: &str = "A rather long session title that cannot possibly fit in eighty points";

#[test]
fn one_line_label_does_not_wrap_and_elides() {
    let mut h = Harness::builder()
        .with_size(vec2(80.0, 200.0))
        .build_ui_state(
            |ui, st: &mut (Rect, f32, f32)| {
                let row = ui.text_style_height(&TextStyle::Body);
                let full = ui.fonts_mut(|f| {
                    f.layout_no_wrap(
                        LONG.to_owned(),
                        TextStyle::Body.resolve(ui.style()),
                        egui::Color32::WHITE,
                    )
                    .size()
                    .x
                });
                *st = (one_line_label(ui, LONG).rect, row, full);
            },
            (Rect::NOTHING, 0.0, 0.0),
        );
    h.run();
    let (rect, row, full) = *h.state();
    assert!(
        rect.height() <= row + 0.5,
        "one row: {} vs {row}",
        rect.height()
    );
    assert!(
        rect.width() <= 80.0 && full > rect.width(),
        "elided: {} of {full}",
        rect.width()
    );
}

#[test]
fn text_field_context_menu_opens_on_secondary_click() {
    let mut h = Harness::new_ui_state(
        |ui, value: &mut String| {
            text_field(ui, value, "Session name");
        },
        "hello".to_owned(),
    );
    h.run();
    assert!(h.query_by_label("Cut Ctrl+X").is_none());
    h.get_by_role(Role::TextInput).click_secondary();
    h.run();
    // A menu button reads its label then its shortcut.
    for item in [
        "Cut Ctrl+X",
        "Copy Ctrl+C",
        "Paste Ctrl+V",
        "Select all Ctrl+A",
    ] {
        assert!(h.query_by_label(item).is_some(), "menu lists {item}");
    }
}

struct Act(&'static str, Option<&'static str>, Option<&'static str>);

impl Rankable for Act {
    fn title(&self) -> &str {
        self.0
    }
    fn hint(&self) -> Option<&str> {
        self.1
    }
    fn keywords(&self) -> Option<&str> {
        self.2
    }
}

const ACTS: &[Act] = &[
    Act("Open Security panel", Some("panel"), None),
    Act(
        "Settings: Theme",
        Some("Appearance"),
        Some("light and dark/theme/dark/light/color"),
    ),
    Act(
        "Security",
        Some("view"),
        Some("Findings, quarantine & approvals"),
    ),
    Act("New session", None, None),
];

#[test]
fn command_palette_filters_and_enter_selects() {
    let mut pal = CommandPalette::default();
    pal.open();
    let mut h = Harness::builder()
        .with_size(vec2(800.0, 600.0))
        .build_ui_state(
            |ui, (pal, picked): &mut (CommandPalette, Option<&'static str>)| {
                if let Some(a) = pal.show(ui.ctx(), crate::theme::lucid_dark(), ACTS) {
                    *picked = Some(a.0);
                }
            },
            (pal, None),
        );
    h.run();
    h.get_by_role(Role::TextInput).type_text("quarantine");
    h.run();
    assert!(
        h.query_by_label("Open Security panel").is_none(),
        "filtered out"
    );
    h.key_press(Key::Enter);
    h.run();
    let (pal, picked) = h.state();
    assert_eq!(*picked, Some("Security"));
    assert!(!pal.is_open());
}

/// Enter after typing picks the best match, even with the pointer resting over another row
/// (only a moving pointer selects, as the TS `mousemove`).
#[test]
fn command_palette_resting_pointer_does_not_steal_selection() {
    let pick = |hover: bool| {
        let mut pal = CommandPalette::default();
        pal.open();
        let mut h = Harness::builder()
            .with_size(vec2(800.0, 600.0))
            .build_ui_state(
                |ui, (pal, picked): &mut (CommandPalette, Option<&'static str>)| {
                    if let Some(a) = pal.show(ui.ctx(), crate::theme::lucid_dark(), ACTS) {
                        *picked = Some(a.0);
                    }
                },
                (pal, None),
            );
        h.run();
        if hover {
            h.get_by_label_contains("New session").hover();
            h.run();
        }
        h.get_by_role(Role::TextInput).type_text("se");
        h.run();
        h.key_press(Key::Enter);
        h.run();
        h.state().1
    };
    assert_eq!(pick(true), pick(false));
    assert!(pick(false).is_some());
}

#[test]
fn command_palette_search_and_secret_field_a11y() {
    let mut pal = CommandPalette::default();
    pal.open();
    let mut h = Harness::builder()
        .with_size(vec2(800.0, 600.0))
        .build_ui_state(
            |ui, pal: &mut CommandPalette| {
                pal.show(ui.ctx(), crate::theme::lucid_dark(), ACTS);
            },
            pal,
        );
    h.run();
    h.get_by_role_and_label(
        Role::TextInput,
        "Search views, settings, sessions, agents and commands",
    );
}

/// A wiped secret cannot be brought back with Ctrl+Z.
#[test]
fn secret_field_keeps_no_undo_history() {
    let mut h = Harness::new_ui_state(
        |ui, value: &mut String| {
            super::secret_field(ui, value, "Passphrase");
        },
        String::new(),
    );
    h.run();
    h.get_by_role(Role::PasswordInput).type_text("hunter2");
    h.run();
    h.state_mut().clear();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().as_str(), "");
}

#[test]
fn toasts_carry_alert_or_status_roles() {
    use super::{ToastOpts, ToastStack, ToastTone};
    let palette = crate::theme::palettes().first().unwrap();
    for (tone, role) in [
        (ToastTone::Danger, Role::Alert),
        (ToastTone::Warn, Role::Alert),
        (ToastTone::Ok, Role::Status),
        (ToastTone::Info, Role::Status),
    ] {
        let mut stack = ToastStack::default();
        stack.push(ToastOpts::new("Heads up", "").tone(tone));
        let mut h = Harness::builder()
            .with_size(vec2(800.0, 600.0))
            .build_ui_state(|ui, s: &mut ToastStack| s.show(ui.ctx(), palette), stack);
        h.run();
        h.get_by_role_and_label(role, "Heads up");
    }
}

#[test]
fn hint_fields_keep_their_name_and_menu() {
    let mut h = Harness::new_ui_state(
        |ui, v: &mut (String, String)| {
            text_field_hint(ui, &mut v.0, "Job name", "e.g. nightly backup");
            secret_field_hint(ui, &mut v.1, "API key", "sk-...");
        },
        (String::new(), "hunter2".to_owned()),
    );
    h.run();
    h.get_by_label("Job name");
    h.get_by_label("API key").click_secondary();
    h.run();
    assert!(h.query_by_label("Paste Ctrl+V").is_some(), "menu kept");
}
