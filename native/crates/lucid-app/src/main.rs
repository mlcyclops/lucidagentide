// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-app`: the LUCID desktop binary that replaces Electron (ADR-R001).
//!
//! Starts the engine through `lucid-shell` ([`boot`]), shows the splash until it answers its
//! health check with this launch's nonce, then the `lucid-ui` shell over a `lucid-api` client.
//! An engine that cannot start shows its reason and never a fake success. Closing the window
//! stops the engine tree. `--version` prints the version and exits.
//!
//! `lucid://` SEAM: links reaching a second launch focus this window but are not yet forwarded
//! to the UI (`lucid_shell::os::deep_link::AuthUrlInbox` has no receiving area).

mod boot;
mod dialogs;
mod prefs;
mod screens;

use std::ops::ControlFlow;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use eframe::egui;
use lucid_shell::os::single_instance::{self, Instance};
use lucid_ui::areas::{Engine, MemPrefs, NoEngine, Relaunch, UiPrefs};
use lucid_ui::engine::ApiEngine;
use lucid_ui::shell::{MIN_SIZE, START_SIZE, Shell, WINDOW_TITLE};
use lucid_updater as _;

use boot::{EndOnDrop, EngineRun, LIVENESS_EVERY, Launch, lock};
use screens::FailureChoice;

/// The UI preferences store: the JSON file under the data folder, or memory when there is no
/// home folder to put it in.
fn open_prefs() -> Box<dyn UiPrefs> {
    match prefs::data_dir() {
        Some(d) => Box::new(prefs::FilePrefs::load(d.join(prefs::FILE_NAME))),
        None => Box::new(MemPrefs::default()),
    }
}

/// Where the window is in the engine's start.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    /// Waiting for the health handshake.
    Starting,
    /// The engine answered; the shell shows.
    Ready,
    /// It did not; the reason is shown.
    Failed(String),
}

type Shared<T> = Arc<Mutex<T>>;

/// The engine side of the window: the run, its client, the phase and the end-of-run flag.
struct Wire {
    run: Shared<EngineRun>,
    engine: ApiEngine,
    phase: Shared<Phase>,
    ending: Arc<AtomicBool>,
}

impl Wire {
    /// Run `step` (the first health wait, or a restart) on a worker thread, then set the phase.
    fn settle(&self, step: fn(&Mutex<EngineRun>, &AtomicBool) -> Result<(), String>) {
        let (run, engine, phase, ending) = (
            Arc::clone(&self.run),
            self.engine.clone(),
            Arc::clone(&self.phase),
            Arc::clone(&self.ending),
        );
        engine.mark_down();
        std::thread::spawn(move || {
            let r = step(&run, &ending);
            if r.is_ok() {
                engine.mark_up();
            }
            *lock(&phase) = r.map_or_else(Phase::Failed, |()| Phase::Ready);
        });
    }
}

/// RELAUNCH: the command an app relaunch runs, set when the window is asked to close for it.
type RelaunchCell = Shared<Option<std::process::Command>>;

/// `app.relaunch(); app.quit()`: remembers this binary with the same arguments and closes the
/// window. Like Electron, the new process starts only when this one is done ([`after_window`]). The
/// window stays open when the app cannot find itself.
fn relaunch_app(ctx: &egui::Context, relaunch: &RelaunchCell) {
    if let Ok(exe) = std::env::current_exe() {
        let mut cmd = std::process::Command::new(exe);
        cmd.args(std::env::args_os().skip(1));
        *lock(relaunch) = Some(cmd);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

/// What follows the window: free the instance lock, stop the engine, then start the relaunch. A
/// relaunch that starts earlier finds the lock held, takes itself for a second launch and quits.
fn after_window<L, E>(instance: L, engine: E, relaunch: &RelaunchCell) {
    // The lock first, so that a launch by hand while the engine stops becomes the new primary
    // instead of handing its argv to this exiting process.
    drop(instance);
    drop(engine);
    if let Some(mut cmd) = lock(relaunch).take() {
        let _ = cmd.spawn();
    }
}

/// The window: the splash, the failure, or the shell over the live engine.
struct App {
    shell: Shell,
    wire: Option<Wire>,
    /// Set when the launch itself failed (no engine to retry).
    failed: Option<String>,
    product: &'static str,
    last_check: Instant,
    relaunch: RelaunchCell,
}

impl App {
    fn phase(&self) -> Phase {
        match (&self.wire, &self.failed) {
            (_, Some(why)) => Phase::Failed(why.clone()),
            (Some(w), None) => lock(&w.phase).clone(),
            (None, None) => Phase::Failed("No engine.".into()),
        }
    }

    fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        match self.phase() {
            Phase::Starting => {
                let product = self.product;
                egui::CentralPanel::default().show(ui, |ui| screens::splash(ui, product));
            }
            Phase::Failed(why) => {
                let offered: &[FailureChoice] = if self.wire.is_some() {
                    &[FailureChoice::Retry, FailureChoice::Quit]
                } else {
                    &[FailureChoice::Quit]
                };
                let choice = egui::CentralPanel::default()
                    .show(ui, |ui| screens::failure(ui, &why, offered))
                    .inner;
                match (choice, &self.wire) {
                    (Some(FailureChoice::Retry), Some(w)) => {
                        *lock(&w.phase) = Phase::Starting;
                        w.settle(EngineRun::restart);
                    }
                    (Some(FailureChoice::Quit), _) => {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    _ => {}
                }
            }
            Phase::Ready => {
                self.shell.ui(ui);
                if let Some(w) = &self.wire {
                    // The engine died under a live window: the status line says so at once.
                    if self.last_check.elapsed() >= LIVENESS_EVERY {
                        self.last_check = Instant::now();
                        if let Ok(mut run) = w.run.try_lock()
                            && run.exited()
                            && w.engine.is_running()
                        {
                            w.engine.mark_down();
                        }
                    }
                    ctx.request_repaint_after(LIVENESS_EVERY);
                }
                match self.shell.take_relaunch() {
                    Some(Relaunch::App) => relaunch_app(&ctx, &self.relaunch),
                    Some(Relaunch::Engine) => {
                        if let Some(w) = &self.wire {
                            w.settle(EngineRun::restart);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Single instance (ADR-0206), keyed on the port-suffixed userData: a second launch hands its
/// argv to the first, which comes to the front, and quits (`Break`). A lock that cannot be taken
/// does not stop the app (`Continue(None)`), as Electron's lock failing open.
fn single_instance(
    l: &Launch,
    ctx: &Arc<OnceLock<egui::Context>>,
) -> ControlFlow<(), Option<single_instance::InstanceLock>> {
    match single_instance::acquire(&l.user_data, &std::env::args().collect::<Vec<_>>()) {
        Ok(Instance::Secondary) => ControlFlow::Break(()),
        Ok(Instance::Primary(lock)) => {
            let c = Arc::clone(ctx);
            let _ = lock.listen(move |_argv| {
                if let Some(c) = c.get() {
                    c.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            });
            ControlFlow::Continue(Some(lock))
        }
        Ok(_) | Err(_) => ControlFlow::Continue(None),
    }
}

/// Start the engine of `launch`; the client's repaints wake the window behind `ctx`.
fn wire(launch: &Launch, ctx: &Arc<OnceLock<egui::Context>>) -> Result<Wire, String> {
    let c = Arc::clone(ctx);
    let repaint = Arc::new(move || {
        if let Some(c) = c.get() {
            c.request_repaint();
        }
    });
    let (run, client) =
        EngineRun::start(launch).map_err(|e| format!("The engine could not be started: {e}"))?;
    let engine = ApiEngine::new(client, repaint)
        .map_err(|e| format!("The engine connection could not be set up: {e}"))?;
    Ok(Wire {
        run: Arc::new(Mutex::new(run)),
        engine,
        phase: Arc::new(Mutex::new(Phase::Starting)),
        ending: Arc::default(),
    })
}

fn main() -> eframe::Result {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        #[expect(clippy::print_stdout, reason = "--version prints to stdout")]
        {
            println!("{}", env!("CARGO_PKG_VERSION"));
        }
        return Ok(());
    }
    let ctx_cell: Arc<OnceLock<egui::Context>> = Arc::default();
    let launch = Launch::from_env();
    let instance = match &launch {
        Ok(l) => match single_instance(l, &ctx_cell) {
            ControlFlow::Break(()) => return Ok(()),
            ControlFlow::Continue(lock) => lock,
        },
        Err(_) => None,
    };
    let product = launch.as_ref().map_or("LUCID", |l| l.flavor.product_name);
    let (wire, failed) = match launch.and_then(|l| wire(&l, &ctx_cell)) {
        Ok(w) => (Some(w), None),
        Err(why) => (None, Some(why)),
    };
    // Stop the engine however this function ends (window closed, error, panic).
    let end = wire.as_ref().map(|w| EndOnDrop {
        run: Arc::clone(&w.run),
        ending: Arc::clone(&w.ending),
    });
    if let Some(w) = &wire {
        w.settle(EngineRun::wait_ready);
    }
    let engine: Box<dyn Engine> = match &wire {
        Some(w) => Box::new(w.engine.clone()),
        None => Box::new(NoEngine),
    };
    let shell = Shell::new(engine)
        .with_prefs(open_prefs())
        .with_dialogs(Box::new(dialogs::AppDialogs::new(Arc::clone(&ctx_cell))));
    let relaunch = RelaunchCell::default();
    let mut app = App {
        shell,
        wire,
        failed,
        product,
        last_check: Instant::now(),
        relaunch: Arc::clone(&relaunch),
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(WINDOW_TITLE)
            .with_inner_size(START_SIZE)
            .with_min_inner_size(MIN_SIZE),
        ..Default::default()
    };
    let r = eframe::run_ui_native(WINDOW_TITLE, options, move |ui, _frame| {
        let _ = ctx_cell.set(ui.ctx().clone());
        app.frame(ui);
    });
    after_window(instance, end, &relaunch);
    r
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::Duration;

    use super::*;

    /// Stands for the instance lock or the engine: gives the relaunch time to start too early,
    /// then checks that it did not.
    struct Held(PathBuf);

    impl Drop for Held {
        fn drop(&mut self) {
            if std::thread::panicking() {
                return;
            }
            std::thread::sleep(Duration::from_millis(400));
            assert!(!self.0.exists(), "the new process started too early");
        }
    }

    #[test]
    fn the_relaunch_starts_after_the_lock_and_the_engine_are_gone() {
        let marker =
            std::env::temp_dir().join(format!("lucid-app-relaunch-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/C", "copy", "/Y", "NUL"]);
            c
        } else {
            Command::new("touch")
        };
        cmd.arg(&marker);
        let relaunch: RelaunchCell = Arc::new(Mutex::new(Some(cmd)));
        after_window(
            Held(marker.clone()),
            Held(marker.clone()),
            // The window may still hold its side when the event loop returns.
            &Arc::clone(&relaunch),
        );
        let started = Instant::now();
        while !marker.exists() && started.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(marker.exists(), "the relaunch did not start");
        let _ = std::fs::remove_file(&marker);
    }
}
