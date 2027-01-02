// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The engine start of `desktop/main.ts` over `lucid-shell`: where the engine runs and with what
//! ([`Launch`]), then one run of it ([`EngineRun`]): leftover reaping from the run ledger, the
//! per-launch token and nonce, the spawn, the nonce-checked health wait, restart and the stop at
//! the end of the run.
//!
//! The engine runs behind the front door ([`front_door`]), which the supervisor starts, watches and stops in its
//! place; `LUCID_ENGINE_DIRECT=1` starts the engine itself.
//!
//! The UI token goes to the program that is started, on the line for its standard input (without the front door in its
//! env), to the [`lucid_api::Client`], and to the old window when that is on ([`crate::web`]). None of them prints it.
//!
//! Seams left to their owners (named so they can be found):
//! - RUNTIME SEAM: omp and scanner provisioning (`ensureRuntimes`): only the bun lookup and a
//!   managed omp that already exists are passed on.
//! - VAULT SEAM: the vault's part of the launch env (`prepareLocalProviders`, `prepareCredEnv`) and of
//!   `endRun`. The vault main token is minted and handed to the engine.
//! - PORT ROLL SEAM: the busy default port rolls to a free one; the holder text
//!   (`LUCID_PORT_ROLL_HOLDER`) and the dialog of `reapOrphanedEngine` belong here. Leftovers of an
//!   unclean run are reaped from the run ledger.
//!
//! An installed app finds its engine through [`packaged`]. It is the Agent flavor with no capabilities.

use std::fmt::Write as _;
use std::io::{self, Read as _, Seek as _, SeekFrom};
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_base::leftover_reaper::{
    ChildRecord, EngineVerdict, LeftoverTarget, ProcRow, ProcessOps, StopFate, SystemProcesses,
    list_until, plan_leftovers, recorded_alive, stop_processes,
};
use lucid_base::omp_helper::{self, OmpHelpers, Patience};
use lucid_base::processes::own_start_ticks;
use lucid_base::run_ledger::EngineRecord;
use lucid_base::version::APP_VERSION;
use lucid_policy::incident_report::{
    IncidentEvent, IncidentInput, IncidentKind, IncidentLog, IncidentOutcome, IncidentProcess,
    IncidentProcessAction, to_iso_string,
};
use lucid_policy::incident_store::{incident_dir, record_incident};
use lucid_shell::engine::front_door::{self, DoorSays};
use lucid_shell::engine::launch::{
    self, EngineEnvInputs, EnvKeys, FlavorInfo, Install, bun_fallback, flavor_info, identity_port,
    port_explicit, resolve_build_flavor, resolve_engine_spawn, runtime_path, scrub_inherited_env,
    user_data_dir,
};
use lucid_shell::engine::launch_keys::{Nonce, Token};
use lucid_shell::engine::supervisor::{
    EngineTarget, LatestOutput, LoopbackNet, QUIT_BUDGET, Recorded, RestartReason, SERVER_WAIT,
    START_BUDGET, ServerWait, StdSpawner, Supervisor, append_log, pick_free_loopback_port,
    port_accepting,
};
use lucid_shell::os::deep_link;
use lucid_shell::os::run_ledger::{
    PreviousRun, RunLedger, assess_previous_run, read_ledger_text, run_ledger_path, write_ledger,
};
use lucid_ui::areas::RelaunchOutcome;

use crate::packaged::{self, Package};
use crate::prefs;
use crate::web::OldEngine;
use lucid_ui::old_window;

/// `1` turns the old window on and `0` off, whatever the setting says.
const OLD_WINDOW: &str = "LUCID_OLD_WINDOW";

/// The supervisor the app runs.
pub(crate) type Sup = Supervisor<StdSpawner, LoopbackNet, SystemProcesses>;

/// Node's `process.platform` for this build.
pub(crate) fn platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        other => other,
    }
}

/// Electron's `app.getPath("appData")`.
fn app_data(home: &Path) -> PathBuf {
    let env_dir = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    match platform() {
        "win32" => env_dir("APPDATA").unwrap_or_else(|| home.join("AppData").join("Roaming")),
        "darwin" => home.join("Library").join("Application Support"),
        _ => env_dir("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")),
    }
}

/// The data folder of an installed app whose package cannot be used, for which there is no [`Launch`]; `None` in a
/// source checkout. It is a release's folder, for only a release updates itself.
pub(crate) fn damaged_install_data() -> Option<PathBuf> {
    packaged::find(&std::env::current_exe().ok()?, platform()).err()?;
    let flavor = flavor_info(resolve_build_flavor(None, Some("agent")));
    let port = std::env::var("LUCID_PORT").ok();
    let port = port.as_deref().filter(|p| !p.trim().is_empty());
    let base = app_data(&std::env::home_dir()?).join(flavor.product_name);
    Some(user_data_dir(
        &base,
        identity_port(port, flavor.default_port),
        flavor.default_port,
    ))
}

/// `resolveBun` (`desktop/runtime.ts:89`) minus the bundled copy: `~/.bun/bin`, the system bins,
/// then the first absolute PATH entry that holds it.
fn resolve_bun(home: &Path) -> Option<PathBuf> {
    let exe = if platform() == "win32" {
        "bun.exe"
    } else {
        "bun"
    };
    let mut dirs = vec![home.join(".bun").join("bin")];
    if platform() != "win32" {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    }
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path).filter(|d| d.is_absolute()));
    }
    dirs.into_iter().map(|d| d.join(exe)).find(|p| p.is_file())
}

/// The repo the dev engine runs from: the first ancestor of this executable holding
/// `desktop/dev.ts`, else, in a debug build, the checkout this binary was built from. A release build does not
/// know the build machine's folders (as `lucid_base::repo_root`).
fn dev_repo(exe: &Path) -> Option<PathBuf> {
    let has_dev = |d: &Path| d.join("desktop").join("dev.ts").is_file();
    let found = exe.ancestors().find(|d| has_dev(d)).map(Path::to_owned);
    #[cfg(debug_assertions)]
    let found = found.or_else(|| {
        let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        has_dev(&built).then_some(built)
    });
    found
}

/// Where and how the engine of this launch runs. `Debug` prints env keys only.
#[derive(Clone)]
pub(crate) struct Launch {
    /// `REPO`.
    pub(crate) repo: PathBuf,
    /// The (port-suffixed) userData dir.
    pub(crate) user_data: PathBuf,
    /// `homedir()`.
    pub(crate) home: PathBuf,
    /// Where the engine binds, unless it is busy at start and not explicit (then it rolls).
    pub(crate) port: u16,
    /// `PORT_EXPLICIT`: `LUCID_PORT` was set; an explicit port never rolls.
    pub(crate) port_explicit: bool,
    /// The identity port (JS number).
    pub(crate) identity_port: f64,
    /// The inherited env, scrubbed. May hold secrets: `Debug` prints its keys only.
    pub(crate) inherited: Vec<(String, String)>,
    /// The installed app's own programs; `None` in a source checkout.
    pub(crate) package: Option<Package>,
    /// The build flavor.
    pub(crate) flavor: &'static FlavorInfo,
    /// `LUCID_BUILD_CAPABILITIES` of a dev run.
    pub(crate) capabilities: Vec<String>,
    /// The bun that runs `desktop/dev.ts` and server plugins (the fallback path when none was found).
    pub(crate) bun: PathBuf,
    /// This process's executable (`LUCID_HOST_EXE`).
    pub(crate) host_exe: PathBuf,
    /// Whether what is not ported opens in the old window.
    pub(crate) old_window: bool,
    /// The front door's program: beside the packaged engine, in a dev run beside this one. `None` starts the engine
    /// without it.
    pub(crate) front_door: Option<PathBuf>,
}

impl std::fmt::Debug for Launch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Launch")
            .field("repo", &self.repo)
            .field("user_data", &self.user_data)
            .field("port", &self.port)
            .field(
                "inherited",
                &self.inherited.iter().map(|(k, _)| k).collect::<Vec<_>>(),
            )
            .field("flavor", &self.flavor.name)
            .field("bun", &self.bun)
            .finish_non_exhaustive()
    }
}

impl Launch {
    /// This launch, read from the environment as `desktop/main.ts` does at module load.
    ///
    /// # Errors
    /// The user-facing reason the engine cannot be started at all.
    pub(crate) fn from_env() -> Result<Self, String> {
        let p = platform();
        let mut inherited: Vec<(String, String)> = std::env::vars().collect();
        scrub_inherited_env(&mut inherited, p);
        let keys = EnvKeys::for_platform(p);
        let get = |k: &str| env_value(&inherited, keys, k);
        let host_exe =
            std::env::current_exe().map_err(|e| format!("The app cannot find itself: {e}"))?;
        let package = packaged::find(&host_exe, p)?;
        let flavor = flavor_info(resolve_build_flavor(
            get("LUCID_BUILD_FLAVOR").as_deref(),
            package.as_ref().map(|_| "agent"),
        ));
        let lucid_port = get("LUCID_PORT").filter(|v| package.is_none() || !v.trim().is_empty());
        let named = lucid_port.as_deref();
        let preview = package
            .as_ref()
            .filter(|p| p.channel == packaged::Channel::Preview);
        let identity = identity_port(
            named.or(preview.map(|_| packaged::PORT)),
            flavor.default_port,
        );
        // Number -> port without a cast: "5319" parses, NaN, fractions and 0 do not.
        let port: u16 = format!("{identity}")
            .parse()
            .ok()
            .filter(|p| *p != 0)
            .ok_or_else(|| {
                format!(
                    "LUCID_PORT is set to {:?}, which is not a port number.",
                    lucid_port.as_deref().unwrap_or_default()
                )
            })?;
        let home = std::env::home_dir().ok_or("This account has no home folder.")?;
        let base = app_data(&home).join(flavor.product_name);
        let user_data = user_data_dir(&base, identity, flavor.default_port);
        let repo = match &package {
            Some(p) => p.repo(),
            None => dev_repo(&host_exe).ok_or(
                "No engine to start: this build is not packaged and no LUCID checkout (desktop/dev.ts) was found.",
            )?,
        };
        // A packaged build never takes capabilities from the environment (ADR-0829).
        let capabilities = get("LUCID_BUILD_CAPABILITIES")
            .filter(|_| package.is_none())
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_owned)
            .collect();
        let bun = match &package {
            Some(p) => p.bun.clone(),
            None => resolve_bun(&home).unwrap_or_else(|| bun_fallback(&home, p)),
        };
        let old_window = match get(OLD_WINDOW).as_deref() {
            Some("1") => true,
            Some("0") => false,
            _ => prefs::read(&user_data, old_window::SETTING).as_deref() == Some("1"),
        };
        let direct = get(front_door::DIRECT).as_deref() == Some("1");
        let programs = package
            .as_ref()
            .map_or_else(|| host_exe.with_file_name(""), |p| p.repo().join("bin"));
        let front_door = (!direct).then(|| programs.join(front_door::exe_name(p)));
        Ok(Self {
            repo,
            user_data,
            home,
            port,
            port_explicit: port_explicit(lucid_port.as_deref()),
            identity_port: identity,
            inherited,
            package,
            flavor,
            capabilities,
            bun,
            host_exe,
            front_door,
            old_window,
        })
    }

    /// Whether this app registers `lucid://` as its own: a release on the released app's port (`claimsProtocol`).
    pub(crate) fn claims_links(&self) -> bool {
        self.package
            .as_ref()
            .is_some_and(|p| p.channel == packaged::Channel::Release)
            && deep_link::claims_protocol(self.identity_port, self.flavor.default_port)
    }

    /// The `ensureRuntimes` env (RUNTIME SEAM: no provisioning, only what already exists).
    pub(crate) fn runtime_env(&self) -> Vec<(String, String)> {
        let mut env = self.programs_env();
        if self.old_window {
            // `desktop/dev.ts`: it takes frame tickets and tells every window of an answered question.
            env.push(("LUCID_COMPANION".to_owned(), "1".to_owned()));
        }
        env
    }

    fn programs_env(&self) -> Vec<(String, String)> {
        let p = platform();
        let inherited_path = env_value(&self.inherited, EnvKeys::for_platform(p), "PATH");
        if let Some(package) = &self.package {
            let mut env = package.env(inherited_path.as_deref(), p);
            env.extend(packaged::own_env(&self.user_data, package.channel));
            return env;
        }
        let omp_global = self.user_data.join("runtimes").join("bun-global");
        let mut env = Vec::new();
        if self.bun.is_absolute() && self.bun.is_file() {
            env.push(("LUCID_BUN_BIN".to_owned(), self.bun.display().to_string()));
        }
        let omp = omp_global
            .join("bin")
            .join(if p == "win32" { "omp.exe" } else { "omp" });
        if omp.is_file() {
            env.push(("LUCID_OMP_BIN".to_owned(), omp.display().to_string()));
        }
        env.push((
            "PATH".to_owned(),
            runtime_path(
                self.bun.is_file().then_some(self.bun.as_path()),
                &omp_global,
                inherited_path.as_deref(),
                &self.repo,
                p,
                Path::exists,
            ),
        ));
        env
    }

    /// What the old window needs of the engine on `port`, when it is switched on.
    fn old_engine(&self, port: u16, token: &Token) -> Option<OldEngine> {
        self.old_window.then(|| OldEngine {
            origin: format!("http://127.0.0.1:{port}"),
            token: token.expose().to_owned(),
            store: self.user_data.join("old-window"),
        })
    }

    /// The program and arguments of the engine.
    fn engine_spawn(&self) -> launch::EngineSpawn {
        let mut spawn = resolve_engine_spawn(
            self.install(),
            &self.repo,
            &self.bun,
            Path::exists,
            platform(),
        );
        if self.package.is_some() {
            spawn.args = Package::engine_args();
        }
        spawn
    }

    fn install(&self) -> Install {
        if self.package.is_some() {
            Install::Packaged
        } else {
            Install::Dev
        }
    }

    /// Whether the front door is there, when it is to be used.
    fn check_front_door(&self) -> io::Result<()> {
        let Some(door) = self.front_door.as_ref().filter(|d| !d.is_file()) else {
            return Ok(());
        };
        let fix = if self.package.is_some() {
            "Install the app again"
        } else {
            "Build it with `cargo build -p lucid-engine`"
        };
        let (door, direct) = (door.display(), front_door::DIRECT);
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{door} is missing. {fix}, or set {direct}=1 to run without it."),
        ))
    }

    /// engine.log under userData.
    pub(crate) fn log_path(&self) -> PathBuf {
        self.user_data.join("engine.log")
    }
}

/// The value of `key` in `vars`, comparing names as the platform does: Windows ignores ASCII case,
/// as `process.env` does.
fn env_value(vars: &[(String, String)], keys: EnvKeys, key: &str) -> Option<String> {
    vars.iter()
        .find(|(k, _)| keys.same(k, key))
        .map(|(_, v)| v.clone())
}

fn epoch_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or_default()
        .floor()
}

/// A whole number of milliseconds as the incident keeps it.
fn whole_ms(ms: f64) -> i64 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a time in ms; `as` saturates"
    )]
    let ms = ms as i64;
    ms
}

fn now_ms() -> i64 {
    whole_ms(epoch_ms())
}

/// The last non-blank line of the engine's output (`bestEngineLine`, roughly), the front door's own left out.
fn last_line(tail: &str) -> Option<&str> {
    let of_engine = |l: &&str| !l.is_empty() && !l.contains(front_door::LOG_MARK);
    tail.lines().map(str::trim).rfind(of_engine)
}

/// The file of LUCID that Bun did not find when it read the engine's sources, by its full path.
fn missing_file(tail: &str) -> Option<String> {
    let (_, rest) = tail.split_once("Cannot find module '")?;
    let (file, rest) = rest.split_once("' from '")?;
    let (from, _) = rest.split_once('\'')?;
    if !file.starts_with('.') {
        return None;
    }
    let slash = if from.contains('\\') { '\\' } else { '/' };
    let mut path: Vec<&str> = from.split(slash).collect();
    path.pop();
    for part in file.split('/') {
        match part {
            "." => {}
            ".." => {
                path.pop();
            }
            _ => path.push(part),
        }
    }
    Some(path.join(&slash.to_string()))
}

/// The run ledger of this run, and whether its file is ours to write.
#[derive(Debug)]
struct Book {
    ledger: RunLedger,
    path: PathBuf,
    /// Another LUCID that still runs may own the file. Then this run stays out of it until
    /// [`Self::claim`] sees that the other one is done.
    ours: bool,
}

impl Book {
    fn save(&mut self, now: Recorded) {
        let next = RunLedger {
            engine: now.engine,
            earlier: now.earlier,
            children: now.children,
            ..self.ledger.clone()
        };
        if next != self.ledger {
            self.ledger = next;
            self.write();
        }
    }

    fn write(&self) {
        if self.ours {
            write_ledger(&self.path, &self.ledger);
        }
    }

    /// Takes the file over once its owner has quit or, by the listing `rows`, is gone. Returns the ledger
    /// of an owner that did not end cleanly: the file keeps it until the caller has dealt with it.
    fn claim(&mut self, rows: Option<&[ProcRow]>) -> Option<RunLedger> {
        if self.ours {
            return None;
        }
        let text = read_ledger_text(&self.path);
        if let PreviousRun::Unclean(l) = assess_previous_run(text.as_deref(), self.ledger.main_pid)
        {
            self.ours = rows.is_some_and(|rows| !l.main_is_running(rows));
            return self.ours.then_some(l);
        }
        self.ours = true;
        self.write();
        None
    }
}

/// What the startup recovery did about an unclean previous run.
#[derive(Debug, Default)]
struct Recovery {
    /// The engine.log lines; empty when there was nothing to recover.
    log: String,
    /// What may still run from before.
    left: Vec<LeftoverTarget>,
    /// Engines that could not be stopped.
    earlier: Vec<EngineRecord>,
    /// The ledger must stay as it is: its run is alive, or that could not be looked up.
    keep_ledger: bool,
    /// The process list could not be read, so nothing else here says anything.
    unchecked: bool,
    /// What the incident report says happened; empty when the previous run is still open.
    events: Vec<IncidentEvent>,
    /// The leftovers it tried to stop.
    processes: Vec<IncidentProcess>,
}

impl Recovery {
    /// Its report begins with the run that did not end cleanly.
    fn after(prev: &RunLedger) -> Self {
        let version = if prev.app_version.is_empty() {
            "unknown"
        } else {
            &prev.app_version
        };
        let what = format!(
            "The previous run (version {version}, main process {}) started and never recorded a clean exit.",
            prev.main_pid
        );
        let at = whole_ms(prev.main_started_at);
        Self {
            events: vec![IncidentEvent { at, what }],
            ..Self::default()
        }
    }

    /// One leftover it tried to stop.
    fn tried(&mut self, t: &LeftoverTarget, fate: StopFate) {
        self.processes.push(IncidentProcess {
            pid: i64::from(t.row.pid),
            name: t.row.name.clone(),
            role: t.role.to_owned(),
            started_at: t.row.started_at.and_then(to_iso_string),
            action: if fate == StopFate::Stopped {
                IncidentProcessAction::Stopped
            } else {
                IncidentProcessAction::StopFailed
            },
        });
    }

    fn event(&mut self, what: impl Into<String>) {
        let at = now_ms();
        self.events.push(IncidentEvent {
            at,
            what: what.into(),
        });
    }
}

/// `ENGINE_VERDICT_TEXT`, `main.ts`.
fn verdict_text(v: EngineVerdict) -> &'static str {
    match v {
        EngineVerdict::NoRecord => "The previous run recorded no engine process",
        EngineVerdict::AliveOurs => {
            "The previous run's engine was still running (its pid, image path and start time match the run ledger)"
        }
        EngineVerdict::Gone => "The previous run's engine had already exited",
        EngineVerdict::PidReused => {
            "The previous run's engine had exited and its process id now belongs to an unrelated program, which was left alone"
        }
    }
}

/// The report of an unclean previous run (`recoverFromUncleanExit`, `main.ts`), which the window
/// shows while it restores the session. `log` is the end of engine.log.
fn incident(found: &Recovery, l: &Launch, log: String) -> IncidentInput {
    let stopped = found
        .processes
        .iter()
        .any(|p| p.action == IncidentProcessAction::Stopped);
    let product = l.flavor.product_name;
    let summary = if stopped {
        format!(
            "{product} did not shut down cleanly last time and left processes running. They were identified from the run ledger and stopped before the new engine started. The window will try to resume the previous chat session."
        )
    } else {
        format!(
            "{product} did not shut down cleanly last time (a crash, a forced close, or a power loss). No leftover processes needed stopping. The window will try to resume the previous chat session."
        )
    };
    IncidentInput {
        kind: if stopped {
            IncidentKind::LeftoverProcesses
        } else {
            IncidentKind::UncleanShutdown
        },
        outcome: IncidentOutcome::Pending,
        product: product.to_owned(),
        version: APP_VERSION.to_owned(),
        platform: platform().to_owned(),
        // `process.arch`.
        arch: match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            other => other,
        }
        .to_owned(),
        summary,
        events: found.events.clone(),
        processes: Some(found.processes.clone()),
        logs: Some(vec![IncidentLog {
            name: "engine.log (tail)".to_owned(),
            text: log,
        }]),
        home: Some(l.home.display().to_string()),
    }
}

/// Writes what was done into engine.log, and the incident into `<userData>/incidents`, where the
/// engine reads it for the window.
fn record(found: &Recovery, l: &Launch, log: &Path) {
    append_log(log, "startup recovery", &found.log);
    if found.events.is_empty() {
        return;
    }
    let input = incident(found, l, log_tail(log));
    let dir = incident_dir(
        Some(&l.user_data.display().to_string()),
        input.home.as_deref(),
    );
    let line = match record_incident(&input, dir.as_deref(), now_ms()) {
        Some(meta) => format!("- Incident {} recorded.\n", meta.id),
        None => "- The incident report could not be written.\n".to_owned(),
    };
    append_log(log, "startup recovery", &line);
}

/// The last part of `log`, for a report; empty when it cannot be read.
fn log_tail(log: &Path) -> String {
    const MOST: u64 = 64 * 1024;
    let read = || -> io::Result<Vec<u8>> {
        let mut f = std::fs::File::open(log)?;
        let len = f.metadata()?.len();
        f.seek(SeekFrom::Start(len.saturating_sub(MOST)))?;
        let mut bytes = Vec::new();
        f.take(MOST).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    String::from_utf8_lossy(&read().unwrap_or_default()).into_owned()
}

/// Startup recovery (`desktop/main.ts:296`): a run that died leaves its engine behind. A run that still
/// lives (this app without its instance lock, or one that is closing) uses its engine. Over by `end`.
fn recover(
    ops: &mut impl ProcessOps,
    prev: &RunLedger,
    self_pid: u32,
    platform: &str,
    end: Duration,
) -> Recovery {
    let mut out = Recovery::after(prev);
    let rows = match list_until(ops, None, end) {
        Ok(rows) => rows,
        Err(e) => {
            let _ = writeln!(
                out.log,
                "- The previous run (main pid {}) did not end cleanly, and the process list could not be read ({e}): nothing was stopped.",
                prev.main_pid
            );
            (out.keep_ledger, out.unchecked) = (true, true);
            out.event("The process list could not be read, so nothing was stopped.");
            return out;
        }
    };
    if prev.main_is_running(&rows) {
        let _ = writeln!(
            out.log,
            "- The previous run (main pid {}) is still open; its engine was left alone.",
            prev.main_pid
        );
        out.keep_ledger = true;
        out.events.clear();
        return out;
    }
    let _ = writeln!(
        out.log,
        "- The previous run (main pid {}) did not end cleanly.",
        prev.main_pid
    );
    if prev.engine.is_none() {
        out.log
            .push_str("- The previous run recorded no engine process.\n");
        out.event("The previous run recorded no engine process, so there was nothing to stop.");
    }
    let at = epoch_ms();
    let mut targets: Vec<LeftoverTarget> = Vec::new();
    for engine in prev.engine.iter().chain(&prev.earlier) {
        let plan = plan_leftovers(&rows, Some(engine), self_pid, platform, None, at);
        let _ = writeln!(
            out.log,
            "- Engine pid {}: {}",
            engine.pid,
            plan.engine_verdict.as_str()
        );
        out.event(format!(
            "{}. {} leftover process(es) were proven to belong to it.",
            verdict_text(plan.engine_verdict),
            plan.targets.len()
        ));
        targets.extend(plan.targets);
        out.left.extend(plan.unproven);
    }
    out.left
        .extend(recorded_alive(&rows, &prev.children, self_pid));
    let stop: Vec<ProcRow> = targets.iter().map(|t| t.row.clone()).collect();
    let fates = stop_processes(ops, &stop, platform, None, end);
    let mut failed = Vec::new();
    for (t, (pid, fate)) in targets.into_iter().zip(fates) {
        let (name, role) = (&t.row.name, t.role);
        let _ = writeln!(out.log, "- {}: pid {pid} {name} ({role})", fate.as_str());
        out.tried(&t, fate);
        if fate == StopFate::StopFailed {
            let mut engines = prev.engine.iter().chain(&prev.earlier);
            out.earlier
                .extend(engines.find(|e| e.pid == u64::from(pid)).cloned());
            failed.push(t);
        }
    }
    if !out.processes.is_empty() {
        let gone = out.processes.len() - failed.len();
        out.event(format!(
            "Stopped {gone} of {} leftover process(es).",
            out.processes.len()
        ));
    }
    // Helpers often end by themselves once their engine is gone.
    if !stop.is_empty()
        && !out.left.is_empty()
        && let Ok(rows) = list_until(ops, None, end)
    {
        out.left.retain(|t| {
            rows.iter()
                .any(|r| r.pid == t.row.pid && r.name == t.row.name)
        });
    }
    let mut seen: Vec<u32> = stop.iter().map(|r| r.pid).collect();
    out.left.retain(|t| {
        let first = !seen.contains(&t.row.pid);
        seen.push(t.row.pid);
        first
    });
    for t in &out.left {
        let (pid, name, why) = (t.row.pid, &t.row.name, &t.why);
        let _ = writeln!(
            out.log,
            "- left running, not proven ours: pid {pid} {name} ({why})"
        );
    }
    out.left.extend(failed);
    out
}

/// The run ledger's records of `left`.
fn child_records(left: Vec<LeftoverTarget>) -> Vec<ChildRecord> {
    let record = |r: ProcRow| ChildRecord {
        pid: r.pid,
        started_at: r.started_at,
        name: r.name,
    };
    left.into_iter().map(|t| record(t.row)).collect()
}

/// What the user is told about programs that may still run, `None` when there are none. `unchecked`: it
/// could not be looked up, so there may be others.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the two parts of the notice"
)]
fn left_running_notice<'a>(
    product: &str,
    left: impl Iterator<Item = &'a LeftoverTarget>,
    unchecked: bool,
) -> Option<String> {
    const NAMED: usize = 4;
    let names: Vec<String> = left
        .map(|t| format!("{} (process {})", t.row.name, t.row.pid))
        .collect();
    let shown = names.get(..NAMED).unwrap_or(&names).join(", ");
    let more = names.len().saturating_sub(NAMED);
    let more = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    let mut parts = Vec::new();
    if !names.is_empty() {
        parts.push(format!(
            "{product} left these running because they may not belong to it, or could not close them: {shown}{more}. Close them yourself if you do not need them."
        ));
    }
    if unchecked {
        parts.push(format!(
            "{product} could not check which programs its engine left running, so some may still be running."
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The front door's message when it is not the one in `heard`, which it replaces. Its number is part of it: the same
/// words said again are a new message, and so is the first message of the next front door.
fn new_message(heard: &mut Option<(u32, String)>, door: &DoorSays) -> Option<String> {
    let now = door.for_the_user();
    if now == heard.as_ref().map(|(n, text)| (*n, text.as_str())) {
        return None;
    }
    *heard = now.map(|(n, text)| (n, text.to_owned()));
    now.map(|(_, text)| text.to_owned())
}

/// One run of the engine.
#[derive(Debug)]
pub(crate) struct EngineRun {
    sup: Sup,
    book: Book,
    /// What the user has not been told yet: programs that may still run.
    notice: Option<String>,
    /// The front door's last message for the user, which has been shown, and its number.
    heard: Option<(u32, String)>,
    port: u16,
    log: PathBuf,
    output: LatestOutput,
    product: &'static str,
    package: Option<Package>,
    /// For the old window, until it is taken; `None` when that is off.
    old: Option<OldEngine>,
    /// Where the helpers of this run's agents are.
    omp_helpers: Vec<PathBuf>,
}

/// Makes the data folder for the user alone, when it is not there. LUCID starts no omp from a data folder that others
/// may write, which a new folder would be under a wide umask. One that is there stays as it is.
fn make_data_folder(folder: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(folder)
}

/// P-PORTGUARD.4: a default port that is still busy rolls to a free one. An explicit port never rolls.
fn engine_port(l: &Launch) -> u16 {
    if !l.port_explicit && port_accepting(l.port) {
        pick_free_loopback_port().unwrap_or(l.port)
    } else {
        l.port
    }
}

impl EngineRun {
    /// Reap what an unclean previous run left, mint the token and nonce, write the run ledger and
    /// spawn the engine. Returns the client that carries the token. Blocks up to [`START_BUDGET`]: not
    /// for the thread that draws the window. Starts nothing once `ending` is set.
    ///
    /// # Errors
    /// userData cannot be created, the OS random source failed, the HTTP client cannot be built, or
    /// the app is closing.
    pub(crate) fn start(
        l: &Launch,
        ending: &Arc<AtomicBool>,
    ) -> io::Result<(Self, lucid_api::Client)> {
        Self::start_with(l, ending, SystemProcesses::new())
    }

    /// [`Self::start`], with the process table it reads.
    fn start_with(
        l: &Launch,
        ending: &Arc<AtomicBool>,
        mut procs: SystemProcesses,
    ) -> io::Result<(Self, lucid_api::Client)> {
        let p = platform();
        let started = Instant::now();
        l.check_front_door()?;
        make_data_folder(&l.user_data).map_err(|e| {
            let folder = l.user_data.display();
            let why = format!("the data folder {folder} cannot be made ({e}). Make sure that your user may write there and that the disk is not full.");
            io::Error::new(e.kind(), why)
        })?;
        let self_pid = std::process::id();
        let ledger_path = run_ledger_path(&l.user_data);
        let log = l.log_path();
        let mut found = Recovery::default();
        if let PreviousRun::Unclean(prev) =
            assess_previous_run(read_ledger_text(&ledger_path).as_deref(), self_pid)
        {
            let end = procs.now() + START_BUDGET;
            found = recover(&mut procs, &prev, self_pid, p, end);
            record(&found, l, &log);
        }
        let port = engine_port(l); // after the reap, as in main.ts:1687
        let token = Token::generate()?;
        let vault_token = Token::generate()?;
        let nonce = Nonce::generate()?;
        let client = lucid_api::Client::new(port, token.expose())
            .map_err(|e| io::Error::other(e.to_string()))?;
        let runtime_env = l.runtime_env();
        let old = l.old_engine(port, &token);
        let inputs = EngineEnvInputs {
            inherited: &l.inherited,
            runtime_env: &runtime_env,
            local_provider_env: &[],
            cred_env: &[],
            flavor: l.flavor,
            build_capabilities: &l.capabilities,
            user_data: &l.user_data,
            home: &l.home,
            resources_path: l.package.as_ref().map(|p| p.resources.as_path()),
            port: f64::from(port),
            identity_port: l.identity_port,
            port_roll_holder: None,
            main_token: &token,
            vault_main_token: &vault_token,
            engine_nonce: &nonce,
            main_pid: self_pid,
            host_exe: &l.host_exe,
            plugin_exe: &l.bun,
            platform: p,
        };
        let mut plan = launch::plan(l.engine_spawn(), &l.repo, &inputs);
        if let Some(door) = &l.front_door {
            plan = front_door::put_in_front(door.clone(), plan, port, &token, &vault_token);
        }
        drop((token, vault_token));
        let output = LatestOutput::default();
        let mut sup = Supervisor::new(
            StdSpawner {
                log: Some(log.clone()),
                output: output.clone(),
            },
            LoopbackNet,
            procs,
            EngineTarget {
                plan,
                port,
                nonce,
                platform: p.to_owned(),
                self_pid,
                ending: Arc::clone(ending),
            },
        );
        let notice = left_running_notice(l.flavor.product_name, found.left.iter(), found.unchecked);
        sup.carry(found.earlier, child_records(found.left));
        let mut ledger = RunLedger::fresh(self_pid, epoch_ms(), port, APP_VERSION);
        ledger.main_start_ticks = own_start_ticks();
        let mut book = Book {
            ledger,
            path: ledger_path,
            ours: !found.keep_ledger,
        };
        if ending.load(Ordering::SeqCst) {
            // The old ledger stays: it still names what the recovery could not settle.
            return Err(io::Error::other("the app is closing"));
        }
        book.save(sup.recorded());
        book.write();
        let left = START_BUDGET.saturating_sub(started.elapsed());
        sup.start(left, &mut |r| book.save(r));
        let run = Self {
            sup,
            book,
            notice,
            heard: None,
            port,
            log,
            output,
            product: l.flavor.product_name,
            package: l.package.clone(),
            old,
            omp_helpers: omp_helper::folders(|name| std::env::var_os(name), &l.home),
        };
        Ok((run, client))
    }

    /// The port the engine listens on.
    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    /// Takes what the old window needs of this engine. It holds the token, so nothing else gets it.
    pub(crate) fn take_old(&mut self) -> Option<OldEngine> {
        self.old.take()
    }

    /// Writes down what the engine has started so far (see [`Supervisor::observe`]), and recovers from
    /// another run that kept the ledger until now and died. Blocks for one process query, in the second
    /// case up to [`START_BUDGET`] more.
    pub(crate) fn observe(&mut self) {
        self.observe_with(&mut SystemProcesses::new());
    }

    /// [`Self::observe`], with the process table a late recovery reads.
    fn observe_with(&mut self, procs: &mut impl ProcessOps) {
        let rows = self.sup.observe();
        let Some(prev) = self.book.claim(rows.as_deref()) else {
            self.book.save(self.sup.recorded());
            return;
        };
        let end = procs.now() + START_BUDGET;
        let found = recover(procs, &prev, std::process::id(), platform(), end);
        append_log(&self.log, "recovery", &found.log);
        let notice = left_running_notice(self.product, found.left.iter(), found.unchecked);
        self.notice = notice.or(self.notice.take());
        if found.unchecked {
            // Still unsettled: on record until a later look.
            let engines = prev.engine.into_iter().chain(prev.earlier);
            self.sup.carry(engines.collect(), prev.children);
        } else {
            self.sup.carry(found.earlier, child_records(found.left));
        }
        self.book.save(self.sup.recorded());
        self.book.write();
    }

    /// The engine's output, to be read while this run is busy.
    pub(crate) fn output(&self) -> LatestOutput {
        self.output.clone()
    }

    /// No engine answers now.
    pub(crate) fn is_down(&mut self) -> bool {
        self.exited() || self.is_between_engines()
    }

    /// [`Self::take_notice`] or [`Self::take_message`] has something.
    pub(crate) fn has_news(&self) -> bool {
        self.notice.is_some() || new_message(&mut self.heard.clone(), &self.sup.door()).is_some()
    }

    /// What the user should be told, once.
    pub(crate) fn take_notice(&mut self) -> Option<String> {
        self.notice.take()
    }

    /// What the front door tells the user, each message once.
    pub(crate) fn take_message(&mut self) -> Option<String> {
        new_message(&mut self.heard, &self.sup.door())
    }

    /// The user-facing reason when a foreign program answered on the port.
    fn foreign_why(&self) -> String {
        let (port, product) = (self.port, self.product);
        format!(
            "Another program on this computer is already listening on port {port}, the port {product}'s engine uses. {product} refuses to display a foreign program and never renders it. To fix this, quit that program and relaunch {product}, or launch a separate {product} instance on another port."
        )
    }

    /// The user-facing reason our engine did not answer.
    fn down_why(&mut self) -> String {
        // A damaged file says more than the end of the program it broke.
        if let Some(Err(damage)) = self.package.as_ref().map(Package::check) {
            return damage;
        }
        let port = self.port;
        // Its last lines can arrive a moment after its end.
        for _ in 0..20 {
            if self.sup.exit().is_none() || self.sup.door().refusal().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let (tail, door) = (self.sup.tail(), self.sup.door());
        let how = match self.sup.exit() {
            Some(e) => match e.code {
                Some(front_door::EXIT_PORT_BUSY) => return self.foreign_why(),
                _ if let Some(why) = door.refusal() => {
                    format!("The engine could not be started: {why}.")
                }
                Some(c) => format!("The engine exited with code {c}."),
                None => "The engine could not be started, or was killed.".to_owned(),
            },
            None => "The engine did not answer its health check in time.".to_owned(),
        };
        if let Some(file) = missing_file(&tail) {
            return format!(
                "LUCID did not start: its file {file} is missing. Reinstall LUCID to repair it: your settings and sessions stay.\nEngine log: {}",
                self.log.display()
            );
        }
        let last = last_line(&tail)
            .map(|l| format!("\nLast engine output: {l}"))
            .unwrap_or_default();
        format!(
            "{how}{last}\nPort: {port}\nEngine log: {}",
            self.log.display()
        )
    }

    /// `waitForServer`: Ok once our engine answers with this launch's nonce. Waits in short
    /// slices, releasing `run` between them, so the end of the run (`ending`, set by
    /// [`EndOnDrop`]) is not held up for the whole 30 s window.
    ///
    /// # Errors
    /// The user-facing reason it did not.
    pub(crate) fn wait_ready(run: &Mutex<Self>, ending: &AtomicBool) -> Result<(), String> {
        let started = Instant::now();
        loop {
            if ending.load(Ordering::SeqCst) {
                return Err("The app is closing.".to_owned());
            }
            let mut r = lock(run);
            match r.sup.wait_for_server(Some(WAIT_SLICE)) {
                ServerWait::Ready => return Ok(()),
                ServerWait::Foreign(_) => return Err(r.foreign_why()),
                _ if r.exited() || started.elapsed() >= SERVER_WAIT => return Err(r.down_why()),
                _ => {}
            }
        }
    }

    /// `restartEngineNow` from the window. Ok when the engine answers afterwards (restarted, or it
    /// was healthy and left alone).
    ///
    /// # Errors
    /// The user-facing reason the restart failed or was refused.
    pub(crate) fn restart(
        run: &Mutex<Self>,
        _ending: &AtomicBool,
    ) -> Result<RelaunchOutcome, RelaunchOutcome> {
        lock(run).restart_now()
    }

    fn restart_now(&mut self) -> Result<RelaunchOutcome, RelaunchOutcome> {
        let book = &mut self.book;
        let out = self
            .sup
            .restart("requested from the window", &mut |r| book.save(r));
        self.book.save(self.sup.recorded());
        if let Some(stop) = &out.stop {
            let events = out.events.iter().map(|e| format!("- {e}\n"));
            let lines = events.chain([stop.log.clone()]).collect::<String>();
            append_log(&self.log, "engine restart", &lines);
            self.notice = left_running_notice(self.product, stop.left(), stop.unchecked)
                .or(self.notice.take());
        }
        if out.reason == RestartReason::EngineHealthy {
            return Ok(RelaunchOutcome::LeftRunning);
        }
        if out.ok {
            return Ok(RelaunchOutcome::Healthy);
        }
        Err(match out.reason {
            RestartReason::RateLimited => RelaunchOutcome::TooManyRestarts,
            RestartReason::Exiting => {
                RelaunchOutcome::NotPossible("The app is closing.".to_owned())
            }
            RestartReason::PortForeign => RelaunchOutcome::Failed(self.foreign_why()),
            _ => RelaunchOutcome::Failed(self.down_why()),
        })
    }

    /// The engine process ended.
    pub(crate) fn exited(&mut self) -> bool {
        self.sup.exit().is_some()
    }

    /// The engine behind the front door has ended, and the next one is not up yet.
    pub(crate) fn is_between_engines(&self) -> bool {
        self.sup.door().engine_is_down()
    }

    /// The system ends the session and may not let the program return: a deliberate exit, put
    /// on record before the stop, which may be cut off (`markRunClean`, `main.ts`).
    fn session_ends(&mut self) {
        self.book.claim(None);
        self.book.ledger.clean = true;
        self.book.write();
        let stopped = self.end(QUIT_BUDGET);
        // A logout takes the engine along, stopped or not. A Dock Quit does not: one that would
        // not stop must be looked for at the next start.
        if !stopped && cfg!(target_os = "macos") {
            self.book.ledger.clean = false;
            self.book.write();
        }
    }

    /// `endRun`: stop the engine in at most `budget`; the run is marked clean only when the stop is
    /// verified. What is left is in engine.log, and in the ledger for the next start to tell about.
    pub(crate) fn end(&mut self, budget: Duration) -> bool {
        let from = Instant::now();
        let helpers = OmpHelpers::look(mem::take(&mut self.omp_helpers));
        let report = self.sup.end_run(budget.saturating_sub(from.elapsed()));
        let mut lines = format!("- {}\n{}", report.event, report.log);
        if !report.verified {
            lines.push_str("- Not verified: the next start looks again.\n");
        }
        append_log(&self.log, "exit", &lines);
        // Without a listing only a ledger that nobody uses any more can be taken over.
        self.book.claim(None);
        // A relaunch may already own the ledger (the instance lock goes first): never clobber it.
        let still_ours = read_ledger_text(&self.book.path)
            .and_then(|t| RunLedger::parse(&t))
            .is_some_and(|l| l.main_pid == self.book.ledger.main_pid);
        if still_ours {
            self.book.save(self.sup.recorded());
            // A run that dies of a panic ends through here too, and its engine is stopped; it
            // did not exit cleanly, though, and the next start says so.
            if report.verified && !std::thread::panicking() {
                self.book.ledger.clean = true;
                self.book.write();
            }
        }
        // Last, because the run is on record by now. The agents are gone, so what still has a user is somebody else's.
        helpers.settle(Patience {
            looks: 20,
            limit: HELPERS_WAIT.min(budget.saturating_sub(from.elapsed())),
        });
        report.verified
    }
}

/// Stops the engine when dropped, so a panic or an early return never leaves it running. Sets
/// `ending` first, so that a start, a health wait or a restart in progress gives up at its next
/// step. All of it, that step included, takes [`QUIT_BUDGET`] at most.
#[derive(Debug)]
pub(crate) struct EndOnDrop {
    /// The run to end, once there is one.
    pub(crate) run: Arc<OnceLock<Arc<Mutex<EngineRun>>>>,
    /// The thread that starts it.
    pub(crate) boot: Option<JoinHandle<()>>,
    /// Shared with the waits.
    pub(crate) ending: Arc<AtomicBool>,
}

impl Drop for EndOnDrop {
    fn drop(&mut self) {
        self.ending.store(true, Ordering::SeqCst);
        let from = Instant::now();
        if let Some(boot) = self.boot.take() {
            // A panic there has been reported; what it had started is in `run`.
            let _ = boot.join();
        }
        if let Some(run) = self.run.get() {
            let mut run = lock(run);
            run.end(QUIT_BUDGET.saturating_sub(from.elapsed()));
        }
    }
}

/// Ends the run of a session the system ends without letting the program return (Windows
/// `WM_ENDSESSION`, macOS `applicationWillTerminate`). Never run on either.
#[cfg_attr(
    not(any(windows, target_os = "macos", test)),
    expect(dead_code, reason = "unix hears signals and returns from `main`")
)]
pub(crate) fn session_ends(run: &OnceLock<Arc<Mutex<EngineRun>>>, ending: &AtomicBool) {
    // First: a start or a health wait under way gives up, and lets go of the run.
    ending.store(true, Ordering::SeqCst);
    // A start under way has not put its run there yet.
    let until = Instant::now() + START_PATIENCE;
    while run.get().is_none() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    if let Some(run) = run.get() {
        lock(run).session_ends();
    }
}

/// A poison-tolerant lock: the run is plain state a panic elsewhere leaves usable.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How long a session's end waits for a start under way.
const START_PATIENCE: Duration = Duration::from_secs(3);

/// How long the end of the run waits for omp's helpers.
const HELPERS_WAIT: Duration = Duration::from_secs(2);

/// One slice of the health wait.
const WAIT_SLICE: Duration = Duration::from_millis(500);

/// How often the engine's helpers are written down. On Windows the engine's job already knows its members.
pub(crate) const OBSERVE_EVERY: Duration = Duration::from_secs(if cfg!(windows) { 60 } else { 10 });

/// How long lies between two engine liveness checks once up.
pub(crate) const LIVENESS_EVERY: Duration = Duration::from_millis(500);

#[cfg(test)]
pub(crate) mod tests {
    use std::process::Command;

    use lucid_base::leftover_reaper::engine_record_from_probe;
    #[cfg(unix)]
    use lucid_base::short_folder::ShortFolder;

    use lucid_policy::incident_store::list_incidents;

    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_new_data_folder_is_the_users_alone() {
        use std::os::unix::fs::PermissionsExt;
        let at = std::env::temp_dir().join(format!("lucid-data-folder-{}", std::process::id()));
        let folder = at.join("LucidAgentIDE");
        make_data_folder(&folder).expect("made");
        let mode = |p: &Path| std::fs::metadata(p).expect("there").permissions().mode() & 0o777;
        assert_eq!(mode(&folder), 0o700);
        std::fs::set_permissions(&folder, PermissionsExt::from_mode(0o750)).expect("changed");
        make_data_folder(&folder).expect("there already");
        assert_eq!(mode(&folder), 0o750, "left as it is");
        std::fs::remove_dir_all(&at).expect("removed");
    }

    #[test]
    fn launch_settings_are_found_as_the_platform_names_them() {
        let vars = [("Lucid_Port".to_owned(), "6001".to_owned())];
        let get = |p| env_value(&vars, EnvKeys::for_platform(p), "LUCID_PORT");
        assert_eq!(get("win32").as_deref(), Some("6001"));
        assert_eq!(get("linux"), None);
    }

    #[test]
    fn last_line_skips_blank_tail_lines() {
        assert_eq!(last_line("a\n  b  \n\n \n"), Some("b"));
        assert_eq!(last_line("\n\n"), None);
        assert_eq!(last_line("a\n[front-door] b\n"), Some("a"));
    }

    /// `lucid-engine-rs` in the target folder of this test program.
    fn built_front_door() -> PathBuf {
        let exe = std::env::current_exe().expect("exe");
        let name = front_door::exe_name(platform());
        exe.ancestors()
            .map(|d| d.join(name))
            .find(|p| p.is_file())
            .expect("cargo build -p lucid-engine")
    }

    #[test]
    fn a_missing_file_of_the_engine_is_named() {
        let bun = |file: &str, from: &str| {
            format!("error: Cannot find module '{file}' from '{from}'\n\nBun v1.4.4 (Linux x64)\n")
        };
        assert_eq!(
            missing_file(&bun(
                "../security/gate.ts",
                "/opt/l/repo/harness/agent/import_gate.ts"
            ))
            .as_deref(),
            Some("/opt/l/repo/harness/security/gate.ts")
        );
        assert_eq!(
            missing_file(&bun("./acp.ts", r"C:\l\repo\desktop\dev.ts")).as_deref(),
            Some(r"C:\l\repo\desktop\acp.ts")
        );
        assert_eq!(missing_file(&bun("duckdb", "/l/desktop/dev.ts")), None);
        assert_eq!(missing_file("[engine] up\n"), None);
    }

    /// An isolated launch, as `desktop/scripts/fleet_demo/start_qa_fleet.mjs` isolates its engine:
    /// own HOME and data root under `root`, a free port, OS task registration off, and every
    /// `LUCID_*`, `PI_*`, `OMP_*` and `FAKE_*` variable of the caller dropped.
    fn isolated(root: &Path) -> Launch {
        let home = root.join("home");
        let data = root.join("data");
        std::fs::create_dir_all(home.join(".omp")).expect("home");
        let mut inherited: Vec<(String, String)> = std::env::vars()
            .filter(|(k, _)| {
                let k = k.to_ascii_uppercase();
                !["LUCID_", "PI_", "OMP_", "FAKE_"]
                    .iter()
                    .any(|p| k.starts_with(p))
            })
            .collect();
        inherited.retain(|(k, _)| k != "HOME" && k != "USERPROFILE");
        let h = home.display().to_string();
        inherited.extend([
            ("HOME".to_owned(), h.clone()),
            ("USERPROFILE".to_owned(), h),
            (
                "LUCID_GUI_SETTINGS_FILE".to_owned(),
                home.join(".omp")
                    .join("lucid-gui.json")
                    .display()
                    .to_string(),
            ),
            ("LUCID_JOB_OS_TASKS".to_owned(), "0".to_owned()),
        ]);
        let real_home = std::env::home_dir().expect("home dir");
        let flavor = flavor_info(launch::BuildFlavor::Agent);
        let port = pick_free_loopback_port().expect("free port");
        Launch {
            repo: dev_repo(Path::new(env!("CARGO_MANIFEST_DIR"))).expect("repo"),
            user_data: data,
            home,
            port,
            port_explicit: true,
            identity_port: f64::from(port),
            inherited,
            package: None,
            flavor,
            capabilities: Vec::new(),
            bun: resolve_bun(&real_home).expect("bun on PATH or in ~/.bun/bin"),
            host_exe: std::env::current_exe().expect("exe"),
            front_door: Some(built_front_door()),
            old_window: false,
        }
    }

    /// Boots the real engine (`bun desktop/dev.ts`) isolated, reads `/api/health` and the
    /// settings through the [`lucid_ui::areas::Engine`] trait, then ends the run and checks the
    /// engine tree is gone. Needs bun and `bun install --frozen-lockfile` at the repo root and in
    /// `desktop/`, so it is ignored by default: `cargo test -p lucid-app -- --ignored real_engine`.
    #[test]
    #[ignore = "boots the real engine: needs bun and both bun installs"]
    fn real_engine_answers_health_and_settings_through_the_engine_trait() {
        use lucid_ui::areas::{Engine as _, EngineCall};
        use std::sync::mpsc;

        let root =
            std::env::temp_dir().join(format!("lucid-app-real-engine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let l = isolated(&root);
        let (run, client) = EngineRun::start(&l, &Arc::default()).expect("start");
        let run = Mutex::new(run);
        let ready = EngineRun::wait_ready(&run, &AtomicBool::new(false));
        assert_eq!(ready, Ok(()), "engine did not come up");
        let mut run = run.into_inner().expect("run");
        let engine =
            lucid_ui::engine::ApiEngine::new(client, std::sync::Arc::new(|| {})).expect("engine");
        engine.mark_up();
        assert!(engine.is_running());
        let get = |path: &str| {
            let (tx, rx) = mpsc::channel();
            engine.call(
                EngineCall::get(path),
                Box::new(move |r| tx.send(r).expect("send")),
            );
            rx.recv_timeout(Duration::from_secs(30)).expect("reply")
        };
        let health: serde_json::Value =
            serde_json::from_str(&get("/api/health").expect("health")).expect("health json");
        assert_eq!(health["ok"], serde_json::Value::Bool(true), "{health}");
        let settings: serde_json::Value =
            serde_json::from_str(&get("/api/settings").expect("settings")).expect("settings json");
        assert_eq!(settings["ok"], serde_json::Value::Bool(true), "{settings}");
        assert!(settings["data"].is_object(), "{settings}");
        // Evidence: the shell over the live engine, its status line reporting it.
        let mut h = egui_kittest::Harness::builder()
            .with_size(eframe::egui::Vec2::new(1320.0, 860.0))
            .build_ui_state(
                |ui, shell: &mut lucid_ui::shell::Shell| shell.ui(ui),
                lucid_ui::shell::Shell::new(Box::new(engine.clone())),
            );
        h.run();
        let _ = egui_kittest::kittest::Queryable::get_by_label(&h, "Engine running");
        h.snapshot_options(
            "ENGINE-shell-live-engine",
            &egui_kittest::SnapshotOptions::new().output_path(crate::screens::EVIDENCE),
        );

        assert!(run.end(QUIT_BUDGET), "the engine tree stop was verified");
        assert!(run.exited());
        assert!(!port_accepting(l.port), "port {} still answers", l.port);
        let ledger = read_ledger_text(&run_ledger_path(&l.user_data)).expect("ledger");
        assert!(ledger.contains("\"clean\": true"), "{ledger}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The way back for one release: the real engine without the front door.
    #[test]
    #[ignore = "boots the real engine: needs bun and both bun installs"]
    fn real_engine_starts_without_the_front_door_too() {
        let root = std::env::temp_dir().join(format!("lucid-app-direct-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut l = isolated(&root);
        l.front_door = None;
        // As when the app was started by a program that has a line for its own engine.
        l.inherited
            .push(("LUCID_ENGINE_HANDOFF".to_owned(), "stdin".to_owned()));
        let (run, _client) = EngineRun::start(&l, &Arc::default()).expect("start");
        let run = Mutex::new(run);
        let ready = EngineRun::wait_ready(&run, &AtomicBool::new(false));
        assert_eq!(ready, Ok(()), "engine did not come up");
        assert!(!lock(&run).is_between_engines());
        let note = format!("lucid-front-door-{}.json", l.port);
        assert!(!l.user_data.join(note).exists());
        assert!(lock(&run).end(QUIT_BUDGET), "the stop was verified");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Session Share against the real engine (COLLAB-072, 075..077, APPD-097): the Remote area
    /// hosts the relay on loopback and starts a share, a guest joins by the view link, the roster
    /// shows it, and Stop ends it for the guest. Ignored for the same reason as above.
    #[test]
    #[ignore = "boots the real engine: needs bun and both bun installs"]
    #[expect(
        clippy::too_many_lines,
        reason = "one scenario, read from top to bottom"
    )]
    fn real_engine_hosts_a_share_a_guest_joins() {
        use eframe::egui::accesskit::Role;
        use egui_kittest::kittest::Queryable as _;
        use lucid_ui::areas::{Engine as _, EngineCall, EngineStream, StreamCall, StreamItem};
        use std::sync::mpsc;

        fn until(
            h: &mut egui_kittest::Harness<'static, lucid_ui::shell::Shell>,
            what: &str,
            mut done: impl FnMut(&egui_kittest::Harness<'static, lucid_ui::shell::Shell>) -> bool,
        ) {
            let deadline = Instant::now() + Duration::from_secs(60);
            while !done(h) {
                assert!(Instant::now() < deadline, "timed out waiting for {what}");
                std::thread::sleep(Duration::from_millis(50));
                h.step();
            }
        }
        fn read(stream: &EngineStream, seen: &mut String) {
            for item in stream.poll() {
                if let StreamItem::Line(line) = item {
                    seen.push_str(&line);
                    seen.push('\n');
                }
            }
        }

        let root =
            std::env::temp_dir().join(format!("lucid-app-real-share-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let l = isolated(&root);
        let (run, client) = EngineRun::start(&l, &Arc::default()).expect("start");
        let run = Mutex::new(run);
        let ready = EngineRun::wait_ready(&run, &AtomicBool::new(false));
        assert_eq!(ready, Ok(()), "engine did not come up");
        let mut run = run.into_inner().expect("run");
        let engine =
            lucid_ui::engine::ApiEngine::new(client, std::sync::Arc::new(|| {})).expect("engine");
        engine.mark_up();
        let call = |call: EngineCall| {
            let (tx, rx) = mpsc::channel();
            engine.call(call, Box::new(move |r| tx.send(r).expect("send")));
            let body = rx.recv_timeout(Duration::from_secs(30)).expect("reply");
            serde_json::from_str::<serde_json::Value>(&body.expect("answer")).expect("json")
        };
        let port = pick_free_loopback_port().expect("relay port");
        let mut h = egui_kittest::Harness::builder()
            .with_size(eframe::egui::Vec2::new(1320.0, 860.0))
            .build_ui_state(
                |ui, shell: &mut lucid_ui::shell::Shell| shell.ui(ui),
                lucid_ui::shell::Shell::new(Box::new(engine.clone())),
            );
        h.step();
        h.get_by_role_and_label(Role::Button, "Share session (live)")
            .click();
        // "Host the relay here", bound to loopback so nothing is exposed.
        until(&mut h, "the relay section", |h| {
            h.query_by_label("Host the relay here").is_some()
        });
        h.get_by_label("Host the relay here").click();
        until(&mut h, "the address picker", |h| {
            h.query_by_role_and_label(Role::ComboBox, "Bind address")
                .is_some()
        });
        h.run_steps(5);
        h.get_by_role_and_label(Role::ComboBox, "Bind address")
            .click();
        h.run_steps(3);
        h.get_by_label("127.0.0.1 - this machine only").click();
        h.run_steps(3);
        h.get_by_role_and_label(Role::TextInput, "Port").focus();
        h.run_steps(2);
        h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, eframe::egui::Key::A);
        h.run_steps(1);
        h.get_by_role_and_label(Role::TextInput, "Port")
            .type_text(&port.to_string());
        h.run_steps(2);
        h.get_by_label("Host the relay on this device - no third party ever touches your session, even encrypted.")
            .click();
        until(&mut h, "Start sharing", |h| {
            h.query_by_label("Start sharing").is_some()
        });
        // Folded, it leaves the options in view.
        h.get_by_label("Host the relay here").click();
        h.run_steps(5);
        h.get_by_label("Let a guest drive this session (edit) - their prompts run here, through your security gate. Otherwise guests are view-only.")
            .click();
        h.run_steps(3);
        h.get_by_label("Start sharing").click();
        until(&mut h, "the live share", |h| {
            h.query_by_label("can edit").is_some()
        });

        let status = call(EngineCall::get("/api/collab/status"));
        let link = status["data"]["viewLink"].as_str().expect("view link");
        let guest = engine.stream(StreamCall::Lines {
            path: "/api/collab/join".to_owned(),
            body: serde_json::json!({ "link": link }).to_string(),
        });
        let mut heard = String::new();
        until(&mut h, "the guest in the roster", |h| {
            read(&guest, &mut heard);
            h.query_by_label("Connected participants: 1").is_some()
        });
        until(&mut h, "the guest's welcome", |_| {
            read(&guest, &mut heard);
            heard.contains("welcome")
        });
        // The view link never sends a prompt.
        let refused = call(EngineCall::post(
            "/api/collab/guest-prompt",
            r#"{"text":"from a view link"}"#,
        ));
        assert_eq!(refused["ok"], serde_json::json!(false), "{refused}");

        // An edit guest and a second one after a break, as a phone would (COLLAB-078, 092, 093,
        // 096..098, 107): `guest.ts` checks every frame it gets, the window runs the prompt.
        let edit = status["data"]["fullLink"].as_str().expect("edit link");
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/lucid-app/share_guest.ts");
        let bun = resolve_bun(&std::env::home_dir().expect("home")).expect("bun");
        let mut phone = std::process::Command::new(bun)
            .arg(script)
            .env("LUCID_SHARE_LINK", edit)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("the scripted guest");
        until(&mut h, "the scripted guest", |_| {
            phone.try_wait().expect("its status").is_some()
        });
        let out = phone.wait_with_output().expect("its words");
        let words = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{words}");
        assert!(words.contains("guest: all checks passed"), "{words}");

        h.get_by_label("Stop sharing").click();
        // The guest's reason is the host's bye or the relay's "room closed", whichever it reads
        // first (the TypeScript guest decrypts the bye while the close arrives).
        until(&mut h, "the end of the share", |h| {
            read(&guest, &mut heard);
            h.query_by_label("Start sharing").is_some() && heard.contains(r#""kind":"end""#)
        });

        drop(h);
        drop(guest);
        assert!(run.end(QUIT_BUDGET), "the engine tree stop was verified");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A launch under `root` whose engine program does not exist.
    pub(crate) fn no_engine(root: &Path) -> Launch {
        let _ = std::fs::remove_dir_all(root);
        let mut l = Launch {
            repo: root.join("repo"),
            user_data: root.join("data"),
            home: root.join("home"),
            port: pick_free_loopback_port().expect("free port"),
            port_explicit: true,
            identity_port: 0.0,
            inherited: Vec::new(),
            package: None,
            flavor: flavor_info(launch::BuildFlavor::Agent),
            capabilities: Vec::new(),
            bun: root.join("no-such-bun"),
            host_exe: root.join("lucid-app"),
            front_door: None,
            old_window: false,
        };
        l.identity_port = f64::from(l.port);
        l
    }

    #[test]
    fn a_data_folder_that_cannot_be_made_is_named() {
        let root = std::env::temp_dir().join(format!("lucid-app-folder-{}", std::process::id()));
        let mut l = no_engine(&root);
        std::fs::create_dir_all(&root).expect("a folder");
        std::fs::write(root.join("file"), "").expect("written");
        l.user_data = root.join("file").join("data");
        let why = EngineRun::start(&l, &Arc::default()).expect_err("no folder");
        let why = why.to_string();
        let named = format!("the data folder {} cannot be made", l.user_data.display());
        assert!(why.starts_with(&named), "{why}");
        std::fs::remove_dir_all(&root).expect("it is ours");
    }

    /// No frame is drawn here, as with a hidden window.
    #[test]
    fn an_engine_that_is_gone_is_marked_down_without_a_frame() {
        let root = std::env::temp_dir().join(format!("lucid-app-gone-{}", std::process::id()));
        let l = no_engine(&root);
        let ending = Arc::<AtomicBool>::default();
        let (run, client) = EngineRun::start(&l, &ending).expect("start");
        let engine = lucid_ui::engine::ApiEngine::new(client, Arc::new(|| ())).expect("a client");
        engine.mark_up();
        let run = Arc::new(Mutex::new(run));
        let watched = {
            let (run, engine, ending) = (Arc::clone(&run), engine.clone(), Arc::clone(&ending));
            std::thread::spawn(move || crate::watch(&run, &engine, &ending))
        };
        let asked = || lucid_ui::areas::Engine::is_running(&engine);
        let from = Instant::now();
        while asked() && from.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let still = asked();
        ending.store(true, Ordering::SeqCst);
        watched.join().expect("the watcher ends");
        assert!(!still, "nothing may go to its port any more");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A process that does nothing for a minute, stopped on drop. It is not a child of the test,
    /// because the startup recovery never touches its own process tree.
    struct Idle(u32);

    impl Idle {
        fn start() -> Self {
            let mut c = if cfg!(windows) {
                let mut c = Command::new("powershell");
                c.args([
                    "-NoProfile",
                    "-Command",
                    "(Start-Process ping '-n 60 127.0.0.1' -WindowStyle Hidden -PassThru).Id",
                ]);
                c
            } else {
                let mut c = Command::new("sh");
                c.args(["-c", "sleep 60 >/dev/null 2>&1 & echo $!"]);
                c
            };
            let out = c.output().expect("idle process");
            let pid = String::from_utf8_lossy(&out.stdout).trim().parse();
            Self(pid.expect("pid"))
        }

        fn row(&self) -> Option<ProcRow> {
            processes().into_iter().find(|r| r.pid == self.0)
        }

        fn runs(&self) -> bool {
            self.row().is_some()
        }

        fn stop(&self) {
            let pid = self.0.to_string();
            let _ = if cfg!(windows) {
                Command::new("taskkill").args(["/F", "/PID", &pid]).output()
            } else {
                Command::new("kill").args(["-9", &pid]).output()
            };
            for _ in 0..50 {
                if !self.runs() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }

    impl Drop for Idle {
        fn drop(&mut self) {
            // While a failed test unwinds, nothing here may panic: that aborts the program and the results of all its
            // other tests are lost. The process ends by itself after a minute.
            if !std::thread::panicking() && self.runs() {
                self.stop();
            }
        }
    }

    fn processes() -> Vec<ProcRow> {
        SystemProcesses::alone()
            .list(None, Duration::from_secs(5))
            .expect("process list")
    }

    /// The unclean ledger of a run with this main process and this engine.
    fn ledger_of(main: &Idle, engine: &Idle) -> RunLedger {
        let row = engine.row();
        let record =
            engine_record_from_probe(platform(), engine.0, row.as_ref(), "sleep", epoch_ms());
        RunLedger::fresh(main.0, epoch_ms(), 1, "x").with_engine(Some(record))
    }

    /// Electron and this app may run side by side: neither may take the other for a crashed run.
    #[test]
    fn start_leaves_an_open_electron_app_and_its_ledger_alone() {
        let root = std::env::temp_dir().join(format!("lucid-app-beside-{}", std::process::id()));
        let l = no_engine(&root);
        let (main, engine) = (Idle::start(), Idle::start());
        std::fs::create_dir_all(&l.user_data).expect("data");
        let electron = l.user_data.join("run-state.json");
        assert!(write_ledger(&electron, &ledger_of(&main, &engine)));
        let before = read_ledger_text(&electron);
        let (mut run, _client) = EngineRun::start(&l, &Arc::default()).expect("start");
        assert!(engine.runs(), "the open app lost its engine");
        assert!(run.end(QUIT_BUDGET));
        assert_eq!(read_ledger_text(&electron), before);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A helper of omp's where the agents of `l` look for it, with one language server that has a user only at the first
    /// look, as when the agent ends. Gives each request after the hello when it comes. `answers`: so many it answers.
    #[cfg(unix)]
    fn omps_helper(l: &Launch, root: &Path, answers: usize) -> std::sync::mpsc::Receiver<String> {
        use std::io::{BufRead as _, BufReader, Write as _};
        let folders = omp_helper::folders(|name| std::env::var_os(name), &l.home);
        let folder = folders.first().expect("one");
        assert!(folder.starts_with(root), "not the user's own");
        std::fs::create_dir_all(folder).expect("the folder");
        std::fs::write(folder.join("token"), "0".repeat(64)).expect("the token");
        let listener = std::os::unix::net::UnixListener::bind(folder.join("daemon.sock"));
        let listener = listener.expect("free");
        let (tell, asked) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("a connection");
            let mut lines = BufReader::new(stream.try_clone().expect("the same")).lines();
            let _hello = lines.next();
            writeln!(stream, r#"{{"v":1,"daemon":{{}}}}"#).expect("sent");
            for (n, line) in lines.map_while(Result::ok).enumerate() {
                let request: serde_json::Value = serde_json::from_str(&line).expect("JSON");
                let _ = tell.send(request["op"].as_str().expect("a request").to_owned());
                if n < answers {
                    let unit = serde_json::json!({
                        "id": "lsp", "generation": "1", "state": "ready", "leases": i32::from(n == 0),
                        "policy": { "hold": "leases" },
                    });
                    let result = serde_json::json!({ "units": [unit] });
                    let answer =
                        serde_json::json!({ "id": request["id"], "ok": true, "result": result });
                    // After a stop nobody waits for the answer.
                    let _ = writeln!(stream, "{answer}");
                }
            }
        });
        asked
    }

    #[cfg(unix)]
    #[test]
    fn the_end_of_the_run_settles_omps_helper() {
        let root = ShortFolder::new().expect("a folder");
        let l = no_engine(root.path());
        let asked = omps_helper(&l, root.path(), usize::MAX);
        let (mut run, _client) = EngineRun::start(&l, &Arc::default()).expect("start");
        assert!(run.end(QUIT_BUDGET));
        assert!(asked.iter().any(|op| op == "stop"), "it was asked to");
    }

    /// The run is on record before the helper is waited for, and the wait is short.
    #[cfg(unix)]
    #[test]
    fn a_helper_that_stops_answering_costs_two_seconds_after_the_record() {
        let root = ShortFolder::new().expect("a folder");
        let l = no_engine(root.path());
        let asked = omps_helper(&l, root.path(), 1);
        let (mut run, _client) = EngineRun::start(&l, &Arc::default()).expect("start");
        let (ledger, log) = (run.book.path.clone(), run.log.clone());
        let looks = std::thread::spawn(move || {
            assert_eq!(asked.recv().expect("the first look"), "list");
            assert_eq!(asked.recv().expect("the next"), "list");
            let from = Instant::now();
            let ledger = read_ledger_text(&ledger).and_then(|t| RunLedger::parse(&t));
            let log = std::fs::read_to_string(log).unwrap_or_default();
            (from, ledger.is_some_and(|l| l.clean), log)
        });
        assert!(run.end(QUIT_BUDGET));
        let ended = Instant::now();
        let (from, clean, log) = looks.join().expect("no panic");
        assert!(clean, "marked before the wait");
        assert!(log.contains("exit"), "written before the wait: {log}");
        let took = ended - from;
        assert!(took < Duration::from_secs(4), "{took:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_close_without_time_left_does_not_wait_for_omps_helper() {
        let root = ShortFolder::new().expect("a folder");
        let l = no_engine(root.path());
        let asked = omps_helper(&l, root.path(), 1);
        let (mut run, _client) = EngineRun::start(&l, &Arc::default()).expect("start");
        run.end(Duration::ZERO);
        let long = Duration::from_secs(10);
        assert_eq!(asked.recv_timeout(long).as_deref(), Ok("list"), "the look");
        let more = asked.recv_timeout(long);
        let gone = std::sync::mpsc::RecvTimeoutError::Disconnected;
        assert_eq!(more, Err(gone), "nothing after it");
    }

    /// The process table of a made-up machine; it never answers when `rows` is `None`.
    struct Table {
        rows: Option<Vec<ProcRow>>,
        /// Ignores every signal.
        stubborn: Option<u32>,
        signals: Vec<u32>,
        clock: Duration,
    }

    impl Table {
        fn new(rows: Option<Vec<ProcRow>>) -> Self {
            Self {
                rows,
                stubborn: None,
                signals: Vec::new(),
                clock: Duration::ZERO,
            }
        }
    }

    impl ProcessOps for Table {
        fn list(
            &mut self,
            _pid: Option<std::num::NonZeroU32>,
            limit: Duration,
        ) -> io::Result<Vec<ProcRow>> {
            if self.rows.is_none() {
                self.clock += limit;
            }
            self.rows.clone().ok_or(io::ErrorKind::TimedOut.into())
        }
        fn signal(&mut self, row: &ProcRow, _: lucid_base::leftover_reaper::Signal) {
            self.signals.push(row.pid);
            if let Some(rows) = &mut self.rows
                && self.stubborn != Some(row.pid)
            {
                rows.retain(|r| r.pid != row.pid);
            }
        }
        fn pause(&mut self, d: Duration) {
            self.clock += d;
        }
        fn now(&mut self) -> Duration {
            self.clock
        }
    }

    fn table_row(pid: u32, name: &str) -> ProcRow {
        ProcRow {
            pid,
            ppid: 1,
            name: name.into(),
            exe: None,
            command: Some(name.into()),
            argv0: None,
            started_at: Some(1_700_000_000_000.0),
            start_ticks: None,
            holder: false,
            cpu_ms: None,
            io_bytes: None,
        }
    }

    fn dead_run() -> RunLedger {
        let engine = |pid| EngineRecord {
            pid,
            started_at: 1_700_000_000_000.0,
            start_ticks: None,
            exe: "bun".into(),
        };
        let mut l =
            RunLedger::fresh(90, 1_700_000_000_000.0, 1, "x").with_engine(Some(engine(100)));
        l.earlier = vec![engine(200)];
        l.children = vec![ChildRecord {
            pid: 300,
            started_at: None,
            name: "omp".into(),
        }];
        l
    }

    /// The window reads this report while it restores the session, so it must be on disk and say
    /// what was stopped.
    #[test]
    fn an_unclean_run_leaves_the_incident_the_window_shows() {
        let root = std::env::temp_dir().join(format!("lucid-app-incident-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let l = no_engine(&root);
        let user_data = l.user_data.clone();
        std::fs::create_dir_all(&user_data).expect("folder");
        let log = l.log_path();
        std::fs::write(&log, "last words\n").expect("log");
        let mut t = Table::new(Some(vec![table_row(100, "bun")]));
        record(
            &recover(&mut t, &dead_run(), 7, "linux", START_BUDGET),
            &l,
            &log,
        );
        let found = list_incidents(Some(&user_data.join("incidents")));
        let [one] = found.as_slice() else {
            panic!("{found:?}")
        };
        assert_eq!(one.kind, IncidentKind::LeftoverProcesses);
        assert!(!one.seen, "not shown yet");
        assert!(
            one.input.summary.contains("left processes running"),
            "{one:?}"
        );
        let report = std::fs::read_to_string(&one.report_path).expect("report");
        assert!(report.contains("Stopped 1 of 1"), "{report}");
        assert!(report.contains("last words"), "{report}");
        // A run that is still open is not a crash.
        let mut t = Table::new(Some(vec![table_row(90, "lucid-app")]));
        let open = recover(&mut t, &dead_run(), 7, "linux", START_BUDGET);
        assert!(open.keep_ledger && open.events.is_empty(), "{open:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The next start reads the ledger: a panic leaves it unclean, the session's end does not.
    #[cfg(unix)]
    #[test]
    fn a_panic_is_no_clean_exit_and_a_session_end_is() {
        let clean = |l: &Launch| {
            let text = read_ledger_text(&run_ledger_path(&l.user_data)).expect("ledger");
            RunLedger::parse(&text).expect("a ledger").clean
        };
        let started = |root: &Path| {
            let l = no_engine(root);
            let (run, _client) = EngineRun::start(&l, &Arc::default()).expect("start");
            let cell = Arc::new(OnceLock::new());
            assert!(cell.set(Arc::new(Mutex::new(run))).is_ok(), "empty");
            (l, cell)
        };
        let root = ShortFolder::new().expect("a folder");
        let (l, run) = started(root.path());
        let end = EndOnDrop {
            run,
            boot: None,
            ending: Arc::default(),
        };
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _end = end;
            panic!("a fault of the window");
        }));
        assert!(
            panicked.is_err() && !clean(&l),
            "a panic was put down as clean"
        );
        let root = ShortFolder::new().expect("a folder");
        let (l, run) = started(root.path());
        assert!(!clean(&l), "a run in progress");
        // As during a start: the run is put there a moment later.
        let (late, ending) = (Arc::new(OnceLock::new()), AtomicBool::new(false));
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(200));
                let run = Arc::clone(run.get().expect("set above"));
                assert!(late.set(run).is_ok(), "empty");
            });
            session_ends(&late, &ending);
        });
        assert!(ending.load(Ordering::SeqCst), "waits give up");
        assert!(clean(&l), "the session's end");
    }

    #[test]
    fn recovery_ends_every_recorded_engine_and_names_the_helpers_it_leaves() {
        let rows = vec![
            table_row(100, "bun"),
            table_row(200, "bun"),
            table_row(300, "omp"),
        ];
        let mut t = Table::new(Some(rows.clone()));
        let r = recover(&mut t, &dead_run(), 7, "linux", START_BUDGET);
        assert_eq!(t.signals, [100, 200]);
        assert_eq!(r.left.iter().map(|t| t.row.pid).collect::<Vec<_>>(), [300]);
        assert!(!r.keep_ledger && r.earlier.is_empty(), "{r:?}");
        for line in [
            "stopped: pid 100 bun",
            "left running, not proven ours: pid 300 omp",
        ] {
            assert!(r.log.contains(line), "{}", r.log);
        }
        let notice = left_running_notice("LUCID", r.left.iter(), false).expect("a notice");
        assert!(notice.contains("omp (process 300)"), "{notice}");
        assert_eq!(left_running_notice("LUCID", [].iter(), false), None);
        // An engine that does not go stays on record and is named too.
        let mut t = Table::new(Some(rows));
        t.stubborn = Some(200);
        let r = recover(&mut t, &dead_run(), 7, "linux", START_BUDGET);
        assert_eq!(r.earlier.iter().map(|e| e.pid).collect::<Vec<_>>(), [200]);
        let left: Vec<u32> = r.left.iter().map(|t| t.row.pid).collect();
        assert_eq!(left, [300, 200]);
    }

    /// "Could not look" is logged with its reason, told to the user, costs no more than the budget, and
    /// the ledger that names the old engine stays.
    #[test]
    fn recovery_without_a_process_list_keeps_the_ledger_and_says_so() {
        let mut t = Table::new(None);
        let r = recover(&mut t, &dead_run(), 7, "linux", START_BUDGET);
        assert!(r.keep_ledger && r.log.contains("timed out"), "{r:?}");
        assert!(t.clock <= START_BUDGET && t.signals.is_empty());
        let notice = left_running_notice("LUCID", r.left.iter(), r.unchecked);
        assert!(notice.is_some_and(|n| n.contains("could not check")));
        // The open instance is left alone in the same way.
        t.rows = Some(vec![table_row(90, "lucid-app"), table_row(100, "bun")]);
        let r = recover(&mut t, &dead_run(), 7, "linux", START_BUDGET);
        assert!(r.keep_ledger && t.signals.is_empty(), "{r:?}");
        assert!(!r.unchecked);
    }

    #[test]
    fn the_ledger_of_an_open_instance_is_taken_over_only_once_it_is_gone() {
        let root = std::env::temp_dir().join(format!("lucid-app-claim-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("dir");
        let path = run_ledger_path(&root);
        assert!(write_ledger(&path, &dead_run()));
        let mut book = Book {
            ledger: RunLedger::fresh(7, 1.0, 1, "x"),
            path: path.clone(),
            ours: false,
        };
        let on_disk = || RunLedger::parse(&read_ledger_text(&path).expect("ledger"));
        let open = [table_row(90, "lucid-app")];
        for rows in [None, Some(open.as_slice())] {
            assert_eq!(book.claim(rows), None);
            book.save(Recorded::default());
            assert_eq!(on_disk(), Some(dead_run()));
        }
        assert_eq!(book.claim(Some(&[])), Some(dead_run()));
        assert_eq!(on_disk(), Some(dead_run()), "until it is dealt with");
        book.save(Recorded::default());
        book.write();
        assert_eq!(on_disk().map(|l| l.main_pid), Some(7));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The other run was still open at our start and died later: its engine is ended and its helper
    /// named, as at a start.
    #[test]
    fn a_run_that_dies_after_our_start_is_recovered_from() {
        let root = std::env::temp_dir().join(format!("lucid-app-late-{}", std::process::id()));
        let l = no_engine(&root);
        let (main, engine, helper) = (Idle::start(), Idle::start(), Idle::start());
        std::fs::create_dir_all(&l.user_data).expect("data");
        let mut ledger = ledger_of(&main, &engine);
        ledger.children = child_records(vec![LeftoverTarget {
            row: helper.row().expect("helper"),
            role: "helper",
            why: String::new(),
        }]);
        assert!(write_ledger(&run_ledger_path(&l.user_data), &ledger));
        let (mut run, _client) = EngineRun::start(&l, &Arc::default()).expect("start");
        run.observe();
        assert!(engine.runs(), "the other run is open");
        assert_eq!(run.take_notice(), None);
        main.stop();
        run.observe();
        assert!(!engine.runs(), "the dead run's engine is still there");
        assert!(helper.runs(), "an unproven helper was ended");
        let told = run.take_notice().expect("told");
        assert!(told.contains(&format!("(process {})", helper.0)), "{told}");
        assert!(!run.end(QUIT_BUDGET), "the helper is left");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_message_of_the_front_door_is_told_once() {
        let (mut heard, mut door) = (None, DoorSays::default());
        let say = |door: &mut DoorSays, text: &str| {
            door.hear(&format!(
                "[front-door] for the user: {text}\n[front-door] more\n"
            ));
        };
        door.hear("[front-door] noise\n");
        assert_eq!(new_message(&mut heard, &door), None);
        say(&mut door, "a");
        assert_eq!(new_message(&mut heard, &door).as_deref(), Some("a"));
        assert_eq!(new_message(&mut heard, &door), None);
        say(&mut door, "b");
        assert_eq!(new_message(&mut heard, &door).as_deref(), Some("b"));
        // Said again, the same words are a new message.
        say(&mut door, "b");
        assert_eq!(new_message(&mut heard, &door).as_deref(), Some("b"));
        // The next front door begins again, also when nobody looked in between.
        door = DoorSays::default();
        say(&mut door, "c");
        say(&mut door, "d");
        say(&mut door, "e");
        assert_eq!(new_message(&mut heard, &door).as_deref(), Some("e"));
    }

    #[test]
    fn a_closing_app_starts_no_engine() {
        let root = std::env::temp_dir().join(format!("lucid-app-closing-{}", std::process::id()));
        let l = no_engine(&root);
        let ending = Arc::new(AtomicBool::new(true));
        assert!(EngineRun::start(&l, &ending).is_err());
        assert_eq!(read_ledger_text(&run_ledger_path(&l.user_data)), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A dead run's orphan is named, not ended, and a record without an engine says so.
    #[test]
    fn recovery_names_the_orphans_of_a_gone_engine_and_a_record_without_one() {
        let orphan = ProcRow {
            ppid: 100,
            ..table_row(400, "whisper-server")
        };
        let mut t = Table::new(Some(vec![orphan]));
        let r = recover(&mut t, &dead_run(), 7, "linux", START_BUDGET);
        assert_eq!(r.left.iter().map(|t| t.row.pid).collect::<Vec<_>>(), [400]);
        assert!(t.signals.is_empty() && !r.log.contains("no engine process"));
        let line = "left running, not proven ours: pid 400 whisper-server";
        assert!(r.log.contains(line), "{}", r.log);
        let bare = RunLedger::fresh(90, 1_700_000_000_000.0, 1, "x");
        let r = recover(&mut t, &bare, 7, "linux", START_BUDGET);
        assert!(r.log.contains("recorded no engine process"), "{}", r.log);
    }

    /// A late recovery that cannot read the process list keeps what the dead run had on record.
    #[test]
    fn a_late_recovery_without_a_process_list_keeps_the_dead_runs_record() {
        let root = std::env::temp_dir().join(format!("lucid-app-unread-{}", std::process::id()));
        let l = no_engine(&root);
        let (main, engine) = (Idle::start(), Idle::start());
        std::fs::create_dir_all(&l.user_data).expect("data");
        let mut ledger = ledger_of(&main, &engine);
        ledger.children = vec![ChildRecord {
            pid: 300,
            started_at: None,
            name: "omp".into(),
        }];
        let path = run_ledger_path(&l.user_data);
        assert!(write_ledger(&path, &ledger));
        let (mut run, _client) = EngineRun::start(&l, &Arc::default()).expect("start");
        main.stop();
        let mut unread = Table::new(None);
        run.observe_with(&mut unread);
        assert!(unread.signals.is_empty() && engine.runs());
        let kept = RunLedger::parse(&read_ledger_text(&path).expect("ledger")).expect("parses");
        assert_eq!(kept.earlier, ledger.engine.into_iter().collect::<Vec<_>>());
        assert_eq!(kept.children, ledger.children);
        let told = run.take_notice().expect("told");
        assert!(told.contains("could not check"), "{told}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An engine that crashes and leaves a helper: the restart, the exit and the next start each say
    /// so in engine.log, and the user is told after the restart and the start.
    #[cfg(unix)]
    #[test]
    fn a_left_helper_is_told_about_after_a_restart_a_quit_and_a_start() {
        let root = std::env::temp_dir().join(format!("lucid-app-left-{}", std::process::id()));
        let mut l = no_engine(&root);
        l.bun = root.join("bun");
        let script = "#!/bin/sh\nsleep 64 >/dev/null 2>&1 &\nsleep 0.3\nexit 1\n";
        std::fs::create_dir_all(&l.repo).expect("repo");
        crate::exec_file::executable(&l.bun, script);
        let path = std::env::var("PATH").expect("PATH");
        l.inherited.push(("PATH".to_owned(), path));

        let ended = |run: &mut EngineRun| {
            let from = Instant::now();
            while !run.exited() {
                assert!(from.elapsed() < Duration::from_secs(20), "never ended");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let (log_path, ledger_path) = (l.log_path(), run_ledger_path(&l.user_data));
        let log = || std::fs::read_to_string(&log_path).expect("engine.log");
        let ledger = || {
            let text = read_ledger_text(&ledger_path);
            RunLedger::parse(&text.expect("ledger")).expect("ledger parses")
        };
        let (mut run, _client) = EngineRun::start(&l, &Arc::default()).expect("start");
        ended(&mut run);
        assert!(run.restart_now().is_err());
        let first = Idle(ledger().children.first().expect("a helper").pid);
        assert!(first.runs());
        let named = format!("sleep (process {})", first.0);
        let told = run.take_notice().expect("told after the restart");
        assert!(told.contains(&named), "{told}");
        assert!(log().contains("engine restart ---"), "{}", log());

        ended(&mut run);
        assert!(!run.end(QUIT_BUDGET), "two helpers are left");
        let left: Vec<Idle> = ledger().children.iter().map(|c| Idle(c.pid)).collect();
        assert_eq!(left.len(), 2);
        assert!(!ledger().clean);
        let text = log();
        let (_, exit) = text.split_once("exit ---").expect("the exit is logged");
        for helper in &left {
            assert!(exit.contains(&format!("pid {}", helper.0)), "{exit}");
        }

        // The next start, of another process: our own pid would not count as a previous run.
        let mut next = ledger();
        next.main_pid = u32::MAX;
        assert!(write_ledger(&ledger_path, &next));
        l.bun = root.join("no-such-bun");
        let (mut run, _client) = EngineRun::start(&l, &Arc::default()).expect("start");
        assert!(
            run.take_notice()
                .expect("told at the start")
                .contains(&named)
        );
        assert!(log().contains("startup recovery ---"), "{}", log());
        assert!(
            left.iter().all(Idle::runs),
            "a start ends no unproven helper"
        );
        drop(left);
        assert!(run.end(QUIT_BUDGET), "both have gone since");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// This app without its instance lock, or a run that is still closing.
    #[test]
    fn start_stops_the_engine_of_a_dead_run_only() {
        let root = std::env::temp_dir().join(format!("lucid-app-reap-{}", std::process::id()));
        let l = no_engine(&root);
        let (main, engine) = (Idle::start(), Idle::start());
        std::fs::create_dir_all(&l.user_data).expect("data");
        let ledger = ledger_of(&main, &engine);
        assert!(write_ledger(&run_ledger_path(&l.user_data), &ledger));
        let (mut run, _client) = EngineRun::start(&l, &Arc::default()).expect("start");
        assert!(engine.runs(), "the live run lost its engine");
        assert!(run.end(QUIT_BUDGET));
        let kept = read_ledger_text(&run_ledger_path(&l.user_data)).expect("ledger");
        assert_eq!(kept, ledger.serialize(), "the open run lost its ledger");

        main.stop();
        assert!(write_ledger(&run_ledger_path(&l.user_data), &ledger));
        let (mut run, _client) = EngineRun::start(&l, &Arc::default()).expect("start");
        assert!(!engine.runs(), "the dead run's engine is still there");
        assert!(run.end(QUIT_BUDGET));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A start after an unclean end, on a machine that does not say which processes run: a new engine
    /// starts, the old one is left alone and stays on record, the user is told, and the quit ends ours.
    #[cfg(unix)]
    #[test]
    fn a_start_after_an_unclean_end_works_when_the_process_list_does_not_answer() {
        let root = std::env::temp_dir().join(format!("lucid-app-hangs-{}", std::process::id()));
        let mut l = no_engine(&root);
        l.bun = root.join("bun");
        std::fs::create_dir_all(&l.repo).expect("repo");
        std::fs::create_dir_all(&l.user_data).expect("data");
        crate::exec_file::executable(&l.bun, "#!/bin/sh\nexec sleep 67\n");
        let path = std::env::var("PATH").expect("PATH");
        l.inherited.push(("PATH".to_owned(), path));
        let (main, old) = (Idle::start(), Idle::start());
        let ledger = ledger_of(&main, &old);
        main.stop();
        let ledger_path = run_ledger_path(&l.user_data);
        assert!(write_ledger(&ledger_path, &ledger));

        let hangs = SystemProcesses::reading(|_| {
            loop {
                std::thread::park();
            }
        });
        let from = Instant::now();
        let started = EngineRun::start_with(&l, &Arc::default(), hangs);
        let (mut run, _client) = started.expect("start");
        assert!(from.elapsed() < START_BUDGET, "{:?}", from.elapsed());
        assert!(!run.exited(), "no engine");
        assert!(old.runs(), "a process nobody looked at was ended");
        let told = run.take_notice().expect("told");
        assert!(told.contains("could not check"), "{told}");
        let from = Instant::now();
        assert!(!run.end(QUIT_BUDGET), "nobody could look");
        assert!(from.elapsed() < QUIT_BUDGET, "{:?}", from.elapsed());
        assert!(run.exited(), "the engine runs on");
        assert_eq!(read_ledger_text(&ledger_path), Some(ledger.serialize()));

        // The next start can look: it ends the old engine.
        l.bun = root.join("no-such-bun");
        let (mut run, _client) = EngineRun::start(&l, &Arc::default()).expect("start");
        assert!(!old.runs(), "the old engine is still there");
        assert!(run.end(QUIT_BUDGET));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A launch whose engine program does not exist fails honestly, with the reason.
    #[test]
    fn missing_engine_program_fails_with_its_reason() {
        let root = std::env::temp_dir().join(format!("lucid-app-no-engine-{}", std::process::id()));
        let l = no_engine(&root);
        let (run, _client) = EngineRun::start(&l, &Arc::default()).expect("start");
        let run = Mutex::new(run);
        let why = EngineRun::wait_ready(&run, &AtomicBool::new(false)).expect_err("must fail");
        let mut run = run.into_inner().expect("run");
        assert!(why.contains("could not be started"), "{why}");
        assert!(why.contains("spawn failed"), "{why}");
        assert!(why.contains(&format!("Port: {}", l.port)), "{why}");
        // A relaunch took the ledger over: ending this run must not mark the new one clean.
        let path = run_ledger_path(&l.user_data);
        let theirs = RunLedger::fresh(std::process::id() + 1, 1.0, l.port, "x");
        assert!(write_ledger(&path, &theirs));
        assert!(run.end(QUIT_BUDGET));
        assert_eq!(
            RunLedger::parse(&read_ledger_text(&path).expect("ledger")),
            Some(theirs)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The two ways in which the front door gives up, in the words the window shows.
    #[cfg(unix)]
    #[test]
    fn why_the_front_door_gave_up_is_what_the_user_reads() {
        let root = std::env::temp_dir().join(format!("lucid-app-says-{}", std::process::id()));
        for (script, says) in [
            (
                "echo 'a reason of its own' >&2; echo '[front-door] cannot start: it ended with exit status: 3' >&2; exit 1",
                "The engine could not be started: it ended with exit status: 3.\nLast engine output: a reason of its own\n",
            ),
            (
                "echo '[front-door] cannot start: Address in use' >&2; exit 48",
                "Another program on this computer is already listening on port ",
            ),
        ] {
            let mut l = no_engine(&root);
            std::fs::create_dir_all(&l.repo).expect("repo");
            let door = root.join("door");
            crate::exec_file::executable(&door, format!("#!/bin/sh\n{script}\n"));
            l.front_door = Some(door);
            let (run, _client) = EngineRun::start(&l, &Arc::default()).expect("start");
            let run = Mutex::new(run);
            let why = EngineRun::wait_ready(&run, &AtomicBool::new(false)).expect_err("must fail");
            assert!(why.starts_with(says), "{why}");
            assert!(lock(&run).end(QUIT_BUDGET), "nothing is left");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_front_door_is_named_and_so_is_the_way_around_it() {
        let root = std::env::temp_dir().join(format!("lucid-app-no-door-{}", std::process::id()));
        let mut l = no_engine(&root);
        let door = root.join("no-such-door");
        l.front_door = Some(door.clone());
        let why = EngineRun::start(&l, &Arc::default()).expect_err("must fail");
        let why = why.to_string();
        assert!(why.contains(&door.display().to_string()), "{why}");
        assert!(why.contains("LUCID_ENGINE_DIRECT=1"), "{why}");
        assert!(!l.user_data.exists(), "nothing was begun");
    }

    #[test]
    fn platform_names_follow_node() {
        assert!(
            [
                "linux", "darwin", "win32", "freebsd", "openbsd", "netbsd", "android", "ios"
            ]
            .contains(&platform())
        );
    }
}
