// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Network verdicts shared by the engine (which probes the active provider's host and summarizes
//! the samples) and the UI (port of `desktop/renderer/net_status.ts`, ADR-0423). No I/O, no
//! timers: every function is a total function of its inputs.

use std::borrow::Cow;
use std::fmt;

use serde_json::{Value, json};
use url::Url;

use crate::jsnode::js_round;

/// The closed set of connection states the indicator shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum NetState {
    /// Not measured yet.
    Checking,
    /// Answering.
    Online,
    /// Answering slowly.
    Slow,
    /// Some probes are lost.
    Unstable,
    /// Not answering.
    Offline,
}

impl NetState {
    /// The TS string value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Checking => "checking",
            Self::Online => "online",
            Self::Slow => "slow",
            Self::Unstable => "unstable",
            Self::Offline => "offline",
        }
    }
}

/// One probe of the provider host.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain record mirrored from the TS interface"
)]
pub struct NetSample {
    /// Epoch ms of the probe.
    pub at: f64,
    /// Whether the host answered.
    pub ok: bool,
    /// The round trip when it answered.
    pub ms: Option<f64>,
}

/// What the engine reports on `/api/net-status`.
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain record mirrored from the TS interface"
)]
pub struct NetView {
    /// The connection state.
    pub state: NetState,
    /// The probed host, display only.
    pub target: String,
    /// The last round trip.
    pub last_ms: Option<f64>,
    /// The median round trip over the recent successful probes.
    pub median_ms: Option<f64>,
    /// The mean absolute difference between consecutive successful probes.
    pub jitter_ms: Option<f64>,
    /// The share of failed probes among the [`RECENT`] newest, 0 to 1.
    pub loss: f64,
    /// Probes in the window.
    pub samples: usize,
    /// The last [`STABLE_RUN`] probes all answered: safe to resend a held prompt.
    pub stable: bool,
    /// Epoch ms of the last answer.
    pub last_ok_at: Option<f64>,
    /// Epoch ms of the last probe.
    pub checked_at: Option<f64>,
    /// Round trips over the window, oldest first, `None` for a failed probe.
    pub history: Vec<Option<f64>>,
}

/// A number as `JSON.stringify` writes it: no `.0` on an integral value.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "guarded: integral and well inside i64"
)]
fn number(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 9e15 {
        json!(x as i64)
    } else {
        json!(x)
    }
}

impl NetView {
    /// The wire form (the TS object).
    pub fn to_json(&self) -> Value {
        let optional = |x: Option<f64>| x.map_or(Value::Null, number);
        json!({
            "state": self.state.as_str(),
            "target": self.target,
            "lastMs": optional(self.last_ms),
            "medianMs": optional(self.median_ms),
            "jitterMs": optional(self.jitter_ms),
            "loss": number(self.loss),
            "samples": self.samples,
            "stable": self.stable,
            "lastOkAt": optional(self.last_ok_at),
            "checkedAt": optional(self.checked_at),
            "history": self.history.iter().map(|x| optional(*x)).collect::<Vec<_>>(),
        })
    }
}

/// Probes kept for the summary.
pub const NET_WINDOW: usize = 12;
/// A median round trip at or above this reads as a slow link.
pub const SLOW_MS: f64 = 800.0;
/// Probes that loss and the median are judged on (the newest of the window).
pub const RECENT: usize = 6;
/// A failed share at or above this reads as unstable.
pub const UNSTABLE_LOSS: f64 = 0.25;
/// Consecutive answered probes before the link counts as stable again.
pub const STABLE_RUN: usize = 3;
/// A held prompt is resent automatically at most this many times.
pub const MAX_AUTO_RESEND: u32 = 2;
/// A "starting" hold resends without the live model list after this long.
pub const STARTUP_GRACE_MS: f64 = 15_000.0;

/// The newest `n` entries.
fn last_n<T>(all: &[T], n: usize) -> &[T] {
    all.split_at(all.len().saturating_sub(n)).1
}

/// A window count (at most [`NET_WINDOW`]) as a JS Number.
fn count(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// Summarizes the most recent probes (oldest first) into the indicator's view.
pub fn summarize_net(all: &[NetSample], target: &str) -> NetView {
    let samples = last_n(all, NET_WINDOW);
    let last = samples.last();
    let previous = samples.iter().rev().nth(1);
    // Loss and the median read the newest probes only: after an outage the window is full of
    // misses, and judging on it would keep a recovered link unstable for half a minute.
    let recent = last_n(samples, RECENT);
    let answered: Vec<f64> = recent
        .iter()
        .filter(|s| s.ok)
        .filter_map(|s| s.ms)
        .collect();
    let loss = if recent.is_empty() {
        0.0
    } else {
        count(recent.len() - answered.len()) / count(recent.len())
    };
    let jitter_ms = (answered.len() >= 2).then(|| {
        let sum: f64 = answered
            .iter()
            .zip(answered.iter().skip(1))
            .map(|(a, b)| (b - a).abs())
            .sum();
        js_round(sum / count(answered.len() - 1))
    });
    let mut sorted = answered;
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    let median_ms = match (sorted.len() % 2, sorted.get(mid)) {
        (_, None) => None,
        (0, Some(&high)) => sorted.get(mid - 1).map(|low| js_round((low + high) / 2.0)),
        (_, Some(&middle)) => Some(middle),
    };
    let tail = last_n(samples, STABLE_RUN);
    let stable = tail.len() == STABLE_RUN && tail.iter().all(|s| s.ok);
    let state = match last {
        None => NetState::Checking,
        // One lone failure at boot is not yet offline: the first probe also pays for DNS and TLS.
        Some(l) if !l.ok && previous.is_none_or(|p| !p.ok) => {
            if samples.len() == 1 {
                NetState::Checking
            } else {
                NetState::Offline
            }
        }
        Some(l) if !l.ok || loss >= UNSTABLE_LOSS => NetState::Unstable,
        Some(_) if median_ms.is_some_and(|m| m >= SLOW_MS) => NetState::Slow,
        Some(_) => NetState::Online,
    };
    NetView {
        state,
        target: target.to_owned(),
        last_ms: last.filter(|l| l.ok).and_then(|l| l.ms),
        median_ms,
        jitter_ms,
        loss,
        samples: samples.len(),
        stable,
        last_ok_at: samples.iter().rev().find(|s| s.ok).map(|s| s.at),
        checked_at: last.map(|l| l.at),
        history: samples.iter().map(|s| s.ms.filter(|_| s.ok)).collect(),
    }
}

/// "84 ms" under a second, "1.2 s" above, "--" when unknown.
pub fn fmt_latency(ms: Option<f64>) -> String {
    let Some(ms) = ms.filter(|m| m.is_finite()) else {
        return "--".to_owned();
    };
    if ms < 1000.0 {
        return format!("{} ms", js_round(ms));
    }
    let seconds = ms / 1000.0;
    // `toFixed` rounds an exact tie up, Rust to even: they differ only on a .25 fraction.
    #[expect(clippy::float_cmp, reason = "an exact binary tie is the case to catch")]
    let nudge = if seconds.fract() == 0.25 { 0.01 } else { 0.0 };
    format!("{:.1} s", seconds + nudge)
}

/// What the operating system reports about the network (TS `browserOnline`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a two-valued TS boolean")]
pub enum OsNet {
    /// A network is there.
    Up,
    /// The OS reports no network.
    Down,
}

impl From<bool> for OsNet {
    fn from(browser_online: bool) -> Self {
        if browser_online { Self::Up } else { Self::Down }
    }
}

/// The effective state: the OS saying "no network" wins over any engine answer.
pub fn effective_state(view: Option<&NetView>, os: OsNet) -> NetState {
    if os == OsNet::Down {
        return NetState::Offline;
    }
    view.map_or(NetState::Checking, |v| v.state)
}

/// The status segment's tone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum NetTone {
    /// Online.
    Ok,
    /// Slow or unstable.
    Warn,
    /// Offline.
    Bad,
    /// Checking.
    Idle,
}

impl NetTone {
    /// The TS string value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Bad => "bad",
            Self::Idle => "idle",
        }
    }
}

/// Status-bar copy.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain record mirrored from the TS interface"
)]
pub struct NetLabel {
    /// The tone.
    pub tone: NetTone,
    /// The segment text.
    pub text: String,
    /// The popover title.
    pub title: &'static str,
    /// One or two sentences.
    pub detail: String,
}

/// Status-bar copy for a view.
pub fn net_label(view: Option<&NetView>, os: OsNet) -> NetLabel {
    let host = view
        .filter(|v| !v.target.is_empty())
        .map(|v| format!(" to {}", v.target))
        .unwrap_or_default();
    let latency = fmt_latency(view.and_then(|v| v.median_ms.or(v.last_ms)));
    let (tone, text, title, detail) = match effective_state(view, os) {
        NetState::Online => {
            let detail = format!("Round trip{host} is {latency}.");
            (NetTone::Ok, latency, "Network: online", detail)
        }
        NetState::Slow => (
            NetTone::Warn,
            format!("Slow {latency}"),
            "Network: slow",
            format!("Round trip{host} is {latency}. Replies may take longer to start."),
        ),
        NetState::Unstable => (
            NetTone::Warn,
            format!(
                "Unstable {}% loss",
                js_round(view.map_or(0.0, |v| v.loss) * 100.0)
            ),
            "Network: unstable",
            format!(
                "Some checks{host} are not answered. LUCID waits for the connection to settle before it blames a model."
            ),
        ),
        NetState::Offline => (
            NetTone::Bad,
            "Offline".to_owned(),
            "Network: offline",
            if os == OsNet::Up {
                format!("No answer{host}. LUCID waits and retries on its own.")
            } else {
                "This computer reports no network connection.".to_owned()
            },
        ),
        NetState::Checking => (
            NetTone::Idle,
            "Checking".to_owned(),
            "Network: checking",
            "Measuring the connection to your model provider.".to_owned(),
        ),
    };
    NetLabel {
        tone,
        text,
        title,
        detail,
    }
}

/// Why a turn produced nothing. Only `Model` earns the switch-model card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum FailureCause {
    /// The wire.
    Network,
    /// The engine was still starting.
    Starting,
    /// The provider answered, or said nothing, on a healthy link.
    Model,
}

impl FailureCause {
    /// The TS string value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Network => "network",
            Self::Starting => "starting",
            Self::Model => "model",
        }
    }
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Whether `word` occurs in `s` with a `\b` on both sides.
fn has_word(s: &str, word: &str) -> bool {
    let bytes = s.as_bytes();
    s.match_indices(word).any(|(i, _)| {
        let before = i.checked_sub(1).and_then(|p| bytes.get(p));
        !before.copied().is_some_and(is_word)
            && !bytes.get(i + word.len()).copied().is_some_and(is_word)
    })
}

/// Transport-level failure text: DNS, sockets, TLS, fetch. Never a provider's own refusal.
/// `s` is ASCII-lowercased.
fn is_network_error(s: &str) -> bool {
    const CODES: [&str; 10] = [
        "enotfound",
        "eai_again",
        "econnreset",
        "econnrefused",
        "econnaborted",
        "etimedout",
        "enetunreach",
        "enetdown",
        "ehostunreach",
        "epipe",
    ];
    const PHRASES: [&str; 13] = [
        "getaddrinfo",
        "socket hang up",
        "fetch failed",
        "network error",
        "network is unreachable",
        "network connection",
        "unable to connect",
        "failed to fetch",
        "tls handshake",
        "connection reset",
        "connection refused",
        "connection closed",
        "connection lost",
    ];
    // `\b(UND_ERR_[A-Z_]+)\b`: the letters and underscores must end at a non-word character.
    let undici = s.match_indices("und_err_").any(|(i, prefix)| {
        let bytes = s.as_bytes();
        let start = i + prefix.len();
        let run = bytes
            .iter()
            .skip(start)
            .take_while(|b| b.is_ascii_lowercase() || **b == b'_')
            .count();
        !i.checked_sub(1)
            .and_then(|p| bytes.get(p))
            .copied()
            .is_some_and(is_word)
            && run > 0
            && !bytes.get(start + run).is_some_and(u8::is_ascii_digit)
    });
    undici
        || CODES.iter().any(|c| has_word(s, c))
        || PHRASES.iter().any(|p| s.contains(p))
        || ["reset", "refused", "closed", "lost"]
            .iter()
            .any(|end| s.contains(&format!("connection was {end}")))
        || has_word(s, "dns")
}

/// omp's startup handshake ran out of time: a wait, not a model fault. A spawn failure is an
/// install problem and stays out. `s` is ASCII-lowercased.
fn is_startup_timeout(s: &str) -> bool {
    s.strip_prefix("acp: ").is_some_and(|rest| {
        [
            "initialize",
            "session/new",
            "session/load",
            "session/resume",
            "session/set_config_option",
            "session/set_mode",
        ]
        .iter()
        .any(|step| {
            rest.strip_prefix(step)
                .is_some_and(|r| r.starts_with(" timed out"))
        })
    })
}

/// Classifies a turn that produced no output. Network evidence wins, then a startup timeout,
/// else the model.
pub fn classify_turn_failure(
    reason: Option<&str>,
    view: Option<&NetView>,
    os: OsNet,
) -> FailureCause {
    let state = effective_state(view, os);
    if matches!(state, NetState::Offline | NetState::Unstable) {
        return FailureCause::Network;
    }
    let reason = reason.unwrap_or_default().to_ascii_lowercase();
    if is_network_error(&reason)
        || (state == NetState::Slow && (reason.contains("timed out") || reason.contains("timeout")))
    {
        FailureCause::Network
    } else if is_startup_timeout(&reason) {
        FailureCause::Starting
    } else {
        FailureCause::Model
    }
}

/// What has loaded at boot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    clippy::struct_excessive_bools,
    reason = "plain record mirrored from the TS interface"
)]
pub struct Readiness {
    /// The engine answers.
    pub engine: bool,
    /// The network is stable.
    pub network: bool,
    /// Models are listed.
    pub models: bool,
    /// Settings are loaded.
    pub settings: bool,
}

/// The first thing still loading, in the order the user waits on them.
pub fn readiness_pending(r: Readiness) -> Option<&'static str> {
    if !r.engine {
        Some("Connecting to the LUCID engine")
    } else if !r.network {
        Some("Waiting for a stable network")
    } else if !r.models {
        Some("Loading models")
    } else if !r.settings {
        Some("Loading settings")
    } else {
        None
    }
}

/// What a held prompt's next tick is judged on.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain record mirrored from the TS interface"
)]
pub struct StandbyInput<'a> {
    /// Why the turn failed.
    pub cause: FailureCause,
    /// The latest view.
    pub view: Option<&'a NetView>,
    /// What the OS reports.
    pub os: OsNet,
    /// The live model list landed.
    pub models_ready: bool,
    /// How long the prompt has waited.
    pub waited_ms: f64,
    /// Automatic resends already spent.
    pub attempts: u32,
}

/// What a held prompt does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain record mirrored from the TS interface"
)]
pub struct StandbyVerdict {
    /// Resend it.
    pub resend: bool,
    /// The automatic budget is spent: hand the choice back to the user.
    pub give_up: bool,
    /// What the prompt waits on.
    pub line: &'static str,
}

/// Decides what a held (standby) prompt does on this tick.
pub fn standby_verdict(i: &StandbyInput<'_>) -> StandbyVerdict {
    let verdict = |resend, give_up, line| StandbyVerdict {
        resend,
        give_up,
        line,
    };
    if i.attempts >= MAX_AUTO_RESEND {
        return verdict(false, true, "Still failing after the connection came back.");
    }
    let state = effective_state(i.view, i.os);
    // Three answers in a row are good enough to try, whatever the minute before looked like.
    let stable =
        i.os == OsNet::Up && i.view.is_some_and(|v| v.stable) && state != NetState::Offline;
    if !stable {
        let line = if state == NetState::Offline {
            "Waiting for the network to come back"
        } else {
            "Waiting for the connection to settle"
        };
        return verdict(false, false, line);
    }
    if i.cause == FailureCause::Starting && !i.models_ready && i.waited_ms < STARTUP_GRACE_MS {
        return verdict(false, false, "Waiting for LUCID to finish loading models");
    }
    verdict(true, false, "Connection is stable, sending again")
}

/// Whether a toast is held in the network popover: warn and danger toasts during an outage,
/// never a security notice.
pub fn should_hold_toast(
    tone: Option<&str>,
    title: &str,
    desc: &str,
    view: Option<&NetView>,
    os: OsNet,
) -> bool {
    const NEVER_HOLD: [&str; 11] = [
        "block",
        "quarantin",
        "secur",
        "approv",
        "denied",
        "policy",
        "lockdown",
        "scan",
        "gate",
        "secret",
        "credential",
    ];
    let never = |text: &str| {
        let text = text.to_ascii_lowercase();
        NEVER_HOLD.iter().any(|word| text.contains(word))
    };
    matches!(tone, Some("warn" | "danger"))
        && !never(title)
        && !never(desc)
        && matches!(
            effective_state(view, os),
            NetState::Offline | NetState::Unstable
        )
}

/// The configured probe URLs. Either may carry credentials, so `Debug` hides them.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain record mirrored from the TS options object"
)]
pub struct ProbeOpts<'a> {
    /// The managed or environment probe URL; wins over everything.
    pub override_url: Option<&'a str>,
    /// The configured gov gateway.
    pub asksage_base: Option<&'a str>,
}

impl fmt::Debug for ProbeOpts<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let hidden = |url: Option<&str>| url.map(|_| "<set>");
        f.debug_struct("ProbeOpts")
            .field("override_url", &hidden(self.override_url))
            .field("asksage_base", &hidden(self.asksage_base))
            .finish()
    }
}

/// The host a model's turns travel to. A fixed table: the model id only selects an entry, it
/// never names a URL for the engine to fetch.
pub fn probe_target_for<'a>(model: &str, opts: ProbeOpts<'a>) -> &'a str {
    if let Some(url) = opts.override_url.filter(|u| !u.is_empty()) {
        return url;
    }
    let v = model.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| v.contains(w));
    let o_series = || {
        let b = v.as_bytes();
        v.match_indices('o').any(|(i, _)| {
            i.checked_sub(1)
                .is_none_or(|p| matches!(b.get(p), Some(b'-' | b'/')))
                && b.get(i + 1).is_some_and(u8::is_ascii_digit)
        })
    };
    if let Some(base) = opts.asksage_base.filter(|b| !b.is_empty())
        && has(&["asksage"])
    {
        base
    } else if has(&["claude", "fable", "anthropic"]) {
        "https://api.anthropic.com"
    } else if has(&["gemini", "google"]) {
        "https://generativelanguage.googleapis.com"
    } else if has(&["grok", "xai"]) {
        "https://api.x.ai"
    } else if has(&["openrouter"]) {
        "https://openrouter.ai"
    } else if has(&["gpt", "openai", "codex"]) || o_series() {
        "https://api.openai.com"
    } else {
        // Unknown provider: the connectivity check Windows itself uses. No credentials.
        "http://www.msftconnecttest.com/connecttest.txt"
    }
}

/// The display host of a probe URL (no scheme, no path); the input when it is not a URL.
pub fn host_of(url: &str) -> Cow<'_, str> {
    let Ok(parsed) = Url::parse(url) else {
        return Cow::Borrowed(url);
    };
    let host = parsed.host_str().unwrap_or_default();
    Cow::Owned(match parsed.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    })
}
