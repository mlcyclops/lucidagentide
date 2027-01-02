// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `voice` of the owner table, the part this program answers: the managed offline Whisper
//! (`/api/whisper/status`, `install`, `start`, `stop`, `remove`), with the answers of `desktop/dev.ts`, its files under
//! `~/.omp/whisper` and the life of its server.
//!
//! The rest of the group stays with the TypeScript engine (`Plan::Pass`): `/api/voices`, `/api/tts/speak` and
//! `/api/transcribe` need the stored keys of the providers, the sign-ins of `agent.db`, the CUI lockdown with its audit,
//! and for Whistle a model that runs in the engine.
//!
//! The built-in table gives the group to this program. Every front door on a data folder may own it at once, each with
//! a server and a port of its own. They share `~/.omp/whisper`, where the server is staged and a model downloaded under
//! a lock, and `~/.omp/whistle`, where each file takes its name whole.
//!
//! Before each start of the TypeScript engine [`Voice::engine_starts`] says whose the group is. While it is this
//! program's, the servers that ended engines left are ended, the model a clip will need is fetched, the server starts
//! for the first clip and stops when idle (`docs/parity/lean-start.md`). When the group goes
//! to the other engine, the server and the downloads are ended before that engine starts. A start by the user points
//! the STT at the server through the settings link; a clip and a share do so only where the settings name no server, or
//! one on this computer that accepts no connection, and start none for a server of the user's.
//!
//! The engine neither starts the server nor fetches Whistle's files then, so the front door sees to it before it passes
//! a request on that needs them (`Prepare`): a clip, the routes that run Whistle, and the start and stop of a share,
//! whose guests' clips reach the engine without passing this program.

mod on_demand;
mod share;
mod system;

use std::cell::OnceCell;
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use hyper::body::Bytes;
use lucid_base::build_flavor::{flavor_info, resolve_build_flavor};
use lucid_base::common_lock::{FileLock, group_lock};
use lucid_base::origin_guard::token_valid;
use lucid_media::whisper_binary_stage::{StageIo, StageResult, stage_whisper_binary};
use lucid_media::whisper_capability::{MachineSpecs, WhisperTier, whisper_capability};
use lucid_media::whisper_install::whisper_serve_url;
use lucid_media::whisper_manager::{
    BinResolveIo, BinSource, DownloadIo, DownloadResult, HttpResponse, ResolvedBin,
    download_whisper_model, resolve_whisper_bin,
};
use lucid_media::whisper_runtime::{
    AutostartVoice, BIN_HINT, StartOptions, WhisperActionResult, WhisperProc, WhisperRuntime,
    WhisperRuntimeDeps, WhisperStatusView, default_port_from_env, should_autostart_whisper,
};
use lucid_media::whistle_assets::{WHISTLE_ASSETS, WhistleDirIo, resolve_whistle_dir};
use lucid_media::whistle_stage::stage_whistle_assets;
use lucid_policy::creator_registry::{CREATOR_PROVIDER_IDS, CreatorProviderId};
use lucid_settings::change::Object;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::AbortHandle;
use tokio::time::{Instant, timeout};

use self::on_demand::{Clip, Effects, START_WAIT, WhisperOnDemand};
use crate::log::log;
use crate::owners::{Group, Owner, OwnerTable};
use crate::settings_link::SettingsLink;
use crate::start_line::IDLE_STOP_MS;
use crate::usage::Asked;

pub(crate) use share::guests_drive;
pub use system::Machine;

/// What a request is told that arrives while the group goes from one engine to the other.
const CHANGING: &str = "LUCID is changing the engine of voice, try again";
/// Between two times the downloads are ended while the starts and installs under way come to their end.
const CANCEL_AGAIN: Duration = Duration::from_millis(50);
/// How long a server may take to end when asked, before the release of the group kills it.
const SERVER_END: Duration = Duration::from_secs(2);
/// Between two looks at whether it has ended.
const SERVER_AGAIN: Duration = Duration::from_millis(20);
/// The lock of the whisper folder that is held while the pinned server is staged into it.
const STAGE_LOCK: &str = "whisper-server";
/// The one that is held while a model is downloaded into it.
const MODEL_LOCK: &str = "whisper-model";
/// Between two looks at whether the group is still this program's, while another holds one of those locks.
const LOCK_LOOK: Duration = Duration::from_millis(100);
/// How long one of those locks is waited for: a download of another front door that stands still has no end.
const LOCK_WAIT: Duration = Duration::from_mins(10);

/// What the group needs from the machine; [`Machine`] is the real one.
pub trait System: Send + Sync + fmt::Debug {
    /// Arch, platform, memory and cores, as Node names them.
    fn specs(&self) -> MachineSpecs;
    /// One GET, following redirects.
    ///
    /// # Errors
    /// The reason when no answer came.
    fn fetch(&self, url: &str) -> Result<HttpResponse, String>;
    /// Starts a whisper-server.
    fn spawn(&self, bin: &str, args: &[String]) -> WhisperProc;
    /// Whether a whisper-server answers on this port.
    fn health(&self, port: u16) -> bool;
    /// Whether something accepts a connection at `host`, a name or address of this computer, and `port` within 200 ms.
    fn accepts(&self, host: &str, port: u16) -> bool;
    /// Ends whatever listens on this port.
    fn reap_port(&self, port: u16);
    /// Ends the whisper-servers that engines which have ended left running.
    fn reap_left_servers(&self);
    /// Ends the fetches under way: the read of each body fails.
    fn cancel_downloads(&self);
    /// Ends the server process `pid` by force: it did not end when asked.
    fn kill_server(&self, pid: u32);
    /// A program on `PATH`.
    fn which(&self, name: &str) -> Option<String>;
    /// Waits.
    fn sleep(&self, ms: u64);
}

/// What this program needs to know to answer for the group.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Config {
    /// The home folder; the models lie in `~/.omp/whisper`.
    pub home: PathBuf,
    /// The TypeScript engine's folder, its working folder: a relative `LUCID_WHISPER_BIN` is read from there.
    pub folder: PathBuf,
    /// Where a packaged app keeps `whisper/whisper-server` (`LUCID_RESOURCES`, else `desktop` in the engine's folder).
    pub resources: PathBuf,
    /// The environment of this program.
    pub env: HashMap<String, String>,
    /// The UI token of this start.
    pub ui_token: String,
    /// Node's `process.platform`.
    pub platform: String,
    /// Node's `process.arch`.
    pub arch: String,
}

impl Config {
    /// The configuration for this machine; `folder` is the TypeScript engine's folder.
    pub fn new(
        home: PathBuf,
        folder: &Path,
        env: HashMap<String, String>,
        ui_token: String,
    ) -> Self {
        let resources = env
            .get("LUCID_RESOURCES")
            .filter(|r| !r.is_empty())
            .map_or_else(|| folder.join("desktop"), PathBuf::from);
        Self {
            home,
            folder: folder.to_owned(),
            resources,
            env,
            ui_token,
            platform: system::platform().to_owned(),
            arch: system::arch().to_owned(),
        }
    }
}

/// A Whisper route this program answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Status,
    Install,
    Start,
    Stop,
    Remove,
}

impl Action {
    /// Whether it reads `{ tier }` from the body.
    pub(crate) fn has_body(self) -> bool {
        matches!(self, Self::Install | Self::Start | Self::Remove)
    }
}

/// What happens with one request of the group.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Plan {
    /// The TypeScript engine answers.
    Pass,
    /// The request has no UI token.
    Refuse,
    /// This program answers.
    Answer(Action),
}

/// Whether `owners` gives the group `voice` to this program.
pub(crate) fn owned(owners: &OwnerTable) -> bool {
    let mine = |g: &Group| g.name() == "voice" && g.owner() == Owner::Rust;
    owners.groups().any(mine)
}

/// What the front door does for a request before, or after, it passes it on to the engine while the group is this
/// program's ([`Voice::prepare`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Prepare {
    /// A clip to transcribe: [`Voice::server_for_clip`] before, in use until the answer is through.
    Clip,
    /// The engine runs Whistle for it: [`Voice::fetch_whistle`] before.
    Whistle,
    /// A probe: [`Voice::fetch_whistle`] before, if it [`probes_whistle`].
    Probe,
    /// A share starts or stops: [`Voice::follow_share`] after the answer.
    Share,
}

/// Whether `POST /api/creator/probe` with this body probes Whistle (`desktop/dev.ts`): it is the provider the body
/// names, or the body names none that is known and all are probed. A body that is not JSON probes nothing.
pub(crate) fn probes_whistle(body: &[u8]) -> bool {
    match lucid_base::json::from_slice::<Value>(body) {
        Ok(Value::Null) | Err(_) => false,
        Ok(body) => body["providerId"].as_str().is_none_or(|named| {
            named == CreatorProviderId::Whistle.as_str()
                || CREATOR_PROVIDER_IDS.iter().all(|p| p.as_str() != named)
        }),
    }
}

/// A clip in use: the managed server counts as used until this is dropped.
#[derive(Debug)]
pub(crate) struct InUse {
    _clip: Option<Clip<Managed>>,
}

/// Whose the STT server is that the settings name, as a clip sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Named {
    /// This program's.
    Ours,
    /// Nobody's: none is named, or one on this computer that accepts no connection. A clip points the STT at this
    /// program's.
    Nobody,
    /// Somebody else's, here or elsewhere. It stays.
    Theirs,
}

/// The group's state: the one managed server.
#[derive(Debug)]
pub struct Voice {
    core: Arc<Core>,
    /// The server while it is needed; `None` while the group is not this program's.
    on_demand: Mutex<Option<Arc<WhisperOnDemand<Managed>>>>,
    /// Held for writing while [`Voice::release`] runs.
    releasing: tokio::sync::RwLock<()>,
    /// The task that looks at the share started or stopped last.
    share: Mutex<Option<AbortHandle>>,
}

/// What the routes and the server on demand work with.
#[derive(Debug)]
struct Core {
    config: Config,
    model_dir: PathBuf,
    runtime: WhisperRuntime,
    system: Arc<dyn System>,
    settings: OnceLock<SettingsLink>,
    /// The tier the user started last.
    tier: Mutex<Option<WhisperTier>>,
    /// Held for the whole of an install or a start: one runs at a time, and who gives the group up waits for it.
    working: Arc<tokio::sync::Mutex<()>>,
    /// The last fetch of Whistle's files.
    whistle: Mutex<Option<Fetching>>,
    /// Held while a server is spawned, so that who ends it waits for the spawn.
    life: Mutex<Life>,
    /// Told each time the group is given up.
    given_up: watch::Sender<()>,
}

/// A fetch of Whistle's files, which every request that needs them meanwhile waits for.
#[derive(Debug)]
struct Fetching {
    /// Closed when it has ended.
    ended: watch::Receiver<()>,
    /// A request has waited for it in vain. No later one waits for it.
    late: bool,
}

impl Fetching {
    fn under_way(&self) -> bool {
        self.ended.has_changed().is_ok()
    }
}

/// Who may start a server, and the servers that may still run.
#[derive(Debug, Default)]
struct Life {
    tenure: Tenure,
    /// Those this program spawned and has not seen to have ended.
    servers: Vec<Arc<Server>>,
}

/// Whose the group is.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Tenure {
    /// Also before anybody has said it: only its owner starts servers and writes the group's files.
    #[default]
    Theirs,
    Ours,
    /// This program ends.
    Over,
}

/// [`WhisperProc::failure`].
type Failure = Box<dyn Fn() -> Option<String> + Send>;

/// A server this program spawned.
struct Server {
    pid: u32,
    asked: AtomicBool,
    kill: Mutex<Box<dyn Fn() + Send>>,
    failure: Mutex<Option<Failure>>,
}

impl fmt::Debug for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Server")
            .field("pid", &self.pid)
            .field("asked", &self.asked)
            .finish_non_exhaustive()
    }
}

impl Server {
    /// Asks it to end, once, whoever asks first: the runtime on a stop, or whoever ends them all.
    fn end(&self) {
        if !self.asked.swap(true, Ordering::SeqCst) {
            (lock(&self.kill))();
        }
    }

    /// Why it has ended; `None` while it runs.
    fn exit(&self) -> Option<String> {
        lock(&self.failure).as_ref().and_then(|why| why())
    }

    /// Whether it may still run. One that cannot say counts as gone.
    fn runs(&self) -> bool {
        lock(&self.failure)
            .as_ref()
            .is_some_and(|why| why().is_none())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Voice {
    /// The group on this machine.
    pub fn new(config: Config) -> Self {
        let system = Arc::new(Machine::new(config.env.clone(), config.platform.clone()));
        Self::with_system(config, system)
    }

    /// The group on a machine that `system` stands for.
    pub fn with_system(config: Config, system: Arc<dyn System>) -> Self {
        let port = default_port_from_env(config.env.get("LUCID_WHISPER_PORT").map(String::as_str));
        let core = Arc::new(Core {
            model_dir: config.home.join(".omp").join("whisper"),
            runtime: WhisperRuntime::new(port),
            config,
            system,
            settings: OnceLock::new(),
            tier: Mutex::default(),
            working: Arc::default(),
            whistle: Mutex::default(),
            life: Mutex::default(),
            given_up: watch::Sender::new(()),
        });
        Self {
            core,
            on_demand: Mutex::default(),
            releasing: tokio::sync::RwLock::default(),
            share: Mutex::default(),
        }
    }

    /// Reads and writes the voice settings over `settings`. Without it they count as their defaults and a start leaves
    /// them as they are.
    #[must_use]
    pub fn with_settings(self, settings: SettingsLink) -> Self {
        // The first one counts.
        let _ = self.core.settings.set(settings);
        self
    }

    /// Before an engine of the TypeScript starts with the owners in `owners`: `port` is the port it is given for the
    /// dictation server in place of the one of this program's environment. The engine starts when this has returned: by
    /// then a group that is not this program's has no server and no download here.
    pub async fn engine_starts(&self, owners: &OwnerTable, port: Option<u16>) {
        if !owned(owners) {
            return self.release().await;
        }
        let core = &self.core;
        if matches!(core.tenure(), Tenure::Ours | Tenure::Over) {
            return;
        }
        let own = core.config.env.get("LUCID_WHISPER_PORT");
        let own = || default_port_from_env(own.map(String::as_str));
        core.runtime.set_default_port(port.unwrap_or_else(own));
        lock(&self.on_demand).get_or_insert_with(|| on_demand(core));
        {
            let mut life = lock(&core.life);
            if life.tenure != Tenure::Over {
                life.tenure = Tenure::Ours;
            }
        }
        // One that a crashed engine left would be used by the first clip and never stopped.
        let reaping = Arc::clone(core);
        if let Err(e) =
            tokio::task::spawn_blocking(move || reaping.system.reap_left_servers()).await
        {
            log(format_args!("voice: {e}"));
        }
        // The engine does not wait for the download.
        let core = Arc::clone(core);
        tokio::spawn(async move {
            let working = Arc::clone(&core.working).lock_owned().await;
            tokio::task::spawn_blocking(move || {
                let _working = working;
                core.fetch_model();
            });
        });
    }

    /// The group goes to the other engine: nothing new starts, and when this returns the servers this program started
    /// have ended, and so have its starts and downloads. A server that does not end when asked is killed after two
    /// seconds, on Windows it is only asked. [`Self::engine_starts`] can give the group back.
    pub async fn release(&self) {
        let _releasing = self.releasing.write().await;
        {
            let mut life = lock(&self.core.life);
            if life.tenure != Tenure::Over {
                life.tenure = Tenure::Theirs;
            }
        }
        // A start that waits for the owner of the settings stops waiting.
        self.core.given_up.send_replace(());
        let on_demand = lock(&self.on_demand).take();
        if let Some(on_demand) = on_demand {
            on_demand.released().await;
        }
        // Before the wait for the starts: one that waits for its server ends with the server, also a server that has to
        // be killed.
        self.core.end_server();
        self.core.system.cancel_downloads();
        self.core.servers_ended().await;
        let whistle = lock(&self.core.whistle)
            .as_ref()
            .map(|fetching| fetching.ended.clone());
        let free = async {
            let _working = self.core.working.lock().await;
            if let Some(mut ended) = whistle {
                // Its end closes the channel.
                let _ = ended.changed().await;
            }
        };
        tokio::pin!(free);
        loop {
            self.core.system.cancel_downloads();
            if tokio::time::timeout(CANCEL_AGAIN, &mut free).await.is_ok() {
                break;
            }
        }
        // What a start stored after the server was ended.
        self.core.end_server();
    }

    /// What the engine needs to transcribe a clip, if the group is this program's: the server up, when the settings ask
    /// for the managed one, or Whistle's files, when they ask for that. A server that does not come up and files that
    /// cannot be fetched are not told here: the engine says what is wrong. The server counts as used until what this
    /// returns is dropped. Needs the tokio runtime.
    pub(crate) async fn server_for_clip(&self) -> InUse {
        if self.core.provider() == Some("whistle") {
            self.fetch_whistle().await;
        }
        let clip = match self.on_demand() {
            Some(on_demand) => Some(on_demand.clip().await),
            None => None,
        };
        // A release that ends this wait has not ended the server yet, and the clip must not find it.
        drop(self.releasing.read().await);
        InUse { _clip: clip }
    }

    /// Fetches Whistle's files into `~/.omp/whistle` when no folder the engine looks in has them: it cannot while the
    /// group is this program's. Returns when the fetch has ended, or after the time a clip waits for a server; the
    /// fetch then goes on and nobody waits for it any more.
    pub(crate) async fn fetch_whistle(&self) {
        let Some(mut ended) = self.fetch_to_wait_for() else {
            return;
        };
        if timeout(START_WAIT, ended.changed()).await.is_err()
            && let Some(fetching) = &mut *lock(&self.core.whistle)
            && fetching.ended.same_channel(&ended)
        {
            fetching.late = true;
        }
    }

    /// The end of the fetch to wait for: of the one under way, else of a new one. One at a time, so who waits for one
    /// that fails does not fetch again.
    fn fetch_to_wait_for(&self) -> Option<watch::Receiver<()>> {
        let mut last = lock(&self.core.whistle);
        if let Some(fetching) = last.as_ref().filter(|f| f.under_way()) {
            return (!fetching.late).then(|| fetching.ended.clone());
        }
        let (end, ended) = watch::channel(());
        let core = Arc::clone(&self.core);
        tokio::task::spawn_blocking(move || {
            // Dropped with the fetch, however it ends.
            let _end = end;
            core.fetch_whistle();
        });
        *last = Some(Fetching {
            ended: ended.clone(),
            late: false,
        });
        Some(ended)
    }

    /// What this program does for a request that goes on to the engine while the group is this program's. `None`:
    /// nothing, also for one without the UI token, which the engine refuses.
    pub(crate) fn prepare(&self, asked: Asked<'_>) -> Option<Prepare> {
        if asked.method != "POST" {
            return None;
        }
        // The engine of the standard build refuses the routes of the Creator one.
        let creator = || {
            let flavor = resolve_build_flavor(Some(&self.core.config.env), None);
            flavor_info(flavor).creator_build
        };
        let what = match asked.path {
            "/api/transcribe" => Prepare::Clip,
            "/api/creator/align" if creator() => Prepare::Whistle,
            "/api/creator/probe" if creator() => Prepare::Probe,
            "/api/collab/start" | "/api/collab/stop" => Prepare::Share,
            _ => return None,
        };
        token_valid(asked.token, &self.core.config.ui_token).then_some(what)
    }

    /// While `on`, a share that may edit is active and the server is not stopped for being idle. Needs the tokio
    /// runtime.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the state of the share, which the caller has as a flag"
    )]
    pub(crate) fn keep_up(&self, on: bool) {
        if let Some(on_demand) = self.on_demand() {
            on_demand.keep_up(on);
        }
    }

    fn on_demand(&self) -> Option<Arc<WhisperOnDemand<Managed>>> {
        lock(&self.on_demand).clone()
    }

    pub(crate) fn plan(&self, asked: Asked<'_>) -> Plan {
        let post = asked.method == "POST";
        let action = match asked.path {
            "/api/whisper/status" => Action::Status,
            "/api/whisper/install" if post => Action::Install,
            "/api/whisper/start" if post => Action::Start,
            "/api/whisper/stop" if post => Action::Stop,
            "/api/whisper/remove" if post => Action::Remove,
            _ => return Plan::Pass,
        };
        if token_valid(asked.token, &self.core.config.ui_token) {
            Plan::Answer(action)
        } else {
            Plan::Refuse
        }
    }

    /// The answer to `action`, with the body of the request. It may take long: a download, a start.
    pub(crate) async fn answer(self: &Arc<Self>, action: Action, body: Bytes) -> Bytes {
        let working = match action {
            Action::Install | Action::Start => {
                Some(Arc::clone(&self.core.working).lock_owned().await)
            }
            Action::Status | Action::Stop | Action::Remove => None,
        };
        let voice = Arc::clone(self);
        let done = tokio::task::spawn_blocking(move || {
            let _working = working;
            voice.answer_now(action, &body)
        })
        .await;
        done.unwrap_or_else(|e| {
            log(format_args!("voice: {e}"));
            Bytes::from_static(br#"{"ok":false,"error":"internal error"}"#)
        })
    }

    fn answer_now(&self, action: Action, body: &[u8]) -> Bytes {
        let tier = if action.has_body() {
            match tier_of(body) {
                Ok(tier) => tier,
                // `readBody` threw.
                Err(Thrown) => {
                    return Bytes::from_static(br#"{"ok":false,"error":"internal error"}"#);
                }
            }
        } else {
            None
        };
        let core = &self.core;
        // These write the group's files or start a server.
        let writes = matches!(action, Action::Install | Action::Start | Action::Remove);
        if writes && core.tenure() != Tenure::Ours {
            return Bytes::from(result(&fail(CHANGING)).to_string());
        }
        let refused = OnceCell::new();
        let deps = core.deps(&refused);
        let reply = match action {
            Action::Status => json!({ "ok": true, "data": core.runtime.whisper_status(&deps) }),
            Action::Install => core.staged(&deps).unwrap_or_else(|| {
                let r = match parse(tier.as_deref()) {
                    Ok(tier) => core.runtime.install_whisper(&deps, tier, &mut |_| {}),
                    Err(tier) => Core::unoffered(&deps, tier),
                };
                result(&r)
            }),
            Action::Start => core.staged(&deps).unwrap_or_else(|| {
                let r = match parse(tier.as_deref()) {
                    Ok(tier) => core.runtime.start_whisper(
                        &deps,
                        StartOptions {
                            tier,
                            ..StartOptions::default()
                        },
                    ),
                    Err(_) if (deps.resolve_bin)().is_none() => fail(BIN_HINT),
                    Err(tier) => Core::unoffered(&deps, tier),
                };
                // Also when the settings were not changed: the idle stop is then what ends the server.
                if r.ok {
                    *lock(&core.tier) = r.tier;
                    if let Some(on_demand) = self.on_demand() {
                        on_demand.switched(true);
                    }
                }
                // `setSttUrl` threw.
                result(&refused.get().map_or(r, |why| fail(why.clone())))
            }),
            Action::Stop => {
                if let Some(on_demand) = self.on_demand() {
                    on_demand.switched(false);
                }
                let r = core.runtime.stop_whisper(Some(&deps));
                json!({ "ok": r.ok, "data": r })
            }
            Action::Remove => {
                let name = tier.unwrap_or_default();
                let r = match parse(Some(&name)) {
                    Ok(Some(tier)) => core.runtime.remove_whisper_model(&deps, tier),
                    _ => fail(format!("unknown model tier: {name}")),
                };
                result(&r)
            }
        };
        Bytes::from(reply.to_string())
    }

    /// The end of this program: ends the server it started, also one whose start is under way, and its downloads, and
    /// refuses new starts. Not a server it found on the port: as in the TypeScript engine, the port is reaped only when
    /// the user stops it.
    pub fn stop_whisper(&self) {
        // Set under the lock, so that it waits for a spawn under way.
        lock(&self.core.life).tenure = Tenure::Over;
        self.core.system.cancel_downloads();
        self.core.end_server();
    }
}

fn on_demand(core: &Arc<Core>) -> Arc<WhisperOnDemand<Managed>> {
    let idle = Duration::from_millis(u64::from(IDLE_STOP_MS));
    Arc::new(WhisperOnDemand::new(Managed(Arc::clone(core)), idle))
}

/// The managed server as the server on demand sees it.
#[derive(Debug)]
struct Managed(Arc<Core>);

impl Effects for Managed {
    fn wanted(&self) -> bool {
        self.0.wants_server()
    }

    async fn healthy(&self) -> bool {
        Arc::clone(&self.0).find_server().await
    }

    async fn start(&self) -> bool {
        let core = Arc::clone(&self.0);
        let working = Arc::clone(&core.working).lock_owned().await;
        let started = tokio::task::spawn_blocking(move || {
            let _working = working;
            core.start()
        });
        started.await.unwrap_or_else(|e| {
            log(format_args!("voice: {e}"));
            false
        })
    }

    fn owned(&self) -> bool {
        self.0.runtime.whisper_owned()
    }

    fn stop(&self) {
        self.0.end_server();
    }
}

impl Core {
    fn tenure(&self) -> Tenure {
        lock(&self.life).tenure
    }

    /// Ends the servers this program started, also one that is just being spawned.
    fn end_server(&self) {
        for server in &lock(&self.life).servers {
            server.end();
        }
        self.runtime.stop_whisper(None);
    }

    /// Waits until the servers that were asked to end are gone, and kills one that takes [`SERVER_END`].
    async fn servers_ended(&self) {
        let mut until = Instant::now() + SERVER_END;
        let mut killed = false;
        loop {
            let running: Vec<u32> = {
                let mut life = lock(&self.life);
                life.servers.retain(|server| server.runs());
                life.servers.iter().map(|server| server.pid).collect()
            };
            if running.is_empty() {
                return;
            }
            if Instant::now() >= until {
                if killed {
                    log(format_args!("voice: the server does not end"));
                    return;
                }
                for pid in running {
                    self.system.kill_server(pid);
                }
                killed = true;
                until += SERVER_END;
            }
            tokio::time::sleep(SERVER_AGAIN).await;
        }
    }

    /// Spawns a server for the owner of the group. The lock is held, so that who ends the servers waits for the spawn.
    fn spawn(&self, bin: &str, args: &[String]) -> Result<WhisperProc, String> {
        let mut life = lock(&self.life);
        match life.tenure {
            Tenure::Over => return Err("LUCID is ending".to_owned()),
            Tenure::Theirs => return Err(CHANGING.to_owned()),
            Tenure::Ours => {}
        }
        let proc = self.system.spawn(bin, args);
        let says = proc.failure.is_some();
        let server = Arc::new(Server {
            pid: proc.pid,
            asked: AtomicBool::new(false),
            kill: Mutex::new(proc.kill),
            failure: Mutex::new(proc.failure),
        });
        life.servers.retain(|server| server.runs());
        life.servers.push(Arc::clone(&server));
        let ended = Arc::clone(&server);
        Ok(WhisperProc {
            pid: server.pid,
            kill: Box::new(move || server.end()),
            failure: says.then(|| {
                let failure: Failure = Box::new(move || ended.exit());
                failure
            }),
        })
    }

    /// Whether a server answers on the managed port, no matter who started it.
    fn answers(&self) -> bool {
        let refused = OnceCell::new();
        let deps = self.deps(&refused);
        (deps.health)(self.runtime.whisper_status(&deps).port)
    }

    /// The port of the managed server.
    fn port(&self) -> u16 {
        let refused = OnceCell::new();
        let deps = self.deps(&refused);
        self.runtime.whisper_status(&deps).port
    }

    /// Whose the server is that the settings name. Asks it for a connection when it is another one on this computer.
    fn named(&self) -> Named {
        // Settings that cannot be read do not say that the address is free.
        let Some(values) = self.settings() else {
            return Named::Theirs;
        };
        let Some(url) = self.given_stt_url(&values) else {
            return Named::Nobody;
        };
        let Ok(url) = url::Url::parse(url) else {
            return Named::Nobody;
        };
        // The hosts that `should_autostart_whisper` takes for this computer.
        let host = url
            .host_str()
            .filter(|h| matches!(*h, "127.0.0.1" | "localhost" | "[::1]"));
        match (host, url.port_or_known_default()) {
            (Some(_), Some(port)) if port == self.port() => Named::Ours,
            (Some(host), Some(port)) if !self.system.accepts(host, port) => Named::Nobody,
            _ => Named::Theirs,
        }
    }

    /// The STT server the user gave: the setting, else `LUCID_STT_URL`.
    fn given_stt_url<'a>(&'a self, values: &'a Object) -> Option<&'a str> {
        let env = self.config.env.get("LUCID_STT_URL").map(String::as_str);
        text(values, "sttUrl").or(env.filter(|v| !v.is_empty()))
    }

    /// Whether a server answers on the managed port, no matter who started it. The STT is then pointed at it if the
    /// server the settings name is nobody's: that of a LUCID that has ended, or one whose change was not confirmed.
    async fn find_server(self: Arc<Self>) -> bool {
        let found = tokio::task::spawn_blocking(move || {
            let answers = self.answers();
            if answers && self.named() == Named::Nobody {
                let refused = OnceCell::new();
                let deps = self.deps(&refused);
                (deps.set_stt_url)(&whisper_serve_url(self.port()));
                if let Some(why) = refused.get() {
                    log(format_args!(
                        "voice: the STT was not pointed at the server: {why}"
                    ));
                }
            }
            answers
        });
        found.await.unwrap_or(false)
    }

    /// The lock `name` of the whisper folder, which every front door of this user shares, so that two of them never
    /// write one file at once. Waits while another holds it, for as long as the group is this program's and
    /// [`LOCK_WAIT`] at most.
    fn lock_folder(&self, name: &str) -> Result<FileLock, String> {
        let began = Instant::now();
        let mut said = false;
        loop {
            if self.tenure() != Tenure::Ours {
                return Err(CHANGING.to_owned());
            }
            match group_lock(&self.model_dir, name, LOCK_LOOK) {
                Ok(Some(lock)) => return Ok(lock),
                Ok(None) if began.elapsed() >= LOCK_WAIT => {
                    let minutes = LOCK_WAIT.as_secs() / 60;
                    return Err(format!(
                        "another LUCID has been fetching whisper files for {minutes} minutes; try again when it is done"
                    ));
                }
                Ok(None) => {
                    if !std::mem::replace(&mut said, true) {
                        log(format_args!(
                            "voice: waiting for another LUCID, which holds the lock {name}"
                        ));
                    }
                }
                Err(e) => {
                    let folder = self.model_dir.display();
                    return Err(format!("the lock {name} in {folder} cannot be used: {e}"));
                }
            }
        }
    }

    /// The lock under which the server below the whisper folder is looked at or staged, so that what another front door
    /// is still copying in is not taken for it. `None` for a server from elsewhere, for which that folder need not be
    /// writable.
    fn staging_lock(&self) -> Result<Option<FileLock>, String> {
        if self
            .resolve_bin()
            .is_some_and(|bin| bin.source != BinSource::Staged)
        {
            return Ok(None);
        }
        self.lock_folder(STAGE_LOCK).map(Some)
    }

    /// A start on demand; `true` when it brought a server up. A clip that finds it failed says so itself; the reason
    /// goes to the log.
    fn start(&self) -> bool {
        // A start from the settings may have run while this one waited. A server of the user's needs none of ours,
        // and a start would point the STT away from it.
        if self.tenure() != Tenure::Ours || self.answers() || self.named() == Named::Theirs {
            return false;
        }
        // Not while another front door copies the server in: half of it is not one.
        if let Err(why) = self.staging_lock() {
            log(format_args!("voice: the server did not start: {why}"));
            return false;
        }
        let refused = OnceCell::new();
        let deps = self.deps(&refused);
        let tier = *lock(&self.tier);
        let r = self.runtime.start_whisper(
            &deps,
            StartOptions {
                tier,
                ..StartOptions::default()
            },
        );
        if let Some(why) = refused.get().or(r.reason.as_ref().filter(|_| !r.ok)) {
            log(format_args!("voice: the server did not start: {why}"));
        }
        r.ok
    }

    /// What `desktop/dev.ts` does when it starts with an idle time: the model the first clip needs is fetched.
    fn fetch_model(&self) {
        if self.tenure() != Tenure::Ours {
            return;
        }
        let refused = OnceCell::new();
        let deps = self.deps(&refused);
        if !self.autostarts(&self.runtime.whisper_status(&deps)) {
            return;
        }
        let r = self.runtime.install_whisper(&deps, None, &mut |_| {});
        if let Some(why) = r.reason.filter(|_| !r.ok) {
            log(format_args!("voice: the model was not fetched: {why}"));
        }
    }

    /// Whether the settings ask for the managed server and this computer can run it, also while one runs.
    fn wants_server(&self) -> bool {
        let refused = OnceCell::new();
        let deps = self.deps(&refused);
        let mut status = self.runtime.whisper_status(&deps);
        status.running = false;
        self.autostarts(&status)
    }

    /// The settings; `None` when they cannot be read.
    fn settings(&self) -> Option<Object> {
        match self.settings.get().map(SettingsLink::values) {
            Some(Ok(values)) => Some(values),
            Some(Err(e)) => {
                log(format_args!("voice: the settings cannot be read: {e}"));
                None
            }
            None => Some(Object::new()),
        }
    }

    /// The STT provider the settings name.
    fn provider(&self) -> Option<&'static str> {
        self.settings().map(|values| stt_provider(&values))
    }

    /// `shouldAutostartWhisper(status, voiceSettings())`.
    fn autostarts(&self, status: &WhisperStatusView) -> bool {
        let Some(values) = self.settings() else {
            return false;
        };
        let stt_url = self
            .given_stt_url(&values)
            .unwrap_or("http://localhost:9000");
        let voice = AutostartVoice {
            stt_provider: stt_provider(&values).to_owned(),
            stt_url: stt_url.to_owned(),
        };
        should_autostart_whisper(status, &voice)
    }

    /// `ensureWhistleDir` without the worker: the pinned files are fetched when no folder has them. A failed fetch is
    /// tried again by the next request.
    fn fetch_whistle(&self) {
        if self.tenure() != Tenure::Ours {
            return;
        }
        let staged = self.config.home.join(".omp").join("whistle");
        let resources = self.config.resources.to_string_lossy();
        let found = resolve_whistle_dir(&WhistleDirIo {
            env: &self.config.env,
            resources_path: Some(&resources),
            staged_dir: Some(&staged.to_string_lossy()),
            // A relative folder is the engine's folder's.
            exists: &|p| self.config.folder.join(p).exists(),
        });
        if found.is_some() {
            return;
        }
        let fetch = |url: &str| self.system.fetch(url);
        match stage_whistle_assets(&fetch, &staged, &WHISTLE_ASSETS) {
            Ok(_) => log(format_args!(
                "voice: staged Whistle in {}",
                staged.display()
            )),
            Err(why) => log(format_args!("voice: Whistle was not fetched: {why}")),
        }
    }

    /// `setSttUrl`: the STT is pointed at `url` when the settings say something else, and this returns when their owner
    /// has confirmed that. Blocks a thread of the runtime that may block.
    fn point_stt(&self, url: &str) -> Result<(), String> {
        let Some(settings) = self.settings.get() else {
            return Ok(());
        };
        // Before the look at the tenure, so that no release is missed.
        let mut given_up = self.given_up.subscribe();
        if self.tenure() != Tenure::Ours {
            return Err(CHANGING.to_owned());
        }
        let url = url.to_owned();
        let unwanted = Arc::new(AtomicBool::new(false));
        let change = settings.change_unless(Arc::clone(&unwanted), move |values| {
            values.insert("sttProvider".to_owned(), "whisper".into());
            values.insert("sttUrl".to_owned(), url.into());
        });
        Handle::current().block_on(async {
            tokio::select! {
                changed = change => changed.map_err(|e| e.to_string()),
                _ = given_up.changed() => {
                    // The start is told that it did not happen, so the change must not land later.
                    unwanted.store(true, Ordering::SeqCst);
                    Err(CHANGING.to_owned())
                }
            }
        })
    }

    /// TS `ensureWhisperBinary`: when no whisper-server resolves, the pinned one is staged in `~/.omp/whisper/bin`.
    /// The answer when that fails.
    fn staged(&self, deps: &WhisperRuntimeDeps<'_>) -> Option<Value> {
        // Taken before the look that counts.
        let _staging = match self.staging_lock() {
            Ok(lock) => lock,
            Err(why) => return Some(result(&fail(why))),
        };
        if (deps.resolve_bin)().is_some() {
            return None;
        }
        let env = &self.config.env;
        let fetch = |url: &str| self.system.fetch(url);
        let io = StageIo {
            fetch: &fetch,
            platform: &self.config.platform,
            arch: &self.config.arch,
            env,
        };
        match stage_whisper_binary(&self.model_dir.join("bin"), &io) {
            StageResult::Ok { path } => {
                log(format_args!(
                    "voice: staged the pinned whisper-server at {path}"
                ));
                None
            }
            StageResult::Err { reason } => Some(json!({
                "ok": false,
                "data": { "ok": false, "reason": reason },
                "error": reason,
            })),
            other => {
                log(format_args!("voice: {other:?}"));
                Some(json!({ "ok": false, "error": "internal error" }))
            }
        }
    }

    /// `planWhisperInstall` for a tier the catalog does not know: no machine can run it, and it is not offered.
    fn unoffered(deps: &WhisperRuntimeDeps<'_>, tier: &str) -> WhisperActionResult {
        if !whisper_capability(&(deps.specs)()).capable {
            return fail("This machine can't run on-device Whisper (needs ~2GB+ free RAM).");
        }
        fail(format!(
            "The {tier} model is no longer offered (slow and unstable through the local whisper server) - use tiny, \
             base, or small."
        ))
    }

    /// TS `whisperDeps()`.
    fn deps<'a>(&'a self, refused: &'a OnceCell<String>) -> WhisperRuntimeDeps<'a> {
        let dir = &self.model_dir;
        // Best effort, as in the TypeScript engine, and only for the owner of the group.
        if self.tenure() == Tenure::Ours {
            let _ = std::fs::create_dir_all(dir);
        }
        let system = &self.system;
        WhisperRuntimeDeps {
            specs: Box::new(|| system.specs()),
            model_dir: dir.to_string_lossy().into_owned(),
            list_models: Box::new(move || {
                std::fs::read_dir(dir).map_or_else(
                    |_| Vec::new(),
                    |entries| {
                        entries
                            .filter_map(|e| e.ok()?.file_name().into_string().ok())
                            .collect()
                    },
                )
            }),
            resolve_bin: Box::new(move || self.resolve_bin()),
            download: Box::new(move |model, dest, progress| {
                let _downloading = match self.lock_folder(MODEL_LOCK) {
                    Ok(lock) => lock,
                    Err(reason) => return DownloadResult::Err { reason },
                };
                // Another front door has fetched it meanwhile. A file under the model's name is whole.
                if let Ok(there) = std::fs::metadata(dest) {
                    return DownloadResult::Ok {
                        path: dest.to_owned(),
                        bytes: there.len(),
                    };
                }
                let io = DownloadIo {
                    fetch: Box::new(|url| system.fetch(url)),
                    write_stream: Box::new(system::write_stream),
                    read_head: Box::new(system::read_head),
                    rename: Box::new(|from, to| {
                        std::fs::rename(from, to).map_err(|e| e.to_string())
                    }),
                    remove: Box::new(|path| std::fs::remove_file(path).map_err(|e| e.to_string())),
                };
                download_whisper_model(model, dest, &io, Some(progress))
            }),
            spawn: Box::new(|bin, args| self.spawn(bin, args)),
            health: Box::new(|port| system.health(port)),
            set_stt_url: Box::new(move |url| {
                if let Err(why) = self.point_stt(url) {
                    // One start points it once.
                    let _ = refused.set(why);
                }
            }),
            sleep: Box::new(|ms| system.sleep(ms)),
            reap_port: Some(Box::new(|port| system.reap_port(port))),
            remove_model: Some(Box::new(move |file| {
                std::fs::remove_file(dir.join(file)).is_ok()
            })),
            model_size_mb: Some(Box::new(move |file| {
                #[expect(
                    clippy::as_conversions,
                    clippy::cast_precision_loss,
                    reason = "a size in MB, as JavaScript divides a Number"
                )]
                std::fs::metadata(dir.join(file))
                    .ok()
                    .map(|m| m.len() as f64 / (1024.0 * 1024.0))
            })),
        }
    }

    fn resolve_bin(&self) -> Option<ResolvedBin> {
        let resources = self.config.resources.to_string_lossy();
        let staged = self.model_dir.join("bin");
        let staged = staged.to_string_lossy();
        let folder = &self.config.folder;
        let mut bin = resolve_whisper_bin(&BinResolveIo {
            env: &self.config.env,
            exists: &|p| folder.join(p).exists(),
            which: &|name| self.system.which(name),
            resources_path: Some(&resources),
            staged_dir: Some(&staged),
            platform: &self.config.platform,
        })?;
        if Path::new(&bin.path).is_relative() {
            bin.path = folder.join(&bin.path).to_string_lossy().into_owned();
        }
        Some(bin)
    }
}

/// A setting that is a text and not empty.
fn text<'a>(values: &'a Object, key: &str) -> Option<&'a str> {
    values
        .get(key)
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
}

/// `voiceSettings().sttProvider`: one it does not know is whisper.
fn stt_provider(values: &Object) -> &'static str {
    match text(values, "sttProvider") {
        Some("elevenlabs") => "elevenlabs",
        Some("whistle") => "whistle",
        _ => "whisper",
    }
}

/// `req.json()` or the field access threw.
struct Thrown;

/// `body.tier` when it is text, `None` when it is anything else.
fn tier_of(body: &[u8]) -> Result<Option<String>, Thrown> {
    let value: Value = lucid_base::json::from_slice(body).map_err(|_| Thrown)?;
    match value {
        Value::Null => Err(Thrown),
        Value::Object(mut o) => Ok(match o.remove("tier") {
            Some(Value::String(t)) => Some(t),
            _ => None,
        }),
        _ => Ok(None),
    }
}

/// A tier of the catalog, or the text that is none.
fn parse(tier: Option<&str>) -> Result<Option<WhisperTier>, &str> {
    match tier {
        None => Ok(None),
        Some(t) => serde_json::from_value(Value::String(t.to_owned()))
            .map(Some)
            .map_err(|_| t),
    }
}

fn fail(reason: impl Into<String>) -> WhisperActionResult {
    WhisperActionResult {
        ok: false,
        reason: Some(reason.into()),
        tier: None,
    }
}

/// `json({ ok: rr.ok, data: rr, error: rr.reason })`.
fn result(r: &WhisperActionResult) -> Value {
    let mut reply = json!({ "ok": r.ok, "data": r });
    if let Some(reason) = &r.reason {
        reply["error"] = json!(reason);
    }
    reply
}
