// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! FLEET-703: the animated role glyphs on the role picker, drawn reduced-motion for stable
//! snapshots, plus a check that animation actually changes the drawing over time.

use egui::Vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::providers::role_icons::{Motion, Role, RoleGlyphsScreen, paint_role};
use lucid_ui::areas::{AreaCtx, NoEngine, Requests};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(760.0, 560.0);

fn evidence(name: &str, theme_id: &'static str, size: Vec2) {
    let requests = Requests::default();
    let mut screen = RoleGlyphsScreen::new();
    screen.motion = Motion::Reduced;
    let mut h = Harness::builder().with_size(size).build_ui(move |ui| {
        let palette = theme::palette(theme_id).expect("palette");
        theme::apply(ui.ctx(), palette);
        egui::CentralPanel::default().show(ui, |ui| {
            screen.ui(ui, &AreaCtx::new(palette, &requests, &NoEngine));
        });
    });
    h.run();
    for role in Role::ALL {
        assert!(h.query_by_label(role.label()).is_some(), "{name}: {role:?}");
    }
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(dir));
}

#[test]
fn providers_role_lucid_dark_wide() {
    evidence(
        "FLEET-703-role-glyphs-after-lucid-dark-wide",
        "lucid-dark",
        WIDE,
    );
}

#[test]
fn providers_role_lucid_dark_narrow() {
    evidence(
        "FLEET-703-role-glyphs-after-lucid-dark-narrow",
        "lucid-dark",
        NARROW,
    );
}

#[test]
fn providers_role_lucid_light_wide() {
    evidence(
        "FLEET-703-role-glyphs-after-lucid-light-wide",
        "lucid-light",
        WIDE,
    );
}

#[test]
fn providers_role_lucid_light_narrow() {
    evidence(
        "FLEET-703-role-glyphs-after-lucid-light-narrow",
        "lucid-light",
        NARROW,
    );
}

fn shapes(role: Role, t: f64, m: Motion) -> String {
    let ctx = egui::Context::default();
    let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
        let painter = ctx.layer_painter(egui::LayerId::background());
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::splat(28.0));
        paint_role(&painter, rect, role, egui::Color32::WHITE, t, m);
    });
    out.textures_delta.clear();
    format!("{:?}", out.shapes)
}

#[test]
fn providers_role_glyphs_distinct() {
    let all: std::collections::HashSet<String> = Role::ALL
        .iter()
        .map(|r| shapes(*r, 0.0, Motion::Reduced))
        .collect();
    assert_eq!(all.len(), 5);
}

#[test]
fn providers_role_animates_unless_reduced() {
    for role in Role::ALL {
        assert_ne!(
            shapes(role, 0.3, Motion::Animated),
            shapes(role, 1.0, Motion::Animated),
            "{role:?} animates"
        );
        assert_eq!(
            shapes(role, 0.3, Motion::Reduced),
            shapes(role, 1.0, Motion::Reduced),
            "{role:?} still"
        );
    }
}
