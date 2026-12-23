// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/fleet_resources.ts` (P-FLEET.L2): sustained-pressure lane admission.
//!
//! Lane count is unlimited and a spike is free; the only refusal is CPU or memory at or above 90%
//! continuously for 30 seconds. A UX guard, not a security gate: it fails OPEN. Readings come from
//! `lucid_base::system_profile::sample_system`; this module is the window arithmetic over them.

use lucid_base::system_profile::SystemSnapshot;
use serde::Serialize;

/// At or above this, on either metric, the machine is under load.
pub const FLEET_PRESSURE_PCT: u32 = 90;
/// How long pressure must hold, unbroken, before a new lane is refused.
pub const FLEET_SUSTAIN_MS: i64 = 30_000;
/// Ring-buffer cap.
pub const FLEET_HISTORY_MAX: usize = 240;

/// One machine reading. A `None` metric is "no evidence", never "fine" and never "hot".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct PressureSample {
    /// Epoch ms.
    pub at: i64,
    /// CPU busy percent.
    pub cpu_pct: Option<u32>,
    /// Used memory percent.
    pub mem_pct: Option<u32>,
}

/// Which metric of a reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum PressureMetric {
    /// `cpuPct`.
    Cpu,
    /// `memPct`.
    Mem,
}

impl PressureSample {
    fn metric(&self, metric: PressureMetric) -> Option<u32> {
        match metric {
            PressureMetric::Cpu => self.cpu_pct,
            PressureMetric::Mem => self.mem_pct,
        }
    }
}

/// Used memory as a percent of total, or `None` when the snapshot carried no memory evidence.
pub fn mem_pct_of(snap: &SystemSnapshot) -> Option<u32> {
    let total = u128::from(snap.mem_total_mb);
    let used = total.saturating_sub(u128::from(snap.mem_free_mb));
    // Rounds half up, as `Math.round` does; `checked_div` is `None` for an unknown total.
    (200 * used + total)
        .checked_div(2 * total)
        .and_then(|pct| u32::try_from(pct).ok())
}

/// A system snapshot as a timestamped pressure reading.
pub fn pressure_of(snap: &SystemSnapshot, at: i64) -> PressureSample {
    PressureSample {
        at,
        cpu_pct: snap.cpu_busy_pct,
        mem_pct: mem_pct_of(snap),
    }
}

/// Appends a reading and drops what the window can no longer need. Keeps twice the sustain window so
/// a streak that has just crossed the line still has its oldest hot sample to measure from. A clock
/// that jumps backward resets the history rather than inventing a streak.
pub fn push_sample(history: &mut Vec<PressureSample>, s: PressureSample) {
    let cutoff = s.at.saturating_sub(FLEET_SUSTAIN_MS * 2);
    history.retain(|h| h.at >= cutoff && h.at <= s.at);
    history.push(s);
    let excess = history.len().saturating_sub(FLEET_HISTORY_MAX);
    history.drain(..excess);
}

/// How long, unbroken and ending at the newest reading, this metric has been at or above the line.
/// 0 means not under sustained pressure: the latest reading is below the line or missing, or it is
/// the only hot one. A cool or unknown reading breaks the streak.
pub fn hot_ms(history: &[PressureSample], metric: PressureMetric) -> i64 {
    let hot = |s: &&PressureSample| s.metric(metric).is_some_and(|v| v >= FLEET_PRESSURE_PCT);
    let Some(newest) = history.last() else {
        return 0;
    };
    history
        .iter()
        .rev()
        .take_while(hot)
        .last()
        .map_or(0, |oldest| newest.at.saturating_sub(oldest.at).max(0))
}

/// May one more lane start, and the evidence for the answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct LaneAdmission {
    /// Whether the lane may start.
    pub ok: bool,
    /// The refusal, with the measured percent and duration.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Latest CPU evidence.
    pub cpu_pct: Option<u32>,
    /// Latest memory evidence.
    pub mem_pct: Option<u32>,
    /// Unbroken ms above the line.
    pub cpu_hot_ms: i64,
    /// Unbroken ms above the line.
    pub mem_hot_ms: i64,
    /// The line, so no caller hardcodes it.
    pub pressure_pct: u32,
    /// The window, so no caller hardcodes it.
    pub sustain_ms: i64,
}

/// `Math.round(ms / 1000)` for a non-negative duration.
fn secs(ms: i64) -> i64 {
    ms.saturating_add(500) / 1000
}

/// May one more lane start, given this pressure history? Lane count never enters the verdict.
pub fn lane_admission(history: &[PressureSample]) -> LaneAdmission {
    let newest = history.last();
    let mut admission = LaneAdmission {
        ok: true,
        reason: None,
        cpu_pct: newest.and_then(|s| s.cpu_pct),
        mem_pct: newest.and_then(|s| s.mem_pct),
        cpu_hot_ms: hot_ms(history, PressureMetric::Cpu),
        mem_hot_ms: hot_ms(history, PressureMetric::Mem),
        pressure_pct: FLEET_PRESSURE_PCT,
        sustain_ms: FLEET_SUSTAIN_MS,
    };
    let held = format!(
        "held {FLEET_PRESSURE_PCT}%+ for {}s",
        secs(FLEET_SUSTAIN_MS)
    );
    let refusal = |what: &str, pct: Option<u32>, hot: i64, advice: &str| {
        format!(
            "system {what} has been at {}% for {}s ({held} is not a burst) - {advice}",
            pct.unwrap_or(FLEET_PRESSURE_PCT),
            secs(hot)
        )
    };
    if admission.mem_hot_ms >= FLEET_SUSTAIN_MS {
        admission.reason = Some(refusal(
            "memory",
            admission.mem_pct,
            admission.mem_hot_ms,
            "stop an agent or close something before adding one",
        ));
    } else if admission.cpu_hot_ms >= FLEET_SUSTAIN_MS {
        admission.reason = Some(refusal(
            "CPU",
            admission.cpu_pct,
            admission.cpu_hot_ms,
            "let the current work drain before adding an agent",
        ));
    }
    admission.ok = admission.reason.is_none();
    admission
}
