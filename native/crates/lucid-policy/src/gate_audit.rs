// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/gate_audit.ts`.

/// Human-readable reason a gate approval was denied (timeout, turn ended, or explicit deny).
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors the TS signature gateDenyReason(optionId, timedOut)"
)]
pub fn gate_deny_reason(option_id: Option<&str>, timed_out: bool) -> String {
    if timed_out {
        return "fail-closed (no response in 5m)".to_string();
    }
    if option_id.is_none_or(str::is_empty) {
        return "fail-closed (turn ended)".to_string();
    }
    "denied by you".to_string()
}
