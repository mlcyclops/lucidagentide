// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Per-provider rate-limit usage from the headers of the user's OWN model calls, for the status-bar
//! meter (port of `desktop/usage_meter.ts`, ADR-0790).
//!
//! Honesty rules: a value the headers did not carry is None and renders "not reported"; the account
//! is never filled in; a window past its reset carries no figure; a reading older than `STALE_MS`
//! is flagged stale without raising or clearing a warning. Times are JS epoch milliseconds.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::js::{self, round};

/// At or above this fraction a window is in the warning state.
pub const WARN_AT: f64 = 0.8;
/// A reading older than this is shown as stale.
pub const STALE_MS: f64 = 15.0 * 60_000.0;
/// Readings kept at most (one per provider and auth kind).
pub const MAX_READINGS: usize = 24;
/// The only header name prefixes forwarded and accepted.
pub const USAGE_HEADER_PREFIXES: [&str; 4] = [
    "anthropic-ratelimit-",
    "x-ratelimit-",
    "x-codex-primary-",
    "x-codex-secondary-",
];
const MAX_HEADERS: usize = 64;
/// In UTF-16 units.
const MAX_VALUE_LEN: usize = 200;
const MAX_PROVIDER_LEN: usize = 64;
/// In UTF-16 units.
const MAX_MODEL_LEN: usize = 120;
/// How many providers the status bar names before folding the rest into "+N".
pub const BAR_PROVIDERS: usize = 2;

/// Filtered, lowercased rate-limit headers.
pub type UsageHeaders = BTreeMap<String, String>;

/// How the account that made the call pays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum UsageAuth {
    /// A subscription (OAuth).
    Subscription,
    /// An API key.
    ApiKey,
}

impl UsageAuth {
    /// The TS string value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Subscription => "subscription",
            Self::ApiKey => "api-key",
        }
    }
}

/// How bad it is. Declared in rank order, so `max` is "the worse of two".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum UsageLevel {
    /// No figure and no verdict.
    #[default]
    Unknown,
    /// Below the warning threshold.
    Ok,
    /// From [`WARN_AT`], or the provider warns.
    Warn,
    /// Full, or the provider rejects.
    Limit,
}

impl UsageLevel {
    /// The TS string value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Limit => "limit",
        }
    }
}

/// One rate-limit window as the headers report it.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "a plain value, as the TS object")]
pub struct UsageWindow {
    /// Window id (`5h`, `tokens`, `primary`).
    pub id: String,
    /// Display label.
    pub label: String,
    /// 0..1.
    pub used_fraction: Option<f64>,
    /// When it resets.
    pub resets_at: Option<f64>,
    /// Allowance.
    pub limit: Option<f64>,
    /// What is left.
    pub remaining: Option<f64>,
    /// The provider's own verdict (`allowed_warning`, `rejected`).
    pub status: Option<String>,
}

/// One response's headers, parsed.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "a plain value, as the TS object")]
pub struct ParsedUsage {
    /// How the account pays.
    pub auth: UsageAuth,
    /// The windows reported.
    pub windows: Vec<UsageWindow>,
    /// The provider's overall verdict.
    pub status: Option<String>,
    /// When the overall verdict lapses.
    pub status_resets_at: Option<f64>,
}

/// A parsed response and where it came from.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "a plain value, as the TS object")]
pub struct UsageReading {
    /// The headers.
    pub usage: ParsedUsage,
    /// omp provider id.
    pub provider: String,
    /// Model of the call.
    pub model: Option<String>,
    /// When the response arrived.
    pub observed_at: f64,
}

/// A window as shown at a given moment.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "a plain value, as the TS object")]
pub struct UsageWindowView {
    /// Window id.
    pub id: String,
    /// Display label.
    pub label: String,
    /// Percent 0..100 (one decimal from 99), None for "not reported".
    pub percent: Option<f64>,
    /// When it resets.
    pub resets_at: Option<f64>,
    /// The reset passed: the figure is history.
    pub expired: bool,
    /// Severity.
    pub level: UsageLevel,
    /// Allowance.
    pub limit: Option<f64>,
    /// What is left.
    pub remaining: Option<f64>,
}

/// One provider row.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "a plain value, as the TS object")]
pub struct UsageProviderView {
    /// `provider|auth`.
    pub key: String,
    /// omp provider id.
    pub provider: String,
    /// Display name.
    pub name: String,
    /// How the account pays.
    pub auth: UsageAuth,
    /// Model of the reading.
    pub model: Option<String>,
    /// When read.
    pub observed_at: f64,
    /// Age at view time.
    pub age_ms: f64,
    /// Older than [`STALE_MS`].
    pub stale: bool,
    /// Worst level.
    pub level: UsageLevel,
    /// The window that binds first (highest percent).
    pub peak: Option<UsageWindowView>,
    /// All windows.
    pub windows: Vec<UsageWindowView>,
}

/// Every provider and the worst level among them.
#[derive(Debug, Clone, Default, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "a plain value, as the TS object")]
pub struct UsageMeterView {
    /// Most used first.
    pub providers: Vec<UsageProviderView>,
    /// Worst level.
    pub level: UsageLevel,
}

/// A finite number from a header. JS `Number` also takes `0x`, `0o` and `0b` forms; a rate-limit
/// header never carries one.
fn number(v: Option<&String>) -> Option<f64> {
    js::trim(v?).parse::<f64>().ok().filter(|n| n.is_finite())
}

fn text(v: Option<&String>) -> Option<String> {
    v.map(|s| js::trim(s))
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn clamp01(n: f64) -> f64 {
    n.clamp(0.0, 1.0)
}

/// Epoch seconds (or ms, when already that large) as ms; None for anything non-positive.
fn epoch_ms(v: Option<&String>) -> Option<f64> {
    let n = number(v).filter(|n| *n > 0.0)?;
    Some(if n < 1e12 { n * 1000.0 } else { n })
}

static DURATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[0-9]+(?:\.[0-9]+)?(?:ms|s|m|h|d))+$").expect("valid pattern")
});
static DURATION_PART: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([0-9]+(?:\.[0-9]+)?)(ms|s|m|h|d)").expect("valid pattern"));

/// An `OpenAI`-style duration (`6m0s`, `1.5s`, `100ms`) from `now_ms`, or None. The whole value must
/// be a duration.
pub fn parse_duration(d: &str, now_ms: f64) -> Option<f64> {
    let s = js::trim(d);
    if !DURATION.is_match(s) {
        return None;
    }
    let ms: f64 = DURATION_PART
        .captures_iter(s)
        .map(|part| {
            let unit = match &part[2] {
                "ms" => 1.0,
                "s" => 1e3,
                "m" => 6e4,
                "h" => 36e5,
                _ => 864e5,
            };
            part[1].parse::<f64>().map_or(f64::INFINITY, |v| v * unit)
        })
        .sum();
    ms.is_finite().then_some(now_ms + ms)
}

/// An RFC 3339 instant. TS `Date.parse` also reads looser forms (no offset as local time).
fn rfc3339(v: Option<&String>) -> Option<f64> {
    let at: jiff::Timestamp = v?.parse().ok()?;
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "epoch milliseconds are a JS Number"
    )]
    let ms = at.as_millisecond() as f64;
    (ms > 0.0).then_some(ms)
}

fn window_label(minutes: Option<f64>, fallback: &str) -> String {
    match minutes.filter(|m| *m > 0.0) {
        None => fallback.to_owned(),
        Some(m) if m % 1440.0 == 0.0 => format!("{}-day", m / 1440.0),
        Some(m) if m % 60.0 == 0.0 => format!("{}-hour", m / 60.0),
        Some(m) => format!("{m}-minute"),
    }
}

static UNIFIED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^anthropic-ratelimit-unified-([0-9]+[hd](?:_[a-z0-9]+)?)-(?:utilization|reset|status)$",
    )
    .expect("valid pattern")
});

/// `5h` is "5-hour", `7d_oi` "7-day (model scoped)", `7d_opus` "7-day (opus)".
fn unified_label(id: &str) -> String {
    let (duration, scope) = id.split_once('_').map_or((id, None), |(d, s)| (d, Some(s)));
    let (count, unit) = match duration.strip_suffix('h') {
        Some(n) => (n, "hour"),
        None => (duration.trim_end_matches('d'), "day"),
    };
    match scope {
        None => format!("{count}-{unit}"),
        Some(scope) => format!(
            "{count}-{unit} ({})",
            if scope == "oi" { "model scoped" } else { scope }
        ),
    }
}

/// used = 1 - remaining / limit, when both are reported and the limit is positive.
fn from_remaining(limit: Option<f64>, remaining: Option<f64>) -> Option<f64> {
    let limit = limit.filter(|l| *l > 0.0)?;
    Some(clamp01(1.0 - remaining? / limit))
}

/// Anthropic subscription: `anthropic-ratelimit-unified-<window>-{utilization,reset,status}`.
pub fn parse_anthropic_unified(h: &UsageHeaders) -> Option<ParsedUsage> {
    let rank = |id: &str| match id {
        "5h" => 0,
        "7d" => 1,
        _ => 2,
    };
    // The overage, slow, grace and fallback families do not match: they are not usage windows.
    let ids: BTreeSet<(u8, &str)> = h
        .keys()
        .filter_map(|k| Some(UNIFIED.captures(k)?.get(1)?.as_str()))
        .map(|id| (rank(id), id))
        .collect();
    let windows: Vec<UsageWindow> = ids
        .into_iter()
        .filter_map(|(_, id)| {
            let field = |f: &str| h.get(&format!("anthropic-ratelimit-unified-{id}-{f}"));
            let used = number(field("utilization"));
            let resets_at = epoch_ms(field("reset"));
            let status = text(field("status"));
            (used.is_some() || resets_at.is_some() || status.is_some()).then(|| UsageWindow {
                id: id.to_owned(),
                label: unified_label(id),
                used_fraction: used.map(clamp01),
                resets_at,
                limit: None,
                remaining: None,
                status,
            })
        })
        .collect();
    let status = text(h.get("anthropic-ratelimit-unified-status"));
    if windows.is_empty() && status.is_none() {
        return None;
    }
    Some(ParsedUsage {
        auth: UsageAuth::Subscription,
        windows,
        status,
        status_resets_at: epoch_ms(h.get("anthropic-ratelimit-unified-reset")),
    })
}

fn api_key_usage(windows: Vec<UsageWindow>) -> Option<ParsedUsage> {
    (!windows.is_empty()).then_some(ParsedUsage {
        auth: UsageAuth::ApiKey,
        windows,
        status: None,
        status_resets_at: None,
    })
}

fn bucket(
    id: &str,
    label: &str,
    limit: Option<f64>,
    remaining: Option<f64>,
    resets_at: Option<f64>,
) -> UsageWindow {
    UsageWindow {
        id: id.to_owned(),
        label: label.to_owned(),
        used_fraction: from_remaining(limit, remaining),
        resets_at,
        limit,
        remaining,
        status: None,
    }
}

/// Anthropic API key: `anthropic-ratelimit-<kind>-{limit,remaining,reset}`.
pub fn parse_anthropic_api_key(h: &UsageHeaders) -> Option<ParsedUsage> {
    let kinds = [
        ("requests", "Requests"),
        ("tokens", "Tokens"),
        ("input-tokens", "Input tokens"),
        ("output-tokens", "Output tokens"),
    ];
    let windows = kinds
        .into_iter()
        .filter_map(|(kind, label)| {
            let field = |f: &str| h.get(&format!("anthropic-ratelimit-{kind}-{f}"));
            let limit = number(field("limit"));
            let remaining = number(field("remaining"));
            let resets_at = rfc3339(field("reset"));
            (limit.is_some() || remaining.is_some() || resets_at.is_some())
                .then(|| bucket(kind, label, limit, remaining, resets_at))
        })
        .collect();
    api_key_usage(windows)
}

/// `OpenAI` Codex subscription:
/// `x-codex-{primary,secondary}-{used-percent,window-minutes,reset-at|reset-after-seconds}`.
pub fn parse_codex(h: &UsageHeaders, now_ms: f64) -> Option<ParsedUsage> {
    let windows: Vec<UsageWindow> = [("primary", "Primary"), ("secondary", "Secondary")]
        .into_iter()
        .filter_map(|(key, fallback)| {
            let field = |f: &str| h.get(&format!("x-codex-{key}-{f}"));
            let percent = number(field("used-percent"));
            let after = number(field("reset-after-seconds")).filter(|a| *a >= 0.0);
            let resets_at =
                epoch_ms(field("reset-at")).or_else(|| after.map(|a| now_ms + a * 1000.0));
            (percent.is_some() || resets_at.is_some()).then(|| UsageWindow {
                id: key.to_owned(),
                label: window_label(number(field("window-minutes")), fallback),
                used_fraction: percent.map(|p| clamp01(p / 100.0)),
                resets_at,
                limit: None,
                remaining: None,
                status: None,
            })
        })
        .collect();
    (!windows.is_empty()).then_some(ParsedUsage {
        auth: UsageAuth::Subscription,
        windows,
        status: None,
        status_resets_at: None,
    })
}

/// `OpenAI` API key and compatible providers: `x-ratelimit-{limit,remaining,reset}-<kind>`.
pub fn parse_openai_api_key(h: &UsageHeaders, now_ms: f64) -> Option<ParsedUsage> {
    let windows = [("requests", "Requests"), ("tokens", "Tokens")]
        .into_iter()
        .filter_map(|(kind, label)| {
            let field = |f: &str| h.get(&format!("x-ratelimit-{f}-{kind}"));
            let limit = number(field("limit"));
            let remaining = number(field("remaining"));
            let resets_at = field("reset").and_then(|d| parse_duration(d, now_ms));
            (limit.is_some() || remaining.is_some())
                .then(|| bucket(kind, label, limit, remaining, resets_at))
        })
        .collect();
    api_key_usage(windows)
}

/// Keep only well-formed rate-limit headers, lowercased. Anything else (auth, cookies, request ids)
/// is dropped.
pub fn pick_usage_headers(raw: &Value) -> UsageHeaders {
    let mut out = UsageHeaders::new();
    let Some(object) = raw.as_object() else {
        return out;
    };
    let mut kept = 0;
    for (k, v) in object {
        let Some(value) = v.as_str().filter(|v| js::len16(v) <= MAX_VALUE_LEN) else {
            continue;
        };
        let key = k.to_lowercase();
        if !USAGE_HEADER_PREFIXES.iter().any(|p| key.starts_with(p)) {
            continue;
        }
        out.insert(key, value.to_owned());
        kept += 1;
        if kept >= MAX_HEADERS {
            break;
        }
    }
    out
}

/// Parse whichever header family a response carries. Subscription families win over API-key ones.
pub fn parse_usage_headers(raw: &Value, now_ms: f64) -> Option<ParsedUsage> {
    let h = pick_usage_headers(raw);
    let has = |prefix: &str| h.keys().any(|k| k.starts_with(prefix));
    if has("anthropic-ratelimit-unified-") {
        parse_anthropic_unified(&h)
    } else if has("x-codex-") {
        parse_codex(&h, now_ms)
    } else if has("anthropic-ratelimit-") {
        parse_anthropic_api_key(&h)
    } else if has("x-ratelimit-") {
        parse_openai_api_key(&h, now_ms)
    } else {
        None
    }
}

fn verdict(status: Option<&str>) -> UsageLevel {
    match status.map(str::to_lowercase).as_deref() {
        Some("rejected") => UsageLevel::Limit,
        Some("allowed_warning") => UsageLevel::Warn,
        _ => UsageLevel::Unknown,
    }
}

/// Ok below [`WARN_AT`], warn from it, limit when full or rejected. `allowed_warning` warns below
/// the threshold. No figure and no verdict is unknown, never ok.
pub fn usage_level(used_fraction: Option<f64>, status: Option<&str>) -> UsageLevel {
    let figure = match used_fraction {
        None => UsageLevel::Unknown,
        Some(f) if f >= 1.0 => UsageLevel::Limit,
        Some(f) if f >= WARN_AT => UsageLevel::Warn,
        Some(_) => UsageLevel::Ok,
    };
    figure.max(verdict(status))
}

/// Whether a reading is older than [`STALE_MS`] at `now`.
pub fn is_stale(observed_at: f64, now: f64) -> bool {
    now - observed_at > STALE_MS
}

/// A used fraction as the percent shown: whole numbers below 99, then one decimal cut (not rounded),
/// so only a full window reads 100.
pub fn used_percent(fraction: f64) -> f64 {
    if fraction >= 1.0 {
        return 100.0;
    }
    let p = fraction * 100.0;
    if p >= 99.0 {
        (fraction * 1000.0 + 1e-9).floor() / 10.0
    } else {
        round(p)
    }
}

/// A window at `now`; past its reset it carries no figure.
pub fn window_view(w: &UsageWindow, now: f64) -> UsageWindowView {
    let expired = w.resets_at.is_some_and(|at| at <= now);
    let fraction = w.used_fraction.filter(|_| !expired);
    UsageWindowView {
        id: w.id.clone(),
        label: w.label.clone(),
        percent: fraction.map(used_percent),
        resets_at: w.resets_at,
        expired,
        level: if expired {
            UsageLevel::Unknown
        } else {
            usage_level(fraction, w.status.as_deref())
        },
        limit: w.limit,
        remaining: w.remaining.filter(|_| !expired),
    }
}

/// A short display name for an omp provider id (the id itself when unknown).
pub fn provider_name(provider: &str) -> &str {
    match provider.to_lowercase().as_str() {
        "anthropic" => "Claude",
        "openai" => "OpenAI",
        "openai-codex" => "Codex",
        "google" | "google-gemini-cli" => "Gemini",
        "xai" => "Grok",
        "github-copilot" => "Copilot",
        "deepseek" => "DeepSeek",
        "groq" => "Groq",
        "openrouter" => "OpenRouter",
        "mistral" => "Mistral",
        _ => provider,
    }
}

/// The store key: one row per provider and auth kind.
pub fn reading_key(provider: &str, auth: UsageAuth) -> String {
    format!("{}|{}", provider.to_lowercase(), auth.as_str())
}

/// A reading as shown at `now`.
pub fn provider_view(r: &UsageReading, now: f64) -> UsageProviderView {
    let windows: Vec<UsageWindowView> = r
        .usage
        .windows
        .iter()
        .map(|w| window_view(w, now))
        .collect();
    let mut peak: Option<(f64, &UsageWindowView)> = None;
    for w in &windows {
        if let Some(percent) = w.percent
            && peak.is_none_or(|(best, _)| percent > best)
        {
            peak = Some((percent, w));
        }
    }
    let mut level = windows.iter().map(|w| w.level).max().unwrap_or_default();
    // The overall verdict counts only until its own reset (or, unreported, while some window is
    // still current).
    let live = r
        .usage
        .status_resets_at
        .map_or_else(|| windows.iter().any(|w| !w.expired), |at| at > now);
    if live {
        level = level.max(verdict(r.usage.status.as_deref()));
    }
    UsageProviderView {
        key: reading_key(&r.provider, r.usage.auth),
        provider: r.provider.clone(),
        name: provider_name(&r.provider).to_owned(),
        auth: r.usage.auth,
        model: r.model.clone(),
        observed_at: r.observed_at,
        age_ms: (now - r.observed_at).max(0.0),
        stale: is_stale(r.observed_at, now),
        level,
        peak: peak.map(|(_, w)| w.clone()),
        windows,
    }
}

/// "Claude 82%", or "Claude not reported" when no window carries a current percent.
pub fn provider_bar_text(p: &UsageProviderView) -> String {
    match p.peak.as_ref().and_then(|w| w.percent) {
        Some(percent) => format!("{} {percent}%", p.name),
        None => format!("{} not reported", p.name),
    }
}

/// The status-bar text: the most-used providers, then "+N". Empty when there is nothing.
pub fn bar_text(view: &UsageMeterView) -> String {
    let head: Vec<String> = view
        .providers
        .iter()
        .take(BAR_PROVIDERS)
        .map(provider_bar_text)
        .collect();
    let head = head.join(" \u{b7} ");
    match view.providers.len().checked_sub(BAR_PROVIDERS) {
        Some(more) if more > 0 => format!("{head} +{more}"),
        _ => head,
    }
}

/// "in 2h 14m", "in 3d 4h", "in 45s"; "passed" for the past; "not reported" for None.
pub fn reset_in(resets_at: Option<f64>, now: f64) -> String {
    let Some(at) = resets_at else {
        return "not reported".to_owned();
    };
    let s = round((at - now) / 1000.0);
    if s <= 0.0 {
        return "passed".to_owned();
    }
    let d = (s / 86400.0).floor();
    let h = (s % 86400.0 / 3600.0).floor();
    let m = (s % 3600.0 / 60.0).floor();
    if d > 0.0 {
        format!("in {d}d {h}h")
    } else if h > 0.0 {
        format!("in {h}h {m}m")
    } else if m > 0.0 {
        format!("in {m}m")
    } else {
        format!("in {s}s")
    }
}

/// "just now", "4m ago", "2h ago", "3d ago".
pub fn seen_ago(age_ms: f64) -> String {
    let s = (age_ms / 1000.0).floor();
    if s < 60.0 {
        return "just now".to_owned();
    }
    let m = (s / 60.0).floor();
    if m < 60.0 {
        return format!("{m}m ago");
    }
    let h = (m / 60.0).floor();
    if h < 48.0 {
        format!("{h}h ago")
    } else {
        format!("{}d ago", (h / 24.0).floor())
    }
}

/// `^[a-z0-9][a-z0-9._-]{0,63}$`, ASCII case-insensitive.
fn is_provider_id(p: &str) -> bool {
    p.len() <= MAX_PROVIDER_LEN
        && p.starts_with(|c: char| c.is_ascii_alphanumeric())
        && p.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// The engine's readings, oldest first.
#[derive(Debug, Default)]
pub struct UsageMeterStore {
    readings: Vec<(String, UsageReading)>,
}

impl UsageMeterStore {
    /// Record one response's rate-limit headers from a `{provider, model, status, headers}` report.
    /// The route takes the agent token, so everything is re-validated: false, keeping nothing, when
    /// the provider id is invalid or no header is understood. The newest reading per provider and
    /// auth kind replaces the older one.
    pub fn record(&mut self, report: &Value, now: f64) -> bool {
        let provider = report
            .get("provider")
            .and_then(Value::as_str)
            .map_or("", js::trim);
        if !is_provider_id(provider) {
            return false;
        }
        let Some(usage) = report
            .get("headers")
            .and_then(|h| parse_usage_headers(h, now))
        else {
            return false;
        };
        let model = report
            .get("model")
            .and_then(Value::as_str)
            .map(js::trim)
            .filter(|m| !m.is_empty())
            .map(|m| js::head16(m, MAX_MODEL_LEN));
        let key = reading_key(provider, usage.auth);
        self.readings.retain(|(k, _)| *k != key);
        self.readings.push((
            key,
            UsageReading {
                usage,
                provider: provider.to_lowercase(),
                model,
                observed_at: now,
            },
        ));
        let excess = self.readings.len().saturating_sub(MAX_READINGS);
        self.readings.drain(..excess);
        true
    }

    /// Every provider, most used first (no percent sorts last), and the worst level among them.
    pub fn view(&self, now: f64) -> UsageMeterView {
        let mut providers: Vec<UsageProviderView> = self
            .readings
            .iter()
            .map(|(_, r)| provider_view(r, now))
            .collect();
        let percent =
            |p: &UsageProviderView| p.peak.as_ref().and_then(|w| w.percent).unwrap_or(-1.0);
        providers.sort_by(|a, b| {
            percent(b)
                .total_cmp(&percent(a))
                .then_with(|| b.observed_at.total_cmp(&a.observed_at))
        });
        let level = providers.iter().map(|p| p.level).max().unwrap_or_default();
        UsageMeterView { providers, level }
    }
}
