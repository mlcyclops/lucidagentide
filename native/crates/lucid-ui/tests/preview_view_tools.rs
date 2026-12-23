// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Preview panel's device viewports, pan, Browse and overflow menu.

mod preview_fake;

use egui::accesskit::Role;
use egui::{Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::{AreaId, FileDialog, FileDialogResult};
use preview_fake::{State, agent, click, harness, has, open, path_field};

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

/// The top left of the drawn picture, which moves as the view pans.
fn corner(h: &Harness<'static, State>) -> egui::Pos2 {
    h.get_by_role(Role::Image).rect().min
}

/// A picture zoomed well past a small panel.
fn zoomed() -> Harness<'static, State> {
    let mut h = preview_fake::harness_at("lucid-dark", preview_fake::NARROW);
    open(&mut h, "/tmp/chart.png");
    for _ in 0..25 {
        click(&mut h, "+");
    }
    h
}

fn drag(h: &mut Harness<'static, State>, from: egui::Pos2, by: Vec2) {
    h.hover_at(from);
    h.run_steps(2);
    h.drag_at(from);
    h.run_steps(2);
    h.hover_at(from + by);
    h.run_steps(2);
    h.drop_at(from + by);
    h.run_steps(3);
}

#[test]
fn pan_drags_and_arrows_move_the_view_and_stop_at_the_edge() {
    let mut h = zoomed();
    let start = corner(&h);
    click(&mut h, "Pan");
    assert!(h.query_by_label("Panning \u{b7} Esc").is_some());
    let grab = egui::pos2(260.0, 400.0);
    drag(&mut h, grab, vec2(-60.0, 0.0));
    assert!(
        (start.x - corner(&h).x - 60.0).abs() < 2.0,
        "{:?}",
        corner(&h)
    );

    // Past the edge it stays, and the way back has no dead zone.
    drag(&mut h, grab, vec2(400.0, 0.0));
    assert!(
        (corner(&h).x - start.x).abs() < 1.0,
        "{start:?} {:?} {:?}",
        corner(&h),
        picture(&h)
    );
    drag(&mut h, grab, vec2(-30.0, 0.0));
    assert!((start.x - corner(&h).x - 30.0).abs() < 2.0);

    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert!(
        (start.x - corner(&h).x - 70.0).abs() < 2.0,
        "{:?}",
        corner(&h)
    );
}

#[test]
fn escape_and_window_blur_leave_pan_mode() {
    let mut h = zoomed();
    click(&mut h, "Pan");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("Pan").is_some());
    assert!(h.get_by_label("Pan").is_focused());

    click(&mut h, "Pan");
    h.event(egui::Event::WindowFocused(false));
    h.run_steps(3);
    assert!(h.query_by_label("Pan").is_some());
}

#[test]
fn pan_needs_a_file_and_a_new_load_ends_it() {
    let mut h = harness();
    assert!(h.get_by_label("Pan").accesskit_node().is_disabled());
    open(&mut h, "https://example.com");
    assert!(h.get_by_label("Pan").accesskit_node().is_disabled());
    open(&mut h, "/tmp/chart.png");
    click(&mut h, "Pan");
    open(&mut h, "/tmp/mine.md");
    assert!(h.query_by_label("Pan").is_some());
}

#[test]
fn the_more_menu_closes_on_escape_outside_press_and_item() {
    let mut h = harness();
    let open_menu = |h: &mut Harness<'static, State>| {
        click(h, "More preview actions");
        assert!(has(h, "Browse workspace"));
    };
    open_menu(&mut h);
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(!has(&h, "Browse workspace"));
    assert!(h.get_by_label("More preview actions").is_focused());

    open_menu(&mut h);
    h.drag_at(egui::pos2(200.0, 600.0));
    h.drop_at(egui::pos2(200.0, 600.0));
    h.run_steps(4);
    assert!(!has(&h, "Browse workspace"));

    open_menu(&mut h);
    h.get_by_label_contains("Browse workspace").click();
    h.run_steps(4);
    assert!(!has(&h, "Browse workspace"));
}

/// Picks Browse and answers the dialog it asked for.
fn browse(h: &mut Harness<'static, State>, answer: FileDialogResult) -> FileDialog {
    click(h, "More preview actions");
    h.get_by_label_contains("Browse workspace").click();
    h.run_steps(4);
    let mut asked = h.state().requests.take_dialogs();
    assert_eq!(asked.len(), 1, "Browse asks for one dialog");
    let (ticket, dialog) = asked.remove(0);
    h.state().requests.deliver_dialog(ticket, answer);
    h.run_steps(4);
    dialog
}

#[test]
fn browse_opens_the_picked_file_on_yours() {
    let mut h = harness();
    agent(&mut h, "/tmp/agent.md");
    click(&mut h, "Agent");
    let picked = FileDialogResult::Picked("/tmp/mine.md".into());
    let FileDialog::PickFile { title, filters } = browse(&mut h, picked) else {
        panic!("not a file dialog");
    };
    assert_eq!(title, "Open a file to preview");
    let types: Vec<&[String]> = filters.iter().map(|f| f.extensions.as_slice()).collect();
    assert_eq!(
        types[0],
        [
            "html", "htm", "svg", "md", "png", "jpg", "jpeg", "gif", "pdf"
        ]
    );
    assert_eq!(types[1], ["*"]);
    assert!(has(&h, "Kept on the Yours tab."));
    assert_eq!(path_field(&h), "/tmp/mine.md");
    assert_eq!(preview_fake::opened_area(&h), Some(AreaId::Preview));
}

#[test]
fn a_cancelled_browse_changes_nothing_and_a_failed_one_says_why() {
    let mut h = harness();
    open(&mut h, "/tmp/mine.md");
    browse(&mut h, FileDialogResult::Cancelled);
    assert!(has(&h, "Kept on the Yours tab."));
    assert_eq!(h.state().toasts.len(), 0);

    browse(&mut h, FileDialogResult::Failed("no portal".into()));
    let toast = h.state().toasts.last().expect("a toast");
    assert_eq!(toast.title, "Couldn't open the file picker");
    assert_eq!(toast.desc, "no portal. Paste a path above instead.");
}
