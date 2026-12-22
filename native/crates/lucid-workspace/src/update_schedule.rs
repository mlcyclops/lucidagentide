// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/update_schedule.ts: when to check for, and prompt about, updates (clock injected, as in TS).

use crate::js::{js_number, js_sign};
use std::cmp::Ordering;

/// Minimum gap between timer-driven update checks (4 hours).
pub const CHECK_INTERVAL_MS: i64 = 4 * 3_600_000;
/// How long "Later" silences the update prompt (24 hours).
pub const SNOOZE_MS: i64 = 24 * 3_600_000;

/// What asked for an update check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CheckTrigger {
    /// App start.
    Launch,
    /// The periodic timer.
    Timer,
    /// Wake from sleep.
    Resume,
    /// The user asked.
    Manual,
}

/// How the user closed the update prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PromptChoice {
    /// Snooze the prompt.
    Later,
    /// Install now.
    Install,
    /// Close without snoozing.
    Dismiss,
}

struct Ver<'a> {
    core: Vec<f64>,
    pre: Vec<&'a str>,
}

fn split(v: &str) -> Ver<'_> {
    let v = v.strip_prefix('v').unwrap_or(v);
    let v = v.split('+').next().unwrap_or("");
    let (core, pre) = match v.split_once('-') {
        Some((c, p)) => (c, p),
        None => (v, ""),
    };
    let num = |n: &str| {
        let x = js_number(n);
        if x.is_nan() { 0.0 } else { x }
    };
    Ver {
        core: core.split('.').map(num).collect(),
        pre: if pre.is_empty() {
            vec![]
        } else {
            pre.split('.').collect()
        },
    }
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Semver-ish order: -1, 0 or 1. Mirrors the TS parsing quirks (see PORTING.md).
/// TS can also return NaN (two huge digit-only prerelease ids that overflow to
/// Infinity); that maps to 0 here, while `offer_pending` sees the raw NaN.
#[expect(
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "compare_raw yields only -1, 0, 1 or NaN, and NaN is handled first"
)]
pub fn compare_versions(a: &str, b: &str) -> i32 {
    let r = compare_raw(a, b);
    if r.is_nan() { 0 } else { r as i32 }
}

#[expect(
    clippy::many_single_char_names,
    reason = "mirrors the TS compare loop's names"
)]
fn compare_raw(a: &str, b: &str) -> f64 {
    let (x, y) = (split(a), split(b));
    for i in 0..x.core.len().max(y.core.len()) {
        let d = x.core.get(i).copied().unwrap_or(0.0) - y.core.get(i).copied().unwrap_or(0.0);
        if d != 0.0 && !d.is_nan() {
            return js_sign(d);
        }
    }
    if x.pre.is_empty() || y.pre.is_empty() {
        return match y.pre.len().cmp(&x.pre.len()) {
            Ordering::Less => -1.0,
            Ordering::Equal => 0.0,
            Ordering::Greater => 1.0,
        };
    }
    for i in 0..x.pre.len().max(y.pre.len()) {
        let (p, q) = (x.pre.get(i), y.pre.get(i));
        let (p, q) = match (p, q) {
            (Some(p), Some(q)) => (*p, *q),
            (p, _) => return if p.is_none() { -1.0 } else { 1.0 },
        };
        if p == q {
            continue;
        }
        let (pn, qn) = (is_digits(p), is_digits(q));
        if pn && qn {
            return js_sign(js_number(p) - js_number(q));
        }
        if pn != qn {
            return if pn { -1.0 } else { 1.0 };
        }
        return if p.encode_utf16().lt(q.encode_utf16()) {
            -1.0
        } else {
            1.0
        };
    }
    0.0
}

/// Update check and prompt state machine.
pub struct UpdateSchedule {
    now: Box<dyn Fn() -> i64>,
    checked_at: Option<i64>,
    pending: Option<String>,
    open: bool,
    downloading: bool,
    snoozed_until: i64,
}

impl std::fmt::Debug for UpdateSchedule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdateSchedule")
            .field("checked_at", &self.checked_at)
            .field("pending", &self.pending)
            .field("open", &self.open)
            .field("downloading", &self.downloading)
            .field("snoozed_until", &self.snoozed_until)
            .finish_non_exhaustive()
    }
}

impl UpdateSchedule {
    /// Creates a schedule reading time from `now` (ms).
    pub fn new(now: impl Fn() -> i64 + 'static) -> Self {
        Self {
            now: Box::new(now),
            checked_at: None,
            pending: None,
            open: false,
            downloading: false,
            snoozed_until: 0,
        }
    }
    /// Whether `trigger` should run a check now; only the timer is rate-limited.
    pub fn should_check(&self, trigger: CheckTrigger) -> bool {
        trigger != CheckTrigger::Timer
            || self
                .checked_at
                .is_none_or(|c| (self.now)() - c >= CHECK_INTERVAL_MS)
    }
    /// Records that a check just ran.
    pub fn note_checked(&mut self) {
        self.checked_at = Some((self.now)());
    }
    /// Milliseconds until the timer may check again; 0 if never checked.
    pub fn next_check_in_ms(&self) -> i64 {
        self.checked_at
            .map_or(0, |c| (CHECK_INTERVAL_MS - ((self.now)() - c)).max(0))
    }
    /// Stores `version` as pending if newer than the current one; returns whether it was stored.
    pub fn offer_pending(&mut self, version: &str) -> bool {
        if let Some(p) = &self.pending
            && compare_raw(version, p) <= 0.0
        {
            return false;
        }
        self.pending = Some(version.to_string());
        true
    }
    /// The newest offered version, if any.
    pub fn pending(&self) -> Option<&str> {
        self.pending.as_deref()
    }
    /// Whether the prompt may open; `manual` bypasses the snooze.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "mirrors the TS canPrompt(manual) signature"
    )]
    pub fn can_prompt(&self, manual: bool) -> bool {
        !self.open && !self.downloading && (manual || (self.now)() >= self.snoozed_until)
    }
    /// Marks the prompt as showing.
    pub fn prompt_opened(&mut self) {
        self.open = true;
    }
    /// Marks the prompt closed; `Later` snoozes it.
    pub fn prompt_closed(&mut self, choice: PromptChoice) {
        self.open = false;
        if choice == PromptChoice::Later {
            self.snoozed_until = (self.now)() + SNOOZE_MS;
        }
    }
    /// Marks a download in progress, which blocks the prompt.
    pub fn download_started(&mut self) {
        self.downloading = true;
    }
    /// Marks the download finished.
    pub fn download_ended(&mut self) {
        self.downloading = false;
    }
}
