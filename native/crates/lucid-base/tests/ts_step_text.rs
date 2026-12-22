// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported from `desktop/step_text.test.ts`: one #[test] per TS test, same order.

use lucid_base::step_text::StepTextJoiner;

/// Feed a scripted turn: Some are text chunks, None is a tool call.
fn joined(j: &mut StepTextJoiner, steps: &[Option<&str>]) -> String {
    let mut out = String::new();
    for s in steps {
        match s {
            None => j.tool(),
            Some(chunk) => out.push_str(&j.text(chunk)),
        }
    }
    out
}

#[test]
fn ts_step_text_text_resumed_after_a_tool_call_starts_a_new_paragraph_chunks_within_a_message_stay_joined()
 {
    let mut j = StepTextJoiner::new();
    assert_eq!(
        joined(
            &mut j,
            &[
                Some("Evaluating the "),
                Some("surfaces."),
                None,
                None,
                Some("Running the "),
                Some("server."),
                None,
                Some("Done."),
            ]
        ),
        "Evaluating the surfaces.\n\nRunning the server.\n\nDone."
    );
}

#[test]
fn ts_step_text_a_turn_that_opens_with_a_tool_call_gets_no_leading_break_one_already_on_a_new_line_gets_no_extra()
 {
    let mut j = StepTextJoiner::new();
    assert_eq!(
        joined(&mut j, &[None, Some("First."), None, Some("\nSecond.")]),
        "First.\nSecond."
    );
}

#[test]
fn ts_step_text_reset_starts_a_fresh_turn_a_tool_call_at_the_end_of_the_last_turn_never_separates_the_next()
 {
    let mut j = StepTextJoiner::new();
    joined(&mut j, &[Some("Old answer."), None]);
    j.reset();
    assert_eq!(joined(&mut j, &[Some("New answer.")]), "New answer.");
}
