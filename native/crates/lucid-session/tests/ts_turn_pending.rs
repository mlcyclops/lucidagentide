//! Tests ported from the TS `turn_pending` suite.
use lucid_session::turn_pending::*;
use serde_json::json;

#[test]
fn ts_turn_pending_pending_label_a_task_tool_call_is_labeled_as_a_subagent() {
    assert_eq!(
        pending_label(&json!({"title":"Map the callers","rawInput":{"agent":"scout","task":"x"}})),
        "subagent scout: Map the callers"
    );
    assert_eq!(
        pending_label(
            &json!({"rawInput":{"context":"c","tasks":[{"agent":"scout","task":"a"},{"task":"b"},{"agent":"scout","task":"c"}]}})
        ),
        "subagent scout+task \u{d7}3"
    );
}

#[test]
fn ts_turn_pending_pending_label_a_plain_tool_uses_kind_and_title_deduped_and_capped() {
    assert_eq!(
        pending_label(&json!({"kind":"execute","title":"cargo build"})),
        "execute: cargo build"
    );
    assert_eq!(
        pending_label(&json!({"kind":"read","title":"read"})),
        "read"
    );
    assert_eq!(pending_label(&json!({})), "tool");
    assert!(
        pending_label(&json!({"kind":"execute","title":"x".repeat(200)}))
            .chars()
            .count()
            <= 80
    );
}

#[test]
fn ts_turn_pending_parse_task_call_a_batch_reads_each_items_own_agent_name_and_task() {
    let r = parse_task_call(&json!({"context":"c","tasks":[{"name":"Scout","agent":"scout","task":"map it"},{"task":"fix it"}]})).unwrap();
    assert_eq!(
        r,
        vec![
            TaskCallItem {
                agent: "scout".into(),
                name: "Scout".into(),
                task: "map it".into()
            },
            TaskCallItem {
                agent: "task".into(),
                name: String::new(),
                task: "fix it".into()
            },
        ]
    );
}

#[test]
fn ts_turn_pending_parse_task_call_the_single_form_and_the_todo_op() {
    let item = |a: &str, n: &str, t: &str| {
        vec![TaskCallItem {
            agent: a.into(),
            name: n.into(),
            task: t.into(),
        }]
    };
    assert_eq!(
        parse_task_call(&json!({"agent":"scout","task":"t"})),
        Some(item("scout", "", "t"))
    );
    assert_eq!(
        parse_task_call(&json!({"name":"N","task":"t"})),
        Some(item("task", "N", "t"))
    );
    assert_eq!(
        parse_task_call(&json!({"op":"done","task":"Ship it"})),
        None
    );
    assert_eq!(parse_task_call(&json!({"path":"a.ts"})), None);
    assert_eq!(parse_task_call(&json!({"tasks":[{"agent":"x"}]})), None);
}

#[test]
fn ts_turn_pending_track_settle_lifecycle() {
    let mut open = OpenCalls::default();
    track_tool_call(
        &mut open,
        &json!({"toolCallId":"a","kind":"execute","title":"build"}),
        1000.0,
    );
    track_tool_call(
        &mut open,
        &json!({"toolCallId":"b","rawInput":{"agent":"scout","task":"x"}}),
        2000.0,
    );
    assert_eq!(open.len(), 2);
    settle_tool_call(&mut open, &json!({"toolCallId":"a","status":"in_progress"}));
    assert_eq!(open.len(), 2);
    settle_tool_call(&mut open, &json!({"toolCallId":"a","status":"completed"}));
    assert_eq!(open.len(), 1);
    assert!(open.contains("b"));
    settle_tool_call(&mut open, &json!({"toolCallId":"b","status":"failed"}));
    assert_eq!(open.len(), 0);
}

#[test]
fn ts_turn_pending_no_id_or_born_terminal_is_never_tracked() {
    let mut open = OpenCalls::default();
    track_tool_call(&mut open, &json!({"kind":"read"}), 0.0);
    track_tool_call(
        &mut open,
        &json!({"toolCallId":"x","status":"completed","kind":"read"}),
        0.0,
    );
    assert_eq!(open.len(), 0);
    settle_tool_call(
        &mut open,
        &json!({"toolCallId":"ghost","status":"completed"}),
    );
}

#[test]
fn ts_turn_pending_pending_snapshot_longest_running_first_elapsed_computed_capped() {
    let mut open = OpenCalls::default();
    open.insert(
        "new".into(),
        PendingCall {
            label: "read: a".into(),
            started_at: 9_000.0,
        },
    );
    open.insert(
        "old".into(),
        PendingCall {
            label: "subagent explore".into(),
            started_at: 1_000.0,
        },
    );
    let snap = pending_snapshot(&open, 10_000.0, 6);
    assert_eq!(
        snap.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(),
        ["subagent explore", "read: a"]
    );
    assert_eq!(snap[0].elapsed_ms, 9_000.0);
    assert_eq!(pending_snapshot(&open, 10_000.0, 1).len(), 1);
}

#[test]
fn ties_keep_insertion_order_and_negative_elapsed_clamps_to_zero() {
    let mut open = OpenCalls::default();
    open.insert(
        "a".into(),
        PendingCall {
            label: "A".into(),
            started_at: 5.0,
        },
    );
    open.insert(
        "b".into(),
        PendingCall {
            label: "B".into(),
            started_at: 5.0,
        },
    );
    open.insert(
        "c".into(),
        PendingCall {
            label: "C".into(),
            started_at: 50.0,
        },
    );
    let snap = pending_snapshot(&open, 10.0, 6);
    assert_eq!(
        snap.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(),
        ["A", "B", "C"]
    );
    assert_eq!(snap[2].elapsed_ms, 0.0);
}

#[test]
fn numeric_tool_call_ids_are_stringified() {
    let mut open = OpenCalls::default();
    track_tool_call(&mut open, &json!({"toolCallId":7,"kind":"read"}), 0.0);
    assert!(open.contains("7"));
    settle_tool_call(&mut open, &json!({"toolCallId":7,"status":"cancelled"}));
    assert!(open.is_empty());
}

#[test]
fn every_terminal_status_closes_and_unknown_ones_do_not() {
    for st in ["completed", "failed", "rejected", "cancelled", "canceled"] {
        let mut open = OpenCalls::default();
        track_tool_call(&mut open, &json!({"toolCallId":"a"}), 0.0);
        settle_tool_call(&mut open, &json!({"toolCallId":"a","status":st}));
        assert!(open.is_empty(), "{st}");
    }
    let mut open = OpenCalls::default();
    track_tool_call(&mut open, &json!({"toolCallId":"a"}), 0.0);
    settle_tool_call(&mut open, &json!({"toolCallId":"a","status":"pending"}));
    assert_eq!(open.len(), 1);
}

#[test]
fn label_cap_ends_with_an_ellipsis() {
    let l = pending_label(&json!({"kind":"k","title":"é".repeat(120)}));
    assert_eq!(l.chars().count(), 80);
    assert!(l.ends_with('\u{2026}'));
}
