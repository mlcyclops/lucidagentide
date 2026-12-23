// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! After stills of the "Needs you" dropdown: one row of each kind with its icon (SECURITY-172),
//! open over a toast in the same corner (SECURITY-177).

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::jobs::attention::AttentionBell;
use lucid_ui::areas::{AreaCtx, Engine, EngineCall, EngineReply, Requests};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme;
use lucid_ui_kit::widgets::{ToastOpts, ToastStack};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);
/// 2026-10-08 14:00 UTC.
const NOW: f64 = 1_791_468_000_000.0;

const FIVE: &str = r#"{"ok":true,"data":{"items":[
 {"seq":5,"lane_id":"l5","lane_name":"Release notes writer","kind":"needs-approval","at":1791467990000,"notify":true},
 {"seq":4,"lane_id":"l4","lane_name":"Docs checker","kind":"needs-input","at":1791467900000,"notify":true},
 {"seq":3,"lane_id":"l3","lane_name":"Dependency auditor with a remarkably long agent name that never ends","kind":"stuck","at":1791467700000,"notify":true},
 {"seq":2,"lane_id":"l2","lane_name":"Triage","kind":"done","at":1791460800000,"notify":true},
 {"seq":1,"lane_id":"l1","lane_name":"Nightly build","kind":"failed","at":1791300000000,"notify":true}],
 "unread":5,"epoch":"e","viewing":null,"prefs":{"enabled":true,"sound":false,"kinds":{"needs-approval":true,"needs-input":true,"stuck":true,"done":true}}}}"#;

#[derive(Debug)]
struct Five;

impl Engine for Five {
    fn call(&self, _call: EngineCall, reply: EngineReply) {
        reply(Ok(FIVE.to_owned()));
    }

    fn is_running(&self) -> bool {
        true
    }
}

fn still(theme_id: &str, size: Vec2, tag: &str) {
    let palette = theme::palette(theme_id).expect("theme");
    let requests = Requests::default();
    let mut bell = AttentionBell::with_clock(NOW);
    let mut toasts = ToastStack::default();
    toasts.push(
        ToastOpts::new(
            "Welcome to LUCID",
            "Press the palette shortcut to search every area.",
        )
        .timeout(60_000.0),
    );
    let mut h = Harness::builder()
        .with_size(size)
        .with_max_steps(12)
        .build_ui(move |ui| {
            theme::apply(ui.ctx(), palette);
            let ctx = AreaCtx::new(palette, &requests, &Five);
            // Left of the toasts, as in the title bar, with the dropdown reaching under them.
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - 440.0).max(0.0));
                bell.ui(ui, &ctx);
            });
            toasts.show(ui.ctx(), palette);
        });
    // The toast keeps ticking, so the harness never settles: step instead of running.
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Needs you: 5 open")
        .click_accesskit();
    h.run_steps(4);
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{theme_id} {tag}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(
        format!("SECURITY-172-after-{theme_id}-{tag}"),
        &SnapshotOptions::new().output_path(out),
    );
}

#[test]
fn security_172_snapshot_dark_wide() {
    still("lucid-dark", WIDE, "wide");
}

#[test]
fn security_172_snapshot_dark_narrow() {
    still("lucid-dark", NARROW, "narrow");
}

#[test]
fn security_172_snapshot_light_wide() {
    still("lucid-light", WIDE, "wide");
}

#[test]
fn security_172_snapshot_light_narrow() {
    still("lucid-light", NARROW, "narrow");
}
