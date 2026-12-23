// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The shell in Lucid Dark and Lucid Light, wide and narrow: snapshot evidence and a box audit
//! of the same frame, plus navigation driven through the rail.

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::SnapshotOptions;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::{AreaId, NoEngine};
use lucid_ui::shell::{MIN_SIZE, Nav, Shell};
use lucid_ui_kit::audit::audit_harness;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);

fn harness(theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(NoEngine));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    h
}

fn evidence(name: &str, theme: &str, size: Vec2) {
    let mut h = harness(theme, size);
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
}

#[test]
fn shell_lucid_dark_wide() {
    evidence("SHELL-skeleton-lucid-dark-wide", "lucid-dark", WIDE);
}

#[test]
fn shell_lucid_dark_narrow() {
    evidence("SHELL-skeleton-lucid-dark-narrow", "lucid-dark", NARROW);
}

#[test]
fn shell_lucid_light_wide() {
    evidence("SHELL-skeleton-lucid-light-wide", "lucid-light", WIDE);
}

#[test]
fn shell_lucid_light_narrow() {
    evidence("SHELL-skeleton-lucid-light-narrow", "lucid-light", NARROW);
}

#[test]
fn settings_overlay_covers_main_and_esc_closes() {
    let mut h = harness("lucid-dark", WIDE);
    assert!(h.state().main_rect().is_some(), "main area is free");
    h.get_by_label("Settings").click();
    h.run();
    assert_eq!(h.state().nav().overlay(), Some(AreaId::Settings));
    assert!(
        h.state().main_rect().is_none(),
        "web views hide under the overlay"
    );
    let report = audit_harness(&h);
    assert!(report.is_clean(), "overlay: {report:?}");
    h.snapshot_options(
        "SHELL-settings-overlay",
        &SnapshotOptions::new().output_path(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../docs/parity/evidence"
        )),
    );
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(h.state().nav(), Nav::Main(AreaId::Chat));
}

#[test]
fn rail_switches_main_area() {
    let mut h = harness("lucid-dark", WIDE);
    h.get_by_label("Fleet").click();
    h.run();
    assert_eq!(h.state().nav(), Nav::Main(AreaId::Fleet));
}

/// `lucid-ui-kit/build.rs` sets these; without them parallel snapshot tests crash the process.
#[cfg(windows)]
#[test]
fn windows_snapshot_settings_reach_the_tests() {
    for name in ["WGPU_BACKEND", "RUST_TEST_THREADS"] {
        assert!(
            std::env::var_os(name).is_some(),
            "{name} is not set; run the tests through cargo"
        );
    }
}
