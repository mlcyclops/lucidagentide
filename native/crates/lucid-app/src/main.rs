// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-app`: the LUCID desktop binary that replaces Electron (ADR-R001).
//!
//! Starts the engine through `lucid-shell` ([`boot`]), shows the splash until it answers its
//! health check with this launch's nonce, then the `lucid-ui` shell over a `lucid-api` client.
//! An engine that cannot start shows its reason and never a fake success. A lock of Electron's in
//! the data folder is shown first, and the engine waits for it ([`leftover`]). Closing the window
//! stops the engine tree. Everything that asks the system for processes runs off the window's thread. `--version` prints the version and exits.
//!
//! `lucid://` SEAM: links reaching a second launch focus this window but are not yet forwarded
//! to the UI (`lucid_shell::os::deep_link::AuthUrlInbox` has no receiving area).

mod boot;
mod dialogs;
mod leftover;
mod prefs;
mod screens;

use std::mem;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use eframe::egui;
use lucid_shell::os::opener;
use lucid_shell::os::single_instance::{self, Instance};
use lucid_ui::areas::{
    Engine, MemPrefs, NoEngine, Relaunch, RelaunchOutcome, RelaunchTicket, UiPrefs,
};
use lucid_ui::engine::ApiEngine;
use lucid_ui::shell::{MIN_SIZE, START_SIZE, Shell, WINDOW_TITLE};
use lucid_updater as _;

use boot::{EndOnDrop, EngineRun, LIVENESS_EVERY, Launch, OBSERVE_EVERY, lock};
use screens::FailureChoice;

/// The UI preferences store: the JSON file in the app's userData folder (which a contained agent
/// cannot write, unlike `~/.omp`, ADR-0837), or memory when the launch has no such folder.
fn open_prefs(user_data: Option<PathBuf>) -> Box<dyn UiPrefs> {
    match user_data {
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
    /// The receiver gets how it ended.
    fn settle(&self, step: Step) -> Receiver<RelaunchOutcome> {
        let (tx, rx) = mpsc::channel();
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
            *lock(&phase) = r.as_ref().map_or_else(
                |o| {
                    // No shell to show the notice in: it goes under the reason.
                    let notice = lock(&run).take_notice();
                    let why = why(o);
                    Phase::Failed(notice.map_or(why.clone(), |n| format!("{why}\n\n{n}")))
                },
                |_| Phase::Ready,
            );
            // Nobody listens for the first health wait or a Retry.
            let _ = tx.send(r.unwrap_or_else(|o| o));
        });
        rx
    }
}

/// A step of the engine's life that [`Wire::settle`] runs.
type Step = fn(&Mutex<EngineRun>, &AtomicBool) -> Result<RelaunchOutcome, RelaunchOutcome>;

/// The failure screen's words for an engine step that did not succeed.
fn why(outcome: &RelaunchOutcome) -> String {
    match outcome {
        RelaunchOutcome::TooManyRestarts => {
            "The engine was restarted less than a minute ago; try again shortly.".to_owned()
        }
        RelaunchOutcome::NotPossible(m) | RelaunchOutcome::Failed(m) => m.clone(),
        _ => "The engine did not come back.".to_owned(),
    }
}

/// The first health wait, as a [`Step`].
fn wait_ready(
    run: &Mutex<EngineRun>,
    ending: &AtomicBool,
) -> Result<RelaunchOutcome, RelaunchOutcome> {
    EngineRun::wait_ready(run, ending)
        .map(|()| RelaunchOutcome::Healthy)
        .map_err(RelaunchOutcome::Failed)
}

/// RELAUNCH: the command an app relaunch runs, set when the window is asked to close for it.
type RelaunchCell = Shared<Option<std::process::Command>>;

/// `app.relaunch(); app.quit()`: remembers this binary with the same arguments and closes the
/// window. Like Electron, the new process starts only when this one is done ([`after_window`]). The
/// window stays open, and the outcome says why, when the app cannot find itself.
fn relaunch_app(ctx: &egui::Context, relaunch: &RelaunchCell) -> Option<RelaunchOutcome> {
    match std::env::current_exe() {
        Ok(exe) => {
            let mut cmd = std::process::Command::new(exe);
            cmd.args(std::env::args_os().skip(1));
            *lock(relaunch) = Some(cmd);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            None
        }
        Err(e) => Some(RelaunchOutcome::Failed(format!(
            "LUCID could not start again: {e}"
        ))),
    }
}

/// What follows the window: free the instance lock, stop the engine, then start the relaunch. A
/// relaunch that starts earlier finds the lock held, takes itself for a second launch and quits.
fn after_window<L, E>(instance: L, engine: E, relaunch: &RelaunchCell) {
    // The lock first, so that a launch by hand while the engine stops becomes the new primary
    // instead of handing its argv to this exiting process.
    drop(instance);
    drop(engine);
    if let Some(mut cmd) = lock(relaunch).take()
        && let Err(e) = cmd.spawn()
    {
        // The window is gone by now, so stderr is all that is left to say it on.
        #[expect(clippy::print_stderr, reason = "no window left to show it in")]
        {
            eprintln!("LUCID could not start again: {e}");
        }
    }
}

/// The window: the splash, the failure, or the shell over the live engine.
struct App {
    shell: Shell,
    /// A lock in the data folder: nothing else shows, and the engine waits.
    locked: Option<leftover::Gate>,
    /// The engine side, on its way from the thread that starts it.
    arriving: Option<Receiver<Result<Wire, String>>>,
    /// Makes the shell over the engine that arrived.
    make_shell: Box<dyn Fn(Box<dyn Engine>) -> Shell>,
    wire: Option<Wire>,
    /// Set when the launch itself failed (no engine to retry).
    failed: Option<String>,
    product: &'static str,
    last_check: Instant,
    relaunch: RelaunchCell,
    /// An engine restart under way: the tickets that asked, and where its outcome arrives.
    restarting: Option<(Vec<RelaunchTicket>, Receiver<RelaunchOutcome>)>,
}

impl App {
    fn phase(&self) -> Phase {
        match (&self.wire, &self.failed) {
            (_, Some(why)) => Phase::Failed(why.clone()),
            (Some(w), None) => lock(&w.phase).clone(),
            (None, None) if self.arriving.is_some() => Phase::Starting,
            (None, None) => Phase::Failed("No engine.".into()),
        }
    }

    fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if let Some(gate) = &mut self.locked {
            match egui::CentralPanel::default()
                .show(ui, |ui| gate.show(ui))
                .inner
            {
                Some(leftover::Choice::Start) => self.locked = None,
                Some(leftover::Choice::Quit) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                None => {}
            }
            return;
        }
        if let Some(came) = self.arriving.as_ref().map(Receiver::try_recv)
            && !matches!(came, Err(TryRecvError::Empty))
        {
            self.arriving = None;
            match came {
                Ok(Ok(w)) => {
                    self.shell = (self.make_shell)(Box::new(w.engine.clone()));
                    self.wire = Some(w);
                }
                Ok(Err(why)) => self.failed = Some(why),
                Err(_) => self.failed = Some("The engine could not be started.".to_owned()),
            }
        }
        if let Some((tickets, rx)) = &self.restarting
            && let Ok(outcome) = rx.try_recv()
        {
            self.shell.deliver_relaunch(tickets, &outcome);
            self.restarting = None;
        }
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
                        if let Ok(mut run) = w.run.try_lock() {
                            if run.exited() && w.engine.is_running() {
                                w.engine.mark_down();
                            }
                            if let Some(text) = run.take_notice() {
                                self.shell.show_notice(LEFT_RUNNING, &text);
                            }
                        }
                    }
                    ctx.request_repaint_after(LIVENESS_EVERY);
                }
                if let Some((what, mut tickets)) = self.shell.take_relaunch() {
                    let refused = match (what, &self.wire) {
                        (Relaunch::App, _) => relaunch_app(&ctx, &self.relaunch),
                        (Relaunch::Engine, Some(w)) => {
                            // One restart at a time: later tickets wait for the same outcome.
                            if let Some((waiting, _)) = &mut self.restarting {
                                waiting.append(&mut tickets);
                            } else {
                                self.restarting =
                                    Some((mem::take(&mut tickets), w.settle(EngineRun::restart)));
                            }
                            None
                        }
                        _ => Some(RelaunchOutcome::NotPossible(
                            "This build cannot restart the engine.".to_owned(),
                        )),
                    };
                    if let Some(outcome) = refused {
                        self.shell.deliver_relaunch(&tickets, &outcome);
                    }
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

/// The title of the notice about programs that may still run.
const LEFT_RUNNING: &str = "Some helper programs are still running";

/// What the thread that starts the engine shares with [`EndOnDrop`].
#[derive(Clone, Default)]
struct Ending {
    run: Arc<OnceLock<Shared<EngineRun>>>,
    flag: Arc<AtomicBool>,
}

/// Start the engine of `launch`; the client's repaints wake the window behind `ctx`.
fn wire(launch: &Launch, ctx: &Arc<OnceLock<egui::Context>>, end: &Ending) -> Result<Wire, String> {
    let c = Arc::clone(ctx);
    let repaint = Arc::new(move || {
        if let Some(c) = c.get() {
            c.request_repaint();
        }
    });
    let (run, client) = EngineRun::start(launch, &end.flag)
        .map_err(|e| format!("The engine could not be started: {e}"))?;
    let run = Arc::clone(end.run.get_or_init(|| Arc::new(Mutex::new(run))));
    let engine = ApiEngine::new(client, repaint)
        .map_err(|e| format!("The engine connection could not be set up: {e}"))?;
    Ok(Wire {
        run,
        engine,
        phase: Arc::new(Mutex::new(Phase::Starting)),
        ending: Arc::clone(&end.flag),
    })
}

/// Writes the engine's helpers down every [`OBSERVE_EVERY`], the first time soon after the start.
fn observe(run: &Shared<EngineRun>, ending: &AtomicBool) {
    let mut wait = Duration::from_secs(2);
    loop {
        std::thread::sleep(wait);
        if ending.load(Ordering::SeqCst) {
            return;
        }
        lock(run).observe();
        wait = OBSERVE_EVERY;
    }
}

/// Waits while the lock dialog is up: false when it closed without clearing the way, as it does
/// when the window goes first.
fn may_go(may_start: Option<Receiver<()>>) -> bool {
    may_start.is_none_or(|open| open.recv().is_ok())
}

/// Starts the engine on a thread of its own, so that the window is there at once. The receiver gets
/// the engine side, its health wait under way.
fn start_engine(
    launch: Launch,
    ctx: Arc<OnceLock<egui::Context>>,
    end: Ending,
    may_start: Option<Receiver<()>>,
) -> (JoinHandle<()>, Receiver<Result<Wire, String>>) {
    let (tx, rx) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        if !may_go(may_start) {
            return;
        }
        let w = wire(&launch, &ctx, &end);
        if let Ok(w) = &w {
            w.settle(wait_ready);
            let (run, ending) = (Arc::clone(&w.run), Arc::clone(&w.ending));
            std::thread::spawn(move || observe(&run, &ending));
        }
        // The window may be gone already; then the run is ended through `end`.
        let _ = tx.send(w);
        if let Some(c) = ctx.get() {
            c.request_repaint();
        }
    });
    (thread, rx)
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
    let user_data = launch.as_ref().ok().map(|l| l.user_data.clone());
    let product = launch.as_ref().map_or("LUCID", |l| l.flavor.product_name);
    let ending = Ending::default();
    let (locked, may_start) = launch
        .as_ref()
        .ok()
        .and_then(|l| leftover::Gate::find(&l.user_data, product))
        .unzip();
    let (thread, arriving, failed) = match launch {
        Ok(l) => {
            let (thread, rx) = start_engine(l, Arc::clone(&ctx_cell), ending.clone(), may_start);
            (Some(thread), Some(rx), None)
        }
        Err(why) => (None, None, Some(why)),
    };
    // Stop the engine however this function ends (window closed, error, panic).
    let end = EndOnDrop {
        run: ending.run,
        boot: thread,
        ending: ending.flag,
    };
    let dialogs_ctx = Arc::clone(&ctx_cell);
    let make_shell = move |engine| {
        Shell::new(engine)
            .with_prefs(open_prefs(user_data.clone()))
            .with_dialogs(Box::new(dialogs::AppDialogs::new(Arc::clone(&dialogs_ctx))))
            .with_file_reveal(Box::new(|path| {
                opener::show_in_folder(path, &opener::SystemOpener)
            }))
    };
    let relaunch = RelaunchCell::default();
    let mut app = App {
        shell: make_shell(Box::new(NoEngine)),
        locked,
        arriving,
        make_shell: Box::new(make_shell),
        wire: None,
        failed,
        product,
        last_check: Instant::now(),
        relaunch: Arc::clone(&relaunch),
        restarting: None,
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

    /// SHELL-227: where Ask Lucid is docked is written to the preferences file and read back by
    /// the next launch.
    #[test]
    fn ask_lucid_placement_survives_a_relaunch() {
        use egui_kittest::kittest::Queryable as _;
        use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
        use lucid_ui::areas::AreaId;

        const EVIDENCE: &str =
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");

        /// One launch of the app over the preferences in `dir`, showing Ask Lucid.
        fn launch(dir: &std::path::Path, theme: &str, size: egui::Vec2) -> Harness<'static, Shell> {
            let mut shell = Shell::new(Box::new(NoEngine)).with_prefs(open_prefs(Some(dir.into())));
            shell.set_theme(theme);
            shell.set_nav(shell.nav().open(AreaId::AskLucid));
            let mut h = Harness::builder()
                .with_size(size)
                .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
            h.run_steps(4);
            h
        }

        let mut results = SnapshotResults::new();
        for theme in ["lucid-dark", "lucid-light"] {
            for (width, size) in [("wide", START_SIZE), ("narrow", MIN_SIZE)] {
                let size = egui::Vec2::from(size);
                let dir = std::env::temp_dir().join(format!(
                    "lucid-app-dock-{theme}-{width}-{}",
                    std::process::id()
                ));
                let _ = std::fs::remove_dir_all(&dir);
                let mut first = launch(&dir, theme, size);
                let right = first.get_by_label("Dock bottom").rect();
                first.get_by_label("Dock bottom").click();
                first.run_steps(4);
                let bottom = first.get_by_label("Dock bottom").rect();
                assert_ne!(right, bottom, "the dock moved");
                drop(first);

                let mut again = launch(&dir, theme, size);
                assert_eq!(again.get_by_label("Dock bottom").rect(), bottom);
                let name = format!("SHELL-227-relaunched-{theme}-{width}-after");
                let report = lucid_ui_kit::audit::audit_harness(&again);
                assert!(report.is_clean(), "{name}: {report:?}");
                again.snapshot_options(&name, &SnapshotOptions::new().output_path(EVIDENCE));
                results.extend_harness(&mut again);
                std::fs::remove_dir_all(dir).expect("cleanup");
            }
        }
    }

    #[test]
    fn the_engine_starts_only_when_the_lock_dialog_cleared_the_way() {
        assert!(may_go(None), "no lock");
        let (open, may_start) = mpsc::channel();
        let waiting = std::thread::spawn(move || may_go(Some(may_start)));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!waiting.is_finished(), "waits while the dialog is up");
        open.send(()).expect("open");
        assert!(waiting.join().expect("join"));
        let (open, may_start) = mpsc::channel::<()>();
        drop(open);
        assert!(!may_go(Some(may_start)), "the window went first");
    }

    /// Text only, no picture: the dialog stands in front of the splash until its button is used.
    #[cfg(unix)]
    #[test]
    fn a_left_over_lock_shows_before_the_engine_starts() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable as _;

        let dir = std::env::temp_dir().join(format!("lucid-app-window-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let host = Command::new("uname").arg("-n").output().expect("uname");
        let host = String::from_utf8(host.stdout).expect("host name");
        // No system gives a process this number.
        let target = format!("{}-2147483646", host.trim());
        std::os::unix::fs::symlink(target, dir.join("SingletonLock")).expect("lock");

        let (gate, may_start) = leftover::Gate::find(&dir, "LUCID").expect("a lock");
        let (_engine, arriving) = mpsc::channel();
        let app = App {
            shell: Shell::new(Box::new(NoEngine)),
            locked: Some(gate),
            arriving: Some(arriving),
            make_shell: Box::new(Shell::new),
            wire: None,
            failed: None,
            product: "LUCID",
            last_check: Instant::now(),
            relaunch: RelaunchCell::default(),
            restarting: None,
        };
        let mut h = Harness::builder()
            .with_size(egui::Vec2::from(START_SIZE))
            .with_step_dt(0.0)
            .build_ui_state(|ui, app: &mut App| app.frame(ui), app);
        h.run_steps(2);
        assert_eq!(h.query_all_by_label("Starting the engine…").count(), 0);
        assert!(may_start.try_recv().is_err(), "not before the click");
        h.get_by_label("Clean up and start").click();
        h.run_steps(3);
        let _ = h.get_by_label("Starting the engine…");
        assert_eq!(may_start.try_recv(), Ok(()));
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    /// Text only, no picture: the notice stays until it is dismissed.
    #[test]
    fn the_notice_about_running_helpers_names_them() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable as _;

        let mut shell = Shell::new(Box::new(NoEngine));
        shell.show_notice(LEFT_RUNNING, "omp (process 300)");
        let mut h = Harness::builder()
            .with_size(egui::Vec2::from(START_SIZE))
            .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
        h.run_steps(4);
        for text in [LEFT_RUNNING, "omp (process 300)"] {
            let shown = h.query_all_by_label_contains(text).count();
            assert_ne!(shown, 0, "{text}");
        }
    }
}
