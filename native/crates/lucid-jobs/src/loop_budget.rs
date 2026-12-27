// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Per-loop spend accounting and the budget kill switch (port of `desktop/loop_budget.ts`).

use crate::js;

/// Running spend of one loop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoopSpend {
    /// Sum of each finished maker turn's peak cost.
    pub usd: f64,
    /// Peak context fill seen (not summed).
    pub peak_context_tokens: f64,
    /// Finished maker turns so far.
    pub turns: u32,
}

/// A loop that has spent nothing yet.
pub fn new_loop_spend() -> LoopSpend {
    LoopSpend {
        usd: 0.0,
        peak_context_tokens: 0.0,
        turns: 0,
    }
}

/// Fold a finished turn in; non-finite or non-positive inputs count as zero.
pub fn add_turn_spend(
    spend: &LoopSpend,
    turn_peak_usd: f64,
    turn_peak_context_tokens: f64,
) -> LoopSpend {
    let pos = |x: f64| if x.is_finite() && x > 0.0 { x } else { 0.0 };
    LoopSpend {
        usd: spend.usd + pos(turn_peak_usd),
        peak_context_tokens: js::max(spend.peak_context_tokens, pos(turn_peak_context_tokens)),
        turns: spend.turns.saturating_add(1),
    }
}

/// True once a positive cap is reached; a non-positive cap never trips.
pub fn over_budget(spent_usd: f64, cap_usd: f64) -> bool {
    cap_usd > 0.0 && spent_usd >= cap_usd
}

/// Finite, positive dollar amount rounded to cents; anything else is 0 (no cap).
pub fn normalize_budget(cap_usd: f64) -> f64 {
    if cap_usd.is_finite() && cap_usd > 0.0 {
        js::round(cap_usd * 100.0) / 100.0
    } else {
        0.0
    }
}

/// `normalize_budget(Number(s))`: trimmed decimal/exponent text plus 0x/0o/0b integers; empty is 0.
pub fn normalize_budget_str(s: &str) -> f64 {
    normalize_budget(js::string_to_number(s))
}
