// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/update_progress.ts: weighted update progress bar with an ETA (clock injected, as in TS).

use crate::js::{js_max, js_min, js_number_to_string, js_round};
use serde::Serialize;

/// Stage of an update, in the order the bar fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum UpdatePhase {
    /// Downloading the update payload.
    Download,
    /// Verifying the downloaded payload.
    Verify,
    /// Installed and ready to restart.
    Ready,
}

/// Relative share of the bar each phase takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weights {
    /// Weight of the download phase.
    pub download: f64,
    /// Weight of the verify phase.
    pub verify: f64,
    /// Weight of the ready phase.
    pub ready: f64,
}

/// What the UI shows after a progress report.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressView {
    /// The phase that was reported.
    pub phase: UpdatePhase,
    /// Overall fill, 0..=1, never moving backwards.
    pub fraction: f64,
    /// Estimated milliseconds remaining, once the estimate is trusted.
    pub eta_ms: Option<f64>,
    /// Human text for `eta_ms`.
    pub eta: Option<String>,
}

const ORDER: [UpdatePhase; 3] = [
    UpdatePhase::Download,
    UpdatePhase::Verify,
    UpdatePhase::Ready,
];
const SAMPLE_MS: f64 = 1000.0;
const GATE_MS: f64 = 5000.0;
const GATE_SAMPLES: u32 = 3;
const ALPHA: f64 = 0.3;
/// At or above this share of CPU time busy, the estimate takes the slower rate.
const BUSY: f64 = 0.75;

/// Tracks a monotonic progress fraction and a smoothed rate for the ETA.
#[derive(Debug)]
pub struct UpdateProgress {
    weights: [f64; 3],
    fraction: f64,
    last: Option<(f64, f64)>, // (t, units)
    samples: u32,
    latest: f64,
    ewma: f64,
    start_ms: f64,
}

const fn idx(p: UpdatePhase) -> usize {
    match p {
        UpdatePhase::Download => 0,
        UpdatePhase::Verify => 1,
        UpdatePhase::Ready => 2,
    }
}

impl UpdateProgress {
    /// Starts tracking with initial phase weights at clock time `start_ms`.
    pub fn new(weights: Weights, start_ms: f64) -> Self {
        Self {
            weights: [weights.download, weights.verify, weights.ready],
            fraction: 0.0,
            last: None,
            samples: 0,
            latest: 0.0,
            ewma: 0.0,
            start_ms,
        }
    }

    /// TS default cpuBusy = 0 becomes an explicit argument.
    pub fn report(
        &mut self,
        phase: UpdatePhase,
        done: f64,
        total: f64,
        now_ms: f64,
        cpu_busy: f64,
    ) -> ProgressView {
        if total > 0.0 {
            self.weights[idx(phase)] = total;
        }
        let sum: f64 = ORDER.iter().fold(0.0, |n, p| n + self.weights[idx(*p)]);
        let mut computed = 1.0;
        if phase != UpdatePhase::Ready && sum > 0.0 {
            let before: f64 = ORDER[..idx(phase)]
                .iter()
                .fold(0.0, |n, p| n + self.weights[idx(*p)]);
            computed = (before + js_min(js_max(done, 0.0), self.weights[idx(phase)])) / sum;
        }
        self.fraction = js_min(1.0, js_max(self.fraction, computed));

        // Rate samples count the bar's own units, so a restart reads as no progress, never as negative progress.
        let units = self.fraction * sum;
        match self.last {
            None => self.last = Some((now_ms, units)),
            Some((t, u)) if now_ms - t >= SAMPLE_MS => {
                let rate = js_max(0.0, units - u) / (now_ms - t);
                self.ewma = if self.samples > 0 {
                    ALPHA * rate + (1.0 - ALPHA) * self.ewma
                } else {
                    rate
                };
                self.latest = rate;
                self.samples += 1;
                self.last = Some((now_ms, units));
            }
            _ => {}
        }

        let mut eta_ms = None;
        if self.fraction < 1.0 && now_ms - self.start_ms >= GATE_MS && self.samples >= GATE_SAMPLES
        {
            let rate = if cpu_busy >= BUSY {
                js_min(self.latest, self.ewma)
            } else {
                self.ewma
            };
            if rate > 0.0 {
                eta_ms = Some(((1.0 - self.fraction) * sum) / rate);
            }
        }
        ProgressView {
            phase,
            fraction: self.fraction,
            eta_ms,
            eta: eta_ms.map(eta_text),
        }
    }
}

/// "under a minute" below `60_000` ms, else "about N min" (JS Math.round).
pub fn eta_text(ms: f64) -> String {
    if ms < 60_000.0 {
        "under a minute".to_string()
    } else {
        format!("about {} min", js_number_to_string(js_round(ms / 60_000.0)))
    }
}

/// Cumulative CPU time counters for one CPU, as from `os.cpus()`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CpuTimes {
    /// Time in user mode.
    pub user: f64,
    /// Time in niced user mode.
    pub nice: f64,
    /// Time in kernel mode.
    pub sys: f64,
    /// Idle time.
    pub idle: f64,
    /// Time servicing interrupts.
    pub irq: f64,
}

/// Mean busy share across the next-list's CPUs, 0..=1; a CPU missing from prev counts 0 busy but still divides.
#[expect(
    clippy::cast_precision_loss,
    clippy::as_conversions,
    reason = "JS parity: array length as a Number; CPU counts are far below 2^52"
)]
pub fn cpu_busy(prev: &[CpuTimes], next: &[CpuTimes]) -> f64 {
    if next.is_empty() {
        return 0.0;
    }
    let mut sum = 0.0;
    for (c, p) in next.iter().zip(prev) {
        let total =
            c.user + c.nice + c.sys + c.idle + c.irq - (p.user + p.nice + p.sys + p.idle + p.irq);
        if total > 0.0 {
            sum += 1.0 - (c.idle - p.idle) / total;
        }
    }
    js_min(1.0, js_max(0.0, sum / next.len() as f64))
}
