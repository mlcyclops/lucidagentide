// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-app`: the LUCID desktop binary that replaces Electron (ADR-R001).
//!
//! Starts the engine through `lucid-shell` ([`boot`]), shows the splash until it answers its
//! health check with this launch's nonce, then the `lucid-ui` shell over a `lucid-api` client.
//! An engine that cannot start shows its reason and never a fake success. Closing the window
//! stops the engine tree. Everything that asks the system for processes runs off the window's thread. `--version` prints the version and exits.
//!
//! A `lucid://` sign-in link, from the start or from a second launch, goes to the engine ([`links`]).

// An installed app opens no console window beside its own.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent_browser;
mod boot;
mod calls;
#[cfg_attr(
    not(windows),
    expect(dead_code, reason = "Windows only; tested on every host")
)]
mod cli_forwarder;
mod dialogs;
#[cfg(all(test, unix))]
#[path = "../../lucid-base/tests/support/exec_file.rs"]
mod exec_file;
mod frameless;
mod links;
#[cfg(target_os = "macos")]
mod mac_menu;
mod notify;
mod old_data;
mod packaged;
mod prefs;
mod screens;
mod session_end;
mod software_gl;
mod update;
mod web;

use std::cell::Cell;
use std::mem;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use eframe::egui;
use lucid_base::version::APP_VERSION;
use lucid_shell::engine::supervisor::LatestOutput;
use lucid_shell::os::single_instance::{self, Instance};
use lucid_shell::os::{deep_link, opener};
use lucid_ui::areas::{
    Engine, MemPrefs, NoEngine, Relaunch, RelaunchOutcome, RelaunchTicket, UiPrefs,
};
use lucid_ui::engine::ApiEngine;
use lucid_ui::shell::{MIN_SIZE, START_SIZE, Shell, WINDOW_TITLE};
use lucid_webview::agent::AgentWindow;

use boot::{EndOnDrop, EngineRun, LIVENESS_EVERY, Launch, OBSERVE_EVERY, lock};
use screens::FailureChoice;

/// The UI preferences store: the JSON file in the app's userData folder (which a contained agent
/// cannot write, unlike `~/.omp`, ADR-0837), or memory when the launch has no such folder. True
/// when a damaged file was set aside, so the choices start from their defaults.
fn open_prefs(user_data: Option<PathBuf>) -> (Box<dyn UiPrefs>, bool) {
    match user_data {
        Some(d) => {
            let kept = prefs::FilePrefs::load(d.join(prefs::FILE_NAME));
            let set_aside = kept.set_aside();
            (Box::new(kept), set_aside)
        }
        None => (Box::new(MemPrefs::default()), false),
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
    /// What the engine prints, for the splash.
    output: LatestOutput,
    ending: Arc<AtomicBool>,
    /// This start copied the old app's data and there are scheduled jobs: said once, when the shell shows.
    jobs_run_again: bool,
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
            engine.wake();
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

/// What follows the window: free the instance lock, stop the engine, then install the update the
/// person chose or start the relaunch. A new process that starts earlier finds the lock held, takes
/// itself for a second launch and quits.
fn after_window<L, E>(
    instance: L,
    engine: E,
    install: Option<update::Installing>,
    relaunch: &RelaunchCell,
) {
    // The lock first, so that a launch by hand while the engine stops becomes the new primary
    // instead of handing its argv to this exiting process.
    drop(instance);
    drop(engine);
    if let Some(install) = install {
        // The installed version starts itself.
        install.run();
    } else if let Some(mut cmd) = lock(relaunch).take()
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
    /// The engine of the old window, once it runs.
    old: web::Engine,
    /// The port of the engine, once it runs: the Preview never shows it as a page.
    port: Option<u16>,
    /// The engine side, on its way from the thread that starts it.
    arriving: Option<Receiver<Result<Wire, String>>>,
    /// Makes the shell over the engine that arrived.
    make_shell: Box<dyn Fn(Box<dyn Engine>) -> Shell>,
    wire: Option<Wire>,
    /// Set when the launch itself failed (no engine to retry).
    failed: Option<String>,
    product: &'static str,
    /// The window's id for the desktop (Wayland `app_id`, X11 class): a release's is its menu entry's name, so
    /// that the dock shows that entry's icon.
    window_id: Option<&'static str>,
    last_check: Instant,
    relaunch: RelaunchCell,
    /// The preferences file was damaged and set aside: said once, when the shell shows.
    prefs_set_aside: Rc<Cell<bool>>,
    /// What the watch beside the window reads and tells.
    watch: Arc<notify::Watch>,
    /// The session ends: the window closes without a question.
    session_over: Arc<AtomicBool>,
    /// The macOS menu's Quit was chosen.
    quit_asked: Arc<AtomicBool>,
    /// What became of each `lucid://` link, to tell the user.
    links_done: Receiver<links::Outcome>,
    /// An engine restart under way: the tickets that asked, and where its outcome arrives.
    restarting: Option<(Vec<RelaunchTicket>, Receiver<RelaunchOutcome>)>,
    /// The update loop; `None` in a build or install that checks nothing.
    updater: Option<update::Handle>,
    /// The install the person chose, run when the window is gone.
    installing: update::Pending,
    /// What the failure screen adds when the version that fails was just installed.
    way_back: Option<String>,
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

    /// What is typed under the splash is kept for the message box. An Enter among it sends nothing.
    fn keep_typed(&mut self, ui: &egui::Ui) {
        self.shell.type_ahead(Shell::typed(ui));
    }

    /// Another shell, over `engine`. What was typed so far goes along.
    fn new_shell(&mut self, engine: Box<dyn Engine>) {
        let typed = self.shell.take_typed_ahead();
        self.shell = (self.make_shell)(engine);
        self.shell.type_ahead(typed);
    }

    /// Takes the engine, or why there is none, once the thread that starts it has said so.
    fn take_arrival(&mut self) {
        if let Some(came) = self.arriving.as_ref().map(Receiver::try_recv)
            && !matches!(came, Err(TryRecvError::Empty))
        {
            self.arriving = None;
            match came {
                Ok(Ok(w)) => {
                    self.new_shell(Box::new(w.engine.clone()));
                    let mut run = lock(&w.run);
                    *lock(&self.old) = run.take_old();
                    self.port = Some(run.port());
                    drop(run);
                    if self.updater.is_some() {
                        self.shell.allow_update_checks();
                    }
                    self.wire = Some(w);
                }
                Ok(Err(why)) => self.failed = Some(why),
                Err(_) => self.failed = Some("The engine could not be started.".to_owned()),
            }
        }
    }

    /// What may not wait until the window is drawn again, since a minimized or covered one is
    /// not: the closes, asked for or not.
    fn heed(&mut self, ctx: &egui::Context) {
        // The end of the session is not asked about.
        if self.session_over.load(Ordering::SeqCst) {
            // Nothing installs on a way out that nobody chose it for.
            drop(update::take(&self.installing));
            self.shell.allow_close();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            ctx.request_repaint();
        }
        // The macOS menu's Quit.
        if self.quit_asked.swap(false, Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            ctx.request_repaint();
        }
        match self.links_done.try_recv() {
            Ok(links::Outcome::SignedIn) => self.shell.show_signed_in(),
            Ok(links::Outcome::Refused) => self.shell.show_notice(
                "Sign-in failed",
                "The engine did not take the sign-in. Sign in again.",
            ),
            Err(_) => {}
        }
        self.shell.set_working_agents(self.watch.working());
        self.hear_updater(ctx);
        self.shell.logic(ctx);
    }

    /// Passes what the update loop says to the shell, and what was pressed to the loop.
    fn hear_updater(&mut self, ctx: &egui::Context) {
        let Some(updater) = &self.updater else {
            return;
        };
        while let Some(told) = updater.told() {
            match told {
                update::Told::Card(card) => self.shell.set_update_state(card),
                update::Told::Notice(text) => self.shell.update_notice(&text),
                update::Told::Warn(title, text) => self.shell.show_notice(&title, &text),
                update::Told::Open(url) => {
                    // The address is the feed's own; a refusal opens nothing.
                    let _ = opener::open_external_http(&url, &opener::SystemOpener);
                }
                update::Told::Install(install) => {
                    *lock(&self.installing) = Some(install);
                    // Closing asks about unsent text and a running answer, like any close.
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            ctx.request_repaint();
        }
        if self.shell.take_stayed() && update::take(&self.installing).is_some() {
            updater.stayed();
        }
        if let Some((version, index)) = self.shell.take_update_choice() {
            updater.choice(version, index);
        }
        if self.shell.take_update_check() {
            updater.check();
        }
    }

    /// The shell, with what the watch beside the window has for it.
    fn draw_shell(&mut self, ui: &mut egui::Ui) {
        if let Some(lane) = self.watch.take_clicked() {
            self.shell.open_agent(&lane);
        }
        if let Some(port) = self.port {
            lucid_ui::areas::preview::set_engine_port(ui.ctx(), port);
        }
        self.shell.ui(ui);
    }

    /// Starts again what an area asked to have restarted: the app, or the engine alone.
    fn restart_as_asked(&mut self, ctx: &egui::Context) {
        if let Some((what, mut tickets)) = self.shell.take_relaunch() {
            let refused = match (what, &self.wire) {
                (Relaunch::App, _) => {
                    let refused = relaunch_app(ctx, &self.relaunch);
                    // The user asked for the restart: it is not asked about again. One
                    // that did not happen leaves the question in place.
                    if refused.is_none() {
                        self.shell.allow_close();
                    }
                    refused
                }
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

    fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        // Takes effect on the next frame, so the first one is drawn unscaled behind the splash.
        ctx.set_zoom_factor(self.shell.scale());
        frameless::resize_edges(&ctx);
        // The macOS menu has no item for Cmd+M.
        if cfg!(target_os = "macos")
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::M))
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        self.take_arrival();
        if let Some((tickets, rx)) = &self.restarting
            && let Ok(outcome) = rx.try_recv()
        {
            self.shell.deliver_relaunch(tickets, &outcome);
            self.restarting = None;
        }
        match self.phase() {
            Phase::Starting => {
                self.keep_typed(ui);
                self.shell.bare_titlebar(ui);
                let product = self.product;
                let door = self.wire.as_ref().map(|w| w.output.door());
                let waits = door.as_ref().and_then(|d| d.waiting());
                egui::CentralPanel::default().show(ui, |ui| screens::splash(ui, product, waits));
                self.shell.close_question(ui);
            }
            Phase::Failed(why) => {
                self.shell.bare_titlebar(ui);
                let offered: &[FailureChoice] = if self.wire.is_some() {
                    &[FailureChoice::Retry, FailureChoice::Quit]
                } else {
                    &[FailureChoice::Quit]
                };
                let choice = egui::CentralPanel::default()
                    .show(ui, |ui| {
                        screens::failure(ui, &why, self.way_back.as_deref(), offered)
                    })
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
                self.shell.close_question(ui);
            }
            Phase::Ready => {
                // This version runs: a failure from here on is not the update's.
                self.way_back = None;
                if self.prefs_set_aside.take() {
                    self.shell.show_notice(PREFS_SET_ASIDE.0, PREFS_SET_ASIDE.1);
                }
                if let Some(w) = &mut self.wire
                    && std::mem::take(&mut w.jobs_run_again)
                {
                    self.shell.show_notice(JOBS_RUN_AGAIN.0, JOBS_RUN_AGAIN.1);
                }
                self.draw_shell(ui);
                if let (Some(updater), Some(w)) = (&self.updater, &self.wire) {
                    updater.engine_up(&w.engine);
                }
                if let Some(w) = &self.wire {
                    // The engine died under a live window: the status line says so at once.
                    if self.last_check.elapsed() >= LIVENESS_EVERY {
                        self.last_check = Instant::now();
                        if let Ok(mut run) = w.run.try_lock() {
                            let down = run.is_down();
                            // A restart from the window marks it itself.
                            if down == w.engine.is_running() && self.restarting.is_none() {
                                if down {
                                    w.engine.mark_down();
                                } else {
                                    w.engine.mark_up();
                                }
                            }
                            if let Some(text) = run.take_notice() {
                                self.shell.show_notice(LEFT_RUNNING, &text);
                            }
                            if let Some(text) = run.take_message() {
                                self.shell.show_notice(ENGINE_CHANGE, &text);
                            }
                        }
                    }
                }
                self.restart_as_asked(&ctx);
            }
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.heed(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.frame(ui);
    }
}

/// Single instance (ADR-0206), keyed on the port-suffixed userData: a second launch hands its
/// argv to the first, which comes to the front and takes the link among them, and quits (`Break`). A lock that cannot be taken
/// does not stop the app (`Continue(None)`), as Electron's lock failing open.
fn single_instance(
    l: &Launch,
    ctx: &Arc<OnceLock<egui::Context>>,
    links: &Sender<String>,
) -> ControlFlow<(), Option<single_instance::InstanceLock>> {
    match single_instance::acquire(&l.user_data, &std::env::args().collect::<Vec<_>>()) {
        Ok(Instance::Secondary) => ControlFlow::Break(()),
        Ok(Instance::Primary(lock)) => {
            let (c, links) = (Arc::clone(ctx), links.clone());
            let _ = lock.listen(move |argv| {
                links::queue(&argv, &links);
                if let Some(c) = c.get() {
                    notify::raise(c);
                }
            });
            ControlFlow::Continue(Some(lock))
        }
        Ok(_) | Err(_) => ControlFlow::Continue(None),
    }
}

/// The title of the notice about programs that may still run.
const LEFT_RUNNING: &str = "Some helper programs are still running";
/// The title of what the front door tells the user.
const ENGINE_CHANGE: &str = "A change to the engine";
/// Title and text of the notice about a preferences file that could not be read.
const PREFS_SET_ASIDE: (&str, &str) = (
    "Your interface choices were reset",
    "The file that keeps them could not be read, so they start from their defaults. It was set aside as lucid-native-ui-prefs.json.bad.",
);
/// The notice of the first start after an update: `lucid job` refuses while only the old app's data folder exists, so
/// scheduled jobs did not run until now.
const JOBS_RUN_AGAIN: (&str, &str) = (
    "Your scheduled jobs run again",
    "They did not run between the update and this start. From now on they run as scheduled.",
);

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
    let mut jobs_run_again = false;
    if let Some(package) = &launch.package {
        // Before the engine, which writes into `~/.omp`, and before anything else of this app does.
        // True at one start only, the one that finishes the copy.
        jobs_run_again = old_data::take_over(&launch.user_data)?
            && old_data::has_jobs(&old_data::jobs_file(&launch.home));
        let today = packaged::day(std::time::SystemTime::now());
        packaged::backup_once(&launch.home.join(".omp"), &launch.user_data, &today)?;
        package.check_once(&launch.user_data)?;
    }
    let (run, client) = EngineRun::start(launch, &end.flag)
        .map_err(|e| format!("The engine could not be started: {e}"))?;
    let output = run.output();
    let run = Arc::clone(end.run.get_or_init(|| Arc::new(Mutex::new(run))));
    let engine = ApiEngine::new(client, repaint)
        .map_err(|e| format!("The engine connection could not be set up: {e}"))?;
    Ok(Wire {
        run,
        engine,
        phase: Arc::new(Mutex::new(Phase::Starting)),
        output,
        ending: Arc::clone(&end.flag),
        jobs_run_again,
    })
}

/// `--check-install`: says which programs a start would use, or why it would not start. Opens nothing.
#[expect(clippy::print_stdout, reason = "its answer goes to stdout")]
fn check_install() -> eframe::Result {
    let whole = |l: Launch| match &l.package {
        Some(p) => p.check().map(|()| l),
        None => Ok(l),
    };
    match Launch::from_env().and_then(whole) {
        Ok(launch) => {
            println!("engine={}", launch.bun.display());
            for (name, value) in launch.runtime_env() {
                println!("{name}={value}");
            }
            Ok(())
        }
        Err(why) => {
            println!("{why}");
            std::process::exit(1)
        }
    }
}

/// `--check-package`: compares the files beside the program with the package's list, and reads and writes nothing of
/// the user's. The Windows Setup and the `AppImage` updater ask a new copy this before it takes the installed one's
/// place.
#[expect(clippy::print_stdout, reason = "its answer goes to stdout")]
fn check_package() {
    let whole = std::env::current_exe()
        .map_err(|e| format!("The app cannot find itself: {e}"))
        .and_then(|exe| packaged::find(&exe, boot::platform()))
        .and_then(|p| p.ok_or_else(|| "No package lies beside the program.".to_owned()))
        .and_then(|p| p.check());
    if let Err(why) = whole {
        println!("{why}");
        std::process::exit(1)
    }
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

/// Looks after the engine and wakes the window when there is something to see, so that a window at
/// rest is not drawn for it. It also marks an engine that is gone and one the front door brought back: a
/// hidden window draws no frame that would do it.
fn watch(run: &Shared<EngineRun>, engine: &ApiEngine, ending: &AtomicBool) {
    let mut marked = false;
    while !ending.load(Ordering::SeqCst) {
        std::thread::sleep(LIVENESS_EVERY);
        let news = run.try_lock().is_ok_and(|mut r| {
            let (up, down) = (engine.is_running(), r.is_down());
            // What a restart from the window marks stays its own.
            let turn = if up && down {
                engine.mark_down();
                marked = true;
                true
            } else if marked && !down {
                marked = false;
                if !up {
                    engine.mark_up();
                }
                !up
            } else {
                down == up
            };
            // Only the running shell takes what there is to tell: any other screen stays at rest.
            turn || up && r.has_news()
        });
        if news {
            engine.wake();
        }
    }
}

/// Starts the engine on a thread of its own, so that the window is there at once. The receiver gets
/// the engine side, its health wait under way.
fn start_engine(
    launch: Launch,
    ctx: Arc<OnceLock<egui::Context>>,
    seat: Arc<agent_browser::Seat>,
    end: Ending,
    seen: Arc<notify::Watch>,
    (links, links_done): (Receiver<String>, Sender<links::Outcome>),
) -> (JoinHandle<()>, Receiver<Result<Wire, String>>) {
    let (tx, rx) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        let product = launch.flavor.product_name;
        let w = wire(&launch, &ctx, &end);
        if let Ok(w) = &w {
            w.settle(wait_ready);
            let (run, ending) = (Arc::clone(&w.run), Arc::clone(&w.ending));
            std::thread::spawn(move || observe(&run, &ending));
            let (run, ending) = (Arc::clone(&w.run), Arc::clone(&w.ending));
            let engine = w.engine.clone();
            std::thread::spawn(move || watch(&run, &engine, &ending));
            let window = AgentWindow {
                engine_port: lock(&w.run).port(),
                store: launch.user_data.join("agent-browser"),
            };
            let (engine, ending) = (w.engine.clone(), Arc::clone(&w.ending));
            std::thread::spawn(move || agent_browser::serve(engine, &seat, window, &ending));
            let (engine, ending) = (w.engine.clone(), Arc::clone(&w.ending));
            let window = Arc::clone(&ctx);
            std::thread::spawn(move || notify::run(&seen, &engine, &window, &ending, product));
            let (engine, ending) = (w.engine.clone(), Arc::clone(&w.ending));
            std::thread::spawn(move || {
                let waker = engine.clone();
                links::serve(&links, &engine, &ending, |outcome| {
                    let _ = links_done.send(outcome);
                    waker.wake();
                });
            });
        }
        // The window may be gone already; then the run is ended through `end`.
        let _ = tx.send(w);
        if let Some(c) = ctx.get() {
            c.request_repaint();
        }
    });
    (thread, rx)
}

/// True once the session ends; the window behind `ctx` is woken to close.
fn heed_session_end(ctx: &Arc<OnceLock<egui::Context>>) -> Arc<AtomicBool> {
    let over = Arc::<AtomicBool>::default();
    let (said, woken) = (Arc::clone(&over), Arc::clone(ctx));
    session_end::listen(move || {
        said.store(true, Ordering::SeqCst);
        if let Some(c) = woken.get() {
            c.request_repaint();
        }
    });
    over
}

/// Makes the shell over an engine; `set_aside` is set when the preferences file was damaged.
fn shells(
    ctx: &Arc<OnceLock<egui::Context>>,
    user_data: Option<PathBuf>,
    set_aside: &Rc<Cell<bool>>,
) -> impl Fn(Box<dyn Engine>) -> Shell + use<> {
    let (dialogs_ctx, told) = (Arc::clone(ctx), Rc::clone(set_aside));
    move |engine| {
        let (kept, damaged) = open_prefs(user_data.clone());
        told.set(told.get() || damaged);
        Shell::new(engine)
            .with_prefs(kept)
            .with_dialogs(Box::new(dialogs::AppDialogs::new(Arc::clone(&dialogs_ctx))))
            .with_file_reveal(Box::new(|path| {
                opener::show_in_folder(path, &opener::SystemOpener)
            }))
    }
}

/// The way back when this start fails, and the updater of an install that updates itself.
fn updates(
    launch: &Result<Launch, String>,
    ctx_cell: &Arc<OnceLock<egui::Context>>,
) -> (Option<String>, Option<update::Handle>) {
    let data = match launch {
        Ok(l) => Some(l.user_data.clone()),
        Err(_) => boot::damaged_install_data(),
    };
    // First: it marks the note that the updater reads.
    let way_back = data.and_then(|d| update::way_back(&d));
    let woken = Arc::clone(ctx_cell);
    let updater = launch.as_ref().ok().and_then(|l| {
        update::Handle::start(l, move || {
            if let Some(c) = woken.get() {
                c.request_repaint();
            }
        })
    });
    (way_back, updater)
}

/// The window of the old app, and the areas it does not offer.
fn old_window(
    launch: &Launch,
    old: &web::Engine,
) -> Option<(web::Engine, &'static [lucid_ui::areas::AreaId])> {
    let creator = launch.flavor.creator_build || launch.capabilities.iter().any(|c| c == "creator");
    let without = if creator { &[] } else { web::CREATOR };
    launch.old_window.then(|| (Arc::clone(old), without))
}

/// `--version`, `--check-install` and `--check-package`: answers on the terminal and opens nothing.
fn asked_only() -> Option<eframe::Result> {
    match std::env::args().nth(1).as_deref() {
        Some("--version") => {
            #[expect(clippy::print_stdout, reason = "--version prints to stdout")]
            {
                println!("{APP_VERSION}");
            }
            Some(Ok(()))
        }
        Some("--check-install") => Some(check_install()),
        Some("--check-package") => {
            check_package();
            Some(Ok(()))
        }
        _ => None,
    }
}

/// Makes this the one window of its data folder, takes the `lucid://` link of the command line and what a release
/// registers. `Break`: another window has it, and got the link.
fn first_start(
    launch: Option<&Launch>,
    ctx: &Arc<OnceLock<egui::Context>>,
) -> ControlFlow<(), (Option<single_instance::InstanceLock>, Receiver<String>)> {
    let (links, arriving) = mpsc::channel();
    links::queue(&std::env::args().collect::<Vec<_>>(), &links);
    let instance = match launch {
        Some(l) => single_instance(l, ctx, &links)?,
        None => None,
    };
    if let Some(l) = launch
        && l.claims_links()
    {
        claim_links(l);
    }
    #[cfg(target_os = "macos")]
    links::apple::watch(links);
    ControlFlow::Continue((instance, arriving))
}

/// What an installed release takes for itself at each start: `lucid://` links, and on Windows the `lucid` command.
fn claim_links(l: &Launch) {
    #[cfg(windows)]
    if let Some(package) = &l.package
        && let Some(local) = std::env::var_os("LOCALAPPDATA")
    {
        cli_forwarder::install(std::path::Path::new(&local), &package.resources);
    }
    // Only Windows needs the launch.
    #[cfg(not(windows))]
    let _ = l;
    // `reg.exe` and `xdg-settings` take their time.
    std::thread::spawn(|| {
        let _ = deep_link::register_protocol_client(
            deep_link::AUTH_PROTOCOL,
            "lucidagentide-desktop.desktop",
            None,
        );
    });
}

/// A release's window id: the name of its menu entry.
fn window_id(l: &Launch) -> Option<&'static str> {
    let release = l.package.as_ref()?.channel == packaged::Channel::Release;
    release.then_some("lucidagentide-desktop")
}

fn main() -> eframe::Result {
    if let Some(answer) = asked_only() {
        return answer;
    }
    lucid_webview::host::prepare();
    let ctx_cell: Arc<OnceLock<egui::Context>> = Arc::default();
    let launch = Launch::from_env();
    let software_gl = std::env::current_exe()
        .ok()
        .and_then(|exe| software_gl::file(&exe, boot::platform()));
    #[cfg(windows)]
    if let Some(file) = &software_gl
        && software_gl::asked(&std::env::args_os().collect::<Vec<_>>())
        && let Err(e) = software_gl::load(file)
    {
        software_gl::no_window(&format!(
            "This Windows has no OpenGL 2, and the software that replaces it cannot be used ({}: {e}). Install LUCID again.",
            file.display()
        ));
        return Ok(());
    }
    let (instance, arriving_links) = match first_start(launch.as_ref().ok(), &ctx_cell) {
        ControlFlow::Break(()) => return Ok(()),
        ControlFlow::Continue(first) => first,
    };
    let user_data = launch.as_ref().ok().map(|l| l.user_data.clone());
    let old = web::Engine::default();
    let offers_old = launch.as_ref().ok().and_then(|l| old_window(l, &old));
    let product = launch.as_ref().map_or("LUCID", |l| l.flavor.product_name);
    let (way_back, updater) = updates(&launch, &ctx_cell);
    let installing = update::Pending::default();
    let window_id = launch.as_ref().ok().and_then(window_id);
    let ending = Ending::default();
    let system_end = ending.clone();
    let watch = Arc::<notify::Watch>::default();
    let session_over = heed_session_end(&ctx_cell);
    let seat = Arc::<agent_browser::Seat>::default();
    let (tell, links_done) = mpsc::channel();
    let (thread, arriving, failed) = match launch {
        Ok(l) => {
            let (thread, rx) = start_engine(
                l,
                Arc::clone(&ctx_cell),
                Arc::clone(&seat),
                ending.clone(),
                Arc::clone(&watch),
                (arriving_links, tell),
            );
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
    let prefs_set_aside = Rc::new(Cell::new(false));
    let make_shell = shells(&ctx_cell, user_data, &prefs_set_aside);
    let relaunch = RelaunchCell::default();
    let app = App {
        old,
        port: None,
        shell: make_shell(Box::new(NoEngine)),
        arriving,
        make_shell: Box::new(make_shell),
        wire: None,
        failed,
        product,
        window_id,
        last_check: Instant::now(),
        relaunch: Arc::clone(&relaunch),
        prefs_set_aside,
        watch,
        session_over,
        quit_asked: Arc::default(),
        links_done,
        restarting: None,
        updater,
        installing: Arc::clone(&installing),
        way_back,
    };
    let r = show(app, ctx_cell, offers_old, &system_end, seat);
    let second = std::env::current_exe().ok().and_then(|exe| {
        let args = std::env::args_os().skip(1);
        software_gl::second_start(&r, software_gl.as_deref(), &exe, args)
    });
    let r = if second.is_some() { Ok(()) } else { r };
    if let Some(cmd) = second {
        *lock(&relaunch) = Some(cmd);
    }
    after_window(instance, end, update::take(&installing), &relaunch);
    #[cfg(windows)]
    if let Err(e) = &r {
        software_gl::no_window(&e.to_string());
    }
    r
}

/// Opens the window and draws `app` in it until it closes.
fn show(
    app: App,
    ctx_cell: Arc<OnceLock<egui::Context>>,
    offers_old: Option<(web::Engine, &'static [lucid_ui::areas::AreaId])>,
    // What the system's end of the session stops; unix hears signals instead.
    #[cfg_attr(
        not(any(windows, target_os = "macos")),
        expect(unused_variables, reason = "Windows and macOS end it from the window")
    )]
    ending: &Ending,
    seat: Arc<agent_browser::Seat>,
) -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(WINDOW_TITLE)
        // `frame: false` (desktop/main.ts:722): the shell draws the title bar itself.
        .with_decorations(false)
        .with_inner_size(START_SIZE)
        .with_min_inner_size(MIN_SIZE);
    viewport.app_id = app.window_id.map(str::to_owned);
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    web::run(
        WINDOW_TITLE,
        options,
        Box::new(move |cc| {
            let _ = ctx_cell.set(cc.egui_ctx.clone());
            #[cfg(target_os = "linux")]
            web::keep_errors_apart(cc);
            #[cfg(target_os = "macos")]
            {
                let (asked, ctx) = (Arc::clone(&app.quit_asked), cc.egui_ctx.clone());
                let ending = ending.clone();
                mac_menu::heed(
                    move || {
                        asked.store(true, Ordering::SeqCst);
                        ctx.request_repaint();
                    },
                    move || boot::session_ends(&ending.run, &ending.flag),
                );
            }
            #[cfg(windows)]
            {
                let ending = ending.clone();
                session_end::heed_windows(cc, move || {
                    boot::session_ends(&ending.run, &ending.flag);
                });
            }
            Ok(Box::new(web::Window::new(
                &cc.egui_ctx,
                offers_old,
                &seat,
                app,
            )))
        }),
    )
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
            None,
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
            let mut shell =
                Shell::new(Box::new(NoEngine)).with_prefs(open_prefs(Some(dir.into())).0);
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

    /// An app without an engine, on its failure screen, whose shell holds a draft typed before.
    fn failed_app() -> App {
        let mut shell = Shell::new(Box::new(NoEngine));
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::Vec2::from(START_SIZE))
            .build_ui(|ui| shell.ui(ui));
        h.run_steps(4);
        h.event(egui::Event::Text("a draft".to_owned()));
        h.run_steps(3);
        drop(h);
        App {
            old: web::Engine::default(),
            port: None,
            shell,
            arriving: None,
            make_shell: Box::new(Shell::new),
            wire: None,
            failed: Some("The engine stopped.".to_owned()),
            product: "LUCID",
            window_id: None,
            last_check: Instant::now(),
            relaunch: RelaunchCell::default(),
            prefs_set_aside: Rc::default(),
            watch: Arc::default(),
            session_over: Arc::default(),
            quit_asked: Arc::default(),
            links_done: mpsc::channel().1,
            restarting: None,
            updater: None,
            installing: update::Pending::default(),
            way_back: None,
        }
    }

    /// A close asked for while nothing is drawn (minimized, covered), and what the app does then.
    fn hidden_close(app: &mut App, ctx: &egui::Context) -> Vec<egui::ViewportCommand> {
        let mut input = egui::RawInput::default();
        let window = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        window.minimized = Some(true);
        window.events.push(egui::ViewportEvent::Close);
        let mut out = ctx.run_logic(&input, |ctx| app.heed(ctx));
        out.viewport_commands
            .remove(&egui::ViewportId::ROOT)
            .unwrap_or_default()
    }

    #[test]
    fn a_hidden_window_asks_and_the_session_end_does_not() {
        use egui::ViewportCommand as Command;
        let mut app = failed_app();
        let ctx = egui::Context::default();
        let sent = hidden_close(&mut app, &ctx);
        assert!(sent.contains(&Command::CancelClose), "{sent:?}");
        assert!(sent.contains(&Command::Minimized(false)), "{sent:?}");
        app.session_over.store(true, Ordering::SeqCst);
        let sent = hidden_close(&mut app, &ctx);
        assert!(sent.contains(&Command::Close), "{sent:?}");
        assert!(!sent.contains(&Command::CancelClose), "{sent:?}");
    }

    /// The failure screen draws no shell, but the shell still holds what was typed.
    #[test]
    fn the_failure_screen_asks_before_the_draft_is_lost() {
        use egui_kittest::kittest::Queryable as _;
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::Vec2::from(MIN_SIZE))
            // eframe calls `logic`, then `ui`.
            .build_ui_state(
                |ui, app: &mut App| {
                    app.heed(ui.ctx());
                    app.frame(ui);
                },
                failed_app(),
            );
        h.run_steps(4);
        h.input_mut()
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .events
            .push(egui::ViewportEvent::Close);
        h.run_steps(4);
        assert!(h.query_by_label_contains("unsent prompt").is_some());
    }

    /// The shell of the start holds the text while the engine is on its way, when it does not come, and the shell over
    /// the engine that came takes it along.
    #[test]
    fn a_close_before_the_engine_is_there_asks_about_what_was_typed() {
        use egui_kittest::kittest::Queryable as _;
        let (coming, arriving) = mpsc::channel();
        let app = App {
            shell: Shell::new(Box::new(NoEngine)),
            arriving: Some(arriving),
            failed: None,
            ..failed_app()
        };
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::Vec2::from(START_SIZE))
            .build_ui_state(
                |ui, app: &mut App| {
                    app.heed(ui.ctx());
                    app.frame(ui);
                },
                app,
            );
        let asks = |h: &mut egui_kittest::Harness<'_, App>| {
            let window = h.input_mut().viewports.entry(egui::ViewportId::ROOT);
            let events = &mut window.or_default().events;
            events.push(egui::ViewportEvent::Close);
            h.run_steps(4);
            let asked = h.query_by_label_contains("unsent prompt").is_some();
            if asked {
                h.key_press(egui::Key::Escape);
                h.run_steps(4);
            }
            asked
        };
        h.run_steps(2);
        assert!(!asks(&mut h), "nothing typed");
        h.event(egui::Event::Text("fix the login test".to_owned()));
        h.run_steps(2);
        assert_eq!(h.state().phase(), Phase::Starting);
        assert!(asks(&mut h), "on its way");
        h.state_mut().new_shell(Box::new(NoEngine));
        assert!(asks(&mut h), "in the next shell");
        drop(coming);
        h.run_steps(2);
        assert!(matches!(h.state().phase(), Phase::Failed(_)));
        assert!(asks(&mut h), "it did not come");
    }

    /// The engine came up once, so what fails later is not the update.
    #[test]
    fn a_version_that_ran_is_not_said_to_have_failed_to_start() {
        use egui_kittest::kittest::Queryable as _;
        let root = std::env::temp_dir().join(format!("lucid-app-ran-{}", std::process::id()));
        let launch = boot::tests::no_engine(&root);
        let wire = wire(&launch, &Arc::default(), &Ending::default()).expect("wire");
        let phase = Arc::clone(&wire.phase);
        let app = App {
            failed: None,
            wire: Some(wire),
            way_back: Some("To go back, start the old one.".to_owned()),
            ..failed_app()
        };
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::Vec2::from(MIN_SIZE))
            .build_ui_state(|ui, app: &mut App| app.frame(ui), app);
        *lock(&phase) = Phase::Failed("No answer.".to_owned());
        h.run_steps(2);
        let shows = |h: &egui_kittest::Harness<'_, App>, text: &str| {
            h.query_all_by_label_contains(text).count() > 0
        };
        assert!(shows(&h, "To go back"));
        *lock(&phase) = Phase::Ready;
        h.run_steps(2);
        *lock(&phase) = Phase::Failed("The engine is gone.".to_owned());
        h.run_steps(2);
        assert!(shows(&h, "The engine is gone."));
        assert!(!shows(&h, "To go back"));
        drop(h);
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn the_notice_that_scheduled_jobs_run_again_shows_its_text() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable as _;

        let mut shell = Shell::new(Box::new(NoEngine));
        shell.show_notice(JOBS_RUN_AGAIN.0, JOBS_RUN_AGAIN.1);
        let mut h = Harness::builder()
            .with_size(egui::Vec2::from(START_SIZE))
            .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
        h.run_steps(4);
        for text in [JOBS_RUN_AGAIN.0, "did not run"] {
            assert_ne!(h.query_all_by_label_contains(text).count(), 0, "{text}");
        }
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
