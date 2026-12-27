// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Scores a turn estimator against turns that already happened (port of `desktop/eta_backtest.ts`,
//! P-PROGRESS.4, ADR-0413), so a change to the ETA is adopted on numbers.
//!
//! The turns are replayed in order into an empty history. At each checkpoint of a turn's real length the
//! estimator is asked for the time left, then the turn joins the history. A checkpoint with no
//! prediction counts as a miss.

use crate::turn_progress::{DurationHistory, EstimateInput, TurnEstimate, TurnSample};

/// Where in each past turn the estimator is asked, as fractions of its length.
pub const CHECKPOINTS: [f64; 4] = [0.1, 0.25, 0.5, 0.75];
/// A prediction this close to the real time left, relative to it, is a hit.
pub const HIT_BAND: f64 = 0.3;

/// How an estimator did.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct BacktestScore {
    /// Checkpoints asked.
    pub points: usize,
    /// Checkpoints answered with a number.
    pub predicted: usize,
    /// Median absolute error over the answered ones.
    pub median_abs_err_ms: Option<f64>,
    /// Share of all checkpoints within [`HIT_BAND`].
    pub within30: f64,
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a count of checkpoints"
)]
fn ratio(hits: usize, points: usize) -> f64 {
    if points == 0 {
        0.0
    } else {
        hits as f64 / points as f64
    }
}

/// Replays `turns` and scores `estimate`.
pub fn backtest(
    turns: &[TurnSample],
    mut estimate: impl FnMut(&EstimateInput<'_>) -> TurnEstimate,
    checkpoints: &[f64],
) -> BacktestScore {
    let mut history = DurationHistory::default();
    let mut errs = Vec::new();
    let (mut points, mut hits) = (0, 0);
    for t in turns {
        for f in checkpoints {
            let elapsed_ms = f * t.total_ms;
            let actual = t.total_ms - elapsed_ms;
            points += 1;
            let asked = EstimateInput {
                elapsed_ms,
                model: &t.model,
                scope: Some(&t.scope),
                history: &history,
            };
            let Some(left) = estimate(&asked).eta_ms else {
                continue;
            };
            let err = (left - actual).abs();
            errs.push(err);
            if err <= HIT_BAND * actual {
                hits += 1;
            }
        }
        history.add_turn(&t.model, t.total_ms, &t.scope);
    }
    errs.sort_by(f64::total_cmp);
    let mid = errs.len() / 2;
    let median_abs_err_ms = match (errs.len() % 2, errs.get(mid)) {
        (_, None) => None,
        (1, Some(at)) => Some(*at),
        (_, Some(at)) => errs.get(mid - 1).map(|below| f64::midpoint(*below, *at)),
    };
    BacktestScore {
        points,
        predicted: errs.len(),
        median_abs_err_ms,
        within30: ratio(hits, points),
    }
}

/// mulberry32, a value in 0..1.
fn rand(s: &mut u32) -> f64 {
    *s = s.wrapping_add(0x6d2b_79f5);
    let mut t = *s;
    t = (t ^ (t >> 15)).wrapping_mul(t | 1);
    t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 0x3d));
    f64::from(t ^ (t >> 14)) / 4_294_967_296.0
}

/// A deterministic stand-in for a machine's ledger: sessions mix quick answers with long runs, in
/// proportions that differ by session and model. Same seed, same corpus.
#[must_use]
pub fn synthetic_turns(seed: u32, n: usize) -> Vec<TurnSample> {
    const SESSIONS: [(&str, &str, f64, f64); 3] = [
        ("s-chat", "model-a", 0.25, 150_000.0),
        ("s-build", "model-a", 0.7, 450_000.0),
        ("s-mixed", "model-b", 0.45, 300_000.0),
    ];
    let mut s = seed;
    (0..n)
        .map(|_| {
            let pick = rand(&mut s) * 3.0;
            let [chat, build, mixed] = SESSIONS;
            let (scope, model, long_share, long_ms) = if pick < 1.0 {
                chat
            } else if pick < 2.0 {
                build
            } else {
                mixed
            };
            let median = if rand(&mut s) < long_share {
                long_ms
            } else {
                20_000.0
            };
            let radius = (-2.0 * (1.0 - rand(&mut s)).ln()).sqrt();
            let normal = radius * (std::f64::consts::TAU * rand(&mut s)).cos();
            TurnSample {
                model: model.to_owned(),
                scope: scope.to_owned(),
                total_ms: (median * (0.5 * normal).exp()).round().max(1_000.0),
            }
        })
        .collect()
}
