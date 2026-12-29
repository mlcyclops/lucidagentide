// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The saved theme comes back after a restart, without the Settings screen being opened.

use std::cell::RefCell;
use std::rc::Rc;

use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::{Engine, EngineCall, EngineError, EngineReply, MemPrefs, NoEngine, UiPrefs};
use lucid_ui::shell::{START_SIZE, Shell};
use serde_json::json;

/// Answers `GET /api/settings` with `theme`, after failing `failures` times; nothing else.
#[derive(Debug, Clone)]
struct Saved(Rc<RefCell<(Option<&'static str>, u32)>>);

impl Engine for Saved {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if call.path != "/api/settings" {
            return;
        }
        let mut s = self.0.borrow_mut();
        if s.1 > 0 {
            s.1 -= 1;
            reply(Err(EngineError::NotStarted));
        } else if let Some(theme) = s.0 {
            reply(Ok(
                json!({ "ok": true, "data": { "theme": theme } }).to_string()
            ));
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

fn launch(
    engine: Option<&'static str>,
    failures: u32,
    mirror: Option<&str>,
) -> Harness<'static, Shell> {
    let prefs = MemPrefs::default();
    if let Some(id) = mirror {
        prefs.set("lucid.theme", id).expect("memory");
    }
    let engine = Saved(Rc::new(RefCell::new((engine, failures))));
    let shell = Shell::new(Box::new(engine)).with_prefs(Box::new(prefs));
    Harness::builder()
        .with_size(egui::Vec2::from(START_SIZE))
        .with_step_dt(1.0)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell)
}

#[test]
fn the_theme_the_engine_keeps_is_painted_at_start() {
    let mut h = launch(Some("lucid-light"), 0, None);
    h.run_steps(3);
    assert_eq!(h.state().theme_id(), "lucid-light");
    assert!(!h.ctx.global_style().visuals.dark_mode);
}

#[test]
fn the_window_s_own_copy_paints_before_the_engine_answers() {
    let h = launch(None, 0, Some("lucid-light"));
    assert_eq!(h.state().theme_id(), "lucid-light");
}

#[test]
fn the_engine_wins_over_an_old_copy() {
    let mut h = launch(Some("lucid-dark"), 0, Some("lucid-light"));
    h.run_steps(3);
    assert_eq!(h.state().theme_id(), "lucid-dark");
}

#[test]
fn the_window_before_the_shell_takes_the_saved_theme() {
    let prefs = MemPrefs::default();
    prefs.set("lucid.theme", "lucid-light").expect("memory");
    let shell = Shell::new(Box::new(NoEngine)).with_prefs(Box::new(prefs));
    let mut h = Harness::builder()
        .with_size(egui::Vec2::from(START_SIZE))
        .build_ui_state(|ui, shell: &mut Shell| shell.bare_titlebar(ui), shell);
    h.run_steps(2);
    assert!(!h.ctx.global_style().visuals.dark_mode);
}

/// A restart: the theme comes from the engine alone, and the still shows the painted window.
fn restart_still(theme: &'static str) {
    let mut h = launch(Some(theme), 0, None);
    h.run_steps(4);
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(
        format!("SHELL-theme-restart-{theme}"),
        &SnapshotOptions::new().output_path(out),
    );
}

#[test]
fn still_after_a_restart_light() {
    restart_still("lucid-light");
}

#[test]
fn still_after_a_restart_dark() {
    restart_still("lucid-dark");
}

#[test]
fn a_failed_first_read_is_asked_again() {
    let mut h = launch(Some("lucid-light"), 1, None);
    h.run_steps(8);
    assert_eq!(h.state().theme_id(), "lucid-light");
}
