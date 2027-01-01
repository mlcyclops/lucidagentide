// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/whisper_runtime.ts`: the no-code lifecycle for on-device Whisper (install -> start ->
//! wire STT -> stop). All side effects are injected through [`WhisperRuntimeDeps`]. The TS module-scoped
//! state (running proc, port/tier, adopted flag, install progress) lives in a [`WhisperRuntime`] value:
//! one per process in production, one per test here. Its methods take `&self` (interior mutability) so
//! an injected callback may read [`WhisperRuntime::whisper_install_state`] mid-call; the implementation
//! must never hold its lock while calling into the deps or into a `WhisperProc`.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::whisper_capability::{MachineSpecs, WhisperTier, whisper_capability};
use crate::whisper_install::{
    DEFAULT_WHISPER_TIER, InstallOpts, WhisperModel, is_offered_tier, offered_recommendation,
    plan_whisper_install, whisper_model, whisper_model_file_names, whisper_serve_url,
    whisper_server_args,
};
use crate::whisper_manager::{BinSource, DownloadResult, ResolvedBin, js_number};

/// Fallback port when `LUCID_WHISPER_PORT` is unset or invalid (CREATOR-0, ADR-0279).
pub const DEFAULT_WHISPER_PORT: u16 = 9111;

/// Hint shown when no whisper.cpp binary resolves.
pub const BIN_HINT: &str = "No whisper.cpp binary found. Set LUCID_WHISPER_BIN to a whisper-server, or the packaged app bundles one.";

/// A spawned (or fake) whisper-server handle (TS `WhisperProc`).
#[expect(
    missing_debug_implementations,
    reason = "holds boxed `dyn Fn` callbacks, which have no Debug"
)]
pub struct WhisperProc {
    /// OS process id.
    pub pid: u32,
    /// Terminate the process.
    pub kill: Box<dyn Fn() + Send>,
    /// A native launch error or exit reason, including bounded stderr when available.
    pub failure: Option<Box<dyn Fn() -> Option<String> + Send>>,
}

/// Injected side effects (TS `WhisperRuntimeDeps`). Async TS deps are synchronous here.
#[expect(
    clippy::type_complexity,
    reason = "boxed callback signatures mirror the TS deps one-to-one"
)]
#[expect(
    missing_debug_implementations,
    reason = "holds boxed `dyn Fn` callbacks, which have no Debug"
)]
pub struct WhisperRuntimeDeps<'a> {
    /// Probe the machine's specs.
    pub specs: Box<dyn Fn() -> MachineSpecs + 'a>,
    /// Directory holding model files.
    pub model_dir: String,
    /// Filenames present in `model_dir`.
    pub list_models: Box<dyn Fn() -> Vec<String> + 'a>,
    /// Find the whisper-server binary.
    pub resolve_bin: Box<dyn Fn() -> Option<ResolvedBin> + 'a>,
    /// Download a model to a path, reporting progress fractions.
    pub download: Box<dyn Fn(&WhisperModel, &str, &mut dyn FnMut(f64)) -> DownloadResult + 'a>,
    /// `Err(message)` models a throwing TS spawn.
    pub spawn: Box<dyn Fn(&str, &[String]) -> Result<WhisperProc, String> + 'a>,
    /// Whether a server answers health checks on the port.
    pub health: Box<dyn Fn(u16) -> bool + 'a>,
    /// Point the STT engine at the managed server.
    pub set_stt_url: Box<dyn Fn(&str) + 'a>,
    /// Sleep for the given milliseconds.
    pub sleep: Box<dyn Fn(u64) + 'a>,
    /// Best-effort kill of whatever listens on a port.
    pub reap_port: Option<Box<dyn Fn(u16) + 'a>>,
    /// Delete a model file from `model_dir` (basename only); true = gone.
    pub remove_model: Option<Box<dyn Fn(&str) -> bool + 'a>>,
    /// On-disk size of a model file in MB, or None when unreadable.
    pub model_size_mb: Option<Box<dyn Fn(&str) -> Option<f64> + 'a>>,
}

/// One tier row of the status view (TS `WhisperTierView`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WhisperTierView {
    /// The tier.
    pub tier: WhisperTier,
    /// Display label.
    pub label: String,
    /// Whether this machine can run it.
    pub runnable: bool,
    /// Whether its model file is on disk.
    pub installed: bool,
    /// Whether the UI offers it.
    pub offered: bool,
    /// Why it is or is not runnable.
    pub reason: String,
    /// Approximate download size in MB.
    #[serde(rename = "approxMB")]
    pub approx_mb: u32,
    /// On-disk size in MB, when installed and readable.
    #[serde(rename = "diskMB")]
    pub disk_mb: Option<f64>,
}

/// Phase of an install/start (TS `WhisperInstallState["phase"]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum WhisperInstallPhase {
    /// Nothing in progress.
    Idle,
    /// Downloading the model.
    Downloading,
    /// Starting the server.
    Starting,
    /// Finished successfully.
    Done,
    /// Failed; see `reason`.
    Error,
}

/// Live install/start progress (TS `WhisperInstallState`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WhisperInstallState {
    /// An install/start is in progress.
    pub active: bool,
    /// Tier being installed.
    pub tier: Option<WhisperTier>,
    /// Download progress, 0 to 1.
    pub fraction: f64,
    /// Current phase.
    pub phase: WhisperInstallPhase,
    /// Failure reason in the error phase.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Read-only snapshot for the UI (TS `WhisperStatusView`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WhisperStatusView {
    /// Whether this machine can run any tier.
    pub capable: bool,
    /// Recommended tier for this machine.
    pub recommended: Option<WhisperTier>,
    /// Tier used when none is chosen.
    pub default_tier: WhisperTier,
    /// One-line machine summary.
    pub summary: String,
    /// Whether a whisper-server binary resolves.
    pub bin_available: bool,
    /// Where the binary came from, or [`BIN_HINT`] when none resolves.
    pub bin_hint: String,
    /// Whether the managed server is running.
    pub running: bool,
    /// Server port.
    pub port: u16,
    /// Tier the running server has loaded.
    pub active_tier: Option<WhisperTier>,
    /// STT URL of the running server.
    pub serve_url: Option<String>,
    /// One row per tier.
    pub tiers: Vec<WhisperTierView>,
    /// Live install progress.
    pub install: WhisperInstallState,
}

/// TS `WhisperActionResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhisperActionResult {
    /// Whether the action succeeded.
    pub ok: bool,
    /// Failure reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Tier acted on, on success.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<WhisperTier>,
}

/// TS `startWhisper` opts.
#[derive(Default)]
#[expect(
    missing_debug_implementations,
    reason = "holds a `dyn FnMut` progress callback, which has no Debug"
)]
pub struct StartOptions<'a> {
    /// Tier to start (default tier when None).
    pub tier: Option<WhisperTier>,
    /// Port to serve on (the runtime default when None).
    pub port: Option<u16>,
    /// Download progress callback.
    pub on_progress: Option<&'a mut dyn FnMut(f64)>,
}

/// The voice settings [`should_autostart_whisper`] reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutostartVoice {
    /// Selected STT provider id.
    pub stt_provider: String,
    /// Configured STT URL.
    pub stt_url: String,
}

/// Default port from a raw `LUCID_WHISPER_PORT` value: JS `Number(v) > 0` selects it, else 9111.
/// Values JS accepts that are not a valid u16 integer (fractions, > 65535) also fall back to 9111.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "n is checked to be an integer in 1..=65535, so the cast is exact"
)]
pub fn default_port_from_env(value: Option<&str>) -> u16 {
    // Number(undefined) is NaN and Number("") is 0: both fail `> 0`, as does "" here.
    let n = js_number(value.unwrap_or(""));
    if n > 0.0 && n.fract() == 0.0 && n <= f64::from(u16::MAX) {
        n as u16
    } else {
        DEFAULT_WHISPER_PORT
    }
}

/// A managed proc, shared so its closures run without the runtime lock held.
type ProcHandle = Arc<Mutex<WhisperProc>>;

/// Module-scoped TS state (`proc`, `running`, `adopted`, `installState`).
struct RuntimeState {
    proc: Option<ProcHandle>,
    port: u16,
    tier: Option<WhisperTier>,
    adopted: bool,
    install: WhisperInstallState,
}

/// The single managed whisper-server and its install progress.
pub struct WhisperRuntime {
    default_port: AtomicU16,
    state: Mutex<RuntimeState>,
}

impl std::fmt::Debug for WhisperRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WhisperRuntime")
            .field("default_port", &self.default_port)
            .finish_non_exhaustive()
    }
}

/// Lock ignoring poisoning: a panicking injected callback must not wedge the runtime.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `proc.failure?.()` with JS truthiness: an empty reason counts as none.
fn proc_failure(p: &Mutex<WhisperProc>) -> Option<String> {
    let p = lock(p);
    p.failure
        .as_ref()
        .and_then(|f| f())
        .filter(|f| !f.is_empty())
}

/// `${modelDir.replace(/\/$/, "")}/${fileName}`: strips ONE trailing slash.
fn model_path(dir: &str, file: &str) -> String {
    format!("{}/{file}", dir.strip_suffix('/').unwrap_or(dir))
}

fn fail(reason: impl Into<String>) -> WhisperActionResult {
    WhisperActionResult {
        ok: false,
        reason: Some(reason.into()),
        tier: None,
    }
}

fn ok_tier(tier: WhisperTier) -> WhisperActionResult {
    WhisperActionResult {
        ok: true,
        reason: None,
        tier: Some(tier),
    }
}

fn source_name(source: BinSource) -> &'static str {
    match source {
        BinSource::Env => "env",
        BinSource::Bundled => "bundled",
        BinSource::Staged => "staged",
        BinSource::Path => "path",
    }
}

impl WhisperRuntime {
    /// A fresh runtime: nothing running, port = `default_port`, install phase idle.
    pub fn new(default_port: u16) -> Self {
        Self {
            default_port: AtomicU16::new(default_port),
            state: Mutex::new(RuntimeState {
                proc: None,
                port: default_port,
                tier: None,
                adopted: false,
                install: WhisperInstallState {
                    active: false,
                    tier: None,
                    fraction: 0.0,
                    phase: WhisperInstallPhase::Idle,
                    reason: None,
                },
            }),
        }
    }

    /// A fresh runtime whose default port comes from `LUCID_WHISPER_PORT`.
    pub fn from_env() -> Self {
        let raw = std::env::var("LUCID_WHISPER_PORT").ok();
        Self::new(default_port_from_env(raw.as_deref()))
    }

    /// The default port of the starts from now on, for a process that learns its port after this runtime is made. Status
    /// names it at once when no server runs.
    pub fn set_default_port(&self, port: u16) {
        self.default_port.store(port, Ordering::Relaxed);
        let mut state = lock(&self.state);
        if state.proc.is_none() && !state.adopted {
            state.port = port;
        }
    }

    /// Whether this runtime started the server that runs, not one it found on the port (TS `whisperOwned`).
    pub fn whisper_owned(&self) -> bool {
        lock(&self.state).proc.is_some()
    }

    /// The current download/start progress.
    pub fn whisper_install_state(&self) -> WhisperInstallState {
        lock(&self.state).install.clone()
    }

    /// TS `setInstall(patch)`.
    fn set_install(&self, patch: impl FnOnce(&mut WhisperInstallState)) {
        patch(&mut lock(&self.state).install);
    }

    fn set_install_done(&self) {
        self.set_install(|s| {
            s.active = false;
            s.fraction = 1.0;
            s.phase = WhisperInstallPhase::Done;
            s.reason = None;
        });
    }

    fn set_install_error(&self, reason: &str) {
        self.set_install(|s| {
            s.active = false;
            s.phase = WhisperInstallPhase::Error;
            s.reason = Some(reason.to_string());
        });
    }

    /// Snapshot for the UI. Clears a proc whose `failure()` reports a reason (phase becomes error).
    pub fn whisper_status(&self, deps: &WhisperRuntimeDeps<'_>) -> WhisperStatusView {
        let current = lock(&self.state).proc.clone();
        if let Some(cur) = current
            && let Some(reason) = proc_failure(&cur)
        {
            let cleared = {
                let mut st = lock(&self.state);
                // A restart may have stored a new server since the clone; never forget that one.
                let same = st.proc.as_ref().is_some_and(|p| Arc::ptr_eq(p, &cur));
                if same {
                    st.proc = None;
                    st.tier = None;
                }
                same
            };
            if cleared {
                self.set_install_error(&reason);
            }
        }
        let caps = whisper_capability(&(deps.specs)());
        let present: HashSet<String> = (deps.list_models)().into_iter().collect();
        let bin = (deps.resolve_bin)();
        let tiers = caps
            .tiers
            .iter()
            .map(|t| {
                let model = whisper_model(t.tier);
                let installed = present.contains(model.file_name);
                WhisperTierView {
                    tier: t.tier,
                    label: model.label.to_string(),
                    runnable: t.runnable,
                    installed,
                    offered: is_offered_tier(t.tier),
                    reason: t.reason.clone(),
                    approx_mb: model.approx_mb,
                    disk_mb: if installed {
                        deps.model_size_mb.as_ref().and_then(|f| f(model.file_name))
                    } else {
                        None
                    },
                }
            })
            .collect();
        // P-STT.6: recommend within the OFFERED set and name that tier in the summary (first match only,
        // like JS String.replace with a string pattern).
        let recommended = offered_recommendation(&caps);
        let summary = match (caps.recommended, recommended) {
            (Some(raw), Some(rec)) if raw != rec => caps.summary.replacen(
                &format!("recommended model: {}", raw.as_str()),
                &format!("recommended model: {}", rec.as_str()),
                1,
            ),
            _ => caps.summary.clone(),
        };
        let st = lock(&self.state);
        let running = st.proc.is_some() || st.adopted;
        WhisperStatusView {
            capable: caps.capable,
            recommended,
            default_tier: DEFAULT_WHISPER_TIER,
            summary,
            bin_available: bin.is_some(),
            bin_hint: bin.as_ref().map_or_else(
                || BIN_HINT.to_string(),
                |b| format!("whisper-server ({})", source_name(b.source)),
            ),
            running,
            port: st.port,
            active_tier: st.tier,
            serve_url: running.then(|| whisper_serve_url(st.port)),
            tiers,
            install: st.install.clone(),
        }
    }

    /// Download a model tier (`DEFAULT_WHISPER_TIER` when None). Fail-closed on an incapable machine.
    pub fn install_whisper(
        &self,
        deps: &WhisperRuntimeDeps<'_>,
        tier: Option<WhisperTier>,
        on_progress: &mut dyn FnMut(f64),
    ) -> WhisperActionResult {
        let present: HashSet<String> = (deps.list_models)().into_iter().collect();
        let caps = whisper_capability(&(deps.specs)());
        let opts = InstallOpts {
            tier,
            present_models: Some(&present),
        };
        let plan = match plan_whisper_install(&caps, &opts) {
            Ok(p) => p,
            Err(b) => return fail(b.reason),
        };
        if plan.already_installed {
            return ok_tier(plan.tier);
        }
        let dest = model_path(&deps.model_dir, plan.model.file_name);
        self.set_install(|s| {
            s.active = true;
            s.tier = Some(plan.tier);
            s.fraction = 0.0;
            s.phase = WhisperInstallPhase::Downloading;
            s.reason = None;
        });
        let r = (deps.download)(plan.model, &dest, &mut |f| {
            self.set_install(|s| s.fraction = f);
            on_progress(f);
        });
        match r {
            DownloadResult::Ok { .. } => {
                self.set_install_done();
                ok_tier(plan.tier)
            }
            DownloadResult::Err { reason } => {
                self.set_install_error(&reason);
                fail(reason)
            }
        }
    }

    /// Resolve the binary, ensure the model, reclaim or adopt a squatted port, spawn, health-check
    /// (300ms, then up to 60 probes 500ms apart) and wire STT. Fail-closed.
    #[expect(
        clippy::too_many_lines,
        reason = "mirrors TS startWhisper step by step so the differential stays reviewable"
    )]
    pub fn start_whisper(
        &self,
        deps: &WhisperRuntimeDeps<'_>,
        opts: StartOptions<'_>,
    ) -> WhisperActionResult {
        let StartOptions {
            tier,
            port,
            mut on_progress,
        } = opts;
        let Some(bin) = (deps.resolve_bin)() else {
            return fail(BIN_HINT);
        };
        let caps = whisper_capability(&(deps.specs)());
        let present: HashSet<String> = (deps.list_models)().into_iter().collect();
        let install_opts = InstallOpts {
            tier,
            present_models: Some(&present),
        };
        let plan = match plan_whisper_install(&caps, &install_opts) {
            Ok(p) => p,
            Err(b) => return fail(b.reason),
        };
        let model_path = model_path(&deps.model_dir, plan.model.file_name);
        let have = plan.already_installed;
        self.set_install(|s| {
            s.active = true;
            s.tier = Some(plan.tier);
            s.fraction = if have { 1.0 } else { 0.0 };
            s.phase = if have {
                WhisperInstallPhase::Starting
            } else {
                WhisperInstallPhase::Downloading
            };
            s.reason = None;
        });
        if !have {
            let dl = (deps.download)(plan.model, &model_path, &mut |f| {
                self.set_install(|s| s.fraction = f);
                if let Some(cb) = on_progress.as_mut() {
                    cb(f);
                }
            });
            if let DownloadResult::Err { reason } = dl {
                self.set_install_error(&reason);
                return fail(reason);
            }
            self.set_install(|s| {
                s.fraction = 1.0;
                s.phase = WhisperInstallPhase::Starting;
            });
        }
        if lock(&self.state).proc.is_some() {
            self.stop_whisper(None);
        }
        let port = port.unwrap_or_else(|| self.default_port.load(Ordering::Relaxed));
        // P-STT.5: reclaim a squatted port first; adopt the squatter if it survives (never double-spawn).
        if (deps.health)(port) {
            if let Some(reap) = &deps.reap_port {
                reap(port);
            }
            (deps.sleep)(300);
            if (deps.health)(port) {
                {
                    let mut st = lock(&self.state);
                    st.adopted = true;
                    st.port = port;
                    st.tier = None;
                }
                (deps.set_stt_url)(&whisper_serve_url(port));
                self.set_install_done();
                return WhisperActionResult {
                    ok: true,
                    reason: Some(format!(
                        "adopted an already-running whisper server on port {port}"
                    )),
                    tier: None,
                };
            }
        }
        lock(&self.state).adopted = false;
        let started: ProcHandle =
            match (deps.spawn)(&bin.path, &whisper_server_args(&model_path, port)) {
                Ok(p) => Arc::new(Mutex::new(p)),
                Err(e) => {
                    let reason = format!("Could not start whisper-server: {e}");
                    self.set_install_error(&reason);
                    return fail(reason);
                }
            };
        {
            let mut st = lock(&self.state);
            st.proc = Some(Arc::clone(&started));
            st.port = port;
            st.tier = Some(plan.tier);
        }
        (deps.sleep)(300); // let the process bind before the first probe
        for _ in 0..60 {
            if let Some(reason) = proc_failure(&started) {
                let still_current = lock(&self.state)
                    .proc
                    .as_ref()
                    .is_some_and(|p| Arc::ptr_eq(p, &started));
                if still_current {
                    self.stop_whisper(None);
                }
                self.set_install_error(&reason);
                return fail(reason);
            }
            if (deps.health)(port) {
                (deps.set_stt_url)(&whisper_serve_url(port));
                self.set_install_done();
                return ok_tier(plan.tier);
            }
            (deps.sleep)(500);
        }
        self.stop_whisper(None);
        let reason = "the whisper server did not become healthy in time";
        self.set_install_error(reason);
        fail(reason)
    }

    /// Stop the managed server; an adopted server is reaped through `deps.reap_port` when given.
    pub fn stop_whisper(&self, deps: Option<&WhisperRuntimeDeps<'_>>) -> WhisperActionResult {
        // Taken out before `kill` runs, so a kill callback reading status never sees a dying proc.
        let proc = lock(&self.state).proc.take();
        if let Some(p) = proc {
            (lock(&p).kill)();
        }
        let (adopted, port) = {
            let st = lock(&self.state);
            (st.adopted, st.port)
        };
        if adopted {
            if let Some(reap) = deps.and_then(|d| d.reap_port.as_ref()) {
                reap(port);
            }
            lock(&self.state).adopted = false;
        }
        lock(&self.state).tier = None;
        WhisperActionResult {
            ok: true,
            reason: None,
            tier: None,
        }
    }

    /// Delete a downloaded model's weights; never the tier the running server has loaded.
    pub fn remove_whisper_model(
        &self,
        deps: &WhisperRuntimeDeps<'_>,
        tier: WhisperTier,
    ) -> WhisperActionResult {
        let model = whisper_model(tier);
        {
            let st = lock(&self.state);
            if (st.proc.is_some() || st.adopted) && st.tier == Some(tier) {
                return fail(format!(
                    "The {} model is loaded by the running server - stop it first.",
                    tier.as_str()
                ));
            }
        }
        if !(deps.list_models)().iter().any(|f| f == model.file_name) {
            return ok_tier(tier); // already gone
        }
        let Some(remove) = &deps.remove_model else {
            return fail("model removal is unavailable in this build");
        };
        if remove(model.file_name) {
            ok_tier(tier)
        } else {
            fail(format!(
                "couldn't delete {} from {}",
                model.file_name, deps.model_dir
            ))
        }
    }
}

/// Should the app autostart the managed server on launch? Pure.
pub fn should_autostart_whisper(status: &WhisperStatusView, voice: &AutostartVoice) -> bool {
    if voice.stt_provider != "whisper" {
        return false;
    }
    if !status.capable || !status.bin_available || status.running || status.install.active {
        return false;
    }
    // An unparseable url counts as unset (managed locally); a parsed non-loopback host is the user's own.
    if !voice.stt_url.is_empty()
        && url_hostname(&voice.stt_url)
            .is_some_and(|h| !matches!(h.as_str(), "127.0.0.1" | "localhost" | "::1" | "[::1]"))
    {
        return false;
    }
    true
}

/// Full model-file set.
pub fn whisper_model_files() -> Vec<&'static str> {
    whisper_model_file_names()
}

/// `new URL(input).hostname`; None when the parser fails.
fn url_hostname(input: &str) -> Option<String> {
    url::Url::parse(input)
        .ok()?
        .host_str()
        .map(str::to_owned)
        .or_else(|| Some(String::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::whisper_capability::Accel;

    /// A machine with a model and a server, where nothing answers on a port until something is spawned.
    fn deps(spawned: &Mutex<Vec<Vec<String>>>) -> WhisperRuntimeDeps<'_> {
        WhisperRuntimeDeps {
            specs: Box::new(|| MachineSpecs {
                arch: "x64".to_owned(),
                platform: "linux".to_owned(),
                total_ram_gb: 32.0,
                cpu_cores: 8,
                accel: Some(Accel::Cpu),
            }),
            model_dir: "/models".to_owned(),
            list_models: Box::new(|| vec!["ggml-tiny.en.bin".to_owned()]),
            resolve_bin: Box::new(|| {
                Some(ResolvedBin {
                    path: "/bin/whisper-server".to_owned(),
                    source: BinSource::Env,
                })
            }),
            download: Box::new(|_, _, _| unreachable!("the model is there")),
            spawn: Box::new(|_, args| {
                lock(spawned).push(args.to_vec());
                Ok(WhisperProc {
                    pid: 1,
                    kill: Box::new(|| {}),
                    failure: None,
                })
            }),
            health: Box::new(|_| !lock(spawned).is_empty()),
            set_stt_url: Box::new(|_| {}),
            sleep: Box::new(|_| {}),
            reap_port: None,
            remove_model: None,
            model_size_mb: None,
        }
    }

    #[test]
    fn a_server_it_started_is_owned_until_it_is_stopped() {
        let spawned = Mutex::default();
        let runtime = WhisperRuntime::new(DEFAULT_WHISPER_PORT);
        assert!(!runtime.whisper_owned());
        let deps = deps(&spawned);
        assert!(runtime.start_whisper(&deps, StartOptions::default()).ok);
        assert!(runtime.whisper_owned());
        runtime.stop_whisper(Some(&deps));
        assert!(!runtime.whisper_owned());
    }

    #[test]
    fn a_server_it_found_on_the_port_is_not_owned() {
        let spawned = Mutex::new(vec![Vec::new()]);
        let runtime = WhisperRuntime::new(DEFAULT_WHISPER_PORT);
        let deps = deps(&spawned);
        assert!(runtime.start_whisper(&deps, StartOptions::default()).ok);
        assert!(runtime.whisper_status(&deps).running);
        assert!(!runtime.whisper_owned());
    }

    #[test]
    fn a_later_default_port_counts_for_the_status_and_the_next_start() {
        let spawned = Mutex::default();
        let runtime = WhisperRuntime::new(DEFAULT_WHISPER_PORT);
        let deps = deps(&spawned);
        runtime.set_default_port(9200);
        assert_eq!(runtime.whisper_status(&deps).port, 9200);
        assert!(runtime.start_whisper(&deps, StartOptions::default()).ok);
        assert_eq!(
            lock(&spawned)[0].last().map(String::as_str),
            Some("9200"),
            "{spawned:?}"
        );
        // A server that runs keeps its port.
        runtime.set_default_port(9300);
        assert_eq!(runtime.whisper_status(&deps).port, 9200);
    }
}
