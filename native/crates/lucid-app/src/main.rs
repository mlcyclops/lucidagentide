// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-app`: the LUCID desktop binary that replaces Electron (ADR-R001).
//!
//! Opens the `lucid-ui` shell. `--version` prints the version and exits. Snapshots of the window
//! are taken by `lucid-ui`'s kittest tests, not by this binary: it links glow only, no wgpu.

mod prefs;

use lucid_shell as _;
use lucid_ui::areas::{Engine, MemPrefs, NoEngine, Relaunch, UiPrefs};
use lucid_ui::shell::{MIN_SIZE, START_SIZE, Shell, WINDOW_TITLE};
use lucid_updater as _;

/// ENGINE START SEAM: the engine the window calls. `lucid-shell` (PR #935) starts the engine and
/// `lucid-api` (PR #929) talks to it; until both are wired the window has no engine.
fn start_engine() -> Box<dyn Engine> {
    Box::new(NoEngine)
}

/// The UI preferences store: the JSON file under the data folder, or memory when there is no
/// home folder to put it in.
fn open_prefs() -> Box<dyn UiPrefs> {
    match prefs::data_dir() {
        Some(d) => Box::new(prefs::FilePrefs::load(d.join(prefs::FILE_NAME))),
        None => Box::new(MemPrefs::default()),
    }
}

/// RELAUNCH SEAM: acts on [`Relaunch`] once the frame that asked for it ends. The app relaunch
/// starts this binary again with the same arguments and closes the window (`app.relaunch();
/// app.quit()`). The engine restart belongs to `lucid-shell` (PR #935) and is not wired here;
/// until it is, a request for one does nothing.
fn relaunch(what: Relaunch, ctx: &eframe::egui::Context) {
    match what {
        Relaunch::App => {
            let started = std::env::current_exe().and_then(|exe| {
                std::process::Command::new(exe)
                    .args(std::env::args_os().skip(1))
                    .spawn()
            });
            if started.is_ok() {
                ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Close);
            }
        }
        Relaunch::Engine => {}
    }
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
    let mut shell = Shell::new(start_engine()).with_prefs(open_prefs());
    eframe::run_ui_native(WINDOW_TITLE, options, move |ui, _frame| {
        shell.ui(ui);
        if let Some(r) = shell.take_relaunch() {
            relaunch(r, ui.ctx());
        }
    })
}
