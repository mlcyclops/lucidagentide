// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/whisper_runtime.ts: the no-code lifecycle for on-device Whisper (install -> start ->
//! wire STT -> stop). All side effects are injected through [`WhisperRuntimeDeps`]. The TS module-scoped
//! state (running proc, port/tier, adopted flag, install progress) lives in a [`WhisperRuntime`] value:
//! one per process in production, one per test here. Its methods take `&self` (interior mutability) so
//! an injected callback may read [`WhisperRuntime::whisper_install_state`] mid-call; the implementation
//! must never hold its lock while calling into the deps or into a `WhisperProc`.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::whisper_capability::{MachineSpecs, WhisperTier};
use crate::whisper_install::WhisperModel;
use crate::whisper_manager::{DownloadResult, ResolvedBin};

/// Fallback port when `LUCID_WHISPER_PORT` is unset or invalid (CREATOR-0, ADR-0279).
pub const DEFAULT_WHISPER_PORT: u16 = 9111;

/// Hint shown when no whisper.cpp binary resolves.
pub const BIN_HINT: &str = "No whisper.cpp binary found. Set LUCID_WHISPER_BIN to a whisper-server, or the packaged app bundles one.";

/// A spawned (or fake) whisper-server handle (TS `WhisperProc`).
pub struct WhisperProc {
    pub pid: u32,
    pub kill: Box<dyn Fn() + Send>,
    /// A native launch error or exit reason, including bounded stderr when available.
    pub failure: Option<Box<dyn Fn() -> Option<String> + Send>>,
}

/// Injected side effects (TS `WhisperRuntimeDeps`). Async TS deps are synchronous here.
#[allow(clippy::type_complexity)]
pub struct WhisperRuntimeDeps<'a> {
    pub specs: Box<dyn Fn() -> MachineSpecs + 'a>,
    pub model_dir: String,
    /// Filenames present in `model_dir`.
    pub list_models: Box<dyn Fn() -> Vec<String> + 'a>,
    pub resolve_bin: Box<dyn Fn() -> Option<ResolvedBin> + 'a>,
    pub download: Box<dyn Fn(&WhisperModel, &str, &mut dyn FnMut(f64)) -> DownloadResult + 'a>,
    /// `Err(message)` models a throwing TS spawn.
    pub spawn: Box<dyn Fn(&str, &[String]) -> Result<WhisperProc, String> + 'a>,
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
    pub tier: WhisperTier,
    pub label: String,
    pub runnable: bool,
    pub installed: bool,
    pub offered: bool,
    pub reason: String,
    #[serde(rename = "approxMB")]
    pub approx_mb: u32,
    #[serde(rename = "diskMB")]
    pub disk_mb: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WhisperInstallPhase {
    Idle,
    Downloading,
    Starting,
    Done,
    Error,
}

/// Live install/start progress (TS `WhisperInstallState`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WhisperInstallState {
    pub active: bool,
    pub tier: Option<WhisperTier>,
    pub fraction: f64,
    pub phase: WhisperInstallPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Read-only snapshot for the UI (TS `WhisperStatusView`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WhisperStatusView {
    pub capable: bool,
    pub recommended: Option<WhisperTier>,
    pub default_tier: WhisperTier,
    pub summary: String,
    pub bin_available: bool,
    pub bin_hint: String,
    pub running: bool,
    pub port: u16,
    pub active_tier: Option<WhisperTier>,
    pub serve_url: Option<String>,
    pub tiers: Vec<WhisperTierView>,
    pub install: WhisperInstallState,
}

/// TS `WhisperActionResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhisperActionResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<WhisperTier>,
}

/// TS `startWhisper` opts.
#[derive(Default)]
pub struct StartOptions<'a> {
    pub tier: Option<WhisperTier>,
    pub port: Option<u16>,
    pub on_progress: Option<&'a mut dyn FnMut(f64)>,
}

/// The voice settings [`should_autostart_whisper`] reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutostartVoice {
    pub stt_provider: String,
    pub stt_url: String,
}

/// Default port from a raw `LUCID_WHISPER_PORT` value: JS `Number(v) > 0` selects it, else 9111.
/// Values JS accepts that are not a valid u16 integer (fractions, > 65535) also fall back to 9111.
pub fn default_port_from_env(value: Option<&str>) -> u16 {
    let _ = value;
    todo!()
}

/// Module-scoped TS state (`proc`, `running`, `adopted`, `installState`).
struct RuntimeState {
    proc: Option<WhisperProc>,
    port: u16,
    tier: Option<WhisperTier>,
    adopted: bool,
    install: WhisperInstallState,
}

/// The single managed whisper-server and its install progress.
pub struct WhisperRuntime {
    default_port: u16,
    state: Mutex<RuntimeState>,
}

impl WhisperRuntime {
    /// A fresh runtime: nothing running, port = `default_port`, install phase idle.
    pub fn new(default_port: u16) -> Self {
        let _ = default_port;
        todo!()
    }

    /// A fresh runtime whose default port comes from `LUCID_WHISPER_PORT`.
    pub fn from_env() -> Self {
        todo!()
    }

    /// The current download/start progress.
    pub fn whisper_install_state(&self) -> WhisperInstallState {
        todo!()
    }

    /// Snapshot for the UI. Clears a proc whose `failure()` reports a reason (phase becomes error).
    pub fn whisper_status(&self, deps: &WhisperRuntimeDeps) -> WhisperStatusView {
        let _ = deps;
        todo!()
    }

    /// Download a model tier (DEFAULT_WHISPER_TIER when None). Fail-closed on an incapable machine.
    pub fn install_whisper(
        &self,
        deps: &WhisperRuntimeDeps,
        tier: Option<WhisperTier>,
        on_progress: &mut dyn FnMut(f64),
    ) -> WhisperActionResult {
        let _ = (deps, tier, on_progress);
        todo!()
    }

    /// Resolve the binary, ensure the model, reclaim or adopt a squatted port, spawn, health-check
    /// (300ms, then up to 60 probes 500ms apart) and wire STT. Fail-closed.
    pub fn start_whisper(
        &self,
        deps: &WhisperRuntimeDeps,
        opts: StartOptions,
    ) -> WhisperActionResult {
        let _ = (deps, opts);
        todo!()
    }

    /// Stop the managed server; an adopted server is reaped through `deps.reap_port` when given.
    pub fn stop_whisper(&self, deps: Option<&WhisperRuntimeDeps>) -> WhisperActionResult {
        let _ = deps;
        todo!()
    }

    /// Delete a downloaded model's weights; never the tier the running server has loaded.
    pub fn remove_whisper_model(
        &self,
        deps: &WhisperRuntimeDeps,
        tier: WhisperTier,
    ) -> WhisperActionResult {
        let _ = (deps, tier);
        todo!()
    }
}

/// Should the app autostart the managed server on launch? Pure.
pub fn should_autostart_whisper(status: &WhisperStatusView, voice: &AutostartVoice) -> bool {
    let _ = (status, voice);
    todo!()
}

/// Full model-file set.
pub fn whisper_model_files() -> Vec<&'static str> {
    todo!()
}
