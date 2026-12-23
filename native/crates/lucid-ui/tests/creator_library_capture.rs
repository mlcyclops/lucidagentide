// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! After stills of CR-3 (CREATOR-220 jobs, CREATOR-224 library) over the shell, in Lucid Dark and
//! Lucid Light, narrow and wide, with the layout audit of each frame.

#[expect(dead_code, reason = "each Creator test crate uses its own part")]
mod creator_fake;

use creator_fake::{Build, Fake, NARROW, UNLOCKED, WIDE, build_info, edited};
use egui::Vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::AreaId;
use lucid_ui::shell::Shell;
use lucid_ui_kit::audit::audit_harness;
use serde_json::{Value, json};

const EVIDENCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
const JOBS: &str = include_str!("../src/areas/creator/fixtures/jobs.json");
const LIBRARY: &str = include_str!("../src/areas/creator/fixtures/library.json");

fn evidence(theme: &str, size: Vec2, width: &str) {
    // No providers: the jobs and the library are what these stills are of.
    let registry = edited(UNLOCKED, |data| {
        let library: Value = serde_json::from_str(LIBRARY).expect("fixture");
        data["providers"] = json!([]);
        data["tracks"] = library["tracks"].clone();
        data["stats"] = library["stats"].clone();
    });
    let engine = Fake::with_registry(&registry);
    engine.on("GET /api/creator/jobs", JOBS);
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
    for (row, anchor) in [("CREATOR-220", "Recent jobs"), ("CREATOR-224", "Add audio")] {
        h.get_by_label(anchor).scroll_to_me();
        h.run();
        let name = format!("{row}-after-{theme}-{width}");
        let report = audit_harness(&h);
        assert!(report.is_clean(), "{name}: {report:?}");
        h.snapshot_options(&name, &SnapshotOptions::new().output_path(EVIDENCE));
        h.take_snapshot_results().unwrap();
    }
}

#[test]
fn creator_220_lucid_dark_wide() {
    evidence("lucid-dark", WIDE, "wide");
}

#[test]
fn creator_220_lucid_dark_narrow() {
    evidence("lucid-dark", NARROW, "narrow");
}

#[test]
fn creator_220_lucid_light_wide() {
    evidence("lucid-light", WIDE, "wide");
}

#[test]
fn creator_220_lucid_light_narrow() {
    evidence("lucid-light", NARROW, "narrow");
}
