// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a goal lets the agent do without a person: port of `dialRow()` of `desktop/goal_dial.ts` and of `dialStops()`
//! and the goal's branch for commands in `desktop/acp_backend.ts`.

use lucid_policy::exec_policy::{
    DialType, ExecClass, ExecStore, LoopDial, LoopVerdict, loop_exec_verdict, managed_denied,
};
use lucid_policy::managed_config::RiskTier;
use serde_json::Value;

use super::Request;

/// Which rule of a goal kept a call from running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the report names each")]
pub enum StopRule {
    /// The organization denies the program.
    Managed,
    /// A command that always needs a person.
    Catastrophic,
    /// The dial stands below the call.
    Dial,
    /// The address has used up its calls. Another rule may still allow it, or a person.
    Budget,
}

impl StopRule {
    /// As the report of a goal names it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Managed => "managed-deny",
            Self::Catastrophic => "catastrophic",
            Self::Dial => "risk-dial",
            Self::Budget => "call-budget",
        }
    }
}

/// A call that a goal kept from running.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GoalStop {
    /// The rule.
    pub rule: StopRule,
    /// The program, or the tool.
    pub tool: String,
    /// The risk of the call.
    pub tier: RiskTier,
    /// `critical`, `high` or `medium`, for the audit.
    pub severity: &'static str,
    /// Why, for the audit.
    pub reason: String,
}

impl GoalStop {
    pub(super) fn budget() -> Self {
        Self {
            rule: StopRule::Budget,
            tool: "egress".to_owned(),
            tier: RiskTier::T2,
            severity: "medium",
            reason: "the address has used up its calls for this goal".to_owned(),
        }
    }
}

/// An edit that removes a file: `op` of a patch, a line of `apply_patch`, a line of a hashline edit.
fn deletes(input: &Value) -> bool {
    let removes = |line: &str| {
        let line = line.trim_end();
        line == "REM"
            || line
                .strip_prefix("*** Delete File: ")
                .is_some_and(|file| !file.is_empty())
    };
    input["op"] == "delete"
        || input["edits"]
            .as_array()
            .is_some_and(|edits| edits.iter().any(deletes))
        || input["input"]
            .as_str()
            .is_some_and(|text| text.lines().any(removes))
}

/// The row of a call that is no command and reaches nothing outside, or none.
pub(super) fn row_of(request: &Request<'_>) -> Option<DialType> {
    let row = |name: &str| match name {
        "write" | "edit" | "ast_edit" | "lsp" | "move" => Some(DialType::Edit),
        "delete" => Some(DialType::Delete),
        "task" => Some(DialType::Subagent),
        _ => None,
    };
    let row = request
        .tool
        .and_then(row)
        .or_else(|| request.kind.and_then(row))?;
    // A title decides nothing, but one that says so is enough to be careful.
    let removes = request.kind == Some("delete")
        || request.arguments.is_some_and(deletes)
        || (request.agents_title).is_some_and(|title| title.starts_with("Delete "));
    Some(if row == DialType::Edit && removes {
        DialType::Delete
    } else {
        row
    })
}

/// Why `dial` keeps a call of `row` from running, or none.
pub(super) fn stopped(dial: &LoopDial, row: DialType, tool: &str) -> Option<GoalStop> {
    let at = dial.get(&row).copied().unwrap_or(RiskTier::T0);
    (at < row.tier()).then(|| GoalStop {
        rule: StopRule::Dial,
        tool: tool.chars().take(40).collect(),
        tier: row.tier(),
        severity: if row.tier() == RiskTier::T3 {
            "high"
        } else {
            "medium"
        },
        reason: format!("the /goal dial for {} is at {}", row.as_str(), at.as_str()),
    })
}

/// The same of a command.
pub(super) fn command_stopped(
    store: &ExecStore,
    class: &ExecClass,
    dial: &LoopDial,
) -> Option<GoalStop> {
    let at = dial.get(&DialType::Shell).copied();
    if loop_exec_verdict(store, class, at) == LoopVerdict::Auto {
        return None;
    }
    let rule = if managed_denied(store, class).is_some() {
        StopRule::Managed
    } else if class.always_prompt {
        StopRule::Catastrophic
    } else {
        StopRule::Dial
    };
    Some(GoalStop {
        rule,
        tool: class.key.clone().unwrap_or_else(|| "shell".to_owned()),
        tier: class.tier,
        severity: if class.always_prompt {
            "critical"
        } else {
            "high"
        },
        reason: class.reason.clone(),
    })
}
