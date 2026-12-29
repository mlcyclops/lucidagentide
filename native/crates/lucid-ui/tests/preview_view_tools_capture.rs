// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Stills of the Preview panel's device viewports, pan and overflow menu.

mod preview_fake;

use egui_kittest::kittest::Queryable;
use preview_fake::{click, open, stills, stills_over};

#[test]
fn stills_of_a_phone_viewport() {
    stills("APPC-009", |h| {
        open(h, "/home/n/project/agent.md");
        h.get_by_label_contains("Device").click();
        h.run_steps(4);
        h.get_by_label_contains("390\u{d7}844").click();
    });
}

#[test]
fn stills_of_pan_mode() {
    stills("APPB-533", |h| {
        open(h, "/home/n/project/chart.png");
        // Ctrl+wheel: a narrow panel has no "+" (`@container (max-width: 560px)`).
        let middle = h.ctx.content_rect().center();
        h.hover_at(middle);
        for _ in 0..25 {
            h.input_mut().events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0.0, 1.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::CTRL,
            });
            h.run_steps(1);
        }
        click(h, "Pan");
    });
}

#[test]
fn stills_of_the_overflow_menu() {
    stills_over(
        "APPB-494",
        |h| open(h, "/home/n/project/agent.md"),
        |h| click(h, "More preview actions"),
    );
}
