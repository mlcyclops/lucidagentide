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
        for _ in 0..25 {
            click(h, "+");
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
