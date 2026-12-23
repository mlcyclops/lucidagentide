// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/tool_describe.test.ts`, one test per TS test.

use lucid_relay_client::tool_describe::{ToolCall, describe_tool};

fn call(name: &str) -> ToolCall<'_> {
    ToolCall {
        name,
        ..ToolCall::default()
    }
}

fn doing(c: ToolCall<'_>) -> String {
    describe_tool(&c).doing
}

#[test]
fn ts_tool_describe_the_agents_intent_wins_over_everything() {
    assert_eq!(
        doing(ToolCall {
            intent: Some("Running the lane tests"),
            title: Some("bun test"),
            input: Some("bun test"),
            ..call("bash")
        }),
        "Running the lane tests"
    );
}

#[test]
fn ts_tool_describe_a_prose_title_beats_a_built_sentence() {
    assert_eq!(
        doing(ToolCall {
            title: Some("Reading model role settings"),
            ..call("other")
        }),
        "Reading model role settings"
    );
    assert_eq!(
        doing(ToolCall {
            kind: Some("execute"),
            title: Some("bash"),
            input: Some("bun test desktop"),
            ..call("bash")
        }),
        "Running bun test desktop"
    );
    assert_eq!(
        doing(ToolCall {
            title: Some("execute"),
            ..call("execute")
        }),
        "Running a shell command"
    );
}

#[test]
fn ts_tool_describe_path_for_an_edit_and_the_first_argument_line_otherwise() {
    assert_eq!(
        doing(ToolCall {
            path: Some("src/app.ts"),
            ..call("edit")
        }),
        "Editing src/app.ts"
    );
    assert_eq!(
        doing(ToolCall {
            input: Some("TODO\n  in: src"),
            ..call("grep")
        }),
        "Searching TODO"
    );
    let long = "x".repeat(200);
    let read = doing(ToolCall {
        input: Some(&long),
        ..call("read")
    });
    assert!(read.encode_utf16().count() < 120);
    let object = "{\n  \"path\": \"desktop/turn_progress.ts\",\n  \"limit\": 40\n}";
    assert_eq!(
        doing(ToolCall {
            input: Some(object),
            ..call("read")
        }),
        "Reading desktop/turn_progress.ts"
    );
    assert!(
        !describe_tool(&ToolCall {
            input: Some("{\n  \"flag\": true"),
            ..call("other")
        })
        .informative
    );
}

#[test]
fn ts_tool_describe_nothing_known_is_still_a_sentence_keyed_on_the_kind() {
    assert_eq!(doing(call("other")), "Working with a tool");
    assert!(
        !describe_tool(&ToolCall {
            title: Some("tool"),
            ..call("tool")
        })
        .informative
    );
    assert!(
        describe_tool(&ToolCall {
            input: Some("a.ts"),
            ..call("read")
        })
        .informative
    );
    assert_eq!(doing(call("fetch")), "Fetching a web resource");
    assert_eq!(describe_tool(&call("task")).verb, "Delegating");
}

/// Not in the TS file: the argument branches the source names.
#[test]
fn argument_subjects_follow_json_parse() {
    let read = |input: &str| {
        doing(ToolCall {
            input: Some(input),
            ..call("read")
        })
    };
    // A half emoji elsewhere in the object must not lose the subject.
    assert_eq!(read(r#"{"note":"\ud83d","path":"a.ts"}"#), "Reading a.ts");
    // Key order is SUBJECT_KEYS, blank and non-string values are skipped, only the first line counts.
    assert_eq!(
        read(r#"{"name":"n","path":" ","url":7,"command":"  ls -la\nrm x  "}"#),
        "Reading ls -la"
    );
    assert_eq!(read(r#"{"flag":1}"#), "Reading a file");
    // UTF-16 cut: 94 units, then a pair across the cut at 95.
    let long = format!("{}\u{1f600}zz", "x".repeat(94));
    assert_eq!(
        read(&long),
        format!("Reading {}\u{fffd}\u{2026}", "x".repeat(94))
    );
    let fits = "\u{1f600}".repeat(48);
    assert_eq!(read(&fits), format!("Reading {fits}"));
}

/// Not in the TS file: commands and intents stay out of `Debug`.
#[test]
fn debug_prints_no_content() {
    let c = ToolCall {
        name: "bash",
        kind: Some("execute"),
        title: Some("s3cret title"),
        intent: Some("s3cret intent"),
        input: Some("s3cret input"),
        path: Some("s3cret/path"),
    };
    let shown = format!("{c:?} {:?}", describe_tool(&c));
    assert!(!shown.contains("s3cret"), "{shown}");
}
