// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! After stills of CR-2 (CREATOR-213): probe answers and the endpoint dialog over the shell, in Lucid
//! Dark and Lucid Light, narrow and wide, with the layout audit of each frame.

#[expect(dead_code, reason = "each Creator test crate uses its own part")]
mod creator_fake;

use creator_fake::{Build, Fake, NARROW, WIDE, build_info};
use egui::Vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::AreaId;
use lucid_ui::shell::Shell;
use lucid_ui_kit::audit::audit_harness;

const EVIDENCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
const PROBED: &str = include_str!("../src/areas/creator/fixtures/registry_probed.json");

fn shoot(h: &mut Harness<'_, Shell>, name: &str) {
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
    // The harness checks every still when it drops: taking the results per still panics.
    h.snapshot_options(name, &SnapshotOptions::new().output_path(EVIDENCE));
}

fn evidence(theme: &str, size: Vec2, width: &str) {
    // A probe from the future reads "just now" on any day; a real time would age the still.
    let engine = Fake::with_registry(&PROBED.replace("\"at\": ", "\"at\": 9"));
    engine.on("GET /api/build-info", &build_info(Build::Creator));
    let mut shell = Shell::new(Box::new(engine));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    let nav = h.state().nav().open(AreaId::Creator);
    h.state_mut().set_nav(nav);
    h.run();
    shoot(&mut h, &format!("CREATOR-213-after-{theme}-{width}"));
    h.get_by_label("Endpoints ComfyUI").click();
    h.run();
    shoot(&mut h, &format!("CREATOR-355-after-{theme}-{width}"));
}

#[test]
fn creator_213_lucid_dark_wide() {
    evidence("lucid-dark", WIDE, "wide");
}

#[test]
fn creator_213_lucid_dark_narrow() {
    evidence("lucid-dark", NARROW, "narrow");
}

#[test]
fn creator_213_lucid_light_wide() {
    evidence("lucid-light", WIDE, "wide");
}

#[test]
fn creator_213_lucid_light_narrow() {
    evidence("lucid-light", NARROW, "narrow");
}
