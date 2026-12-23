// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The engine start of `desktop/main.ts` over `lucid-shell`: where the engine runs and with what
//! ([`Launch`]), then one run of it ([`EngineRun`]): leftover reaping from the run ledger, the
//! per-launch token and nonce, the spawn, the nonce-checked health wait, restart and the stop at
//! the end of the run.
//!
//! The UI token goes to the engine env and to the [`lucid_api::Client`] and nowhere else: it is
//! dropped as soon as both hold it, and neither prints it.
//!
//! Seams left to their owners (named so they can be found):
//! - RUNTIME SEAM: omp and scanner provisioning (`ensureRuntimes`): only the bun lookup and a
//!   managed omp that already exists are passed on.
//! - VAULT SEAM: `prepareLocalProviders` and `prepareCredEnv` env, and the vault shutdown request of
//!   `endRun` (the vault main token is minted and handed to the engine, never used here yet).
//! - PORT ROLL SEAM: the busy default port rolls to a free one, but the holder text
//!   (`LUCID_PORT_ROLL_HOLDER`) and the interactive orphan dialog (`reapOrphanedEngine`) are not
//!   ported; leftovers of an unclean run are reaped from the run ledger instead.
//! - PACKAGING SEAM: a build counts as packaged when `<exe dir>/resources/repo` exists. There is
//!   no native package yet, so no `lucidBuildFlavor` or capability stamp is read: a packaged
//!   build is the Agent flavor with no capabilities.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_shell::engine::launch::{
    self, EngineEnvInputs, EnvKeys, FlavorInfo, Install, bun_fallback, flavor_info, identity_port,
    port_explicit, resolve_build_flavor, resolve_engine_spawn, runtime_path, scrub_inherited_env,
    user_data_dir,
};
use lucid_shell::engine::launch_keys::{Nonce, Token};
use lucid_shell::engine::reaper::ProcessOps as _;
use lucid_shell::engine::reaper::{SystemProcesses, plan_leftovers, stop_processes};
use lucid_shell::engine::supervisor::{
    EngineTarget, LoopbackNet, RestartReason, SERVER_WAIT, ServerWait, StdSpawner, Supervisor,
    pick_free_loopback_port, port_accepting,
};
use lucid_shell::os::run_ledger::{
    PreviousRun, RunLedger, assess_previous_run, read_ledger_text, run_ledger_path, write_ledger,
};
use lucid_ui::areas::RelaunchOutcome;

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
/// `desktop/dev.ts`, else the checkout this binary was built from.
fn dev_repo(exe: &Path) -> Option<PathBuf> {
    let has_dev = |d: &Path| d.join("desktop").join("dev.ts").is_file();
    exe.ancestors()
        .find(|d| has_dev(d))
        .map(Path::to_owned)
        .or_else(|| {
            let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
            has_dev(&built).then_some(built)
        })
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
    /// `process.resourcesPath` when packaged.
    pub(crate) resources: Option<PathBuf>,
    /// The build flavor.
    pub(crate) flavor: &'static FlavorInfo,
    /// `LUCID_BUILD_CAPABILITIES` of a dev run.
    pub(crate) capabilities: Vec<String>,
    /// The bun that runs `desktop/dev.ts` (the fallback path when none was found).
    pub(crate) bun: PathBuf,
    /// This process's executable (`LUCID_HOST_EXE`, `LUCID_ELECTRON_EXE`).
    pub(crate) host_exe: PathBuf,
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
        let flavor = flavor_info(resolve_build_flavor(
            get("LUCID_BUILD_FLAVOR").as_deref(),
            None,
        ));
        let lucid_port = get("LUCID_PORT");
        let identity = identity_port(lucid_port.as_deref(), flavor.default_port);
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
        let host_exe =
            std::env::current_exe().map_err(|e| format!("The app cannot find itself: {e}"))?;
        let exe_dir = host_exe.parent().unwrap_or(&host_exe).to_owned();
        let packaged = exe_dir.join("resources").join("repo");
        let (resources, repo) = if packaged.is_dir() {
            (Some(exe_dir.join("resources")), packaged)
        } else {
            let repo = dev_repo(&host_exe).ok_or(
                "No engine to start: this build is not packaged and no LUCID checkout (desktop/dev.ts) was found.",
            )?;
            (None, repo)
        };
        // A packaged build never takes capabilities from the environment (ADR-0829).
        let capabilities = get("LUCID_BUILD_CAPABILITIES")
            .filter(|_| resources.is_none())
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_owned)
            .collect();
        let bun = resolve_bun(&home).unwrap_or_else(|| bun_fallback(&home, p));
        Ok(Self {
            repo,
            user_data,
            home,
            port,
            port_explicit: port_explicit(lucid_port.as_deref()),
            identity_port: identity,
            inherited,
            resources,
            flavor,
            capabilities,
            bun,
            host_exe,
        })
    }

    /// The `ensureRuntimes` env (RUNTIME SEAM: no provisioning, only what already exists).
    fn runtime_env(&self) -> Vec<(String, String)> {
        let p = platform();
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
        let inherited_path = self
            .inherited
            .iter()
            .find(|(k, _)| k == "PATH" || (p == "win32" && k.eq_ignore_ascii_case("PATH")))
            .map(|(_, v)| v.as_str());
        env.push((
            "PATH".to_owned(),
            runtime_path(
                self.bun.is_file().then_some(self.bun.as_path()),
                &omp_global,
                inherited_path,
                &self.repo,
                p,
                Path::exists,
            ),
        ));
        env
    }

    fn install(&self) -> Install {
        if self.resources.is_some() {
            Install::Packaged
        } else {
            Install::Dev
        }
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

/// The last non-blank line of the engine's output (`bestEngineLine`, roughly).
fn last_line(tail: &str) -> Option<&str> {
    tail.lines().map(str::trim).rfind(|l| !l.is_empty())
}

/// One run of the engine.
#[derive(Debug)]
pub(crate) struct EngineRun {
    sup: Sup,
    ledger: RunLedger,
    ledger_path: PathBuf,
    port: u16,
    log: PathBuf,
    product: &'static str,
}

impl EngineRun {
    /// Reap what an unclean previous run left, mint the token and nonce, write the run ledger and
    /// spawn the engine. Returns the client that carries the token.
    ///
    /// # Errors
    /// userData cannot be created, the OS random source failed, or the HTTP client cannot be built.
    pub(crate) fn start(l: &Launch) -> io::Result<(Self, lucid_api::Client)> {
        let p = platform();
        std::fs::create_dir_all(&l.user_data)?;
        let self_pid = std::process::id();
        let mut procs = SystemProcesses::new(p, std::env::var("SystemRoot").ok());
        let ledger_path = run_ledger_path(&l.user_data);
        // Startup recovery (desktop/main.ts:296): a run that died leaves its engine tree behind. A
        // run that still lives (this app without its instance lock, or one that is closing) uses its engine.
        if let PreviousRun::Unclean(prev) =
            assess_previous_run(read_ledger_text(&ledger_path).as_deref(), self_pid)
            && let Some(engine) = prev.engine.as_ref()
            && let Ok(rows) = procs.list(None)
            && !prev.main_is_running(&rows)
        {
            let plan = plan_leftovers(&rows, Some(engine), self_pid, p, None);
            let rows: Vec<_> = plan.targets.into_iter().map(|t| t.row).collect();
            stop_processes(&mut procs, &rows, p, None);
        }
        // P-PORTGUARD.4, after the reap as in main.ts:1687: a default port still busy rolls to a
        // free one. An explicit port never rolls.
        let port = if !l.port_explicit && port_accepting(l.port) {
            pick_free_loopback_port().unwrap_or(l.port)
        } else {
            l.port
        };
        let token = Token::generate()?;
        let vault_token = Token::generate()?;
        let nonce = Nonce::generate()?;
        let client = lucid_api::Client::new(port, token.expose())
            .map_err(|e| io::Error::other(e.to_string()))?;
        let runtime_env = l.runtime_env();
        let inputs = EngineEnvInputs {
            inherited: &l.inherited,
            runtime_env: &runtime_env,
            local_provider_env: &[],
            cred_env: &[],
            flavor: l.flavor,
            build_capabilities: &l.capabilities,
            user_data: &l.user_data,
            home: &l.home,
            resources_path: l.resources.as_deref(),
            port: f64::from(port),
            identity_port: l.identity_port,
            port_roll_holder: None,
            main_token: &token,
            vault_main_token: &vault_token,
            engine_nonce: &nonce,
            main_pid: self_pid,
            host_exe: &l.host_exe,
            platform: p,
        };
        let spawn = resolve_engine_spawn(l.install(), &l.repo, &l.bun, Path::exists, p);
        let plan = launch::plan(spawn, &l.repo, &inputs);
        drop(token);
        let log = l.log_path();
        let mut sup = Supervisor::new(
            StdSpawner {
                log: Some(log.clone()),
            },
            LoopbackNet,
            procs,
            EngineTarget {
                plan,
                port,
                nonce,
                platform: p.to_owned(),
                self_pid,
            },
        );
        let ledger = RunLedger::fresh(self_pid, epoch_ms(), port, env!("CARGO_PKG_VERSION"));
        write_ledger(&ledger_path, &ledger);
        sup.start();
        let mut run = Self {
            sup,
            ledger,
            ledger_path,
            port,
            log,
            product: l.flavor.product_name,
        };
        run.record();
        Ok((run, client))
    }

    fn record(&mut self) {
        self.ledger = self
            .ledger
            .clone()
            .with_engine(self.sup.engine_record().cloned());
        write_ledger(&self.ledger_path, &self.ledger);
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
        let port = self.port;
        let how = match self.sup.exit() {
            Some(e) => match e.code {
                Some(c) => format!("The engine exited with code {c}."),
                None => "The engine could not be started, or was killed.".to_owned(),
            },
            None => "The engine did not answer its health check in time.".to_owned(),
        };
        let tail = self.sup.tail();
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
        let out = self.sup.restart("requested from the window");
        self.record();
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

    /// `endRun`: stop the engine tree; the run is marked clean only when the stop is verified.
    pub(crate) fn end(&mut self) -> bool {
        let report = self.sup.end_run();
        // A relaunch may already own the ledger (the instance lock goes first): never clobber it.
        let still_ours = read_ledger_text(&self.ledger_path)
            .and_then(|t| RunLedger::parse(&t))
            .is_some_and(|l| l.main_pid == self.ledger.main_pid);
        if report.verified && still_ours {
            write_ledger(&self.ledger_path, &self.ledger.clone().mark_clean());
        }
        report.verified
    }
}

/// Stops the engine when dropped, so a panic or an early return never leaves it running. Sets
/// `ending` first, so a health wait in progress gives the run up within one slice. (A restart in
/// progress is waited out: up to 36 s, the window already closed.)
#[derive(Debug)]
pub(crate) struct EndOnDrop {
    /// The run to end.
    pub(crate) run: Arc<Mutex<EngineRun>>,
    /// Shared with the waits.
    pub(crate) ending: Arc<AtomicBool>,
}

impl Drop for EndOnDrop {
    fn drop(&mut self) {
        self.ending.store(true, Ordering::SeqCst);
        lock(&self.run).end();
    }
}

/// A poison-tolerant lock: the run is plain state a panic elsewhere leaves usable.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One slice of the health wait.
const WAIT_SLICE: Duration = Duration::from_millis(500);

/// How long the window waits between engine liveness checks once up.
pub(crate) const LIVENESS_EVERY: Duration = Duration::from_millis(500);

#[cfg(test)]
mod tests {
    use std::process::Command;

    use lucid_shell::engine::reaper::{ProcRow, engine_record_from_probe};

    use super::*;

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
            resources: None,
            flavor,
            capabilities: Vec::new(),
            bun: resolve_bun(&real_home).expect("bun on PATH or in ~/.bun/bin"),
            host_exe: std::env::current_exe().expect("exe"),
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
        let (run, client) = EngineRun::start(&l).expect("start");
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

        assert!(run.end(), "the engine tree stop was verified");
        assert!(run.exited());
        assert!(!port_accepting(l.port), "port {} still answers", l.port);
        let ledger = read_ledger_text(&run_ledger_path(&l.user_data)).expect("ledger");
        assert!(ledger.contains("\"clean\": true"), "{ledger}");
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
        let (run, client) = EngineRun::start(&l).expect("start");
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
        h.get_by_label("Let a guest drive this session (edit) - their prompts run here, through your approvals + security gate. Otherwise guests are view-only.")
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
        assert!(run.end(), "the engine tree stop was verified");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A launch under `root` whose engine program does not exist.
    fn no_engine(root: &Path) -> Launch {
        let _ = std::fs::remove_dir_all(root);
        let mut l = Launch {
            repo: root.join("repo"),
            user_data: root.join("data"),
            home: root.join("home"),
            port: pick_free_loopback_port().expect("free port"),
            port_explicit: true,
            identity_port: 0.0,
            inherited: Vec::new(),
            resources: None,
            flavor: flavor_info(launch::BuildFlavor::Agent),
            capabilities: Vec::new(),
            bun: root.join("no-such-bun"),
            host_exe: root.join("lucid-app"),
        };
        l.identity_port = f64::from(l.port);
        l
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
            processes()
                .into_iter()
                .find(|r| r.pid.total_cmp(&f64::from(self.0)).is_eq())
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
            if self.runs() {
                self.stop();
            }
        }
    }

    fn processes() -> Vec<ProcRow> {
        SystemProcesses::new(platform(), std::env::var("SystemRoot").ok())
            .list(None)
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
        let (mut run, _client) = EngineRun::start(&l).expect("start");
        assert!(engine.runs(), "the open app lost its engine");
        assert!(run.end());
        assert_eq!(read_ledger_text(&electron), before);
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
        let (mut run, _client) = EngineRun::start(&l).expect("start");
        assert!(engine.runs(), "the live run lost its engine");
        assert!(run.end());

        main.stop();
        assert!(write_ledger(&run_ledger_path(&l.user_data), &ledger));
        let (mut run, _client) = EngineRun::start(&l).expect("start");
        assert!(!engine.runs(), "the dead run's engine is still there");
        assert!(run.end());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A launch whose engine program does not exist fails honestly, with the reason.
    #[test]
    fn missing_engine_program_fails_with_its_reason() {
        let root = std::env::temp_dir().join(format!("lucid-app-no-engine-{}", std::process::id()));
        let l = no_engine(&root);
        let (run, _client) = EngineRun::start(&l).expect("start");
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
        assert!(run.end());
        assert_eq!(
            RunLedger::parse(&read_ledger_text(&path).expect("ledger")),
            Some(theirs)
        );
        let _ = std::fs::remove_dir_all(&root);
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
