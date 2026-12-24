// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A double click and two Enters on a row's button, for the lists that close up when a row leaves.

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

/// Enter on the focused button, then Enter again once the list has been drawn anew.
pub(crate) fn enter_twice<S>(h: &mut Harness<'_, S>) {
    for _ in 0..2 {
        h.key_press(Key::Enter);
        h.run_steps(3);
    }
}

/// A double click, then two Enters, on the first button named `label`: each pair is one press. `taken`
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
    enter_twice(h);
    assert_eq!(taken(h) - before, 2, "{label}: Enter twice");
}
