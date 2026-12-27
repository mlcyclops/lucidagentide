//! Ports of `desktop/goal_verdict.test.ts` (`ts_`) plus characterization tests (`char_`).
use lucid_jobs::goal_verdict::{GoalVerdict, parse_goal_verdict};

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "test helper; a bool reads fine at these call sites"
)]
fn v(done: bool, reason: &str) -> GoalVerdict {
    GoalVerdict {
        done,
        reason: reason.to_string(),
    }
}

#[test]
fn ts_goal_verdict_strict_json_done_true() {
    assert_eq!(
        parse_goal_verdict(r#"{"done": true, "reason": "all tests pass"}"#),
        v(true, "all tests pass")
    );
}
#[test]
fn ts_goal_verdict_strict_json_done_false_embedded_in_prose() {
    assert!(!parse_goal_verdict(r#"Result: {"done": false, "reason": "2 tests failing"} ok"#).done);
}
#[test]
fn ts_goal_verdict_only_literal_true_counts_as_done() {
    assert!(!parse_goal_verdict(r#"{"done": "yes", "reason": "x"}"#).done);
    assert!(!parse_goal_verdict(r#"{"done": 1, "reason": "x"}"#).done);
}
#[test]
fn ts_goal_verdict_empty_reply_not_done() {
    assert!(!parse_goal_verdict("").done);
}
#[test]
fn ts_goal_verdict_whitespace_reply_not_done() {
    assert!(!parse_goal_verdict("   \n ").done);
}
#[test]
fn ts_goal_verdict_malformed_json_never_throws_not_done() {
    assert!(!parse_goal_verdict(r#"{"done": tru"#).done);
}
#[test]
fn ts_goal_verdict_rambling_with_no_verdict_not_done() {
    assert!(!parse_goal_verdict("I think it might be okay maybe?").done);
}
#[test]
fn ts_goal_verdict_clear_pass_language_done() {
    assert!(parse_goal_verdict("The command passed with exit code 0.").done);
}
#[test]
fn ts_goal_verdict_pass_and_fail_mentioned_not_done() {
    assert!(!parse_goal_verdict("Tests passed but lint failed.").done);
}
#[test]
fn ts_goal_verdict_non_zero_exit_not_done() {
    assert!(!parse_goal_verdict("It finished with exit code 1.").done);
}

#[test]
fn char_goal_verdict_empty_reply_reason_text() {
    assert_eq!(
        parse_goal_verdict(""),
        v(false, "checker returned nothing (treated as not done)")
    );
}
#[test]
fn char_goal_verdict_missing_and_null_reason_become_empty() {
    assert_eq!(parse_goal_verdict(r#"{"done": true}"#), v(true, ""));
    assert_eq!(
        parse_goal_verdict(r#"{"done": true, "reason": null}"#),
        v(true, "")
    );
}
#[test]
fn char_goal_verdict_non_string_reason_follows_js_string() {
    assert_eq!(
        parse_goal_verdict(r#"{"done": true, "reason": 42}"#).reason,
        "42"
    );
    assert_eq!(
        parse_goal_verdict(r#"{"done": true, "reason": true}"#).reason,
        "true"
    );
    assert_eq!(
        parse_goal_verdict(r#"{"done": true, "reason": [1,2,3]}"#).reason,
        "1,2,3"
    );
    // An object reason is unreachable: the match ends at the first `}`, so the JSON is cut and the heuristic runs.
    let obj = r#"{"done": true, "reason": {"a":1}}"#;
    assert_eq!(parse_goal_verdict(obj), v(false, obj));
}
#[test]
fn char_goal_verdict_reason_cut_at_240_utf16_units() {
    let long = "x".repeat(300);
    assert_eq!(
        parse_goal_verdict(&format!(r#"{{"done": true, "reason": "{long}"}}"#))
            .reason
            .len(),
        240
    );
    // 130 emoji are 260 UTF-16 units; 240 units keep exactly 120 of them.
    let emoji = "\u{1F600}".repeat(130);
    assert_eq!(
        parse_goal_verdict(&format!(r#"{{"done": true, "reason": "{emoji}"}}"#))
            .reason
            .chars()
            .count(),
        120
    );
}
#[test]
fn char_goal_verdict_nested_object_matches_innermost_brace() {
    assert!(parse_goal_verdict(r#"{"a":{"done":true}}"#).done);
}
#[test]
fn char_goal_verdict_regex_stops_at_first_closing_brace() {
    // `[\s\S]*?\}` is lazy: the match is cut inside the reason string, JSON.parse fails, heuristic runs: not done.
    assert!(!parse_goal_verdict(r#"{"done": true, "reason": "a}b"}"#).done);
}
#[test]
fn char_goal_verdict_word_boundary_is_ascii_only() {
    // JS \b treats an accented letter as a non-word char, so "passed" after it is a whole word.
    assert!(parse_goal_verdict("\u{e9}passed").done);
}
#[test]
fn char_goal_verdict_bare_done_is_not_positive() {
    assert!(!parse_goal_verdict("done").done);
}
#[test]
fn char_goal_verdict_heuristic_reason_is_trimmed_and_cut() {
    assert_eq!(
        parse_goal_verdict("  padded passed  "),
        v(true, "padded passed")
    );
}
#[test]
fn char_goal_verdict_lone_surrogate_keeps_explicit_false() {
    // JSON.parse accepts a lone surrogate escape (a cut emoji); the verdict must stay "not done".
    let r = parse_goal_verdict(r#"{"done": false, "reason": "2 of 3 checks passed \ud83d"}"#);
    assert_eq!(r, v(false, "2 of 3 checks passed \u{fffd}"));
    // A valid pair is untouched.
    let r = parse_goal_verdict(r#"{"done": true, "reason": "ok \ud83d\ude00"}"#);
    assert_eq!(r, v(true, "ok \u{1f600}"));
}

#[test]
fn char_goal_verdict_a_reply_that_cannot_be_held_is_not_done() {
    // JSON.parse reads it; the port cannot, and must not let the keyword guess say "passed".
    let r = parse_goal_verdict(
        r#"{"done": false, "score": 1e999, "reason": "tests passed, one missing"}"#,
    );
    assert_eq!(
        r,
        v(
            false,
            "checker reply could not be read (treated as not done)"
        )
    );
}
