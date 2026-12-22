// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What opening a session does: never stop Main's work unless the user chose to, never put one
//! session in two omp processes.
//!
//! Port of `desktop/renderer/session_switch.ts` (ADR-0403), with `promoteRefusal` from
//! `composer_target.ts` and `laneHoldsSession` from `session_owner.ts`.

#![expect(
    clippy::todo,
    clippy::needless_pass_by_value,
    unused_variables,
    dead_code,
    reason = "packet skeleton"
)]

/// Where a session is live.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SessionLive {
    /// Loaded in Main.
    Main {
        /// Main is working.
        busy: bool,
    },
    /// Held by a spoke.
    Spoke {
        /// Lane id.
        lane_id: String,
        /// Agent name.
        name: String,
        /// Lane status as the fleet reports it.
        status: String,
    },
}

/// The state color of a badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum BadgeTone {
    /// Working.
    Work,
    /// Needs approval.
    Ask,
    /// Awaiting input.
    Ready,
    /// Done.
    Done,
    /// Anything else.
    Dim,
}

/// The sidebar line for a live session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveBadge {
    /// Text.
    pub text: String,
    /// Color.
    pub tone: BadgeTone,
}

/// A lane as the fleet reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchLane {
    /// Lane id.
    pub id: String,
    /// Session it holds.
    pub session_id: Option<String>,
    /// Status.
    pub status: String,
}

/// Input of [`plan_session_switch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchState {
    /// Why Main cannot switch without stopping work; `None` or empty when idle.
    pub busy: Option<String>,
    /// The session Main holds.
    pub main_session_id: Option<String>,
    /// The session the user asked for.
    pub target_id: String,
    /// Every lane.
    pub lanes: Vec<SwitchLane>,
}

/// What opening the target does.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SwitchPlan {
    /// Open in Main.
    Load,
    /// Attach the composer to the spoke holding it.
    Promote {
        /// Lane id.
        lane_id: String,
    },
    /// The spoke cannot attach now.
    Refuse {
        /// Why.
        reason: String,
    },
    /// Main is working: ask the user.
    Ask {
        /// The engine's reason.
        reason: String,
    },
}

/// The engine's answer to the load/new request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SwitchAnswer {
    /// Switched.
    pub ok: bool,
    /// Busy reason from a 409.
    pub busy: Option<String>,
    /// The session Main kept.
    pub session_id: Option<String>,
    /// The lane holding the target.
    pub held_by: Option<String>,
}

/// What the UI does with the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SwitchOutcome {
    /// Switched.
    Done,
    /// Drive the holding spoke.
    Attach {
        /// Lane id.
        lane_id: String,
    },
    /// Reload the session Main kept.
    ShowHolder {
        /// Its id.
        holder_id: String,
        /// Why.
        reason: String,
    },
    /// The view already matches; probe the live turn.
    Recheck {
        /// Why.
        reason: String,
    },
    /// No answer: never treat as switched.
    Unconfirmed,
}

/// Every string on the switch sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchSheetCopy {
    /// Heading.
    pub title: String,
    /// Explanation.
    pub body: String,
    /// Open-as-agent button.
    pub spoke: String,
    /// Its hint.
    pub spoke_hint: String,
    /// Stop button.
    pub stop: String,
    /// Cancel button.
    pub stay: String,
}

/// Numbers each open so that a preflight that lands late is discarded.
#[derive(Debug, Default)]
pub struct SwitchGeneration(u64);

impl SwitchGeneration {
    /// Call before starting a preflight; supersedes all earlier ones.
    pub fn begin(&mut self) -> u64 {
        todo!()
    }

    /// `result`, unless a later [`Self::begin`] happened.
    pub fn current<T>(&self, generation: u64, result: T) -> Option<T> {
        todo!()
    }
}

/// A lane whose child is gone no longer holds its session.
pub fn lane_holds_session(status: &str) -> bool {
    todo!()
}

/// Why a lane in `status` cannot be attached; `None` when it can. Unknown statuses refuse.
pub fn promote_refusal(status: &str) -> Option<&'static str> {
    todo!()
}

/// The sidebar badge; `None` for disk-only or an idle Main session.
pub fn live_badge(live: Option<&SessionLive>) -> Option<LiveBadge> {
    todo!()
}

/// Decides what opening the target does.
pub fn plan_session_switch(state: &SwitchState) -> SwitchPlan {
    todo!()
}

/// Decides what the engine's answer means. `target_id` is `None` for New session.
pub fn switch_outcome(answer: &SwitchAnswer, target_id: Option<&str>) -> SwitchOutcome {
    todo!()
}

/// Sheet copy. `target` is `None` for New session.
pub fn switch_sheet_copy(
    main: Option<&str>,
    target: Option<&str>,
    reason: &str,
) -> SwitchSheetCopy {
    todo!()
}

/// A spoke name from a session title: one line, at most 48 characters, never empty.
pub fn spoke_name_for(title: Option<&str>) -> String {
    todo!()
}
