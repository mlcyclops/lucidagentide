//! Tests ported from the TS `tool_failure` suite.
use lucid_session::tool_failure::*;
use serde_json::json;

#[test]
fn ts_tool_failure_failed_status_reports_the_tool_ran_and_errored() {
    let f = tool_failure_reason(&json!({"status":"failed"}));
    assert!(f.did_run);
    assert_eq!(f.reason, "tool failed");
}

#[test]
fn ts_tool_failure_rejected_status_reports_the_tool_did_not_run() {
    let f = tool_failure_reason(&json!({"status":"rejected"}));
    assert!(!f.did_run);
    assert_eq!(f.reason, "tool did not run");
    assert!(!f.reason.contains("rejected") && !f.reason.contains("denied"));
}

#[test]
fn ts_tool_failure_an_unknown_or_absent_status_is_treated_as_did_not_run() {
    assert!(!tool_failure_reason(&json!({})).did_run);
    assert_eq!(
        tool_failure_reason(&json!({"status":"whatever"})).reason,
        "tool did not run"
    );
}

#[test]
fn ts_tool_failure_message_content_with_direct_text() {
    assert_eq!(
        tool_failure_message(
            &json!({"content":[{"type":"text","text":"no such tool: browser_open"}]})
        ),
        "no such tool: browser_open"
    );
}

#[test]
fn ts_tool_failure_message_content_with_nested_content_text() {
    assert_eq!(
        tool_failure_message(
            &json!({"content":[{"type":"content","content":{"type":"text","text":"ENOENT: missing file"}}]})
        ),
        "ENOENT: missing file"
    );
}

#[test]
fn ts_tool_failure_message_raw_output_string_and_raw_output_error() {
    assert_eq!(tool_failure_message(&json!({"rawOutput":"boom"})), "boom");
    assert_eq!(
        tool_failure_message(&json!({"rawOutput":{"error":"exit code 1"}})),
        "exit code 1"
    );
}

#[test]
fn ts_tool_failure_message_top_level_message_and_error_fields() {
    assert_eq!(
        tool_failure_message(&json!({"message":"tool not enabled"})),
        "tool not enabled"
    );
    assert_eq!(
        tool_failure_message(&json!({"error":"unsupported"})),
        "unsupported"
    );
}

#[test]
fn ts_tool_failure_message_whitespace_is_collapsed_and_capped_at_160() {
    assert_eq!(
        tool_failure_message(&json!({"message":"a\n\n  b\t c"})),
        "a b c"
    );
    assert_eq!(
        tool_failure_message(&json!({"message":"x".repeat(500)}))
            .chars()
            .count(),
        160
    );
}

#[test]
fn ts_tool_failure_message_nothing_to_show_is_empty() {
    assert_eq!(tool_failure_message(&json!({"status":"rejected"})), "");
}

#[test]
fn ts_tool_failure_command_raw_input_command_wins_over_the_title() {
    assert_eq!(
        tool_failure_command(
            &json!({"rawInput":{"command":"make demo"},"title":"$ something-else"})
        ),
        "make demo"
    );
}

#[test]
fn ts_tool_failure_command_falls_back_through_the_exec_key_set() {
    assert_eq!(
        tool_failure_command(&json!({"rawInput":{"script":"pip install requests"}})),
        "pip install requests"
    );
    assert_eq!(
        tool_failure_command(&json!({"input":{"code":"1 + 1"}})),
        "1 + 1"
    );
}

#[test]
fn ts_tool_failure_command_omp_dollar_title_is_used_bare() {
    assert_eq!(
        tool_failure_command(&json!({"title":"$ grep -n x Makefile"})),
        "grep -n x Makefile"
    );
}

#[test]
fn ts_tool_failure_command_a_non_exec_title_or_nothing_is_empty() {
    assert_eq!(
        tool_failure_command(&json!({"title":"Opening game in browser"})),
        ""
    );
    assert_eq!(tool_failure_command(&json!({})), "");
    assert_eq!(tool_failure_command(&json!(null)), "");
}

#[test]
fn ts_tool_failure_command_length_capped_at_400() {
    assert_eq!(
        tool_failure_command(&json!({"rawInput":{"command":"x".repeat(900)}}))
            .chars()
            .count(),
        400
    );
}

#[test]
fn ts_tool_failure_detail_preserves_line_structure() {
    assert_eq!(
        tool_failure_detail(&json!({"rawOutput":"error: not found\r\nexit code 127  "})),
        "error: not found\nexit code 127"
    );
}

#[test]
fn ts_tool_failure_detail_joins_multiple_sources_on_newlines() {
    assert_eq!(
        tool_failure_detail(
            &json!({"content":[{"type":"text","text":"line one"}],"message":"line two"})
        ),
        "line one\nline two"
    );
}

#[test]
fn ts_tool_failure_detail_caps_at_2000_and_returns_empty_when_nothing_attached() {
    assert_eq!(
        tool_failure_detail(&json!({"message":"y".repeat(5000)}))
            .chars()
            .count(),
        2000
    );
    assert_eq!(tool_failure_detail(&json!({"status":"rejected"})), "");
}

#[test]
fn ts_tool_failure_reason_a_failed_tool_with_a_message() {
    assert_eq!(
        tool_failure_reason(
            &json!({"status":"failed","content":[{"type":"text","text":"syntax error at line 3"}]})
        )
        .reason,
        "tool failed: syntax error at line 3"
    );
}

#[test]
fn ts_tool_failure_reason_a_did_not_run_tool_with_an_omp_message() {
    assert_eq!(
        tool_failure_reason(&json!({"status":"rejected","message":"no such tool"})).reason,
        "tool did not run: no such tool"
    );
}

#[test]
fn source_order_is_content_then_raw_output_then_message_error_reason() {
    let u =
        json!({"reason":"r","error":"e","message":"m","rawOutput":"o","content":[{"text":"c"}]});
    assert_eq!(tool_failure_message(&u), "c o m e r");
}

#[test]
fn non_object_content_entries_and_non_string_fields_are_skipped() {
    let u = json!({"content":[1,null,{"text":5},{"text":""}],"rawOutput":{"error":3},"message":7});
    assert_eq!(tool_failure_message(&u), "");
}

#[test]
fn unicode_whitespace_and_non_object_input() {
    assert_eq!(
        tool_failure_message(&json!({"message":"é  日本\u{3000}語"})),
        "é 日本 語"
    );
    assert_eq!(tool_failure_message(&json!("str")), "");
    assert!(!tool_failure_reason(&json!(null)).did_run);
}
