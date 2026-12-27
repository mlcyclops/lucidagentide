// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/net_status.ts` (P-NETSTAT.1, ADR-0423): pure network verdicts. The
//! engine probes the active provider's host; these functions summarize the samples, word the
//! status-bar segment, and decide whether a failed turn is the network's fault or the model's.

use lucid_base::number::to_fixed;
use serde_json::Value;

use super::{has_any, has_word, js_round};

/// What the operating system reports (`navigator.onLine`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum OsNet {
    /// A network connection.
    Online,
    /// No network connection.
    Offline,
}

impl OsNet {
    /// Whether the OS reports a connection.
    pub fn up(self) -> bool {
        self == Self::Online
    }
}

/// The closed set of connection states the indicator shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum NetState {
    /// No verdict yet.
    Checking,
    /// Answering, fast enough.
    Online,
    /// Answering, median at or above [`SLOW_MS`].
    Slow,
    /// Some probes unanswered.
    Unstable,
    /// The last two probes failed, or the OS reports no network.
    Offline,
}

impl NetState {
    /// The wire word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Checking => "checking",
            Self::Online => "online",
            Self::Slow => "slow",
            Self::Unstable => "unstable",
            Self::Offline => "offline",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "online" => Self::Online,
            "slow" => Self::Slow,
            "unstable" => Self::Unstable,
            "offline" => Self::Offline,
            _ => Self::Checking,
        }
    }
}

/// One probe of the provider host: `ms` is the round trip when it answered.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NetSample {
    /// When (ms).
    pub at: f64,
    /// It answered.
    pub ok: bool,
    /// Round trip, when it answered.
    pub ms: Option<f64>,
}

/// What the engine reports on `/api/net-status` and the segment paints.
#[derive(Debug, Clone, PartialEq)]
pub struct NetView {
    /// The verdict.
    pub state: NetState,
    /// Host probed (display only).
    pub target: String,
    /// Last round trip, when the last probe answered.
    pub last_ms: Option<f64>,
    /// Median over the recent answered probes.
    pub median_ms: Option<f64>,
    /// Mean absolute difference between consecutive answered probes.
    pub jitter_ms: Option<f64>,
    /// Failed share of the recent probes, 0..1.
    pub loss: f64,
    /// Probes in the window.
    pub samples: f64,
    /// The last [`STABLE_RUN`] probes all answered.
    pub stable: bool,
    /// When the newest answered probe ran.
    pub last_ok_at: Option<f64>,
    /// When the newest probe ran.
    pub checked_at: Option<f64>,
    /// Oldest-first round trips, `None` for a failed probe (the sparkline).
    pub history: Vec<Option<f64>>,
}

impl NetView {
    /// Reads the engine's view (the `data` of `/api/net-status`); `None` when it is not one.
    pub fn from_json(v: &Value) -> Option<Self> {
        let num = |k: &str| v.get(k).and_then(Value::as_f64);
        Some(Self {
            state: NetState::parse(v.get("state")?.as_str()?),
            target: v
                .get("target")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            last_ms: num("lastMs"),
            median_ms: num("medianMs"),
            jitter_ms: num("jitterMs"),
            loss: num("loss").unwrap_or(0.0),
            samples: num("samples").unwrap_or(0.0),
            stable: v.get("stable").and_then(Value::as_bool).unwrap_or(false),
            last_ok_at: num("lastOkAt"),
            checked_at: num("checkedAt"),
            history: v
                .get("history")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(Value::as_f64).collect())
                .unwrap_or_default(),
        })
    }
}

/// Probes kept for the summary.
pub const NET_WINDOW: usize = 12;
/// Median round trip at or above this reads as slow.
pub const SLOW_MS: f64 = 800.0;
/// Probes that loss and the median are judged on.
pub const RECENT: usize = 6;
/// Failed share at or above this reads as unstable.
pub const UNSTABLE_LOSS: f64 = 0.25;
/// Consecutive answered probes before the link counts as stable.
pub const STABLE_RUN: usize = 3;
/// A held prompt is resent automatically at most this many times.
pub const MAX_AUTO_RESEND: u32 = 2;
/// A "starting" hold resends without the live model list after this long.
pub const STARTUP_GRACE_MS: f64 = 15_000.0;

fn median(xs: &[f64]) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    let mut s = xs.to_vec();
    s.sort_by(f64::total_cmp);
    let mid = s.len() / 2;
    Some(if s.len() % 2 == 1 {
        s[mid]
    } else {
        js_round(f64::midpoint(s[mid - 1], s[mid]))
    })
}

fn tail<T>(xs: &[T], n: usize) -> &[T] {
    &xs[xs.len().saturating_sub(n)..]
}

/// Summarizes the most recent probes (oldest first) into the indicator's view.
pub fn summarize_net(all: &[NetSample], target: &str) -> NetView {
    let samples = tail(all, NET_WINDOW);
    let last = samples.last();
    let prev = samples.len().checked_sub(2).map(|i| &samples[i]);
    let recent = tail(samples, RECENT);
    let recent_ok: Vec<f64> = recent
        .iter()
        .filter(|s| s.ok)
        .filter_map(|s| s.ms)
        .collect();
    let loss = if recent.is_empty() {
        0.0
    } else {
        count_f(recent.len() - recent_ok.len()) / count_f(recent.len())
    };
    let med = median(&recent_ok);
    let jitter = (recent_ok.len() >= 2).then(|| {
        let sum: f64 = recent_ok.windows(2).map(|w| (w[1] - w[0]).abs()).sum();
        js_round(sum / count_f(recent_ok.len() - 1))
    });
    let run = tail(samples, STABLE_RUN);
    let stable = run.len() == STABLE_RUN && run.iter().all(|s| s.ok);
    let state = match last {
        None => NetState::Checking,
        Some(l) if !l.ok && prev.is_none_or(|p| !p.ok) => {
            if samples.len() == 1 {
                NetState::Checking
            } else {
                NetState::Offline
            }
        }
        Some(l) if !l.ok || loss >= UNSTABLE_LOSS => NetState::Unstable,
        Some(_) if med.is_some_and(|m| m >= SLOW_MS) => NetState::Slow,
        Some(_) => NetState::Online,
    };
    NetView {
        state,
        target: target.to_owned(),
        loss,
        stable,
        last_ok_at: samples.iter().rev().find(|s| s.ok).map(|s| s.at),
        last_ms: last.filter(|l| l.ok).and_then(|l| l.ms),
        median_ms: med,
        jitter_ms: jitter,
        samples: count_f(samples.len()),
        checked_at: last.map(|l| l.at),
        history: samples
            .iter()
            .map(|s| if s.ok { s.ms } else { None })
            .collect(),
    }
}

/// A count as f64 (counts here stay far below 2^53).
pub(crate) fn count_f(n: usize) -> f64 {
    u32::try_from(n).map_or(f64::MAX, f64::from)
}

/// "84 ms" under a second, "1.2 s" above, "--" when unknown.
pub fn fmt_latency(ms: Option<f64>) -> String {
    match ms {
        Some(m) if m.is_finite() => {
            if m < 1000.0 {
                format!("{} ms", super::js_num(js_round(m)))
            } else {
                format!("{} s", to_fixed(m / 1000.0, 1))
            }
        }
        _ => "--".to_owned(),
    }
}

/// The effective state: the OS saying "no network" wins over any engine answer.
pub fn effective_state(view: Option<&NetView>, os: OsNet) -> NetState {
    if !os.up() {
        return NetState::Offline;
    }
    view.map_or(NetState::Checking, |v| v.state)
}

/// The segment's tone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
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
    /// The wire word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Bad => "bad",
            Self::Idle => "idle",
        }
    }
}

/// Status-bar copy for a state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetLabel {
    /// Tone.
    pub tone: NetTone,
    /// Segment text.
    pub text: String,
    /// Popover title.
    pub title: String,
    /// One sentence.
    pub detail: String,
}

/// Status-bar copy for a view.
pub fn net_label(view: Option<&NetView>, os: OsNet) -> NetLabel {
    let st = effective_state(view, os);
    let host = view
        .filter(|v| !v.target.is_empty())
        .map(|v| format!(" to {}", v.target))
        .unwrap_or_default();
    let lat = fmt_latency(view.and_then(|v| v.median_ms.or(v.last_ms)));
    let l = |tone, text: String, title: &str, detail: String| NetLabel {
        tone,
        text,
        title: title.to_owned(),
        detail,
    };
    match st {
        NetState::Online => l(
            NetTone::Ok,
            lat.clone(),
            "Network: online",
            format!("Round trip{host} is {lat}."),
        ),
        NetState::Slow => l(
            NetTone::Warn,
            format!("Slow {lat}"),
            "Network: slow",
            format!("Round trip{host} is {lat}. Replies may take longer to start."),
        ),
        NetState::Unstable => l(
            NetTone::Warn,
            format!(
                "Unstable {}% loss",
                super::js_num(js_round(view.map_or(0.0, |v| v.loss) * 100.0))
            ),
            "Network: unstable",
            format!(
                "Some checks{host} are not answered. LUCID waits for the connection to settle before it blames a model."
            ),
        ),
        NetState::Offline => l(
            NetTone::Bad,
            "Offline".to_owned(),
            "Network: offline",
            if os.up() {
                format!("No answer{host}. LUCID waits and retries on its own.")
            } else {
                "This computer reports no network connection.".to_owned()
            },
        ),
        NetState::Checking => l(
            NetTone::Idle,
            "Checking".to_owned(),
            "Network: checking",
            "Measuring the connection to your model provider.".to_owned(),
        ),
    }
}

/// Why a turn produced nothing. Only `Model` earns the switch-model card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FailureCause {
    /// The wire dropped.
    Network,
    /// omp's startup handshake timed out.
    Starting,
    /// The provider answered (or said nothing) on a healthy link.
    Model,
}

impl FailureCause {
    /// The wire word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Network => "network",
            Self::Starting => "starting",
            Self::Model => "model",
        }
    }
}

/// `UND_ERR_[A-Z_]+\b` (case-insensitive) at a word start.
fn und_err(r: &str) -> bool {
    let h = r.as_bytes();
    r.match_indices("und_err_").any(|(i, _)| {
        let starts = i == 0 || !(h[i - 1].is_ascii_alphanumeric() || h[i - 1] == b'_');
        let rest = &h[i + 8..];
        let run = rest
            .iter()
            .take_while(|c| c.is_ascii_alphabetic() || **c == b'_')
            .count();
        let ends = rest.get(run).is_none_or(|c| !c.is_ascii_alphanumeric());
        starts && run > 0 && ends
    })
}

/// The transport-error pattern of `net_status.ts` (`NETWORK_ERR`).
fn network_err(reason: &str) -> bool {
    const WORDS: &[&str] = &[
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
        "dns",
    ];
    const PARTS: &[&str] = &[
        "getaddrinfo",
        "socket hang up",
        "fetch failed",
        "network error",
        "network is unreachable",
        "network connection",
        "unable to connect",
        "connection reset",
        "connection refused",
        "connection closed",
        "connection lost",
        "connection was reset",
        "connection was refused",
        "connection was closed",
        "connection was lost",
        "failed to fetch",
        "tls handshake",
    ];
    let r = reason.to_lowercase();
    WORDS.iter().any(|w| has_word(&r, w)) || und_err(&r) || has_any(&r, PARTS)
}

/// omp's startup handshake ran out of time (`STARTUP_TIMEOUT`).
fn startup_timeout(reason: &str) -> bool {
    let r = reason.to_lowercase();
    let Some(rest) = r.strip_prefix("acp: ") else {
        return false;
    };
    [
        "initialize",
        "session/new",
        "session/load",
        "session/resume",
        "session/set_config_option",
        "session/set_mode",
    ]
    .iter()
    .any(|m| {
        rest.strip_prefix(m)
            .is_some_and(|t| t.starts_with(" timed out"))
    })
}

/// Classifies a turn that produced no output.
pub fn classify_turn_failure(reason: &str, view: Option<&NetView>, os: OsNet) -> FailureCause {
    let st = effective_state(view, os);
    if matches!(st, NetState::Offline | NetState::Unstable) {
        return FailureCause::Network;
    }
    if !reason.is_empty() && network_err(reason) {
        return FailureCause::Network;
    }
    if !reason.is_empty()
        && st == NetState::Slow
        && has_any(&reason.to_lowercase(), &["timed out", "timeout"])
    {
        return FailureCause::Network;
    }
    if !reason.is_empty() && startup_timeout(reason) {
        return FailureCause::Starting;
    }
    FailureCause::Model
}

/// What the boot standby waits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "four independent readiness flags, as in the original"
)]
pub struct Readiness {
    /// The engine answered.
    pub engine: bool,
    /// The link is stable.
    pub network: bool,
    /// The live model list landed.
    pub models: bool,
    /// Settings landed.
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

/// One tick of a held prompt.
#[derive(Debug, Clone, PartialEq)]
pub struct StandbyInput<'a> {
    /// Why it was held.
    pub cause: FailureCause,
    /// The current view.
    pub view: Option<&'a NetView>,
    /// What the OS reports.
    pub os: OsNet,
    /// The live model list landed.
    pub models_ready: bool,
    /// How long the prompt waited.
    pub waited_ms: f64,
    /// Automatic resends already spent.
    pub attempts: u32,
}

/// What a held prompt does now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandbyVerdict {
    /// Resend now.
    pub resend: bool,
    /// The automatic budget is spent.
    pub give_up: bool,
    /// What it waits on.
    pub line: &'static str,
}

/// Decides what a held prompt does on this tick.
pub fn standby_verdict(i: &StandbyInput<'_>) -> StandbyVerdict {
    let v = |resend, give_up, line| StandbyVerdict {
        resend,
        give_up,
        line,
    };
    if i.attempts >= MAX_AUTO_RESEND {
        return v(false, true, "Still failing after the connection came back.");
    }
    let st = effective_state(i.view, i.os);
    let stable = i.os.up() && i.view.is_some_and(|x| x.stable) && st != NetState::Offline;
    if !stable {
        return v(
            false,
            false,
            if st == NetState::Offline {
                "Waiting for the network to come back"
            } else {
                "Waiting for the connection to settle"
            },
        );
    }
    if i.cause == FailureCause::Starting && !i.models_ready && i.waited_ms < STARTUP_GRACE_MS {
        return v(false, false, "Waiting for LUCID to finish loading models");
    }
    v(true, false, "Connection is stable, sending again")
}

/// Whether a warn/danger toast raised during an outage is held instead of shown. Security notices
/// never are.
pub fn should_hold_toast(
    tone: &str,
    title: &str,
    desc: &str,
    view: Option<&NetView>,
    os: OsNet,
) -> bool {
    const NEVER: &[&str] = &[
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
    if tone != "warn" && tone != "danger" {
        return false;
    }
    if has_any(&title.to_lowercase(), NEVER) || has_any(&desc.to_lowercase(), NEVER) {
        return false;
    }
    matches!(
        effective_state(view, os),
        NetState::Offline | NetState::Unstable
    )
}

/// `(^|[-/])o\d` in `v`.
fn o_digit(v: &str) -> bool {
    let h = v.as_bytes();
    h.iter().enumerate().any(|(i, c)| {
        *c == b'o'
            && h.get(i + 1).is_some_and(u8::is_ascii_digit)
            && (i == 0 || matches!(h[i - 1], b'-' | b'/'))
    })
}

/// Maps a model id to the host its turns travel to. `probe_override` (the managed or env probe
/// URL) wins; `asksage_base` is the configured gov gateway.
pub fn probe_target_for(
    model: &str,
    probe_override: Option<&str>,
    asksage_base: Option<&str>,
) -> String {
    if let Some(o) = probe_override.filter(|o| !o.is_empty()) {
        return o.to_owned();
    }
    let v = model.to_lowercase();
    if let Some(b) = asksage_base.filter(|b| !b.is_empty() && v.contains("asksage")) {
        return b.to_owned();
    }
    let host = if has_any(&v, &["claude", "fable", "anthropic"]) {
        "https://api.anthropic.com"
    } else if has_any(&v, &["gemini", "google"]) {
        "https://generativelanguage.googleapis.com"
    } else if has_any(&v, &["grok", "xai"]) {
        "https://api.x.ai"
    } else if v.contains("openrouter") {
        "https://openrouter.ai"
    } else if has_any(&v, &["gpt", "openai", "codex"]) || o_digit(&v) {
        "https://api.openai.com"
    } else {
        "http://www.msftconnecttest.com/connecttest.txt"
    };
    host.to_owned()
}

/// Display host for a probe URL, as `new URL(url).host`: no scheme, path or credentials, the
/// host lowercased, and the default port of `http` (80) or `https` (443) dropped. The input
/// comes back unchanged when it is not a URL. Deviation: IDN hosts are not converted to punycode.
pub fn host_of(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    if scheme.is_empty()
        || !scheme
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"+-.".contains(&c))
    {
        return url.to_owned();
    }
    let auth = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    let host = auth.rsplit_once('@').map_or(auth, |(_, h)| h);
    if host.is_empty() || host.contains(' ') {
        return url.to_owned();
    }
    let host = host.to_lowercase();
    let default = match scheme.to_lowercase().as_str() {
        "http" => Some(":80"),
        "https" => Some(":443"),
        _ => None,
    };
    match default.and_then(|d| host.strip_suffix(d)) {
        Some(h) => h.to_owned(),
        None => host,
    }
}
