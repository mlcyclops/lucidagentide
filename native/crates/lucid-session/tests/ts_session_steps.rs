//! Tests ported from the TS `session_steps` suite.
#![expect(
    clippy::assert_is_empty,
    reason = "assertions kept verbatim from the TS tests"
)]
mod common;
use common::TempDir;
use lucid_session::session_steps::*;
use std::sync::{Mutex, MutexGuard};

// session_steps keeps process-global state and reads LUCID_STEPS_DIR: serialize every test.
static LOCK: Mutex<()> = Mutex::new(());

struct Env {
    _g: MutexGuard<'static, ()>,
    dir: TempDir,
}
fn env() -> Env {
    let g = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = TempDir::new("steps");
    // SAFETY: LOCK serializes every test in this binary that touches the env.
    unsafe { std::env::set_var("LUCID_STEPS_DIR", dir.path()) };
    reset_steps_for_test();
    Env { _g: g, dir }
}
impl Drop for Env {
    fn drop(&mut self) {
        // SAFETY: LOCK is still held by this guard, so no other test touches the env.
        unsafe { std::env::remove_var("LUCID_STEPS_DIR") };
        reset_steps_for_test();
    }
}

fn ev(t: &str) -> StepEventLike {
    StepEventLike {
        event_type: t.into(),
        ..Default::default()
    }
}
fn tool(name: &str, detail: &str) -> StepEventLike {
    StepEventLike {
        name: Some(name.into()),
        detail: Some(detail.into()),
        ..ev("tool")
    }
}
fn think(t: &str) -> StepEventLike {
    StepEventLike {
        text: Some(t.into()),
        ..ev("thinking")
    }
}

// foldSteps

#[test]
fn ts_session_steps_fold_empty_blank_corrupt_lines_no_groups_never_a_throw() {
    assert!(fold_steps::<&str>(&[]).is_empty());
    assert!(fold_steps(&["", "  ", "{oops", "42", "null", "\"str\""]).is_empty());
}

#[test]
fn ts_session_steps_fold_groups_by_turn_sorted_ascending_empty_turns_dropped() {
    let out = fold_steps(&[
        r#"{"k":"prompt","turn":2}"#,
        r#"{"k":"tool","turn":2,"name":"read","detail":"a.ts"}"#,
        r#"{"k":"prompt","turn":1}"#,
        r#"{"k":"think","turn":1,"text":"hmm"}"#,
        r#"{"k":"prompt","turn":3}"#,
    ]);
    assert_eq!(out.iter().map(|g| g.turn).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(out[0].thinking, "hmm");
    assert_eq!(
        out[1].tools,
        [StepTool {
            name: "read".into(),
            detail: "a.ts".into()
        }]
    );
}

#[test]
fn ts_session_steps_fold_invalid_turns_are_skipped_never_misattached() {
    assert!(
        fold_steps(&[
            r#"{"k":"tool","turn":0,"name":"x"}"#,
            r#"{"k":"tool","name":"y"}"#,
            r#"{"k":"think","turn":-1,"text":"z"}"#
        ])
        .is_empty()
    );
}

#[test]
fn ts_session_steps_fold_thinking_caps_per_turn_and_flags_truncation() {
    let big = "x".repeat(THINK_CAP);
    let out = fold_steps(&[
        format!(r#"{{"k":"think","turn":1,"text":"{big}"}}"#),
        r#"{"k":"think","turn":1,"text":"overflow"}"#.to_string(),
    ]);
    assert_eq!(out[0].thinking.chars().count(), THINK_CAP);
    assert!(out[0].thinking_truncated);
}

#[test]
fn ts_session_steps_fold_tool_and_fail_records_cap_per_turn_at_step_cap() {
    let lines: Vec<String> = (0..STEP_CAP + 50)
        .map(|i| format!(r#"{{"k":"tool","turn":1,"name":"t{i}","detail":""}}"#))
        .collect();
    assert_eq!(fold_steps(&lines)[0].tools.len(), STEP_CAP);
}

#[test]
fn ts_session_steps_fold_fail_rows_keep_command_detail_blank_ones_become_none() {
    let out = fold_steps(&[
        r#"{"k":"fail","turn":1,"tool":"bash","reason":"tool failed: exit 127","command":"make","detail":"command not found: make"}"#,
        r#"{"k":"fail","turn":1,"tool":"eval","reason":"r","command":"","detail":""}"#,
    ]);
    assert_eq!(
        out[0].fails[0],
        StepFail {
            tool: "bash".into(),
            reason: "tool failed: exit 127".into(),
            command: Some("make".into()),
            detail: Some("command not found: make".into())
        }
    );
    assert_eq!(out[0].fails[1].command, None);
    assert_eq!(out[0].fails[1].detail, None);
}

// recorder round-trip

#[test]
fn ts_session_steps_record_end_turn_read_thinking_tools_failure_land_under_the_right_turn() {
    let _e = env();
    begin_step_turn(Some("s1"));
    note_step_event(Some("s1"), &think("planning "));
    note_step_event(Some("s1"), &think("the fix"));
    note_step_event(Some("s1"), &tool("read", "app.ts"));
    let fail = StepEventLike {
        tool: Some("bash".into()),
        reason: Some("tool failed: exit 127".into()),
        command: Some("make".into()),
        quarantined: Some(false),
        ..ev("block")
    };
    note_step_event(Some("s1"), &fail);
    end_step_turn(Some("s1"));
    let out = read_turn_steps(Some("s1"));
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].turn, 1);
    assert_eq!(out[0].thinking, "planning the fix");
    assert_eq!(
        out[0].tools,
        [StepTool {
            name: "read".into(),
            detail: "app.ts".into()
        }]
    );
    assert_eq!(out[0].fails[0].command.as_deref(), Some("make"));
}

#[test]
fn ts_session_steps_a_real_quarantine_is_not_recorded_here() {
    let _e = env();
    begin_step_turn(Some("s1"));
    let q = |qr: Option<bool>| StepEventLike {
        tool: Some("write".into()),
        reason: Some("hidden unicode".into()),
        quarantined: qr,
        ..ev("block")
    };
    note_step_event(Some("s1"), &q(Some(true)));
    note_step_event(Some("s1"), &q(None));
    end_step_turn(Some("s1"));
    assert!(read_turn_steps(Some("s1")).is_empty());
}

#[test]
fn ts_session_steps_token_and_other_events_are_ignored() {
    let _e = env();
    begin_step_turn(Some("s1"));
    note_step_event(
        Some("s1"),
        &StepEventLike {
            text: Some("hello".into()),
            ..ev("token")
        },
    );
    note_step_event(Some("s1"), &ev("usage"));
    end_step_turn(Some("s1"));
    assert!(read_turn_steps(Some("s1")).is_empty());
}

#[test]
fn ts_session_steps_turn_ordinals_survive_a_gui_restart() {
    let _e = env();
    begin_step_turn(Some("s1"));
    note_step_event(Some("s1"), &tool("a", ""));
    reset_steps_for_test();
    begin_step_turn(Some("s1"));
    note_step_event(Some("s1"), &tool("b", ""));
    assert_eq!(
        read_turn_steps(Some("s1"))
            .iter()
            .map(|g| g.turn)
            .collect::<Vec<_>>(),
        [1, 2]
    );
}

#[test]
fn ts_session_steps_sync_step_turns_only_ever_raises() {
    let _e = env();
    begin_step_turn(Some("s1"));
    sync_step_turns(Some("s1"), 5.0);
    begin_step_turn(Some("s1"));
    note_step_event(Some("s1"), &tool("x", ""));
    end_step_turn(Some("s1"));
    assert_eq!(read_turn_steps(Some("s1")).last().unwrap().turn, 6);
    sync_step_turns(Some("s1"), 2.0);
    begin_step_turn(Some("s1"));
    note_step_event(Some("s1"), &tool("y", ""));
    assert_eq!(read_turn_steps(Some("s1")).last().unwrap().turn, 7);
}

#[test]
fn ts_session_steps_events_before_any_known_turn_are_dropped() {
    let _e = env();
    note_step_event(Some("s-fresh"), &tool("x", ""));
    assert!(read_turn_steps(Some("s-fresh")).is_empty());
}

#[test]
fn ts_session_steps_blank_or_hostile_session_ids_cannot_write_outside_the_steps_dir() {
    let e = env();
    begin_step_turn(Some(""));
    begin_step_turn(None);
    begin_step_turn(Some("../../evil"));
    note_step_event(Some("../../evil"), &tool("x", ""));
    for n in std::fs::read_dir(e.dir.path()).unwrap() {
        assert!(n.unwrap().file_name().to_string_lossy().ends_with(".jsonl"));
    }
    assert!(!e.dir.path().parent().unwrap().join("evil.jsonl").exists());
    assert!(read_turn_steps(Some("..")).is_empty());
}

#[test]
fn ts_session_steps_delete_steps_removes_the_sidecar_with_its_session() {
    let _e = env();
    begin_step_turn(Some("s1"));
    note_step_event(Some("s1"), &tool("a", ""));
    end_step_turn(Some("s1"));
    assert_eq!(read_turn_steps(Some("s1")).len(), 1);
    delete_steps(Some("s1"));
    assert!(read_turn_steps(Some("s1")).is_empty());
}

// extra edge cases

#[test]
fn sanitized_file_name_and_record_shape() {
    let e = env();
    begin_step_turn(Some("a/b c"));
    let f = e.dir.path().join("a_b_c.jsonl");
    let text = std::fs::read_to_string(&f).unwrap();
    let v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
    assert_eq!(
        (v["k"].as_str(), v["turn"].as_u64()),
        (Some("prompt"), Some(1))
    );
    assert!(v["at"].as_str().unwrap().ends_with('Z'));
}

#[test]
fn long_session_ids_are_cut_to_120_chars() {
    let e = env();
    begin_step_turn(Some(&"a".repeat(300)));
    let names: Vec<_> = std::fs::read_dir(e.dir.path())
        .unwrap()
        .map(|n| n.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(names, [format!("{}.jsonl", "a".repeat(120))]);
}

#[test]
fn live_record_caps_thinking_and_flags_overflow() {
    let _e = env();
    begin_step_turn(Some("s"));
    note_step_event(Some("s"), &think(&"y".repeat(THINK_CAP - 1)));
    note_step_event(Some("s"), &think("zzzz"));
    note_step_event(Some("s"), &think("more"));
    end_step_turn(Some("s"));
    let g = &read_turn_steps(Some("s"))[0];
    assert_eq!(g.thinking.chars().count(), THINK_CAP);
    assert!(g.thinking_truncated);
}

#[test]
fn live_record_stops_at_step_cap() {
    let _e = env();
    begin_step_turn(Some("s"));
    for i in 0..STEP_CAP + 5 {
        note_step_event(Some("s"), &tool(&format!("t{i}"), ""));
    }
    assert_eq!(read_turn_steps(Some("s"))[0].tools.len(), STEP_CAP);
}

#[test]
fn field_caps_600_and_4000() {
    let _e = env();
    begin_step_turn(Some("s"));
    note_step_event(Some("s"), &tool(&"n".repeat(900), &"d".repeat(900)));
    let f = StepEventLike {
        tool: Some("b".into()),
        reason: Some("r".repeat(900)),
        command: Some("c".repeat(900)),
        detail: Some("e".repeat(9000)),
        quarantined: Some(false),
        ..ev("block")
    };
    note_step_event(Some("s"), &f);
    let g = &read_turn_steps(Some("s"))[0];
    assert_eq!((g.tools[0].name.len(), g.tools[0].detail.len()), (600, 600));
    assert_eq!(
        (
            g.fails[0].reason.len(),
            g.fails[0].command.as_ref().unwrap().len(),
            g.fails[0].detail.as_ref().unwrap().len()
        ),
        (600, 600, 4000)
    );
}

#[test]
fn begin_turn_flushes_the_previous_turns_thinking_under_its_own_ordinal() {
    let _e = env();
    begin_step_turn(Some("s"));
    note_step_event(Some("s"), &think("first"));
    begin_step_turn(Some("s"));
    note_step_event(Some("s"), &think("second"));
    let out = read_turn_steps(Some("s"));
    assert_eq!(
        out.iter()
            .map(|g| (g.turn, g.thinking.as_str()))
            .collect::<Vec<_>>(),
        [(1, "first"), (2, "second")]
    );
}

#[test]
fn sync_ignores_nonsense_counts_and_floors_fractions() {
    let _e = env();
    begin_step_turn(Some("s"));
    for n in [f64::NAN, -3.0, f64::INFINITY * 0.0] {
        sync_step_turns(Some("s"), n);
    }
    sync_step_turns(Some("s"), 3.9);
    begin_step_turn(Some("s"));
    note_step_event(Some("s"), &tool("x", ""));
    assert_eq!(read_turn_steps(Some("s"))[0].turn, 4);
}

#[test]
fn none_sid_is_a_no_op_everywhere() {
    let e = env();
    note_step_event(None, &tool("x", ""));
    end_step_turn(None);
    sync_step_turns(None, 4.0);
    delete_steps(None);
    assert!(read_turn_steps(None).is_empty());
    assert_eq!(std::fs::read_dir(e.dir.path()).unwrap().count(), 0);
}

#[test]
fn read_tolerates_a_corrupt_sidecar() {
    let e = env();
    std::fs::write(
        e.dir.path().join("s.jsonl"),
        "{bad\n{\"k\":\"tool\",\"turn\":1,\"name\":\"ok\",\"detail\":\"\"}\n\u{0}\n",
    )
    .unwrap();
    assert_eq!(read_turn_steps(Some("s"))[0].tools[0].name, "ok");
}
