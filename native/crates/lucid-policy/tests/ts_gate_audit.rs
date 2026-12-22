// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Port of `desktop/gate_audit.test.ts`.

use lucid_policy::gate_audit::gate_deny_reason;

#[test]
fn ts_gate_audit_an_explicit_deny_optionid_denied_by_you_your_decision() {
    assert_eq!(gate_deny_reason(Some("exec:deny"), false), "denied by you");
    assert_eq!(
        gate_deny_reason(Some("egress:deny"), false),
        "denied by you"
    );
}

#[test]
fn ts_gate_audit_no_optionid_turn_ended_disconnected_while_pending_fail_closed_not_you() {
    // TS null and undefined both map to None.
    assert_eq!(gate_deny_reason(None, false), "fail-closed (turn ended)");
    assert_eq!(gate_deny_reason(None, false), "fail-closed (turn ended)");
    // Empty string is falsy in TS too.
    assert_eq!(
        gate_deny_reason(Some(""), false),
        "fail-closed (turn ended)"
    );
}

#[test]
fn ts_gate_audit_a_timeout_fail_closed_no_response_not_you_even_if_an_optionid_were_present() {
    assert_eq!(
        gate_deny_reason(None, true),
        "fail-closed (no response in 5m)"
    );
    assert_eq!(
        gate_deny_reason(Some("exec:deny"), true),
        "fail-closed (no response in 5m)"
    );
}
