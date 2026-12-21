// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Rough token and dollar estimate for a /goal loop (port of desktop/loop_estimate.ts).

use crate::js;

pub const MAKER_IN_PER_ITER: u64 = 7_000;
pub const MAKER_OUT_PER_ITER: u64 = 2_000;
pub const CHECKER_IN_PER_ITER: u64 = 1_200;
pub const CHECKER_OUT_PER_ITER: u64 = 300;
pub const MAKER_TOKENS_PER_ITER: u64 = MAKER_IN_PER_ITER + MAKER_OUT_PER_ITER;
pub const CHECKER_TOKENS_PER_ITER: u64 = CHECKER_IN_PER_ITER + CHECKER_OUT_PER_ITER;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopEstimate {
    pub iters: u32,
    pub maker: u64,
    pub checker: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Price {
    pub in_per_m: f64,
    pub out_per_m: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoopCost {
    pub iters: u32,
    pub net: f64,
    pub full: f64,
    pub savings: f64,
    pub cache_rate: f64,
}

/// `Math.min(20, Math.max(1, Math.floor(x) || 1))`.
fn clamp_iters(max_iters: f64) -> u32 {
    let f = max_iters.floor();
    let f = if f == 0.0 || f.is_nan() { 1.0 } else { f };
    f.clamp(1.0, 20.0) as u32
}

pub fn estimate_goal_tokens(max_iters: f64) -> LoopEstimate {
    let iters = clamp_iters(max_iters);
    let maker = iters as u64 * MAKER_TOKENS_PER_ITER;
    let checker = iters as u64 * CHECKER_TOKENS_PER_ITER;
    LoopEstimate {
        iters,
        maker,
        checker,
        total: maker + checker,
    }
}

fn piece_cost(in_tok: u64, out_tok: u64, price: Price, cache_rate: f64) -> (f64, f64) {
    let (in_tok, out_tok) = (in_tok as f64, out_tok as f64);
    let cached = in_tok * cache_rate;
    let fresh = in_tok - cached;
    let net =
        (fresh * price.in_per_m + cached * price.in_per_m * 0.1 + out_tok * price.out_per_m) / 1e6;
    let full = (in_tok * price.in_per_m + out_tok * price.out_per_m) / 1e6;
    (net, full)
}

/// A NaN `cache_rate` propagates like JS `Math.min/max`.
pub fn estimate_goal_cost(
    max_iters: f64,
    maker: Price,
    checker: Price,
    cache_rate: f64,
) -> LoopCost {
    let iters = clamp_iters(max_iters);
    let rate = js::min(1.0, js::max(0.0, cache_rate));
    let m = piece_cost(MAKER_IN_PER_ITER, MAKER_OUT_PER_ITER, maker, rate);
    let c = piece_cost(CHECKER_IN_PER_ITER, CHECKER_OUT_PER_ITER, checker, rate);
    let net = (m.0 + c.0) * iters as f64;
    let full = (m.1 + c.1) * iters as f64;
    LoopCost {
        iters,
        net,
        full,
        savings: full - net,
        cache_rate: rate,
    }
}

/// Whole cents, "$0.00".
pub fn format_usd(n: f64) -> String {
    format!("${}", js::to_fixed(js::round(n * 100.0) / 100.0 + 0.0, 2))
}

fn trim_point_zero(s: String) -> String {
    s.strip_suffix(".0").map(str::to_owned).unwrap_or(s)
}

/// 1500 -> "1.5k", 21000 -> "21k", 1_200_000 -> "1.2M".
pub fn format_tokens(n: f64) -> String {
    if n >= 1_000_000.0 {
        format!("{}M", trim_point_zero(js::to_fixed(n / 1_000_000.0, 1)))
    } else if n >= 10_000.0 {
        format!("{}k", js::number_to_string(js::round(n / 1_000.0)))
    } else if n >= 1_000.0 {
        format!("{}k", trim_point_zero(js::to_fixed(n / 1_000.0, 1)))
    } else {
        js::number_to_string(n)
    }
}
