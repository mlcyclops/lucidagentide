// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `fleet`: the lanes of the Fleet window, the routes of `desktop/dev.ts` over
//! [`lucid_features::lanes`]. The owner table still gives the group to the TypeScript engine.
//!
//! Nothing is read or started before the first request: until then the TypeScript engine may have the lanes. Then the
//! lanes an earlier run left are taken back, and a thread runs the stall ladder and the watch over open calls.

mod channels;
pub mod goal;
mod routes;
mod sessions;

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use lucid_base::leftover_reaper::{ProcessOps as _, QUERY_LIMIT, SystemProcesses, list_until};
use lucid_base::processes::pid_alive;
use lucid_cli::sandbox::host_platform;
use lucid_features::call_pulse::SubagentSignal;
use lucid_features::controller::audit::Audit;
use lucid_features::controller::pairings::Pairings;
use lucid_features::lanes::holder::HolderPool;
use lucid_features::lanes::manager::{LaneConfig, LaneManager};
use lucid_features::turn_progress::DurationHistory;
use lucid_policy::incident_store::engine_data_root;
use lucid_session::subagent_activity::{RealIo, subagent_pulse};
use lucid_workspace::host_git::HostGit;
use lucid_workspace::write_claims::WriteClaims;

use crate::chat::lanes::Lanes;
use crate::chat::launch::Launcher;
use crate::chat::stream::Lines;
use crate::history::History;
use crate::local::{Asked, Asker, Local, Outcome};
use crate::log::log;
use crate::usage::git_exe;
use crate::workspace::{Workspace, settings_file};
use crate::workspaces::Workspaces;

/// How often the machine is read while lanes live, as `desktop/fleet_lanes.ts`.
const PRESSURE_EVERY: Duration = Duration::from_secs(3);
/// The open calls are looked at every so many readings (`PULSE_SAMPLE_MS`), and the stall ladder
/// runs every other such look: twice a minute, as `desktop/dev.ts`.
const READINGS_PER_LOOK: u32 = 5;
const READINGS_PER_LADDER: u32 = 2 * READINGS_PER_LOOK;

/// What the group reads of the process it runs in.
#[derive(Debug)]
#[expect(clippy::exhaustive_structs, reason = "the caller fills every input")]
pub struct Config {
    /// The user's home.
    pub home: PathBuf,
    /// The installed engine.
    pub folder: PathBuf,
    /// The engine's environment.
    pub env: HashMap<String, String>,
}

/// The lanes of one engine.
pub struct FleetGroup {
    config: Config,
    launcher: Arc<Launcher>,
    history: Arc<History>,
    workspaces: Arc<Workspaces>,
    /// For the provider key names host git must not see.
    provider: Workspace,
    asker: Asker,
    open: Mutex<Option<Open>>,
    /// Told a lane a person dismissed, for the controller whose lane it may have been.
    dismissed: OnceLock<Dismissed>,
}

type Dismissed = Box<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

impl fmt::Debug for FleetGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FleetGroup").finish_non_exhaustive()
    }
}

/// The lanes once somebody asked for them.
struct Open {
    manager: LaneManager,
    watch: Watch,
}

impl FleetGroup {
    /// Lanes that start as the chat of `launcher` does.
    pub fn new(
        config: Config,
        launcher: Arc<Launcher>,
        history: Arc<History>,
        workspaces: Arc<Workspaces>,
    ) -> Self {
        let file = settings_file(&config.home, &config.folder, |name| std::env::var_os(name));
        let provider = Workspace::new(config.home.clone(), config.folder.clone(), file);
        Self {
            provider,
            config,
            launcher,
            history,
            workspaces,
            asker: Asker::default(),
            open: Mutex::new(None),
            dismissed: OnceLock::new(),
        }
    }

    /// Tells `hook` every lane a person dismisses, once.
    pub fn on_dismiss(&self, hook: impl Fn(&str) -> Result<(), String> + Send + Sync + 'static) {
        let _ = self.dismissed.set(Box::new(hook));
    }

    /// A person dismissed a lane that was there.
    pub(crate) fn dismissed(&self, lane_id: &str) -> Result<(), String> {
        self.dismissed.get().map_or(Ok(()), |hook| hook(lane_id))
    }

    /// Whether a holder that this engine does not take back still runs the lane's agent.
    pub(crate) fn held_elsewhere(&self, lane_id: &str) -> bool {
        let root = self
            .config
            .env
            .get("LUCID_DATA_ROOT")
            .filter(|r| !r.is_empty());
        let (Some(root), None) = (root, self.lanes().holders()) else {
            return false;
        };
        let record = Path::new(root).join(format!("lane-holders/{lane_id}.lane.json"));
        let Some(record) = std::fs::read_to_string(record)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        else {
            return false;
        };
        let alive = |key: &str| record[key].as_i64().is_some_and(pid_alive);
        alive("pid") || (!cfg!(windows) && alive("childPid"))
    }

    /// Lets go of the lanes: held ones run on for the next engine, the others end. Blocks.
    pub fn shut_down(&self) {
        let open = self
            .open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(open) = open {
            let home = self.config.home.clone();
            // The watch first: it would write the record again.
            open.watch.end();
            open.manager.shutdown();
            sessions::withdraw(&home);
        }
    }

    /// The lanes, if somebody has asked for them.
    fn opened(&self) -> Option<LaneManager> {
        let open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        open.as_ref().map(|open| open.manager.clone())
    }

    /// The lanes, opened on the first call. Blocks.
    pub(crate) fn lanes(&self) -> LaneManager {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(open) = open.as_ref() {
            return open.manager.clone();
        }
        let config = LaneConfig::new(
            self.holders(),
            Arc::new(WriteClaims::new()),
            Arc::new(Mutex::new(DurationHistory::default())),
        );
        let host = Lanes::new(Arc::clone(&self.launcher)).with_controller(
            Audit::new(self.config.home.join(".omp/lucid-events.ndjson")),
            Pairings::new(self.data_root().join("controller-pairings.json")),
        );
        let manager = LaneManager::new(Arc::new(host), config);
        // Before the first lane: one whose key the other engine does not take does not start.
        let (calls, runtime) = (self.launcher.calls(), self.launcher.runtime());
        channels::mirror(manager.channels(), calls, runtime);
        if let Ok(values) = self.launcher.values() {
            manager.set_auto_default(values.get("fleetAutoApprove") == Some(&true.into()));
        }
        // A controller's lanes come back with the controller, under their pairing's policy.
        for (id, back) in manager.restore_unsupervised() {
            if let Err(why) = back {
                log(format_args!("fleet: {id} did not come back: {why}"));
            }
        }
        let watch = watch(manager.clone(), self.config.home.clone());
        *open = Some(Open {
            manager: manager.clone(),
            watch,
        });
        manager
    }

    /// The holders lanes run under, so that they outlive this engine. None: lanes are children of it.
    fn holders(&self) -> Option<HolderPool> {
        let exe = if cfg!(windows) {
            "lucid-holder.exe"
        } else {
            "lucid-holder"
        };
        let repo = self.launcher.repo_root();
        let named = self.config.env.get("LUCID_HOLDER_BIN").map(PathBuf::from);
        let built = [
            repo.join("bin").join(exe),
            repo.join("native/lucid-holder/target/release").join(exe),
        ];
        let binary = named.into_iter().chain(built).find(|path| path.is_file())?;
        match HolderPool::new(self.data_root().join("lane-holders"), binary) {
            Ok(pool) => Some(pool),
            Err(e) => {
                log(format_args!("fleet: lanes run without holders: {e}"));
                None
            }
        }
    }

    pub(crate) fn data_root(&self) -> PathBuf {
        let named = self.config.env.get("LUCID_DATA_ROOT");
        named.filter(|root| !root.is_empty()).map_or_else(
            || self.config.home.join(".omp"),
            |root| self.config.folder.join(root),
        )
    }

    /// git as the engine runs it on a repository of the user's.
    pub(crate) fn git(&self) -> HostGit {
        let names = self.asker.saved_key_names().and_then(|saved| {
            self.provider
                .provider_names(saved)
                .map_err(|e| e.to_string())
        });
        let env = &self.config.env;
        HostGit {
            git: git_exe::find(env).map(PathBuf::from).unwrap_or_default(),
            env: env
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect::<BTreeMap<_, _>>(),
            provider_names: names,
            data_root: engine_data_root(
                env.get("LUCID_DATA_ROOT").map(String::as_str),
                self.config.home.to_str(),
            ),
        }
    }
}

/// The stall ladder and the watch over open calls, until the sender is gone.
fn watch(lanes: LaneManager, home: PathBuf) -> Watch {
    let (stop, stopped) = mpsc::channel::<()>();
    let thread = thread::Builder::new().name("fleet watch".into());
    let started = thread.spawn(move || {
        let mut readings = 0_u32;
        let mut told = sessions::Open::default();
        while stopped.recv_timeout(PRESSURE_EVERY) == Err(mpsc::RecvTimeoutError::Timeout) {
            readings = readings.wrapping_add(1);
            // Told when it changes, and often enough that the record does not age out.
            let open = sessions::open(&lanes);
            if open != told || readings.is_multiple_of(READINGS_PER_LADDER) {
                sessions::publish(&home, &open);
                told = open;
            }
            lanes.feel_pressure();
            if readings.is_multiple_of(READINGS_PER_LADDER) {
                lanes.health_tick();
            }
            if readings.is_multiple_of(READINGS_PER_LOOK) {
                pulse(&lanes, &home);
            }
        }
    });
    let thread = started
        .inspect_err(|e| log(format_args!("fleet: nothing watches the lanes: {e}")))
        .ok();
    Watch { stop, thread }
}

/// The thread that looks after the lanes.
struct Watch {
    stop: mpsc::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Watch {
    /// Returns once the thread has done its last.
    fn end(self) {
        drop(self.stop);
        if let Some(thread) = self.thread {
            // One that panicked has done its last too.
            let _ = thread.join();
        }
    }
}

/// One look at the processes under the lanes that wait for a call.
fn pulse(lanes: &LaneManager, home: &Path) {
    let targets = lanes.pulse_targets();
    if targets.is_empty() {
        return;
    }
    let mut ops = SystemProcesses::new();
    let end = ops.now() + QUERY_LIMIT;
    let rows = list_until(&mut ops, None, end).ok();
    let at = std::time::UNIX_EPOCH
        .elapsed()
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
    for lane in targets {
        let file = (lane.session_id.as_deref())
            .and_then(|session| crate::chat::session_file(home, session));
        let subagent = subagent_pulse(file.as_deref().and_then(Path::to_str), lane.since, &RealIo);
        lanes.observe_pulse(
            &lane.lane_id,
            rows.as_deref(),
            host_platform(),
            at,
            SubagentSignal {
                last_write_at: subagent.last_write_at,
                live: f64::from(u32::try_from(subagent.live).unwrap_or(u32::MAX)),
            },
        );
    }
}

impl Local for FleetGroup {
    fn group(&self) -> &'static str {
        "fleet"
    }

    fn asker(&self) -> Option<&Asker> {
        Some(&self.asker)
    }

    fn needs_workspace(&self) -> bool {
        false
    }

    fn body_max(&self, asked: &Asked<'_>) -> Option<(u64, Outcome)> {
        (asked.path == "/api/fleet/review/send").then(|| {
            let reason = "That request is over the 2 MB limit.";
            let over = serde_json::json!({ "ok": false, "reason": reason });
            (2 * 1024 * 1024, Outcome::data(&over))
        })
    }

    fn lines(&self, asked: &Asked<'_>, body: &[u8]) -> Option<Lines> {
        self.stream(asked, body)
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        self.route(asked, body).unwrap_or_else(|refused| refused)
    }
}
