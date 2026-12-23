// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_features::eta_backtest::{BacktestScore, CHECKPOINTS, backtest, synthetic_turns};
use lucid_features::turn_progress::{estimate_turn, typical_estimate};
use serde_json::{Value, json};

use crate::check;

/// A whole number prints as `JSON.stringify` prints it.
fn n(x: f64) -> Value {
    if x.fract() == 0.0 {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "test values are small integers"
        )]
        let i = x as i64;
        json!(i)
    } else {
        json!(x)
    }
}

fn score(b: BacktestScore) -> Value {
    json!({
        "points": b.points,
        "predicted": b.predicted,
        "medianAbsErrMs": b.median_abs_err_ms.map(n),
        "within30": n(b.within30),
    })
}

pub(crate) fn run(m: &Value) {
    check(m, "synthetic", |i| {
        let seed = u32::try_from(i[0].as_u64().expect("seed")).expect("seed");
        let count = usize::try_from(i[1].as_u64().expect("n")).expect("n");
        let turns = synthetic_turns(seed, count);
        let corpus: Vec<Value> = turns
            .iter()
            .map(|t| json!({ "model": t.model, "totalMs": n(t.total_ms), "scope": t.scope }))
            .collect();
        json!({
            "turns": corpus,
            "typical": score(backtest(&turns, typical_estimate, &CHECKPOINTS)),
            "current": score(backtest(&turns, estimate_turn, &CHECKPOINTS)),
        })
    });
}
