// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The side columns fold by the window's logical width: text zoom narrows it like a small window.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::NoEngine;
use lucid_ui::shell::{MIN_SIZE, Shell};

/// The smallest window at `steps` of text zoom above 100%.
fn smallest_window(steps: u8) -> Harness<'static, Shell> {
    let shell = Shell::new(Box::new(NoEngine));
    let mut h = Harness::builder()
        .with_size(egui::Vec2::from(MIN_SIZE))
        .build_ui_state(
            |ui, shell: &mut Shell| {
                ui.ctx().set_zoom_factor(shell.scale());
                shell.ui(ui);
            },
            shell,
        );
    h.run_steps(4);
    for _ in 0..steps {
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Plus);
        h.run_steps(4);
    }
    // The harness keeps its size in points; the window keeps its size in pixels.
    let scale = h.state_mut().scale();
    h.set_size(egui::Vec2::from(MIN_SIZE) / scale);
    h.run_steps(6);
    h
}

fn sessions_shown(h: &Harness<'_, Shell>) -> bool {
    h.query_by_label("Resize sessions panel").is_some()
}

fn message_box_width(h: &Harness<'_, Shell>) -> f32 {
    h.get_by_role(Role::MultilineTextInput).rect().width()
}

#[test]
fn text_zoom_folds_the_side_columns_so_the_chat_stays_readable() {
    let h = smallest_window(5);
    assert!(!sessions_shown(&h));
    let w = message_box_width(&h);
    // The column around it is wider still: 26 points of margin a side.
    assert!(w >= 280.0, "message box {w} wide");
    let search = h.get_by_role_and_label(Role::Button, "Search LUCID");
    assert!(h.ctx.content_rect().contains_rect(search.rect()));
}

#[test]
fn the_smallest_window_keeps_its_columns_at_100_percent() {
    let h = smallest_window(0);
    assert!(sessions_shown(&h));
}

#[test]
fn folded_sessions_open_on_request_and_come_back_after_zooming_out() {
    let mut h = smallest_window(5);
    h.get_by_role_and_label(Role::Button, "LUCID").click();
    h.run_steps(4);
    assert!(sessions_shown(&h));
    h.get_by_role_and_label(Role::Button, "LUCID").click();
    h.run_steps(4);
    assert!(!sessions_shown(&h));
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num0);
    h.run_steps(2);
    h.set_size(egui::Vec2::from(MIN_SIZE) / 1.08);
    h.run_steps(6);
    assert!(sessions_shown(&h));
}

/// The narrow window has one rule: zoom and Ask Lucid at the right both put the sessions away, and
/// they come back when neither does.
#[test]
fn ask_lucid_and_zoom_fold_the_sessions_by_one_rule() {
    let mut h = smallest_window(0);
    h.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::L,
    );
    h.run_steps(6);
    h.get_by_label("Dock right").click();
    h.run_steps(6);
    assert!(!sessions_shown(&h), "docked right in the smallest window");

    while h.state_mut().scale() < 1.49 {
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Plus);
        h.run_steps(4);
    }
    let scale = h.state_mut().scale();
    h.set_size(egui::Vec2::from(MIN_SIZE) / scale);
    h.run_steps(6);
    assert!(!sessions_shown(&h), "zoomed, docked right");
    let screen = h.ctx.content_rect();
    let composer = h
        .get_by_role_and_label(Role::MultilineTextInput, "Message the agent")
        .rect();
    assert!(screen.contains_rect(composer), "{composer:?} in {screen:?}");
    h.get_by_label("Dock bottom").click();
    h.run_steps(6);
    assert!(!sessions_shown(&h), "still zoomed");

    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num0);
    h.run_steps(2);
    h.set_size(egui::Vec2::from(MIN_SIZE));
    h.run_steps(6);
    assert!(sessions_shown(&h), "both reasons gone");
}
