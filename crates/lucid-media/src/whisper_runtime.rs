// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/whisper_runtime.ts: the no-code lifecycle for on-device Whisper (install -> start ->
//! wire STT -> stop). All side effects are injected through [`WhisperRuntimeDeps`]. The TS module-scoped
//! state (running proc, port/tier, adopted flag, install progress) lives in a [`WhisperRuntime`] value:
//! one per process in production, one per test here. Its methods take `&self` (interior mutability) so
//! an injected callback may read [`WhisperRuntime::whisper_install_state`] mid-call; the implementation
//! must never hold its lock while calling into the deps or into a `WhisperProc`.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::net::{Ipv4Addr, Ipv6Addr};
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
    default_port: u16,
    state: Mutex<RuntimeState>,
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
            default_port,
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
    pub fn whisper_status(&self, deps: &WhisperRuntimeDeps) -> WhisperStatusView {
        let current = lock(&self.state).proc.clone();
        if let Some(reason) = current.as_deref().and_then(proc_failure) {
            {
                let mut st = lock(&self.state);
                st.proc = None;
                st.tier = None;
            }
            self.set_install_error(&reason);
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

    /// Download a model tier (DEFAULT_WHISPER_TIER when None). Fail-closed on an incapable machine.
    pub fn install_whisper(
        &self,
        deps: &WhisperRuntimeDeps,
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
    pub fn start_whisper(
        &self,
        deps: &WhisperRuntimeDeps,
        opts: StartOptions,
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
        let port = port.unwrap_or(self.default_port);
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
    pub fn stop_whisper(&self, deps: Option<&WhisperRuntimeDeps>) -> WhisperActionResult {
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
        deps: &WhisperRuntimeDeps,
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

// WHATWG URL parsing, reduced to what `new URL(input).hostname` (no base) needs. None = the parser fails.
// ponytail: non-ASCII domains get only the UTS 46 fullwidth and ideographic-dot mappings, not full IDNA
// (punycode, NFKC, disallowed code points); a non-ASCII domain is never a loopback name, so the gate
// only differs where TS IDNA would reject the host outright. Upgrade path: the `url` crate.
fn url_hostname(input: &str) -> Option<String> {
    let s: String = input
        .trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let (scheme, rest) = s.split_once(':')?;
    let mut sc = scheme.chars();
    if !sc.next()?.is_ascii_alphabetic()
        || !sc.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }
    match scheme.to_ascii_lowercase().as_str() {
        "file" => file_host(rest),
        "http" | "https" | "ws" | "wss" | "ftp" => {
            let rest = rest.trim_start_matches(['/', '\\']);
            let host = authority_host(rest, &['/', '\\', '?', '#'])?;
            if host.is_empty() {
                return None;
            }
            parse_host(host)
        }
        _ => match rest.strip_prefix("//") {
            None => Some(String::new()),
            Some(r) => {
                let host = authority_host(r, &['/', '?', '#'])?;
                if host.is_empty() {
                    Some(String::new())
                } else {
                    opaque_host(host)
                }
            }
        },
    }
}

/// The host of an authority: userinfo stripped, port validated (digits, <= 65535).
fn authority_host<'a>(rest: &'a str, ends: &[char]) -> Option<&'a str> {
    let auth = &rest[..rest.find(ends).unwrap_or(rest.len())];
    let host_port = match auth.rfind('@') {
        Some(i) if i + 1 == auth.len() => return None,
        Some(i) => &auth[i + 1..],
        None => auth,
    };
    let mut in_brackets = false;
    let colon = host_port.char_indices().find_map(|(i, c)| {
        match c {
            '[' => in_brackets = true,
            ']' => in_brackets = false,
            ':' if !in_brackets => return Some(i),
            _ => {}
        }
        None
    });
    let Some(i) = colon else {
        return Some(host_port);
    };
    let (host, port) = (&host_port[..i], &host_port[i + 1..]);
    if host.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let significant = port.trim_start_matches('0');
    if significant.len() > 5 || significant.parse::<u32>().unwrap_or(0) > 65535 {
        return None;
    }
    Some(host)
}

/// `file:` URLs: a host only after `//`; a drive letter is a path; `localhost` reads as empty.
fn file_host(rest: &str) -> Option<String> {
    let mut cs = rest.chars();
    let slash = |c: Option<char>| matches!(c, Some('/' | '\\'));
    if !(slash(cs.next()) && slash(cs.next())) {
        return Some(String::new());
    }
    let r = cs.as_str();
    let h = &r[..r.find(['/', '\\', '?', '#']).unwrap_or(r.len())];
    let mut hc = h.chars();
    let drive = matches!(
        (hc.next(), hc.next(), hc.next()),
        (Some(a), Some(':' | '|'), None) if a.is_ascii_alphabetic()
    );
    if h.is_empty() || drive {
        return Some(String::new());
    }
    let host = parse_host(h)?;
    Some(if host == "localhost" {
        String::new()
    } else {
        host
    })
}

fn forbidden_host(c: char) -> bool {
    matches!(
        c,
        '\0' | '\t'
            | '\n'
            | '\r'
            | ' '
            | '#'
            | '/'
            | ':'
            | '<'
            | '>'
            | '?'
            | '@'
            | '['
            | '\\'
            | ']'
            | '^'
            | '|'
    )
}

fn forbidden_domain(c: char) -> bool {
    forbidden_host(c) || c <= '\u{1f}' || c == '%' || c == '\u{7f}'
}

/// Special-scheme host parser: IPv6, then percent-decode + domain-to-ASCII (reduced) + IPv4.
fn parse_host(input: &str) -> Option<String> {
    if let Some(inner) = input.strip_prefix('[') {
        return ipv6(inner.strip_suffix(']')?);
    }
    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |j: usize| bytes.get(j).and_then(|b| (*b as char).to_digit(16));
        match (bytes[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                decoded.push((h * 16 + l) as u8);
                i += 3;
            }
            (b, _, _) => {
                decoded.push(b);
                i += 1;
            }
        }
    }
    // Invalid UTF-8 decodes to U+FFFD, which IDNA rejects.
    let domain: String = String::from_utf8(decoded)
        .ok()?
        .chars()
        .map(|c| match c {
            '\u{3002}' | '\u{ff61}' => '.',
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            _ => c,
        })
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if domain.is_empty() || domain.chars().any(forbidden_domain) {
        return None;
    }
    if ends_in_number(&domain) {
        return ipv4(&domain);
    }
    Some(domain)
}

/// Non-special-scheme host: kept verbatim apart from C0-control percent-encoding.
fn opaque_host(input: &str) -> Option<String> {
    if let Some(inner) = input.strip_prefix('[') {
        return ipv6(inner.strip_suffix(']')?);
    }
    if input.chars().any(forbidden_host) {
        return None;
    }
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        if (' '..'\u{7f}').contains(&c) {
            out.push(c);
        } else {
            for b in c.encode_utf8(&mut [0; 4]).bytes() {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    Some(out)
}

/// WHATWG "ends in a number".
fn ends_in_number(domain: &str) -> bool {
    let mut parts: Vec<&str> = domain.split('.').collect();
    if parts.len() > 1 && parts.last() == Some(&"") {
        parts.pop();
    }
    let last = parts.last().copied().unwrap_or("");
    if !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    last.strip_prefix("0x")
        .or_else(|| last.strip_prefix("0X"))
        .is_some_and(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// WHATWG IPv4 parser (1 to 4 parts, decimal/octal/hex), serialized dotted-decimal.
fn ipv4(domain: &str) -> Option<String> {
    let mut parts: Vec<&str> = domain.split('.').collect();
    if parts.len() > 1 && parts.last() == Some(&"") {
        parts.pop();
    }
    if parts.len() > 4 {
        return None;
    }
    let nums = parts
        .iter()
        .map(|p| ipv4_number(p))
        .collect::<Option<Vec<u64>>>()?;
    let (last, init) = nums.split_last()?;
    if init.iter().any(|&n| n > 255) || *last >= 256u64.pow(5 - nums.len() as u32) {
        return None;
    }
    let addr = init
        .iter()
        .enumerate()
        .fold(*last, |acc, (i, &n)| acc + (n << (8 * (3 - i))));
    Some(Ipv4Addr::from(addr as u32).to_string())
}

fn ipv4_number(s: &str) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let (digits, radix) = if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        (h, 16)
    } else if s.len() > 1 && s.starts_with('0') {
        (&s[1..], 8)
    } else {
        (s, 10)
    };
    digits.chars().try_fold(0u64, |acc, c| {
        let d = c.to_digit(radix)?;
        Some(
            acc.saturating_mul(u64::from(radix))
                .saturating_add(u64::from(d)),
        )
    })
}

/// `[` + WHATWG IPv6 serialization + `]` (first longest run of 2+ zero pieces compressed).
fn ipv6(inner: &str) -> Option<String> {
    let seg = inner.parse::<Ipv6Addr>().ok()?.segments();
    let (mut best, mut best_len, mut i) = (None, 1, 0);
    while i < 8 {
        if seg[i] == 0 {
            let start = i;
            while i < 8 && seg[i] == 0 {
                i += 1;
            }
            if i - start > best_len {
                best = Some(start);
                best_len = i - start;
            }
        } else {
            i += 1;
        }
    }
    let mut out = String::from("[");
    let mut i = 0;
    while i < 8 {
        if Some(i) == best {
            out.push_str(if i == 0 { "::" } else { ":" });
            i += best_len;
            continue;
        }
        let _ = write!(out, "{:x}", seg[i]);
        if i < 7 {
            out.push(':');
        }
        i += 1;
    }
    out.push(']');
    Some(out)
}
