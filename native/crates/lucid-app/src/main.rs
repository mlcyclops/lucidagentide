// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-app`: the LUCID desktop binary that replaces Electron (ADR-R001).
//!
//! Opens the `lucid-ui` shell. `--version` prints the version and exits. Snapshots of the window
//! are taken by `lucid-ui`'s kittest tests, not by this binary: it links glow only, no wgpu.

use lucid_shell as _;
use lucid_ui::areas::{Engine, NoEngine};
use lucid_ui::shell::{MIN_SIZE, START_SIZE, Shell, WINDOW_TITLE};
use lucid_updater as _;

/// ENGINE START SEAM: the engine the window calls. `lucid-shell` (PR #935) starts the engine and
/// `lucid-api` (PR #929) talks to it; until both are wired the window has no engine.
fn start_engine() -> Box<dyn Engine> {
    Box::new(NoEngine)
}

fn main() -> eframe::Result {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        #[expect(clippy::print_stdout, reason = "--version prints to stdout")]
        {
            println!("{}", env!("CARGO_PKG_VERSION"));
        }
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(WINDOW_TITLE)
            .with_inner_size(START_SIZE)
            .with_min_inner_size(MIN_SIZE),
        ..Default::default()
    };
    let mut shell = Shell::new(start_engine());
    eframe::run_ui_native(WINDOW_TITLE, options, move |ui, _frame| shell.ui(ui))
}
