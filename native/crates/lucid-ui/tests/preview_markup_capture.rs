// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Stills of the markup layer and its tools.

mod preview_fake;

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::kittest::Queryable;
use preview_fake::{click, open, stills_over};

#[test]
fn stills_of_a_drawn_rectangle_and_the_tools() {
    stills_over(
        "APPC-098",
        |h| {
            open(h, "/home/n/project/chart.png");
            click(h, "More preview actions");
            click(h, "Markup tools");
            click(h, "Rectangle");
            let at = h.get_by_role(Role::Image).rect().min;
            let (from, to) = (at + vec2(40.0, 30.0), at + vec2(220.0, 150.0));
            h.drag_at(from);
            h.run_steps(2);
            h.hover_at(to);
            h.run_steps(2);
            h.drop_at(to);
        },
        |h| {
            click(h, "More preview actions");
            click(h, "Markup tools");
        },
    );
}
