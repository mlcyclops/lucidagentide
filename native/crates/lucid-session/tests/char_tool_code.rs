//! Characterization: `tool_code.ts` has no TS tests; these pin its current behavior.
use lucid_session::tool_code::*;
use serde_json::json;

fn id(p: &str) -> String {
    p.to_string()
}
#[expect(
    clippy::needless_pass_by_value,
    reason = "takes json! literals by value for terse call sites"
)]
fn tc(u: serde_json::Value) -> Option<ToolCode> {
    tool_code(&u, &id, TOOL_CODE_CAP)
}
fn p(s: &str) -> ToolCode {
    ToolCode {
        path: s.into(),
        ..Default::default()
    }
}

#[test]
fn no_raw_input_is_none() {
    assert_eq!(tc(json!({})), None);
    assert_eq!(tc(json!({"rawInput":"str"})), None);
    assert_eq!(tc(json!({"rawInput":null,"input":null})), None);
}

#[test]
fn input_is_the_fallback_for_raw_input() {
    assert_eq!(
        tc(json!({"input":{"path":"a","content":"x"}})),
        Some(ToolCode {
            content: Some("x".into()),
            ..p("a")
        })
    );
}

#[test]
fn content_write_uses_path_then_file_path_and_resolves() {
    let r = tool_code(
        &json!({"rawInput":{"file_path":"f.ts","content":"hi"}}),
        &|s| format!("/w/{s}"),
        100,
    );
    assert_eq!(
        r,
        Some(ToolCode {
            content: Some("hi".into()),
            ..p("/w/f.ts")
        })
    );
    assert_eq!(tc(json!({"rawInput":{"content":"hi"}})).unwrap().path, "");
}

#[test]
fn content_is_clipped_to_cap() {
    let r = tool_code(&json!({"rawInput":{"path":"a","content":"abcdef"}}), &id, 3).unwrap();
    assert_eq!(r.content.as_deref(), Some("abc"));
}

#[test]
fn replacement_pairs_in_all_three_spellings() {
    for (o, n) in [
        ("old_string", "new_string"),
        ("old_text", "new_text"),
        ("oldText", "newText"),
    ] {
        let r = tc(json!({"rawInput":{"path":"a", o:"x", n:"y"}})).unwrap();
        assert_eq!(
            (r.old_text.as_deref(), r.new_text.as_deref()),
            (Some("x"), Some("y")),
            "{o}"
        );
    }
    let r = tc(json!({"rawInput":{"path":"a","old_text":"x"}})).unwrap();
    assert_eq!(
        (r.old_text.as_deref(), r.new_text.as_deref()),
        (Some("x"), Some(""))
    );
}

#[test]
fn content_wins_over_replacement() {
    let r =
        tc(json!({"rawInput":{"path":"a","content":"c","old_text":"x","new_text":"y"}})).unwrap();
    assert_eq!(r.content.as_deref(), Some("c"));
    assert_eq!(r.old_text, None);
}

#[test]
fn single_create_edit_is_raw_content() {
    let r = tc(json!({"rawInput":{"path":"a","edits":[{"op":"create","diff":"line1\nline2\n"}]}}))
        .unwrap();
    assert_eq!(r.content.as_deref(), Some("line1\nline2\n"));
}

#[test]
fn edits_patches_join_and_create_rows_are_plus_prefixed() {
    let r = tc(json!({"rawInput":{"path":"a","edits":[
        {"op":"update","diff":"@@ -1 +1 @@\n-a\n+b"},
        {"op":"create","diff":"x\ny\n"},
        {"op":"update"}, 7, null
    ]}}))
    .unwrap();
    assert_eq!(r.patch.as_deref(), Some("@@ -1 +1 @@\n-a\n+b\n+x\n+y"));
}

#[test]
fn edits_without_diffs_fall_back_to_joined_replacements() {
    let r = tc(json!({"rawInput":{"path":"a","edits":[{"old_text":"a","new_text":"b"},{"oldText":"c","newText":"d"}]}})).unwrap();
    assert_eq!(
        (r.old_text.as_deref(), r.new_text.as_deref()),
        (Some("a\nc"), Some("b\nd"))
    );
}

#[test]
fn delete_rename_and_update_only_edits_keep_just_the_path() {
    assert_eq!(
        tc(json!({"rawInput":{"path":"a","edits":[{"op":"delete"}]}})),
        Some(p("a"))
    );
    assert_eq!(
        tc(json!({"rawInput":{"path":"a","edits":[{"rename":"b"}]}})),
        Some(p("a"))
    );
    assert_eq!(
        tc(json!({"rawInput":{"path":"a","edits":[{"op":"update"}]}})),
        Some(p("a"))
    );
    assert_eq!(
        tc(json!({"rawInput":{"path":"a","edits":[{"op":"noop"}]}})),
        None
    );
    assert_eq!(tc(json!({"rawInput":{"path":"a","edits":[]}})), None);
}

#[test]
fn patch_string_needs_edit_kind_or_title_or_a_begin_patch_envelope() {
    let patch = "*** Begin Patch\n*** Update File: a\n*** End Patch\n";
    assert_eq!(
        tc(json!({"kind":"edit","rawInput":{"path":"a","input":"zzz"}}))
            .unwrap()
            .patch
            .as_deref(),
        Some("zzz")
    );
    assert_eq!(
        tc(json!({"title":"Edit a.ts","rawInput":{"input":"zzz"}}))
            .unwrap()
            .patch
            .as_deref(),
        Some("zzz")
    );
    assert_eq!(
        tc(json!({"title":"credit","rawInput":{"input":"zzz"}})),
        None
    );
    assert_eq!(
        tc(json!({"kind":"other","rawInput":{"input":patch}}))
            .unwrap()
            .patch
            .as_deref(),
        Some(patch)
    );
    assert_eq!(
        tc(json!({"kind":"other","rawInput":{"input":"*** Begin Patch\r\nx\n*** End Patch"}}))
            .unwrap()
            .patch
            .as_deref(),
        Some("*** Begin Patch\r\nx\n*** End Patch")
    );
    assert_eq!(
        tc(json!({"kind":"other","rawInput":{"input":"*** Begin Patch\nno end"}})),
        None
    );
    assert_eq!(
        tc(json!({"kind":"execute","rawInput":{"input":patch}})),
        None
    );
}

#[test]
fn other_tool_inputs_are_not_code() {
    assert_eq!(
        tc(json!({"kind":"execute","rawInput":{"command":"ls"}})),
        None
    );
}

#[test]
fn clip_counts_utf16_units_without_splitting_pairs() {
    let r = tool_code(&json!({"rawInput":{"path":"a","content":"aé日b"}}), &id, 3).unwrap();
    assert_eq!(r.content.as_deref(), Some("aé日"));
}
