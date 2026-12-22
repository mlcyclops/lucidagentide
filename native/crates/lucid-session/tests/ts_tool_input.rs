//! `BigInt` and cyclic rawInput cases cannot exist in `serde_json::Value` (see PORTING.md).
use lucid_session::tool_input::*;
use serde_json::json;

#[test]
fn ts_tool_input_a_shell_line_reads_as_itself_a_search_carries_its_scope() {
    assert_eq!(
        tool_input(
            &json!({"rawInput":{"command":" bun test ","i":"Running tests"}}),
            TOOL_INPUT_CAP
        )
        .as_deref(),
        Some("bun test")
    );
    assert_eq!(
        tool_input(
            &json!({"rawInput":{"pattern":"TODO","paths":["src","test"]}}),
            TOOL_INPUT_CAP
        )
        .as_deref(),
        Some("TODO\n  in: src, test")
    );
    assert_eq!(
        tool_input(
            &json!({"rawInput":{"pattern":"TODO","path":"src"}}),
            TOOL_INPUT_CAP
        )
        .as_deref(),
        Some("TODO\n  in: src")
    );
}

#[test]
fn ts_tool_input_code_bearing_keys_are_stripped_and_an_all_code_call_shows_nothing() {
    let a = tool_input(
        &json!({"rawInput":{"path":"a.ts","content":"x".repeat(100)}}),
        TOOL_INPUT_CAP,
    );
    assert_eq!(
        a,
        Some(serde_json::to_string_pretty(&json!({"path":"a.ts"})).unwrap())
    );
    assert_eq!(
        tool_input(
            &json!({"rawInput":{"content":"x","edits":[{"old_text":"a","new_text":"b"}]}}),
            TOOL_INPUT_CAP
        ),
        None
    );
}

#[test]
fn ts_tool_input_a_string_input_is_trimmed_and_capped() {
    assert_eq!(
        tool_input(&json!({"input":"  x  "}), TOOL_INPUT_CAP).as_deref(),
        Some("x")
    );
    let r = tool_input(
        &json!({"rawInput":"y".repeat(TOOL_INPUT_CAP + 10)}),
        TOOL_INPUT_CAP,
    )
    .unwrap();
    assert_eq!(r.chars().count(), TOOL_INPUT_CAP);
    assert_eq!(tool_input(&json!({"rawInput":"   "}), TOOL_INPUT_CAP), None);
}

#[test]
fn ts_tool_input_a_large_integer_serializes_as_a_number() {
    // TS serializes bigint as a string; a Value has no bigint, so the numeric path is checked instead.
    assert!(
        tool_input(&json!({"rawInput":{"n":10}}), TOOL_INPUT_CAP)
            .unwrap()
            .contains("\"n\": 10")
    );
}

#[test]
fn ts_tool_input_tool_intent_is_the_agents_i_phrase_trimmed_and_bounded_or_nothing() {
    assert_eq!(
        tool_intent(&json!({"rawInput":{"i":"  Reading model role settings "}})).as_deref(),
        Some("Reading model role settings")
    );
    assert_eq!(
        tool_intent(&json!({"rawInput":{"i":"x".repeat(300)}}))
            .unwrap()
            .chars()
            .count(),
        160
    );
    assert_eq!(tool_intent(&json!({"rawInput":{"command":"ls"}})), None);
    assert_eq!(tool_intent(&json!({"rawInput":"ls"})), None);
}

#[test]
fn lead_key_priority_and_blank_values_fall_through() {
    assert_eq!(
        tool_input(
            &json!({"rawInput":{"command":"  ","cmd":"b","query":"q"}}),
            100
        )
        .as_deref(),
        Some("b")
    );
    assert_eq!(
        tool_input(
            &json!({"rawInput":{"url":"http://x","expression":"1"}}),
            100
        )
        .as_deref(),
        Some("http://x")
    );
}

#[test]
fn null_empty_and_code_values_are_dropped_from_the_json_fallback() {
    let r = tool_input(
        &json!({"rawInput":{"a":null,"b":"","c":1,"oldText":"x"}}),
        100,
    )
    .unwrap();
    assert_eq!(r, serde_json::to_string_pretty(&json!({"c":1})).unwrap());
}

#[test]
fn scope_filters_non_string_paths_and_the_result_is_capped() {
    assert_eq!(
        tool_input(
            &json!({"rawInput":{"pattern":"p","paths":["a",3,"b"]}}),
            100
        )
        .as_deref(),
        Some("p\n  in: a, b")
    );
    assert_eq!(
        tool_input(&json!({"rawInput":{"command":"abcdefghij"}}), 4).as_deref(),
        Some("abcd")
    );
}

#[test]
fn non_object_inputs_are_nothing() {
    for v in [
        json!({}),
        json!({"rawInput":null}),
        json!({"rawInput":5}),
        json!({"rawInput":true}),
    ] {
        assert_eq!(tool_input(&v, 100), None, "{v}");
    }
}
