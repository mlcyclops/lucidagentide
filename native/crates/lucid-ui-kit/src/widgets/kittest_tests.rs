// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `egui_kittest` checks of the widgets through the accesskit tree.

use egui::accesskit::Role;
use egui::{Key, Rect, TextStyle, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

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

/// The press on a row takes the focus off the field, and an unfocused `TextEdit` drops its
/// selection: Cut must still find it.
#[test]
fn text_field_menu_cuts_the_selection() {
    let mut h = Harness::new_ui_state(
        |ui, value: &mut String| {
            text_field(ui, value, "Session name");
        },
        "hello".to_owned(),
    );
    h.run();
    h.get_by_role(Role::TextInput).focus();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run();
    h.get_by_role(Role::TextInput).click_secondary();
    h.run();
    h.get_by_label("Cut Ctrl+X").click();
    h.step();
    let cut = h.output().platform_output.commands.clone();
    assert_eq!(cut, [egui::OutputCommand::CopyText("hello".to_owned())]);
    assert_eq!(h.state(), "");
}

/// Both ways a secret field gets its menu: the kit's field, and a caller's own `TextEdit`.
#[test]
fn a_secret_fields_menu_keeps_cut_and_copy_off() {
    let own = |ui: &mut egui::Ui, value: &mut String| {
        let name = ui.label("Passphrase");
        let resp = ui.add(egui::TextEdit::singleline(value).password(true));
        super::secret_clipboard_menu(&mut resp.labelled_by(name.id), value);
    };
    let kit = |ui: &mut egui::Ui, value: &mut String| {
        super::secret_field(ui, value, "Passphrase");
    };
    let fields: [fn(&mut egui::Ui, &mut String); 2] = [own, kit];
    for field in fields {
        let mut h = Harness::new_ui_state(field, "hunter2".to_owned());
        h.run();
        h.get_by_role(Role::PasswordInput).focus();
        h.run();
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
        h.run();
        h.get_by_role(Role::PasswordInput).click_secondary();
        h.run();
        assert!(h.get_by_label("Cut Ctrl+X").accesskit_node().is_disabled());
        assert!(h.get_by_label("Copy Ctrl+C").accesskit_node().is_disabled());
        assert!(
            !h.get_by_label("Paste Ctrl+V")
                .accesskit_node()
                .is_disabled()
        );
    }
}

/// A dialog whose text is taller than the window keeps its button in view and pressable.
#[test]
fn a_tall_dialogs_button_stays_in_the_window() {
    for height in [600.0_f32, 860.0] {
        let mut h = Harness::builder()
            .with_size(egui::vec2(940.0, height))
            .build_ui_state(
                |ui, pressed: &mut u32| {
                    let mut open = true;
                    crate::parts::Dialog::new(egui::Id::unique("tall"), "Tall").show(
                        ui.ctx(),
                        &mut open,
                        |ui| {
                            for n in 0..60 {
                                ui.label(format!("line {n}"));
                            }
                            let button = crate::parts::Button::new("Go on");
                            if crate::parts::dialog_actions(ui, [button]).is_some() {
                                *pressed += 1;
                            }
                        },
                    );
                },
                0,
            );
        h.run();
        let at = h.get_by_label("Go on").rect();
        assert!(at.bottom() <= height, "{height}: {at:?}");
        h.get_by_label("Go on").click();
        h.run();
        assert_eq!(*h.state(), 1, "{height}");
    }
}

/// A press beside the pinned button does not reach what lies under it, and a field the keyboard walks to is not
/// left behind the row.
#[test]
fn a_pinned_dialog_row_covers_what_is_under_it() {
    #[derive(Default)]
    struct Seen {
        under: u32,
        fields: Vec<String>,
    }
    let mut h = Harness::builder()
        .with_size(egui::vec2(940.0, 600.0))
        // The fields are bare: what is measured here is where they are, not their names.
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, seen: &mut Seen| {
                let mut open = true;
                crate::parts::Dialog::new(egui::Id::unique("covered"), "Covered").show(
                    ui.ctx(),
                    &mut open,
                    |ui| {
                        seen.fields.resize(40, String::new());
                        for (n, value) in seen.fields.iter_mut().enumerate() {
                            let row = ui.add_sized(
                                [ui.available_width(), 22.0],
                                egui::TextEdit::singleline(value).id(egui::Id::unique(("f", n))),
                            );
                            seen.under += u32::from(row.clicked());
                        }
                        let button = crate::parts::Button::new("Go on");
                        crate::parts::dialog_actions(ui, [button]);
                    },
                );
            },
            Seen::default(),
        );
    h.run();
    let button = h.get_by_label("Go on").rect();
    let beside = egui::pos2(button.left() - 60.0, button.center().y);
    h.event(egui::Event::PointerMoved(beside));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: beside,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run();
    assert_eq!(h.state().under, 0, "the field under the row took the press");

    for n in 0..30 {
        h.key_press(Key::Tab);
        h.run();
        let top = h.get_by_label("Go on").rect().top();
        let Some(focused) = h.ctx.memory(egui::Memory::focused) else {
            continue;
        };
        let at = h.ctx.read_response(focused).expect("focused control").rect;
        if at.height() < 24.0 {
            assert!(
                at.bottom() <= top,
                "tab {n}: {at:?} behind the row at {top}"
            );
        }
    }
}

/// Toasts keep left of the room a side panel takes, and stay in a window too narrow for that.
#[test]
fn toasts_stand_left_of_the_right_inset() {
    for (inset, right_of_toast) in [(0.0_f32, 1320.0_f32), (500.0, 820.0), (1200.0, 372.0)] {
        let mut h = Harness::builder()
            .with_size(egui::vec2(1320.0, 860.0))
            .build_ui_state(
                move |ui, stack: &mut super::ToastStack| {
                    stack.set_right_inset(inset);
                    stack.show(ui.ctx(), crate::theme::lucid_dark());
                },
                super::ToastStack::default(),
            );
        h.state_mut()
            .push(super::ToastOpts::new("Saved", "Done.").timeout(0.0));
        h.run_steps(30);
        let close = h.get_by_label("Dismiss notification").rect();
        assert!(close.left() >= 0.0, "{inset}: {close:?}");
        assert!(close.right() <= right_of_toast, "{inset}: {close:?}");
        assert!(close.right() > right_of_toast - 60.0, "{inset}: {close:?}");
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

/// A form that shows one record, then none, then another.
struct Form {
    shown: bool,
    name: String,
}

fn click_field(h: &mut Harness<'_, Form>) {
    let at = h.get_by_role(Role::TextInput).rect().center();
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
}

/// The form with "first job" typed into it, a key a frame.
fn form() -> Harness<'static, Form> {
    let mut h = Harness::new_ui_state(
        |ui, f: &mut Form| {
            ui.label("Job");
            if f.shown {
                text_field(ui, &mut f.name, "Name");
            }
        },
        Form {
            shown: true,
            name: String::new(),
        },
    );
    h.run();
    click_field(&mut h);
    for c in "first job".chars() {
        h.event(egui::Event::Text(c.to_string()));
        h.step();
    }
    h
}

fn undo(h: &mut Harness<'_, Form>) {
    click_field(h);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.step();
    h.step();
}

/// Ctrl+Z in a form that was closed and shows another record now does not bring the old text.
#[test]
fn undo_does_not_reach_into_the_record_shown_before() {
    let mut h = form();
    h.state_mut().shown = false;
    h.run_steps(5);
    h.state_mut().shown = true;
    h.state_mut().name = "second job".to_owned();
    h.run_steps(5);
    for _ in 0..3 {
        undo(&mut h);
        assert_eq!(h.state().name, "second job");
    }
}

/// In a field that stayed on the screen it still works.
#[test]
fn undo_works_in_a_field_that_stayed() {
    let mut h = form();
    undo(&mut h);
    assert_ne!(h.state().name, "first job");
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
