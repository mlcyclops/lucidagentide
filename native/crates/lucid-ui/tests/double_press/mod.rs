// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A double click and a held Enter on a row's button, for the lists that close up when a row leaves.

#![allow(dead_code, reason = "each test file uses a different part")]

use egui::{Key, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

/// Two clicks at `at` within egui's double-click time, whatever the harness's own step length is (egui
/// sees no double click between frames a quarter of a second apart).
pub(crate) fn double_click<S>(h: &mut Harness<'_, S>, at: Pos2) {
    let mut now = h.ctx.input(|i| i.time);
    for _ in 0..2 {
        for part in 0..4 {
            match part {
                0 => h.hover_at(at),
                1 => h.drag_at(at),
                2 => h.drop_at(at),
                _ => {}
            }
            now += 1.0 / 60.0;
            h.input_mut().time = Some(now);
            h.step();
        }
    }
    h.input_mut().time = None;
    h.run_steps(3);
}

/// Enter held down on the focused button: the press, then the key's own repeats while the list is drawn
/// anew, then the key is let go.
pub(crate) fn enter_held<S>(h: &mut Harness<'_, S>) {
    h.key_down(Key::Enter);
    h.run_steps(3);
    for _ in 0..2 {
        enter_repeat(h);
        h.run_steps(3);
    }
    h.key_up(Key::Enter);
    h.run_steps(3);
}

/// A double click, then a held Enter, on the first button named `label`: each is one press. `taken`
/// counts what the presses took out of the list.
pub(crate) fn one_each<S>(
    h: &mut Harness<'static, S>,
    label: &str,
    taken: impl Fn(&Harness<'static, S>) -> usize,
) {
    let before = taken(h);
    h.query_all_by_label(label)
        .next()
        .unwrap_or_else(|| panic!("no {label}"))
        .scroll_to_me();
    h.run_steps(4);
    let at = h.query_all_by_label(label).next().expect(label).rect();
    double_click(h, at.center());
    assert_eq!(taken(h) - before, 1, "{label}: a double click");
    // Away from the buttons, so no tooltip lies on the one that moved up.
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_steps(3);
    h.query_all_by_label(label)
        .next()
        .unwrap_or_else(|| panic!("no second {label}"))
        .focus();
    h.run_steps(3);
    enter_held(h);
    assert_eq!(taken(h) - before, 2, "{label}: Enter held");
}

/// One repeat of Enter, as a key that is still held down sends it. egui tells a repeat by the key being
/// down already, so the press before it is `key_down`, not `key_press`.
pub(crate) fn enter_repeat<S>(h: &Harness<'_, S>) {
    h.event(egui::Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: true,
        modifiers: egui::Modifiers::default(),
    });
}
