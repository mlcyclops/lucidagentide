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
//! - PACKAGING SEAM: a build counts as packaged when `<exe dir>/resources/repo` exists.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lucid_shell::engine::launch::{
    self, EngineEnvInputs, FlavorInfo, Install, bun_fallback, flavor_info, identity_port,
    port_explicit, resolve_build_flavor, resolve_engine_spawn, runtime_path, scrub_inherited_env,
    user_data_dir,
};
use lucid_shell::engine::launch_keys::{Nonce, Token};
use lucid_shell::engine::reaper::ProcessOps as _;
use lucid_shell::engine::reaper::{SystemProcesses, plan_leftovers, stop_processes};
use lucid_shell::engine::supervisor::{
    EngineTarget, LoopbackNet, RestartReason, ServerWait, StdSpawner, Supervisor,
    pick_free_loopback_port, port_accepting,
};
use lucid_shell::os::run_ledger::{
    PreviousRun, RunLedger, assess_previous_run, read_ledger_text, run_ledger_path, write_ledger,
};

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

/// Where and how the engine of this launch runs.
#[derive(Debug, Clone)]
pub(crate) struct Launch {
    /// `REPO`.
    pub(crate) repo: PathBuf,
    /// The (port-suffixed) userData dir.
    pub(crate) user_data: PathBuf,
    /// `homedir()`.
    pub(crate) home: PathBuf,
    /// Where the engine binds.
    pub(crate) port: u16,
    /// The identity port (JS number).
    pub(crate) identity_port: f64,
    /// The inherited env, scrubbed. May hold secrets: never printed (`Launch`'s `Debug` is only
    /// used in tests, and the env plan prints keys only).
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

impl Launch {
    /// This launch, read from the environment as `desktop/main.ts` does at module load.
    ///
    /// # Errors
    /// The user-facing reason the engine cannot be started at all.
    pub(crate) fn from_env() -> Result<Self, String> {
        let p = platform();
        let mut inherited: Vec<(String, String)> = std::env::vars().collect();
        scrub_inherited_env(&mut inherited, p);
        let get = |k: &str| {
            inherited
                .iter()
                .find(|(ek, _)| ek == k)
                .map(|(_, v)| v.clone())
        };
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
        // A busy default port rolls to a free one (P-PORTGUARD.4); an explicit port never rolls.
        let port = if !port_explicit(lucid_port.as_deref()) && port_accepting(port) {
            pick_free_loopback_port().unwrap_or(port)
        } else {
            port
        };
        let capabilities = get("LUCID_BUILD_CAPABILITIES")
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
            identity_port: identity,
            inherited,
            resources,
            flavor,
            capabilities,
            bun,
            host_exe,
        })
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
        // Startup recovery (desktop/main.ts:296): a run that died leaves its engine tree behind.
        if let PreviousRun::Unclean(prev) =
            assess_previous_run(read_ledger_text(&ledger_path).as_deref(), self_pid)
            && let Some(engine) = prev.engine.as_ref()
            && let Ok(rows) = procs.list(None)
        {
            let plan = plan_leftovers(&rows, Some(engine), self_pid, p, None);
            let rows: Vec<_> = plan.targets.into_iter().map(|t| t.row).collect();
            stop_processes(&mut procs, &rows, p, None);
        }
        let token = Token::generate()?;
        let vault_token = Token::generate()?;
        let nonce = Nonce::generate()?;
        let client = lucid_api::Client::new(l.port, token.expose())
            .map_err(|e| io::Error::other(e.to_string()))?;
        let runtime_env = {
            let omp_global = l.user_data.join("runtimes").join("bun-global");
            let mut env = Vec::new();
            if l.bun.is_absolute() && l.bun.is_file() {
                env.push(("LUCID_BUN_BIN".to_owned(), l.bun.display().to_string()));
            }
            let omp = omp_global
                .join("bin")
                .join(if p == "win32" { "omp.exe" } else { "omp" });
            if omp.is_file() {
                env.push(("LUCID_OMP_BIN".to_owned(), omp.display().to_string()));
            }
            let inherited_path = l
                .inherited
                .iter()
                .find(|(k, _)| k == "PATH" || (p == "win32" && k.eq_ignore_ascii_case("PATH")))
                .map(|(_, v)| v.as_str());
            env.push((
                "PATH".to_owned(),
                runtime_path(
                    l.bun.is_file().then_some(l.bun.as_path()),
                    &omp_global,
                    inherited_path,
                    &l.repo,
                    p,
                    Path::exists,
                ),
            ));
            env
        };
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
            port: f64::from(l.port),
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
                port: l.port,
                nonce,
                platform: p.to_owned(),
                self_pid,
            },
        );
        let ledger = RunLedger::fresh(self_pid, epoch_ms(), l.port, env!("CARGO_PKG_VERSION"));
        write_ledger(&ledger_path, &ledger);
        sup.start();
        let mut run = Self {
            sup,
            ledger,
            ledger_path,
            port: l.port,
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

    /// `waitForServer`: Ok once our engine answers with this launch's nonce.
    ///
    /// # Errors
    /// The user-facing reason it did not.
    pub(crate) fn wait_ready(&mut self) -> Result<(), String> {
        match self.sup.wait_for_server(None) {
            ServerWait::Ready => Ok(()),
            ServerWait::Foreign(_) => Err(self.foreign_why()),
            _ => Err(self.down_why()),
        }
    }

    /// `restartEngineNow` from the window. Ok when the engine answers afterwards (restarted, or it
    /// was healthy and left alone).
    ///
    /// # Errors
    /// The user-facing reason the restart failed or was refused.
    pub(crate) fn restart(&mut self) -> Result<(), String> {
        let out = self.sup.restart("requested from the window");
        self.record();
        if out.ok || self.sup.answers_health() {
            return Ok(());
        }
        match out.reason {
            RestartReason::RateLimited => Err(
                "The engine was restarted less than a minute ago; try again shortly.".to_owned(),
            ),
            RestartReason::Exiting => Err("The app is closing.".to_owned()),
            RestartReason::PortForeign => Err(self.foreign_why()),
            _ => Err(self.down_why()),
        }
    }

    /// The engine process ended.
    pub(crate) fn exited(&mut self) -> bool {
        self.sup.exit().is_some()
    }

    /// `endRun`: stop the engine tree; the run is marked clean only when the stop is verified.
    pub(crate) fn end(&mut self) -> bool {
        let report = self.sup.end_run();
        if report.verified {
            write_ledger(&self.ledger_path, &self.ledger.clone().mark_clean());
        }
        report.verified
    }
}

/// Stops the engine when dropped, so a panic or an early return never leaves it running.
#[derive(Debug)]
pub(crate) struct EndOnDrop(pub(crate) std::sync::Arc<std::sync::Mutex<EngineRun>>);

impl Drop for EndOnDrop {
    fn drop(&mut self) {
        let mut run = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        run.end();
    }
}

/// How long the window waits between engine liveness checks once up.
pub(crate) const LIVENESS_EVERY: Duration = Duration::from_millis(500);

#[cfg(test)]
mod tests {
    use super::*;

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
        let (mut run, client) = EngineRun::start(&l).expect("start");
        let ready = run.wait_ready();
        assert_eq!(ready, Ok(()), "engine did not come up");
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

    /// A launch whose engine program does not exist fails honestly, with the reason.
    #[test]
    fn missing_engine_program_fails_with_its_reason() {
        let root = std::env::temp_dir().join(format!("lucid-app-no-engine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut l = Launch {
            repo: root.join("repo"),
            user_data: root.join("data"),
            home: root.join("home"),
            port: pick_free_loopback_port().expect("free port"),
            identity_port: 0.0,
            inherited: Vec::new(),
            resources: None,
            flavor: flavor_info(launch::BuildFlavor::Agent),
            capabilities: Vec::new(),
            bun: root.join("no-such-bun"),
            host_exe: root.join("lucid-app"),
        };
        l.identity_port = f64::from(l.port);
        let (mut run, _client) = EngineRun::start(&l).expect("start");
        let why = run.wait_ready().expect_err("must fail");
        assert!(why.contains("could not be started"), "{why}");
        assert!(why.contains("spawn failed"), "{why}");
        assert!(why.contains(&format!("Port: {}", l.port)), "{why}");
        assert!(run.end());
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
