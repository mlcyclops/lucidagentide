// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/sync_state.ts` (P-PWA-FOCUS.2): after a phone's screen was dark, where does the
//! unseen run begin in each conversation, and may the view jump there without asking.
//!
//! A conversation's stream is its prior turns followed by the live items; positions are indices into that.

use std::cmp::Ordering;

/// `SYNC_AUTO_WINDOW_MS`: an absence this short is a glance.
pub const SYNC_AUTO_WINDOW_MS: f64 = 60_000.0;

/// One conversation the phone tracks: the master session or a fleet lane.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct TargetProgress<'a> {
    /// "master" or a lane id.
    pub target: &'a str,
    /// Name in the summary line.
    pub label: &'a str,
    /// Stream length now.
    pub total: f64,
    /// Stream length the user looked at.
    pub seen: f64,
}

/// A conversation with unseen updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct TargetUnseen<'a> {
    /// "master" or a lane id.
    pub target: &'a str,
    /// Display name.
    pub label: &'a str,
    /// How many updates.
    pub count: u64,
    /// Stream index of the first one.
    pub first_unseen: u64,
}

/// What the phone owes the user.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct SyncPlan<'a> {
    /// The focused conversation first when it has any, then by descending count, then by label.
    pub unseen: Vec<TargetUnseen<'a>>,
    /// Sum of the counts.
    pub total_unseen: u64,
    /// Jump without asking.
    pub auto: bool,
    /// "3 updates in Stella", "12 updates in 2 conversations", or "".
    pub summary: String,
}

/// A stream length: a whole number from 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "floored and clamped to 0 first; the cast saturates above u64::MAX, far past any stream"
)]
fn length(n: f64) -> u64 {
    n.floor().max(0.0) as u64
}

/// `localeCompare` stand-in (not ICU): punctuation and space, then digits, then letters ignoring case;
/// lowercase first on a tie. Total, so equal only for equal strings.
fn label_order(a: &str, b: &str) -> Ordering {
    let class = |c: char| {
        let class = if c.is_alphabetic() {
            2
        } else {
            u8::from(c.is_numeric())
        };
        (class, c.to_lowercase().next().unwrap_or(c))
    };
    a.chars()
        .map(class)
        .cmp(b.chars().map(class))
        .then_with(|| {
            let upper = |c: char| c.is_uppercase();
            a.chars().map(upper).cmp(b.chars().map(upper))
        })
        .then_with(|| a.cmp(b))
}

/// `planSync`. Pass [`SYNC_AUTO_WINDOW_MS`] for the TS default window.
#[must_use]
pub fn plan_sync<'a>(
    targets: &[TargetProgress<'a>],
    focus: &str,
    away_ms: f64,
    auto_window_ms: f64,
) -> SyncPlan<'a> {
    // A clock that went backwards or was never sampled reads as no absence: auto-sync.
    let away = if away_ms.is_finite() && away_ms > 0.0 {
        away_ms
    } else {
        0.0
    };
    let window = if auto_window_ms.is_finite() {
        auto_window_ms
    } else {
        SYNC_AUTO_WINDOW_MS
    };
    let mut unseen: Vec<TargetUnseen<'a>> = targets
        .iter()
        .filter_map(|t| {
            // A replay can shrink a stream below what was seen: nothing new, never negative.
            let total = if t.total.is_finite() {
                length(t.total)
            } else {
                0
            };
            let seen = if t.seen.is_finite() {
                length(t.seen).min(total)
            } else {
                total
            };
            (seen < total).then(|| TargetUnseen {
                target: t.target,
                label: t.label,
                count: total - seen,
                first_unseen: seen,
            })
        })
        .collect();
    unseen.sort_by(|a, b| {
        (b.target == focus)
            .cmp(&(a.target == focus))
            .then_with(|| b.count.cmp(&a.count))
            .then_with(|| label_order(a.label, b.label))
    });
    let total_unseen = unseen
        .iter()
        .fold(0_u64, |sum, u| sum.saturating_add(u.count));
    let summary = match unseen.as_slice() {
        [] => String::new(),
        all => {
            let s = if total_unseen == 1 { "" } else { "s" };
            let place = match all {
                [one] => one.label.to_owned(),
                many => format!("{} conversations", many.len()),
            };
            format!("{total_unseen} update{s} in {place}")
        }
    };
    SyncPlan {
        unseen,
        total_unseen,
        auto: away <= window,
        summary,
    }
}
