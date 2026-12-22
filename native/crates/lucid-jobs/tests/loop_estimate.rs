//! Ports of `desktop/loop_estimate.test.ts` (`ts_`) plus characterization tests (`char_`).
use lucid_jobs::loop_estimate::*;

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 5e-7, "{a} vs {b}");
}
const FLAT: Price = Price {
    in_per_m: 10.0,
    out_per_m: 10.0,
};

#[test]
fn ts_loop_estimate_estimate_goal_tokens_scales_linearly() {
    let e = estimate_goal_tokens(6.0);
    assert_eq!(e.iters, 6);
    assert_eq!(e.maker, 6 * MAKER_TOKENS_PER_ITER);
    assert_eq!(e.checker, 6 * CHECKER_TOKENS_PER_ITER);
    assert_eq!(
        e.total,
        6 * (MAKER_TOKENS_PER_ITER + CHECKER_TOKENS_PER_ITER)
    );
}
#[test]
fn ts_loop_estimate_estimate_goal_tokens_clamps_to_1_through_20() {
    assert_eq!(estimate_goal_tokens(0.0).iters, 1);
    assert_eq!(estimate_goal_tokens(99.0).iters, 20);
    assert_eq!(estimate_goal_tokens(f64::NAN).iters, 1);
}
#[test]
fn ts_loop_estimate_format_tokens_compact_human_form() {
    assert_eq!(format_tokens(900.0), "900");
    assert_eq!(format_tokens(1_500.0), "1.5k");
    assert_eq!(format_tokens(21_000.0), "21k");
    assert_eq!(format_tokens(63_000.0), "63k");
    assert_eq!(format_tokens(1_200_000.0), "1.2M");
}
#[test]
fn ts_loop_estimate_estimate_goal_cost_no_cache_net_equals_full() {
    let c = estimate_goal_cost(1.0, FLAT, FLAT, 0.0);
    close(c.net, 0.105);
    close(c.full, 0.105);
    assert_eq!(c.savings, 0.0);
}
#[test]
fn ts_loop_estimate_estimate_goal_cost_cache_discounts_input_only() {
    let c = estimate_goal_cost(1.0, FLAT, FLAT, 1.0);
    close(c.net, 0.0312);
    close(c.full, 0.105);
    close(c.savings, 0.0738);
}
#[test]
fn ts_loop_estimate_estimate_goal_cost_scales_with_iterations_and_clamps() {
    let a = estimate_goal_cost(6.0, FLAT, FLAT, 0.0);
    let b = estimate_goal_cost(1.0, FLAT, FLAT, 0.0);
    close(a.net, b.net * 6.0);
    assert_eq!(estimate_goal_cost(99.0, FLAT, FLAT, 0.0).iters, 20);
}
#[test]
fn ts_loop_estimate_format_usd_rounds_to_whole_cents() {
    assert_eq!(format_usd(0.0), "$0.00");
    assert_eq!(format_usd(0.426), "$0.43");
    assert_eq!(format_usd(12.3), "$12.30");
}

#[test]
fn char_loop_estimate_constants() {
    assert_eq!(
        (
            MAKER_IN_PER_ITER,
            MAKER_OUT_PER_ITER,
            CHECKER_IN_PER_ITER,
            CHECKER_OUT_PER_ITER
        ),
        (7_000, 2_000, 1_200, 300)
    );
    assert_eq!(
        (MAKER_TOKENS_PER_ITER, CHECKER_TOKENS_PER_ITER),
        (9_000, 1_500)
    );
}
#[test]
fn char_loop_estimate_iters_floor_and_non_finite() {
    assert_eq!(estimate_goal_tokens(2.9).iters, 2);
    assert_eq!(estimate_goal_tokens(0.9).iters, 1); // floor 0 is falsy, becomes 1
    assert_eq!(estimate_goal_tokens(-5.0).iters, 1);
    assert_eq!(estimate_goal_tokens(f64::INFINITY).iters, 20);
    assert_eq!(estimate_goal_tokens(f64::NEG_INFINITY).iters, 1);
}
#[test]
fn char_loop_estimate_cache_rate_clamped_and_nan_propagates() {
    assert_eq!(estimate_goal_cost(3.0, FLAT, FLAT, 2.0).cache_rate, 1.0);
    assert_eq!(estimate_goal_cost(3.0, FLAT, FLAT, -1.0).cache_rate, 0.0);
    let c = estimate_goal_cost(3.0, FLAT, FLAT, f64::NAN);
    assert!(c.cache_rate.is_nan() && c.net.is_nan() && c.savings.is_nan());
    assert!(!c.full.is_nan());
}
#[test]
fn char_loop_estimate_format_tokens_boundaries() {
    assert_eq!(format_tokens(999.5), "999.5");
    assert_eq!(format_tokens(1_000.0), "1k");
    assert_eq!(format_tokens(9_999.0), "10k");
    assert_eq!(format_tokens(999_999.0), "1000k");
    assert_eq!(format_tokens(1_000_000.0), "1M");
    assert_eq!(format_tokens(f64::NAN), "NaN");
    assert_eq!(format_tokens(-0.0), "0");
}
#[test]
fn char_loop_estimate_format_usd_js_edges() {
    assert_eq!(format_usd(-0.004), "$0.00"); // JS: Math.round(-0.4) is -0, toFixed gives "0.00"
    assert_eq!(format_usd(f64::NAN), "$NaN");
    assert_eq!(format_usd(f64::INFINITY), "$Infinity");
    assert_eq!(format_usd(0.005), "$0.01");
}
