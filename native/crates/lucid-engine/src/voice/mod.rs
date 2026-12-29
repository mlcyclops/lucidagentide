// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `voice` of the owner table, the part this program answers: the managed offline Whisper
//! (`/api/whisper/status`, `install`, `start`, `stop`, `remove`), with the answers of `desktop/dev.ts` and its files
//! under `~/.omp/whisper`.
//!
//! The rest of the group stays with the TypeScript engine (`Plan::Pass`), because it rests on what only that engine
//! holds:
//!
//! - `/api/voice-settings`, `/api/voice/endpoints*` write the voice settings, which are in `lucid-gui.json`, a file of
//!   the group `settings`. `/api/voice/endpoints` writes as well: it imports what the handoff folder holds.
//! - `/api/voices`, `/api/tts/speak` and `/api/transcribe` need the stored keys of the providers, the sign-ins of
//!   `agent.db`, the CUI lockdown with its audit, and for Whistle a model that runs in the engine.
//!
//! A start points the STT at the server in the TypeScript engine; here it does not, since that is a write of
//! `lucid-gui.json`. This program does not start the server at its own start or for the first clip either: both are
//! part of `/api/transcribe`.

mod on_demand;
mod system;

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use hyper::body::Bytes;
use lucid_base::origin_guard::token_valid;
use lucid_media::whisper_binary_stage::{StageIo, StageResult, stage_whisper_binary};
use lucid_media::whisper_capability::{MachineSpecs, WhisperTier, whisper_capability};
use lucid_media::whisper_manager::{
    BinResolveIo, DownloadIo, HttpResponse, ResolvedBin, download_whisper_model,
    resolve_whisper_bin,
};
use lucid_media::whisper_runtime::{
    BIN_HINT, StartOptions, WhisperActionResult, WhisperProc, WhisperRuntime, WhisperRuntimeDeps,
    default_port_from_env,
};
use serde_json::{Value, json};

use crate::log::log;
use crate::usage::Asked;

pub use system::Machine;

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
    /// Ends whatever listens on this port.
    fn reap_port(&self, port: u16);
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
    /// Where a packaged app keeps `whisper/whisper-server` (`LUCID_RESOURCES`, else the engine's folder).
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
            .map_or_else(|| folder.to_owned(), PathBuf::from);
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

/// The group's state: the one managed server.
#[derive(Debug)]
pub struct Voice {
    config: Config,
    model_dir: PathBuf,
    runtime: WhisperRuntime,
    system: Arc<dyn System>,
    /// Held while a server is spawned, so that the end of this program waits for it.
    life: Mutex<Life>,
}

/// Whether this program is ending, and the way to end the server spawned last.
#[derive(Debug, Default)]
struct Life {
    ending: bool,
    last: Option<Arc<KillOnce>>,
}

/// Ends one server, once, whoever asks first: the runtime on a stop, or the end of this program.
struct KillOnce {
    done: AtomicBool,
    kill: Mutex<Box<dyn Fn() + Send>>,
}

impl fmt::Debug for KillOnce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KillOnce")
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}

impl KillOnce {
    fn run(&self) {
        if !self.done.swap(true, Ordering::SeqCst) {
            (self.kill.lock().unwrap_or_else(PoisonError::into_inner))();
        }
    }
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
        Self {
            model_dir: config.home.join(".omp").join("whisper"),
            runtime: WhisperRuntime::new(port),
            config,
            system,
            life: Mutex::default(),
        }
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
        if token_valid(asked.token, &self.config.ui_token) {
            Plan::Answer(action)
        } else {
            Plan::Refuse
        }
    }

    /// The answer to `action`, with the body of the request. It may take long: a download, a start.
    pub(crate) async fn answer(self: &Arc<Self>, action: Action, body: Bytes) -> Bytes {
        let voice = Arc::clone(self);
        let done = tokio::task::spawn_blocking(move || voice.answer_now(action, &body)).await;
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
        let deps = self.deps();
        let reply = match action {
            Action::Status => json!({ "ok": true, "data": self.runtime.whisper_status(&deps) }),
            Action::Install => self.staged(&deps).unwrap_or_else(|| {
                let r = match parse(tier.as_deref()) {
                    Ok(tier) => self.runtime.install_whisper(&deps, tier, &mut |_| {}),
                    Err(tier) => Self::unoffered(&deps, tier),
                };
                result(&r)
            }),
            Action::Start => self.staged(&deps).unwrap_or_else(|| {
                let r = match parse(tier.as_deref()) {
                    Ok(tier) => self.runtime.start_whisper(
                        &deps,
                        StartOptions {
                            tier,
                            ..StartOptions::default()
                        },
                    ),
                    Err(_) if (deps.resolve_bin)().is_none() => fail(BIN_HINT),
                    Err(tier) => Self::unoffered(&deps, tier),
                };
                result(&r)
            }),
            Action::Stop => {
                let r = self.runtime.stop_whisper(Some(&deps));
                json!({ "ok": r.ok, "data": r })
            }
            Action::Remove => {
                let name = tier.unwrap_or_default();
                let r = match parse(Some(&name)) {
                    Ok(Some(tier)) => self.runtime.remove_whisper_model(&deps, tier),
                    _ => fail(format!("unknown model tier: {name}")),
                };
                result(&r)
            }
        };
        Bytes::from(reply.to_string())
    }

    /// Ends the server this program started, also one whose start is under way, and refuses new starts. Not one it
    /// found on the port: as in the TypeScript engine, the port is reaped only when the user stops it.
    pub fn stop_whisper(&self) {
        let last = {
            let mut life = self.life.lock().unwrap_or_else(PoisonError::into_inner);
            life.ending = true;
            life.last.take()
        };
        if let Some(last) = last {
            last.run();
        }
        self.runtime.stop_whisper(None);
    }

    /// Spawns a server unless this program is ending, with the lock held so that its end waits for the spawn.
    fn spawn(&self, bin: &str, args: &[String]) -> Result<WhisperProc, String> {
        let mut life = self.life.lock().unwrap_or_else(PoisonError::into_inner);
        if life.ending {
            return Err("LUCID is ending".to_owned());
        }
        let proc = self.system.spawn(bin, args);
        let once = Arc::new(KillOnce {
            done: AtomicBool::new(false),
            kill: Mutex::new(proc.kill),
        });
        life.last = Some(Arc::clone(&once));
        Ok(WhisperProc {
            pid: proc.pid,
            kill: Box::new(move || once.run()),
            failure: proc.failure,
        })
    }

    /// TS `ensureWhisperBinary`: when no whisper-server resolves, the pinned one is staged in `~/.omp/whisper/bin`.
    /// The answer when that fails.
    fn staged(&self, deps: &WhisperRuntimeDeps<'_>) -> Option<Value> {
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
    fn deps(&self) -> WhisperRuntimeDeps<'_> {
        let dir = &self.model_dir;
        // Best effort, as in the TypeScript engine.
        let _ = std::fs::create_dir_all(dir);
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
            set_stt_url: Box::new(|url| {
                log(format_args!(
                    "voice: the STT is not pointed at {url}: that is a write of lucid-gui.json, which the group \
                     settings owns"
                ));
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
