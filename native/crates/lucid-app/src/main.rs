// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-app`: the LUCID desktop binary that replaces Electron (ADR-R001).
//!
//! Opens one empty window titled "LUCID". `--version` prints the version and exits.

// The UI crates are linked now so the dependency direction is fixed; nothing uses them yet.
use lucid_shell as _;
use lucid_ui as _;
use lucid_updater as _;

fn main() -> eframe::Result {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        #[expect(clippy::print_stdout, reason = "--version prints to stdout")]
        {
            println!("{}", env!("CARGO_PKG_VERSION"));
        }
        return Ok(());
    }
    eframe::run_ui_native("LUCID", eframe::NativeOptions::default(), |ui, _frame| {
        ui.heading("LUCID");
    })
}
