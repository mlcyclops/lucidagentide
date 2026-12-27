// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/eta_backtest.test.ts` (P-PROGRESS.4, ADR-0413): the replay scores honestly and the adopted
//! estimator beats the P-PROGRESS.1 baseline.

use lucid_features::eta_backtest::{BacktestScore, CHECKPOINTS, backtest, synthetic_turns};
use lucid_features::turn_progress::{
    NO_ESTIMATE, TurnEstimate, TurnSample, estimate_turn, typical_estimate,
};

fn turn(total_ms: f64) -> TurnSample {
    TurnSample {
        model: "m".into(),
        total_ms,
        scope: String::new(),
    }
}

#[test]
fn each_prediction_sees_only_the_turns_that_finished_before_it() {
    let mut seen = Vec::new();
    backtest(
        &[turn(10_000.0), turn(20_000.0), turn(30_000.0)],
        |i| {
            seen.push(i.history.len());
            NO_ESTIMATE
        },
        &[0.5],
    );
    assert_eq!(seen, [0, 1, 2]);
}

#[test]
fn a_checkpoint_without_a_number_is_a_miss_and_the_band_is_30_percent() {
    let turns = [turn(100_000.0)]; // 50 s really left
    let silent = backtest(&turns, |_| NO_ESTIMATE, &[0.5]);
    assert_eq!(
        silent,
        BacktestScore {
            points: 1,
            predicted: 0,
            median_abs_err_ms: None,
            within30: 0.0
        }
    );
    let says = |eta: f64| {
        let says = TurnEstimate {
            eta_ms: Some(eta),
            ..NO_ESTIMATE
        };
        backtest(&turns, |_| says, &[0.5])
    };
    assert_eq!(
        says(64_000.0),
        BacktestScore {
            points: 1,
            predicted: 1,
            median_abs_err_ms: Some(14_000.0),
            within30: 1.0
        }
    );
    assert_eq!(says(34_000.0).within30, 0.0);
}

#[test]
fn the_adopted_estimator_beats_the_baseline_on_the_synthetic_corpus() {
    let turns = synthetic_turns(413, 400);
    let base = backtest(&turns, typical_estimate, &CHECKPOINTS);
    let cur = backtest(&turns, estimate_turn, &CHECKPOINTS);
    // same history floors: the win is not from answering less
    assert_eq!(cur.predicted, base.predicted);
    assert!(cur.median_abs_err_ms.expect("errors") < base.median_abs_err_ms.expect("errors"));
    assert!(cur.within30 > base.within30);
}
