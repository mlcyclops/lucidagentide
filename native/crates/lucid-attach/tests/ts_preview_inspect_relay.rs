// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/preview_inspect_relay.test.ts` (P-PREVIEW.6b, ADR-0153).
//! The TS promise is an mpsc receiver here. TS "non-string field dropped" cases are unrepresentable
//! (fields are `Option<String>`), so those asserts check the absent fields stay `None`.

use lucid_attach::preview_inspect_relay::{
    InspectCommand, InspectRelay, QueuedInspect, RelayStats,
};
use std::sync::mpsc::TryRecvError;

fn cmd(selector: Option<&str>, what: Option<&str>) -> InspectCommand {
    InspectCommand {
        selector: selector.map(String::from),
        what: what.map(String::from),
        ..InspectCommand::default()
    }
}

#[test]
fn ts_preview_inspect_relay_enqueue_next_resolve_round_trips_the_result_to_the_tools_promise() {
    let mut r: InspectRelay<String> = InspectRelay::new();
    let (id, rx) = r.enqueue(&cmd(Some("#app"), Some("summary")));
    let taken = r.next();
    assert_eq!(
        taken,
        Some(QueuedInspect {
            id: id.clone(),
            command: cmd(Some("#app"), Some("summary"))
        })
    );
    assert_eq!(
        r.stats(),
        RelayStats {
            queued: 0,
            waiting: 1
        }
    );
    assert!(r.resolve(&id, "count1".to_string()));
    assert_eq!(rx.recv().expect("result delivered"), "count1");
    assert_eq!(
        r.stats(),
        RelayStats {
            queued: 0,
            waiting: 0
        }
    );
}

#[test]
fn ts_preview_inspect_relay_fifo_across_multiple_commands_unique_ids() {
    let mut r: InspectRelay<String> = InspectRelay::new();
    let (a, _ra) = r.enqueue(&cmd(None, Some("errors")));
    let (b, _rb) = r.enqueue(&cmd(Some("button"), None));
    assert_ne!(a, b);
    assert_eq!(r.next().expect("a").id, a);
    assert_eq!(r.next().expect("b").id, b);
    assert_eq!(r.next(), None);
}

#[test]
fn ts_preview_inspect_relay_commands_are_sanitized_string_only_length_capped() {
    let mut r: InspectRelay<String> = InspectRelay::new();
    let _rx = r.enqueue(&cmd(Some(&"x".repeat(1000)), None));
    let c = r.next().expect("queued").command;
    assert_eq!(c.selector.expect("selector kept").len(), 400);
    assert_eq!(c.what, None);
}

#[test]
fn ts_preview_inspect_relay_carries_structured_action_commands_p_preview_6c_action_value_length_capped()
 {
    let mut r: InspectRelay<String> = InspectRelay::new();
    let full = InspectCommand {
        action: Some("type".into()),
        selector: Some("#name".into()),
        value: Some("y".repeat(5000)),
        what: None,
    };
    let _rx = r.enqueue(&full);
    let c = r.next().expect("queued").command;
    assert_eq!(c.action.as_deref(), Some("type"));
    assert_eq!(c.selector.as_deref(), Some("#name"));
    assert_eq!(c.value.expect("value kept").len(), 2000);
    let _rx2 = r.enqueue(&InspectCommand {
        selector: Some("#b".into()),
        ..InspectCommand::default()
    });
    assert_eq!(r.next().expect("queued").command.action, None);
}

#[test]
fn ts_preview_inspect_relay_abandon_timeout_drops_a_still_queued_command_and_resolves_its_waiter() {
    let mut r: InspectRelay<String> = InspectRelay::new();
    let (id, rx) = r.enqueue(&cmd(None, Some("summary")));
    r.abandon(&id, "timed out".to_string());
    assert_eq!(rx.recv().expect("abandon result"), "timed out");
    assert_eq!(r.next(), None);
    assert_eq!(
        r.stats(),
        RelayStats {
            queued: 0,
            waiting: 0
        }
    );
    assert_eq!(rx.try_recv(), Err(TryRecvError::Disconnected));
}

#[test]
fn ts_preview_inspect_relay_resolve_of_an_unknown_late_id_is_a_no_op_false() {
    let mut r: InspectRelay<String> = InspectRelay::new();
    assert!(!r.resolve("nope", String::new()));
}
