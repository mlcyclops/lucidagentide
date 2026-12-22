// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The collapsed toolbox badge for failed tool-call actions (`toolfail_group.ts`), as a text model: the
//! badge tooltip, and per action the tool, reason, attempted command and full error. Never a security
//! event. egui renders plain text, so the TS HTML escaping has no counterpart here.

/// The expanded list's title (and the badge tooltip's heading).
pub const TOOL_CALL_ACTIONS: &str = "Tool Call Actions";

/// One failed tool-call action.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolFailEntry {
    /// The tool name.
    pub tool: String,
    /// The one-line chip reason ("tool failed: ..." / "tool did not run: ...").
    pub reason: String,
    /// The command the call attempted, bare (no `$ ` prefix).
    pub command: Option<String>,
    /// The full multi-line error text.
    pub detail: Option<String>,
}

impl ToolFailEntry {
    /// The attempted command with its `$ ` marker, when the call carried one.
    #[must_use]
    pub fn command_line(&self) -> Option<String> {
        self.command
            .as_deref()
            .filter(|c| !c.is_empty())
            .map(|c| format!("$ {c}"))
    }

    /// The full error block, unless the one-line reason already shows it (compared whitespace-flattened).
    #[must_use]
    pub fn shown_detail(&self) -> Option<&str> {
        let detail = self.detail.as_deref()?;
        let flat = detail.split_whitespace().collect::<Vec<_>>().join(" ");
        (!flat.is_empty() && !self.reason.contains(&flat)).then_some(detail)
    }
}

/// Whether the failed-call list is expanded under its badge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum GroupState {
    /// Only the badge shows.
    #[default]
    Collapsed,
    /// The badge and the "Tool Call Actions" list show.
    Open,
}

/// The badge tooltip body: "2 tool calls failed or did not run. Click to expand · not a security block".
#[must_use]
pub fn group_tooltip(count: usize, state: GroupState) -> String {
    format!(
        "{count} tool call{} failed or did not run. Click to {} \u{b7} not a security block",
        if count == 1 { "" } else { "s" },
        if state == GroupState::Open {
            "collapse"
        } else {
            "expand"
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fail() -> ToolFailEntry {
        ToolFailEntry {
            tool: "execute".into(),
            reason: "tool failed: command not found: make".into(),
            command: Some("make demo-P-SANDBOX.1 && bun test harness".into()),
            detail: Some("error: command not found: make\nCommand exited with code 127".into()),
        }
    }

    #[test]
    fn tooltip_counts_and_wording() {
        let closed = GroupState::Collapsed;
        assert!(group_tooltip(1, closed).contains("1 tool call failed"));
        assert!(group_tooltip(2, closed).contains("2 tool calls failed"));
        assert!(group_tooltip(1, closed).contains("not a security block"));
        assert!(group_tooltip(1, closed).contains("Click to expand"));
        assert!(group_tooltip(1, GroupState::Open).contains("Click to collapse"));
    }

    #[test]
    fn row_shows_command_and_detail() {
        let f = fail();
        assert_eq!(
            f.command_line().as_deref(),
            Some("$ make demo-P-SANDBOX.1 && bun test harness")
        );
        assert_eq!(
            f.shown_detail(),
            Some("error: command not found: make\nCommand exited with code 127")
        );
    }

    #[test]
    fn no_command_no_line() {
        assert_eq!(
            ToolFailEntry {
                command: None,
                ..fail()
            }
            .command_line(),
            None
        );
    }

    #[test]
    fn detail_already_in_reason_is_not_duplicated() {
        let f = ToolFailEntry {
            reason: "tool failed: boom".into(),
            detail: Some("boom".into()),
            ..fail()
        };
        assert_eq!(f.shown_detail(), None);
    }

    #[test]
    fn multi_line_detail_renders_even_when_first_line_overlaps() {
        let f = ToolFailEntry {
            reason: "tool failed: boom".into(),
            detail: Some("boom\nexit code 1".into()),
            ..fail()
        };
        assert_eq!(f.shown_detail(), Some("boom\nexit code 1"));
    }
}
