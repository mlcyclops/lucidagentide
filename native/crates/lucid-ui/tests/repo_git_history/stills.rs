// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! After stills for the history transfer and auto-archive rows, in both themes and sizes. They
//! render, so they run only where a GPU is free.

use egui::Vec2;
use egui_kittest::{SnapshotOptions, SnapshotResults};
use lucid_ui_kit::audit::audit_harness;

use crate::repo_git_history::{Fake, Screen, WIDE, harness_at};

const NARROW: Vec2 = Vec2::new(940.0, 600.0);

/// An overlap is excused only when exactly one side is a button of the thing floating over the
/// screen: its own buttons still have to clear each other.
pub(crate) fn excused(message: &str, floating: &[&str]) -> bool {
    floating
        .iter()
        .filter(|b| message.contains(&format!("button \"{b}\"")))
        .count()
        == 1
}

pub(crate) fn stills(
    row: &str,
    floating: &[&str],
    engine: impl Fn() -> Fake,
    arrange: impl Fn(&mut Screen),
) {
    let variants = [
        ("lucid-dark", WIDE, "wide"),
        ("lucid-dark", NARROW, "narrow"),
        ("lucid-light", WIDE, "wide"),
        ("lucid-light", NARROW, "narrow"),
    ];
    let mut results = SnapshotResults::new();
    for (theme_id, size, tag) in variants {
        let mut h = harness_at(engine(), theme_id, size);
        arrange(&mut h);
        let report = audit_harness(&h);
        assert!(
            report
                .violations
                .iter()
                .all(|v| excused(&v.message, floating)),
            "{row} {theme_id} {tag}: {report:?}"
        );
        let name = format!("WORKSPACE-{row}-after-{theme_id}-{tag}");
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
        h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
        results.extend(h.take_snapshot_results());
    }
}
