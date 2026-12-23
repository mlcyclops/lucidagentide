// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which run of a goal's command counts as its proof. The updates have the form omp 19.6.0 and 19.8.12 send.

#![expect(
    clippy::needless_pass_by_value,
    reason = "short test helpers; an empty list needs no print"
)]

use lucid_jobs::run::proof::{CommandWatch, Proof};
use serde_json::{Value, json};

const CMD: &str = "cargo test -p demo";

fn call(id: &str, kind: &str, input: Value) -> Value {
    json!({ "sessionUpdate": "tool_call", "toolCallId": id, "kind": kind, "status": "pending", "rawInput": input })
}

fn bash(id: &str, command: &str) -> Value {
    call(
        id,
        "execute",
        json!({ "command": command, "i": "Checking" }),
    )
}

fn ended(id: &str, status: &str, details: Value) -> Value {
    json!({ "sessionUpdate": "tool_call_update", "toolCallId": id, "status": status, "rawOutput": { "content": [], "details": details } })
}

fn watch(updates: &[Value]) -> Proof {
    let mut w = CommandWatch::new(CMD);
    for u in updates {
        w.update(u);
    }
    w.proof()
}

#[test]
fn a_run_that_ended_with_exit_code_0_passes() {
    let ok = ended("a", "completed", json!({ "wallTimeMs": 3 }));
    assert_eq!(watch(&[bash("a", CMD), ok.clone()]), Proof::Passed);
    let zero = ended("a", "completed", json!({ "exitCode": 0 }));
    assert_eq!(watch(&[bash("a", CMD), zero]), Proof::Passed);
    let progress =
        json!({ "sessionUpdate": "tool_call_update", "toolCallId": "a", "status": "in_progress" });
    assert_eq!(watch(&[bash("a", CMD), progress, ok]), Proof::Passed);
}

#[test]
fn nothing_passes_before_the_command_ran() {
    assert_eq!(watch(&[]), Proof::NotRun);
    assert_eq!(watch(&[bash("a", CMD)]), Proof::Running);
    let progress =
        json!({ "sessionUpdate": "tool_call_update", "toolCallId": "a", "status": "in_progress" });
    assert_eq!(watch(&[bash("a", CMD), progress]), Proof::Running);
}

#[test]
fn only_exactly_that_command_counts() {
    let ok = |id| ended(id, "completed", json!({}));
    for other in [
        "cargo test -p demo ",
        "cargo test -p demo; true",
        "cargo test",
        "true # cargo test -p demo",
        "CARGO TEST -P DEMO",
    ] {
        assert_eq!(
            watch(&[bash("a", other), ok("a")]),
            Proof::NotRun,
            "{other:?}"
        );
    }
}

#[test]
fn only_a_shell_call_counts() {
    let ok = ended("a", "completed", json!({}));
    // Another tool whose argument reads like the command.
    for (kind, input) in [
        ("search", json!({ "pattern": CMD })),
        ("search", json!({ "command": CMD })),
        ("read", json!({ "path": CMD })),
        ("other", json!({ "command": CMD })),
        ("fetch", json!({ "url": CMD })),
    ] {
        assert_eq!(
            watch(&[call("a", kind, input.clone()), ok.clone()]),
            Proof::NotRun,
            "{kind} {input}"
        );
    }
    // A command that is not text.
    assert_eq!(
        watch(&[call("a", "execute", json!({ "command": [CMD] })), ok]),
        Proof::NotRun
    );
}

#[test]
fn a_run_started_as_a_service_never_counts() {
    let named = call("a", "execute", json!({ "command": CMD, "name": "tests" }));
    assert_eq!(
        watch(&[named, ended("a", "completed", json!({}))]),
        Proof::NotRun
    );
}

#[test]
fn a_run_moved_to_the_background_has_not_ended() {
    let moved = ended("a", "completed", json!({ "async": { "state": "running" } }));
    assert_eq!(watch(&[bash("a", CMD), moved.clone()]), Proof::Running);
    // Its end comes as a later update of the same call, and replaces what was said.
    let failed = ended("a", "failed", json!({ "exitCode": 3 }));
    assert_eq!(
        watch(&[bash("a", CMD), moved.clone(), failed]),
        Proof::Failed(Some(3))
    );
    let done = ended(
        "a",
        "completed",
        json!({ "async": { "state": "completed" } }),
    );
    assert_eq!(watch(&[bash("a", CMD), moved, done]), Proof::Passed);
    let other_state = ended("a", "completed", json!({ "async": { "state": "queued" } }));
    assert_eq!(watch(&[bash("a", CMD), other_state]), Proof::Running);
    let odd = ended("a", "completed", json!({ "async": "running" }));
    assert_eq!(watch(&[bash("a", CMD), odd]), Proof::Running);
}

#[test]
fn a_failed_run_does_not_pass() {
    let run = bash("a", CMD);
    assert_eq!(
        watch(&[run.clone(), ended("a", "failed", json!({ "exitCode": 3 }))]),
        Proof::Failed(Some(3))
    );
    assert_eq!(
        watch(&[run.clone(), ended("a", "failed", json!({}))]),
        Proof::Failed(None)
    );
    assert_eq!(
        watch(&[run.clone(), ended("a", "rejected", json!({}))]),
        Proof::Failed(None)
    );
    // "completed" beside an exit code that is not 0.
    assert_eq!(
        watch(&[
            run.clone(),
            ended("a", "completed", json!({ "exitCode": 1 }))
        ]),
        Proof::Failed(Some(1))
    );
    assert_eq!(
        watch(&[
            run.clone(),
            ended("a", "completed", json!({ "exitCode": "0" }))
        ]),
        Proof::Failed(None)
    );
    // A status this code does not know.
    assert_eq!(
        watch(&[run, ended("a", "finished", json!({}))]),
        Proof::Running
    );
}

#[test]
fn later_updates_of_the_same_call_replace_the_result() {
    let run = bash("a", CMD);
    let ok = ended("a", "completed", json!({}));
    let bad = ended("a", "failed", json!({ "exitCode": 2 }));
    assert_eq!(
        watch(&[run.clone(), ok.clone(), bad.clone()]),
        Proof::Failed(Some(2))
    );
    assert_eq!(watch(&[run.clone(), bad, ok.clone()]), Proof::Passed);
    // The call turns out to be another command.
    let renamed = json!({ "sessionUpdate": "tool_call_update", "toolCallId": "a", "status": "completed", "rawInput": { "command": "true" } });
    assert_eq!(watch(&[run, ok, renamed]), Proof::NotRun);
    // The command arrives only with an update.
    let late = json!({ "sessionUpdate": "tool_call_update", "toolCallId": "a", "status": "completed", "rawInput": { "command": CMD } });
    assert_eq!(
        watch(&[call("a", "execute", Value::Null), late]),
        Proof::Passed
    );
}

#[test]
fn the_last_run_decides() {
    let ok = |id| ended(id, "completed", json!({}));
    let bad = |id| ended(id, "failed", json!({ "exitCode": 1 }));
    assert_eq!(
        watch(&[bash("a", CMD), ok("a"), bash("b", CMD), bad("b")]),
        Proof::Failed(Some(1))
    );
    assert_eq!(
        watch(&[bash("a", CMD), bad("a"), bash("b", CMD), ok("b")]),
        Proof::Passed
    );
    assert_eq!(
        watch(&[bash("a", CMD), ok("a"), bash("b", CMD)]),
        Proof::Running
    );
    // The end of an earlier run that comes late changes nothing.
    assert_eq!(
        watch(&[bash("a", CMD), bash("b", CMD), bad("b"), ok("a")]),
        Proof::Failed(Some(1))
    );
}

#[test]
fn a_call_that_can_change_a_file_after_the_run_takes_the_proof_away() {
    let pass = [bash("a", CMD), ended("a", "completed", json!({}))];
    for (kind, input) in [
        ("edit", json!({ "path": "src/lib.rs" })),
        ("delete", json!({ "path": "src/lib.rs" })),
        ("move", json!({ "path": "a" })),
        ("execute", json!({ "command": "sed -i s/a/b/ src/lib.rs" })),
        ("execute", json!({ "command": CMD, "name": "svc" })),
        ("other", json!({})),
        ("switch_mode", json!({})),
    ] {
        let mut all = pass.to_vec();
        all.push(call("b", kind, input.clone()));
        assert_eq!(watch(&all), Proof::ChangedAfter, "{kind} {input}");
    }
    // A call without a kind is not known to be harmless.
    let mut all = pass.to_vec();
    all.push(json!({ "sessionUpdate": "tool_call", "toolCallId": "b" }));
    assert_eq!(watch(&all), Proof::ChangedAfter);
    // Reading does not.
    for kind in ["read", "search", "think", "fetch"] {
        let mut all = pass.to_vec();
        all.push(call("b", kind, json!({})));
        assert_eq!(watch(&all), Proof::Passed, "{kind}");
    }
    // A change before the run is what the run tested.
    assert_eq!(
        watch(&[
            call("w", "edit", json!({})),
            bash("a", CMD),
            ended("a", "completed", json!({}))
        ]),
        Proof::Passed
    );
    // The run after the change counts again.
    let mut all = pass.to_vec();
    all.extend([
        call("b", "edit", json!({})),
        bash("c", CMD),
        ended("c", "completed", json!({})),
    ]);
    assert_eq!(watch(&all), Proof::Passed);
}

#[test]
fn a_call_that_first_looked_harmless_and_then_is_not_takes_the_proof_away() {
    let mut all = vec![
        bash("a", CMD),
        ended("a", "completed", json!({})),
        call("b", "read", json!({})),
    ];
    all.push(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "b", "kind": "edit", "status": "completed" }));
    assert_eq!(watch(&all), Proof::ChangedAfter);
}

#[test]
fn updates_that_are_no_tool_calls_change_nothing() {
    let mut all = vec![bash("a", CMD), ended("a", "completed", json!({}))];
    all.push(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": CMD } }));
    all.push(json!({ "sessionUpdate": "usage_update", "used": 1 }));
    all.push(json!({ "sessionUpdate": "tool_call_update", "status": "failed" }));
    all.push(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "never-announced", "status": "failed" }));
    all.push(Value::Null);
    assert_eq!(watch(&all), Proof::Passed);
}

#[test]
fn more_calls_than_are_kept_prove_nothing() {
    let mut w = CommandWatch::new(CMD);
    w.update(&bash("a", CMD));
    w.update(&ended("a", "completed", json!({})));
    for i in 0..5000 {
        w.update(&call(&format!("r{i}"), "read", json!({})));
    }
    assert_eq!(w.proof(), Proof::TooMany);
    // Until the command runs again.
    w.update(&bash("z", CMD));
    w.update(&ended("z", "completed", json!({})));
    assert_eq!(w.proof(), Proof::Passed);
}
