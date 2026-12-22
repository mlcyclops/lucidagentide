//! Ports of `desktop/loop_budget.test.ts` (`ts_`) plus characterization tests (`char_`).
use lucid_jobs::loop_budget::*;

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-10, "{a} vs {b}");
}

#[test]
fn ts_loop_budget_add_turn_spend_sums_per_turn_peak_cost_and_counts_turns() {
    let mut s = new_loop_spend();
    s = add_turn_spend(&s, 0.02, 1200.0);
    s = add_turn_spend(&s, 0.05, 3400.0);
    close(s.usd, 0.07);
    assert_eq!(s.turns, 2);
}
#[test]
fn ts_loop_budget_add_turn_spend_context_tokens_are_a_peak_never_summed() {
    let mut s = new_loop_spend();
    s = add_turn_spend(&s, 0.01, 5000.0);
    s = add_turn_spend(&s, 0.01, 9000.0);
    s = add_turn_spend(&s, 0.01, 7000.0);
    assert_eq!(s.peak_context_tokens, 9000.0);
}
#[test]
fn ts_loop_budget_add_turn_spend_non_finite_or_negative_usage_folds_in_as_zero() {
    let mut s = new_loop_spend();
    s = add_turn_spend(&s, f64::NAN, -100.0);
    s = add_turn_spend(&s, -0.5, f64::INFINITY);
    assert_eq!(s.usd, 0.0);
    assert_eq!(s.peak_context_tokens, 0.0);
    assert_eq!(s.turns, 2);
}
#[test]
fn ts_loop_budget_add_turn_spend_is_pure() {
    let a = new_loop_spend();
    let b = add_turn_spend(&a, 0.03, 100.0);
    assert_eq!(a.usd, 0.0);
    close(b.usd, 0.03);
}
#[test]
fn ts_loop_budget_over_budget_trips_at_or_above_a_positive_cap() {
    assert!(!over_budget(0.49, 0.5));
    assert!(over_budget(0.5, 0.5));
    assert!(over_budget(0.51, 0.5));
}
#[test]
fn ts_loop_budget_over_budget_non_positive_cap_never_trips() {
    assert!(!over_budget(9999.0, 0.0));
    assert!(!over_budget(9999.0, -1.0));
}
#[test]
fn ts_loop_budget_normalize_budget_accepts_positive_amount_rounds_to_cents() {
    assert_eq!(normalize_budget(2.5), 2.5);
    assert_eq!(normalize_budget_str("1.239"), 1.24);
}
#[test]
fn ts_loop_budget_normalize_budget_zero_negative_junk_is_zero() {
    assert_eq!(normalize_budget(0.0), 0.0);
    assert_eq!(normalize_budget(-3.0), 0.0);
    assert_eq!(normalize_budget_str("abc"), 0.0);
    // TS `undefined` (Number(undefined) is NaN) has no Rust type; its f64 equivalent is NaN.
    assert_eq!(normalize_budget(f64::NAN), 0.0);
}

#[test]
fn char_loop_budget_new_loop_spend_is_zeroed() {
    assert_eq!(
        new_loop_spend(),
        LoopSpend {
            usd: 0.0,
            peak_context_tokens: 0.0,
            turns: 0
        }
    );
}
#[test]
fn char_loop_budget_nan_cap_or_spend_never_trips() {
    assert!(!over_budget(1.0, f64::NAN));
    assert!(!over_budget(f64::NAN, 1.0));
}
#[test]
fn char_loop_budget_infinite_cap_is_positive_and_never_reached_by_finite_spend() {
    assert!(!over_budget(1e300, f64::INFINITY));
    assert!(over_budget(f64::INFINITY, f64::INFINITY));
}
#[test]
fn char_loop_budget_normalize_non_finite_is_zero() {
    assert_eq!(normalize_budget(f64::INFINITY), 0.0);
    assert_eq!(normalize_budget(f64::NEG_INFINITY), 0.0);
}
#[test]
fn char_loop_budget_normalize_str_is_number_coercion_of_trimmed_text() {
    assert_eq!(normalize_budget_str(""), 0.0);
    assert_eq!(normalize_budget_str("   "), 0.0);
    assert_eq!(normalize_budget_str(" 2.5 "), 2.5);
    assert_eq!(normalize_budget_str("1e2"), 100.0);
    assert_eq!(normalize_budget_str(".5"), 0.5);
    assert_eq!(normalize_budget_str("5."), 5.0);
    assert_eq!(normalize_budget_str("+3"), 3.0);
    assert_eq!(normalize_budget_str("1_0"), 0.0);
    assert_eq!(normalize_budget_str("Infinity"), 0.0);
}
#[test]
fn char_loop_budget_tiny_amount_rounds_to_zero_cap() {
    assert_eq!(normalize_budget(0.004), 0.0);
}
