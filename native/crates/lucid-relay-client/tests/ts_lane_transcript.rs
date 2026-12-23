// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/lane_transcript.test.ts`, one test per TS `it` or `test` (the body table is
//! one test over its twelve cases).

use std::borrow::Cow;
use std::collections::HashSet;

use lucid_relay_client::answer_chips::{ChipKind, ToolOutcome, tool_chip};
use lucid_relay_client::lane_transcript::{
    LANE_DIFF_ROWS_CAP, LANE_INPUT_CAP, LaneChipBody, LaneRole, LaneToolCode, LaneToolRow,
    LaneToolStatus, LaneTurnRow, LiveTurn, lane_chip, lane_chip_body, lane_tool_doing, mint_id,
    settle_tool_row, transcript_copy_text, turn_copy_text, turn_reply_text,
};
use lucid_relay_client::linediff::{DiffKind, DiffRow, DiffStat};

fn row(name: &str, detail: &str) -> LaneToolRow {
    LaneToolRow {
        id: "c1".into(),
        name: name.into(),
        detail: detail.into(),
        ..LaneToolRow::default()
    }
}

fn code(path: &str) -> LaneToolCode {
    LaneToolCode {
        path: path.into(),
        ..LaneToolCode::default()
    }
}

fn with_code(name: &str, detail: &str, code: LaneToolCode) -> LaneToolRow {
    LaneToolRow {
        code: Some(code),
        ..row(name, detail)
    }
}

fn with_input(name: &str, detail: &str, input: &str) -> LaneToolRow {
    LaneToolRow {
        input: Some(input.into()),
        ..row(name, detail)
    }
}

fn written(content: &str) -> LaneToolCode {
    LaneToolCode {
        content: Some(content.into()),
        ..code("a.ts")
    }
}

fn patched(patch: &str) -> LaneToolCode {
    LaneToolCode {
        patch: Some(patch.into()),
        ..code("a.ts")
    }
}

fn edited(old: &str, new: &str) -> LaneToolCode {
    LaneToolCode {
        old_text: Some(old.into()),
        new_text: Some(new.into()),
        ..code("app.ts")
    }
}

fn turn(role: LaneRole, text: &str, tools: Vec<LaneToolRow>) -> LaneTurnRow {
    LaneTurnRow {
        id: "t1".into(),
        role,
        text: text.into(),
        thinking: None,
        tools,
        error: None,
        images: Vec::new(),
    }
}

fn answer(text: &str, tools: Vec<LaneToolRow>) -> LaneTurnRow {
    turn(LaneRole::Assistant, text, tools)
}

fn prompt(text: &str) -> LaneTurnRow {
    turn(LaneRole::User, text, Vec::new())
}

fn diff_row(kind: DiffKind, text: &str) -> DiffRow<'_> {
    DiffRow {
        kind,
        text: Cow::Borrowed(text),
    }
}

fn kind_of(body: Option<&LaneChipBody<'_>>) -> Option<&'static str> {
    body.map(|b| match b {
        LaneChipBody::Diff { .. } => "diff",
        LaneChipBody::Input { .. } => "input",
        LaneChipBody::Detail { .. } => "detail",
    })
}

fn diff_rows(t: &LaneToolRow) -> Vec<DiffRow<'_>> {
    match lane_chip_body(t) {
        Some(LaneChipBody::Diff { rows }) => rows,
        other => panic!("expected a diff body, got {other:?}"),
    }
}

fn input_text(t: &LaneToolRow) -> Cow<'_, str> {
    match lane_chip_body(t) {
        Some(LaneChipBody::Input { text }) => text,
        other => panic!("expected an input body, got {other:?}"),
    }
}

fn read_tool() -> LaneToolRow {
    with_input("read", "app.ts", "read app.ts:1-40")
}

fn edit_tool() -> LaneToolRow {
    with_code("edit", "app.ts", edited("old line", "new line"))
}

fn bash_tool() -> LaneToolRow {
    with_input("bash", "bun test x", "bun test x")
}

#[test]
fn ts_lane_transcript_mint_id_is_monotone_and_never_collides() {
    let ids: Vec<String> = (0..1000_u32).map(|i| mint_id("t", f64::from(i))).collect();
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 1000);
    assert_eq!((&*ids[0], &*ids[4], &*ids[999]), ("t0", "t4", "t999"));
    let tails: Vec<u32> = ids
        .iter()
        .map(|id| id[1..].parse().expect("numeric tail"))
        .collect();
    assert!(tails.windows(2).all(|w| w[1] > w[0]));
}

#[test]
fn ts_lane_transcript_mint_id_keeps_prefixes_separate_and_never_mints_a_garbage_key() {
    assert_eq!(mint_id("tool", 4.0), "tool4");
    assert_ne!(mint_id("t", 4.0), mint_id("tool", 4.0));
    assert_eq!(mint_id("", 7.0), "id7");
    assert_eq!(mint_id("t", f64::NAN), "t0");
    assert_eq!(mint_id("t", f64::INFINITY), "t0");
    assert_eq!(mint_id("t", 3.7), "t3");
}

#[test]
fn ts_lane_transcript_a_write_with_content_yields_an_add_count_diffstat() {
    let c = lane_chip(&with_code("write", "new.ts", written("l1\nl2\nl3\n")));
    assert_eq!(c.chip.kind, ChipKind::Write);
    assert_eq!(c.chip.k, "write");
    assert_eq!(c.chip.diffstat, Some(DiffStat { add: 3, del: 0 }));
    assert!(!c.chip.failed);
    assert!(c.has_body);
}

#[test]
fn ts_lane_transcript_a_bash_call_is_kind_run_without_a_diffstat() {
    let c = lane_chip(&bash_tool());
    assert_eq!(c.chip.kind, ChipKind::Run);
    assert_eq!(c.chip.diffstat, None);
}

#[test]
fn ts_lane_transcript_agrees_field_for_field_with_the_master_composer_chip() {
    let t = with_code(
        "edit",
        "  app.ts   line 4 ",
        edited("a\nb\nc", "a\nB\nc\nd"),
    );
    let c = lane_chip(&t);
    let master = tool_chip(
        &t.name,
        &t.detail,
        t.code.as_ref().map(LaneToolCode::chip_code).as_ref(),
        ToolOutcome::Ran,
    );
    assert_eq!(c.chip, master);
    assert!(c.has_body);
    assert_eq!(c.chip.detail, "app.ts line 4");
    assert_eq!(c.chip.diffstat, Some(DiffStat { add: 2, del: 1 }));
}

#[test]
fn ts_lane_transcript_has_body_and_the_chip_body_are_the_same_decision() {
    let blank_fields = LaneToolCode {
        content: Some("  ".into()),
        patch: Some(String::new()),
        ..code("a.ts")
    };
    let cases = [
        (
            "authored content",
            with_code("write", "", written("x")),
            Some("diff"),
        ),
        (
            "authored patch",
            with_code("edit", "", patched("+x")),
            Some("diff"),
        ),
        (
            "authored old/new pair",
            with_code("edit", "", edited("x", "y")),
            Some("diff"),
        ),
        ("input only", with_input("", "", "ls -la"), Some("input")),
        ("detail only", row("", "app.ts"), Some("detail")),
        ("name only", row("bash", ""), Some("detail")),
        ("all empty", row("", ""), None),
        ("all whitespace", with_input("  ", "\t", "   "), None),
        ("whitespace input alone", with_input("", "", "   "), None),
        (
            "code with a path but nothing authored",
            with_code("", "", code("a.ts")),
            None,
        ),
        (
            "code fields present but blank",
            with_code("", "", blank_fields),
            None,
        ),
        (
            "blank code, real input",
            LaneToolRow {
                code: Some(written("   ")),
                ..with_input("", "", "cat a.ts")
            },
            Some("input"),
        ),
    ];
    for (why, t, kind) in cases {
        let has_body = lane_chip(&t).has_body;
        let body = lane_chip_body(&t);
        assert_eq!(has_body, kind.is_some(), "{why}");
        assert_eq!(kind_of(body.as_ref()), kind, "{why}");
        match body {
            Some(LaneChipBody::Diff { rows }) => assert_ne!(rows.len(), 0, "{why}"),
            Some(LaneChipBody::Input { text }) => assert_ne!(&*text, "", "{why}"),
            Some(LaneChipBody::Detail { text }) => assert_ne!(text, "", "{why}"),
            None => {}
        }
    }
}

#[test]
fn ts_lane_transcript_a_name_only_row_reveals_the_tool_name() {
    assert_eq!(
        lane_chip_body(&row("bash", "")),
        Some(LaneChipBody::Detail {
            text: "bash".into()
        })
    );
}

#[test]
fn ts_lane_transcript_code_and_input_together_yield_a_diff() {
    let t = LaneToolRow {
        input: Some("{\"path\":\"a.ts\"}".into()),
        ..with_code("write", "a.ts", written("hello"))
    };
    assert_eq!(diff_rows(&t), [diff_row(DiffKind::Add, "hello")]);
}

#[test]
fn ts_lane_transcript_input_and_detail_together_yield_the_input() {
    let t = with_input("bash", "make demo", "make demo && echo ok");
    assert_eq!(input_text(&t), "make demo && echo ok");
}

#[test]
fn ts_lane_transcript_an_input_is_shown_verbatim_apart_from_its_edges() {
    let t = with_input("bash", "", "  line1\n    line2  ");
    assert_eq!(input_text(&t), "line1\n    line2");
}

#[test]
fn ts_lane_transcript_an_old_new_pair_keeps_context_rows() {
    let t = with_code("edit", "", edited("a\nb", "a\nB"));
    assert_eq!(
        diff_rows(&t),
        [
            diff_row(DiffKind::Ctx, "a"),
            diff_row(DiffKind::Del, "b"),
            diff_row(DiffKind::Add, "B"),
        ]
    );
}

#[test]
fn ts_lane_transcript_a_patch_header_row_is_ctx_not_an_add() {
    let patch =
        "[app.ts#1A2B]\nSWAP 4.=4:\n+  const next = 1;\n-  const next = 0;\n context line\n";
    let t = with_code("edit", "app.ts", patched(patch));
    assert_eq!(
        diff_rows(&t),
        [
            diff_row(DiffKind::Ctx, "[app.ts#1A2B]"),
            diff_row(DiffKind::Ctx, "SWAP 4.=4:"),
            diff_row(DiffKind::Add, "+  const next = 1;"),
            diff_row(DiffKind::Del, "-  const next = 0;"),
            diff_row(DiffKind::Ctx, " context line"),
        ]
    );
}

#[test]
fn ts_lane_transcript_a_patch_trailing_newline_adds_no_phantom_row() {
    let t = with_code("edit", "", patched("+one\n"));
    assert_eq!(diff_rows(&t), [diff_row(DiffKind::Add, "+one")]);
}

#[test]
fn ts_lane_transcript_the_diff_cap_keeps_exactly_the_cap_and_says_what_it_dropped() {
    let content: Vec<String> = (0..5000).map(|i| format!("line {i}")).collect();
    let t = with_code("write", "big.ts", written(&content.join("\n")));
    let rows = diff_rows(&t);
    assert_eq!(rows.len(), LANE_DIFF_ROWS_CAP);
    assert_eq!(rows[0], diff_row(DiffKind::Add, "line 0"));
    let second_last = format!("line {}", LANE_DIFF_ROWS_CAP - 2);
    assert_eq!(
        rows[LANE_DIFF_ROWS_CAP - 2],
        diff_row(DiffKind::Add, &second_last)
    );
    let last = &rows[LANE_DIFF_ROWS_CAP - 1];
    assert_eq!(last.kind, DiffKind::Ctx);
    assert!(last.text.contains("truncated"));
    assert!(
        last.text
            .contains(&(5000 - (LANE_DIFF_ROWS_CAP - 1)).to_string())
    );
    assert!(!last.text.contains('\u{2014}'));
}

#[test]
fn ts_lane_transcript_a_diff_exactly_at_the_cap_is_not_marked() {
    let content: Vec<String> = (0..LANE_DIFF_ROWS_CAP).map(|i| format!("l{i}")).collect();
    let t = with_code("write", "", written(&content.join("\n")));
    let rows = diff_rows(&t);
    assert_eq!(rows.len(), LANE_DIFF_ROWS_CAP);
    let last = format!("l{}", LANE_DIFF_ROWS_CAP - 1);
    assert_eq!(rows[LANE_DIFF_ROWS_CAP - 1], diff_row(DiffKind::Add, &last));
}

#[test]
fn ts_lane_transcript_the_input_cap_clips_and_marks_the_clip() {
    let input = "x".repeat(10 * 1024);
    let t = with_input("bash", "", &input);
    let text = input_text(&t);
    let (payload, rest) = text.split_once('\n').expect("a marker line");
    assert_eq!(payload, &input[..LANE_INPUT_CAP]);
    assert!(rest.contains("truncated"));
    assert!(text.contains(&(10 * 1024 - LANE_INPUT_CAP).to_string()));
}

#[test]
fn ts_lane_transcript_an_input_at_the_cap_is_untouched() {
    let input = "y".repeat(LANE_INPUT_CAP);
    assert_eq!(input_text(&with_input("bash", "", &input)), input);
}

#[test]
fn ts_lane_transcript_a_tool_row_is_one_header_line_plus_its_command() {
    assert_eq!(
        turn_copy_text(&answer("Read it.", vec![read_tool()])),
        "[assistant]\n[ran: read] app.ts\n  read app.ts:1-40\nRead it."
    );
}

#[test]
fn ts_lane_transcript_a_diff_renders_signed_rows_and_a_patch_is_not_signed_twice() {
    assert_eq!(
        turn_copy_text(&answer("", vec![edit_tool()])),
        "[assistant]\n[ran: edit] app.ts\n  -old line\n  +new line"
    );
    let t = with_code("edit", "a.ts", patched("[a.ts#1A2B]\n+added"));
    assert_eq!(
        turn_copy_text(&answer("", vec![t])),
        "[assistant]\n[ran: edit] a.ts\n  [a.ts#1A2B]\n  +added"
    );
}

#[test]
fn ts_lane_transcript_a_detail_only_row_does_not_repeat_itself() {
    assert_eq!(
        turn_copy_text(&answer("", vec![row("task", "spawn 3 agents")])),
        "[assistant]\n[ran: task] spawn 3 agents"
    );
}

#[test]
fn ts_lane_transcript_an_empty_turn_copies_to_nothing() {
    assert_eq!(turn_copy_text(&prompt("")), "");
    assert_eq!(turn_copy_text(&answer("   ", Vec::new())), "");
}

#[test]
fn ts_lane_transcript_carries_thinking_an_error_and_an_image_count() {
    let mut t = prompt("Look at this");
    t.images = vec!["data:image/png;base64,AAAA".into()];
    let out = turn_copy_text(&t);
    assert_eq!(out, "[user]\nLook at this\n[1 image attached]");
    assert!(!out.contains("base64"));
    let mut two = prompt("Two");
    two.images = vec!["data:a".into(), "data:b".into()];
    assert!(turn_copy_text(&two).contains("[2 images attached]"));
    assert!(!turn_copy_text(&answer("x", Vec::new())).contains("image"));
    let mut failed = answer("Failed.", Vec::new());
    failed.thinking = Some("weighing\noptions".into());
    failed.error = Some("provider closed the stream".into());
    assert_eq!(
        turn_copy_text(&failed),
        "[assistant]\n[thinking]\n  weighing\n  options\nFailed.\n[error] provider closed the stream"
    );
}

#[test]
fn ts_lane_transcript_round_trips_three_turns_with_tools_plus_a_live_block() {
    let turns = [
        prompt("Refactor the loader."),
        answer("Done, one call site moved.", vec![read_tool(), edit_tool()]),
        prompt("Now the tests."),
    ];
    let tools = [bash_tool()];
    let live = LiveTurn {
        text: "Running the suite",
        thinking: None,
        tools: &tools,
    };
    let out = transcript_copy_text(&turns, Some(&live));
    assert_eq!(
        out,
        [
            "[user]",
            "Refactor the loader.",
            "",
            "[assistant]",
            "[ran: read] app.ts",
            "  read app.ts:1-40",
            "[ran: edit] app.ts",
            "  -old line",
            "  +new line",
            "Done, one call site moved.",
            "",
            "[user]",
            "Now the tests.",
            "",
            "[assistant, in progress]",
            "[ran: bash] bun test x",
            "  bun test x",
            "Running the suite",
        ]
        .join("\n")
    );
    let at = |s: &str| out.find(s).expect("in the copy text");
    assert!(at("Refactor the loader.") < at("Done, one call site moved."));
    assert!(at("Done, one call site moved.") < at("Now the tests."));
    assert!(at("Now the tests.") < at("Running the suite"));
    for markup in ["\u{2014}", "\u{1b}[", "<", "**"] {
        assert!(!out.contains(markup), "{markup:?}");
    }
}

#[test]
fn ts_lane_transcript_an_empty_transcript_copies_to_the_empty_string() {
    assert_eq!(transcript_copy_text(&[], None), "");
    assert_eq!(transcript_copy_text(&[prompt("")], None), "");
    for text in ["   ", ""] {
        let live = LiveTurn {
            text,
            thinking: None,
            tools: &[],
        };
        assert_eq!(transcript_copy_text(&[], Some(&live)), "");
    }
}

#[test]
fn ts_lane_transcript_a_live_block_with_only_a_tool_call_still_copies() {
    let tools = [bash_tool()];
    let live = LiveTurn {
        text: "",
        thinking: None,
        tools: &tools,
    };
    assert_eq!(
        transcript_copy_text(&[], Some(&live)),
        "[assistant, in progress]\n[ran: bash] bun test x\n  bun test x"
    );
}

fn open_call(call_id: &str) -> LaneToolRow {
    LaneToolRow {
        call_id: Some(call_id.into()),
        status: Some(LaneToolStatus::Open),
        ..with_input("run", "bun test", "bun test")
    }
}

#[test]
fn ts_lane_transcript_a_settle_marks_the_open_row_and_an_unknown_id_appends_nothing() {
    let mut rows = [open_call("call-1"), row("read", "a.ts")];
    assert!(settle_tool_row(
        &mut rows,
        "call-1",
        ToolOutcome::Ran,
        Some(4200.0)
    ));
    assert_eq!(rows[0].status, Some(LaneToolStatus::Done));
    assert_eq!(rows[0].elapsed_ms, Some(4200.0));
    assert!(!settle_tool_row(
        &mut rows,
        "call-9",
        ToolOutcome::Failed,
        Some(10.0)
    ));
    assert_eq!(rows[1].status, None);
}

#[test]
fn ts_lane_transcript_a_failed_settle_marks_the_chip_and_drops_a_garbage_length() {
    let mut rows = [open_call("call-1")];
    assert!(settle_tool_row(
        &mut rows,
        "call-1",
        ToolOutcome::Failed,
        Some(f64::NAN)
    ));
    assert_eq!(rows[0].status, Some(LaneToolStatus::Failed));
    assert_eq!(rows[0].elapsed_ms, None);
    assert!(lane_chip(&rows[0]).chip.failed);
}

#[test]
fn ts_lane_transcript_the_intent_line_wins_and_a_code_less_call_falls_back_to_its_command() {
    let intent = LaneToolRow {
        intent: Some("Running the lane tests".into()),
        ..row("run", "bun test")
    };
    assert_eq!(lane_tool_doing(&intent), "Running the lane tests");
    assert_eq!(
        lane_tool_doing(&with_input("execute", "execute", "bun test desktop")),
        "Running bun test desktop"
    );
}

#[test]
fn ts_lane_transcript_an_answer_copies_its_markdown_exactly() {
    let table = "| Time | Section |\n|---|---|\n| 0:00 | Office |";
    let mut t = answer(&format!("\n{table}\n"), vec![row("read", "a.ts")]);
    t.thinking = Some("hmm".into());
    assert_eq!(turn_reply_text(&t), table);
}

#[test]
fn ts_lane_transcript_a_prompt_or_a_textless_answer_copies_as_the_plain_turn() {
    let p = prompt("do it");
    assert_eq!(turn_reply_text(&p), turn_copy_text(&p));
    let tools_only = answer("", vec![row("read", "a.ts")]);
    assert_eq!(turn_reply_text(&tools_only), turn_copy_text(&tools_only));
}

/// Not in the TS file: the input cap counts UTF-16 units.
#[test]
fn the_input_cap_counts_utf16_units() {
    let input = format!("{}\u{1f600}tail", "x".repeat(LANE_INPUT_CAP - 1));
    let t = with_input("bash", "", &input);
    let text = input_text(&t);
    let (payload, rest) = text.split_once('\n').expect("a marker line");
    assert_eq!(
        payload,
        format!("{}\u{fffd}", "x".repeat(LANE_INPUT_CAP - 1))
    );
    assert!(rest.starts_with("[truncated: 5 more characters"), "{rest}");
}

/// Not in the TS file: commands, code and transcript text stay out of `Debug`.
#[test]
fn debug_prints_no_content() {
    let tool = LaneToolRow {
        code: Some(LaneToolCode {
            path: "s3cret-path.ts".into(),
            content: Some("s3cret-content".into()),
            old_text: Some("s3cret-old".into()),
            new_text: Some("s3cret-new".into()),
            patch: Some("s3cret-patch".into()),
        }),
        intent: Some("s3cret-intent".into()),
        ..with_input("bash", "s3cret-detail", "s3cret-input")
    };
    let mut t = answer("s3cret-text", vec![tool.clone()]);
    t.thinking = Some("s3cret-thinking".into());
    t.error = Some("s3cret-error".into());
    t.images = vec!["data:s3cret".into()];
    let live = LiveTurn {
        text: "s3cret-live",
        thinking: Some("s3cret-live-thinking"),
        tools: &t.tools,
    };
    let command = with_input("bash", "", "s3cret-input");
    let titled = row("bash", "s3cret-detail");
    let bodies = [&tool, &command, &titled].map(lane_chip_body);
    let shown = format!("{t:?} {live:?} {bodies:?}");
    assert!(!shown.contains("s3cret"), "{shown}");
}
