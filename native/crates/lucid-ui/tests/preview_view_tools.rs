// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Preview panel's device viewports, pan, Browse and overflow menu.

mod preview_fake;

use egui::accesskit::Role;
use egui::{Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use preview_fake::{State, agent, click, harness, has, open};

/// The size of the drawn picture.
fn picture(h: &Harness<'static, State>) -> Vec2 {
    h.get_by_role(Role::Image).rect().size()
}

fn pick_device(h: &mut Harness<'static, State>, button: &str, row: &str) {
    h.get_by_label_contains(button).click();
    h.run_steps(4);
    // The row's name carries its size; the button shows the device's label alone.
    h.get_by_label_contains(row).click();
    h.run_steps(4);
}

/// The scale the fit rule gives a `device` frame in a room the harness cannot name exactly: the
/// picture is 360 wide, so its drawn width over 360 is the frame's scale.
fn scale(h: &Harness<'static, State>) -> f32 {
    picture(h).x / 360.0
}

#[test]
fn a_phone_viewport_fit_scales_the_page_and_names_itself_on_the_button() {
    let mut h = harness();
    open(&mut h, "/tmp/chart.png");
    assert!((picture(&h) - vec2(360.0, 220.0)).length() < 1.0);
    pick_device(&mut h, "Device", "390\u{d7}844");
    assert!(h.query_by_label("Phone (Portrait)").is_some());
    // 844 px of phone in less than 800 of panel: fitted, and the picture with it.
    let fitted = scale(&h);
    assert!(fitted > 0.5 && fitted < 0.95, "{fitted}");

    // The picked zoom goes on top of the fit, and reads as picked.
    click(&mut h, "+");
    assert!(has(&h, "110%"));
    assert!((scale(&h) - fitted * 1.1).abs() < 0.02, "{}", scale(&h));

    pick_device(&mut h, "Phone (Portrait)", "Desktop (fit to panel)");
    assert!(h.query_by_label("Device").is_some());
    assert!(
        (picture(&h) - vec2(396.0, 242.0)).length() < 1.0,
        "{:?}",
        picture(&h)
    );
}

#[test]
fn a_device_applies_to_every_tab_and_wider_devices_fit_by_width() {
    let mut h = harness();
    open(&mut h, "/tmp/chart.png");
    agent(&mut h, "/tmp/chart.png");
    pick_device(&mut h, "Device", "1024\u{d7}768");
    let yours = scale(&h);
    assert!(yours < 1.0, "{yours}");
    click(&mut h, "Agent");
    assert!(h.query_by_label("Tablet (Landscape)").is_some());
    assert!((scale(&h) - yours).abs() < 0.01);
}

#[test]
fn the_device_menu_closes_on_escape_without_picking() {
    let mut h = harness();
    h.get_by_label_contains("Device").click();
    h.run_steps(4);
    assert!(has(&h, "844\u{d7}390"));
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(!has(&h, "844\u{d7}390"));
    assert!(h.query_by_label("Device").is_some());
}
