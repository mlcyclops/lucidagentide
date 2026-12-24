// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What opening a session does: never stop Main's work unless the user chose to, never put one
//! session in two omp processes.
//!
//! Port of `desktop/renderer/session_switch.ts` (ADR-0403), with `promoteRefusal` from
//! `composer_target.ts` and `laneHoldsSession` from `session_owner.ts`.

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
        self.0 += 1;
        self.0
    }

    /// `result`, unless a later [`Self::begin`] happened.
    pub fn current<T>(&self, generation: u64, result: T) -> Option<T> {
        (generation == self.0).then_some(result)
    }
}

/// A lane whose child is gone no longer holds its session.
pub fn lane_holds_session(status: &str) -> bool {
    status != "stopped" && status != "error"
}

/// Why a lane in `status` cannot be attached; `None` when it can. Unknown statuses refuse.
pub fn promote_refusal(status: &str) -> Option<String> {
    let s = status.trim().to_lowercase();
    let reason = match s.as_str() {
        // The whole point of the feature: take over a lane that is mid-turn, without disturbing it.
        "working" | "awaiting-input" | "done" => return None,
        "starting" => {
            "This agent is still starting and has no session yet. Open it once it reports its first status."
        }
        "needs-approval" => {
            "This agent is waiting on a permission decision. Answer it on its card, then open it."
        }
        "stopped" => {
            "This agent is stopped and its child process is gone. Respawn it, then open it."
        }
        "error" => {
            "This agent ended in an error and its child process is gone. Respawn it, then open it."
        }
        // Fail-closed: an unreported or unrecognized status is NOT evidence that attaching is safe.
        "" => {
            "This agent did not report a status, so opening it is refused. Refresh the fleet and try again."
        }
        other => {
            return Some(format!(
                "This agent reports an unrecognized status \"{}\", so opening it is refused. Refresh the fleet and try again.",
                clip_to(other, 40)
            ));
        }
    };
    Some(reason.to_owned())
}

/// The sidebar badge; `None` for disk-only or an idle Main session.
pub fn live_badge(live: Option<&SessionLive>) -> Option<LiveBadge> {
    match live {
        None | Some(SessionLive::Main { busy: false }) => None,
        Some(SessionLive::Main { busy: true }) => Some(LiveBadge {
            text: "working in Main".into(),
            tone: BadgeTone::Work,
        }),
        Some(SessionLive::Spoke { name, status, .. }) => {
            let spoke = format!("agent \"{}\"", clip(name));
            let (words, tone) = match status.as_str() {
                "working" => ("working", BadgeTone::Work),
                "needs-approval" => ("needs your approval", BadgeTone::Ask),
                "awaiting-input" => ("ready", BadgeTone::Ready),
                "done" => ("done", BadgeTone::Done),
                other => (other, BadgeTone::Dim),
            };
            Some(LiveBadge {
                text: format!("{spoke} \u{b7} {words}"),
                tone,
            })
        }
    }
}

/// Decides what opening the target does.
pub fn plan_session_switch(state: &SwitchState) -> SwitchPlan {
    let owner = state.lanes.iter().find(|l| {
        l.session_id.as_deref() == Some(state.target_id.as_str()) && lane_holds_session(&l.status)
    });
    if let Some(owner) = owner {
        return match promote_refusal(&owner.status) {
            Some(reason) => SwitchPlan::Refuse { reason },
            None => SwitchPlan::Promote {
                lane_id: owner.id.clone(),
            },
        };
    }
    // Main's own session: resumeSession adopts the live turn (or re-shows the idle one). Nothing is stopped.
    if state
        .main_session_id
        .as_deref()
        .is_some_and(|id| !id.is_empty() && id == state.target_id)
    {
        return SwitchPlan::Load;
    }
    match state.busy.as_deref() {
        Some(reason) if !reason.is_empty() => SwitchPlan::Ask {
            reason: reason.into(),
        },
        _ => SwitchPlan::Load,
    }
}

/// Decides what the engine's answer means. `target_id` is `None` for New session.
pub fn switch_outcome(answer: &SwitchAnswer, target_id: Option<&str>) -> SwitchOutcome {
    if let Some(lane_id) = &answer.held_by {
        return SwitchOutcome::Attach {
            lane_id: lane_id.clone(),
        };
    }
    if let Some(reason) = answer.busy.as_deref().filter(|r| !r.is_empty()) {
        // 409 busy naming another session: the engine kept THAT one; reload the holder.
        // Busy on the target itself, or naming nothing: the view already matches; recheck.
        let holder = answer
            .session_id
            .as_deref()
            .filter(|id| !id.is_empty() && Some(*id) != target_id);
        return match holder {
            Some(holder_id) => SwitchOutcome::ShowHolder {
                holder_id: holder_id.into(),
                reason: reason.into(),
            },
            None => SwitchOutcome::Recheck {
                reason: reason.into(),
            },
        };
    }
    if answer.ok {
        SwitchOutcome::Done
    } else {
        // No answer: never treat as a completed switch; fail closed.
        SwitchOutcome::Unconfirmed
    }
}

/// Sheet copy. `target` is `None` for New session.
pub fn switch_sheet_copy(
    main: Option<&str>,
    target: Option<&str>,
    reason: &str,
) -> SwitchSheetCopy {
    // TS truthiness: an empty main title or target counts as absent; `Some("")` is New session.
    let main = main.filter(|m| !m.is_empty());
    let target = target.filter(|t| !t.is_empty());
    let running = main.map_or_else(
        || "The main session".to_string(),
        |m| format!("\"{}\"", clip(m)),
    );
    let next = target.map_or_else(
        || "a new session".to_string(),
        |t| format!("\"{}\"", clip(t)),
    );
    let mut sentence = next.chars();
    let sentence = match sentence.next() {
        Some(first) => format!("{}{rest}", first.to_uppercase(), rest = sentence.as_str()),
        None => next.clone(),
    };
    SwitchSheetCopy {
        title: format!("{running} is still working"),
        body: format!("Opening {next} here would stop it ({reason}). Choose how to open it."),
        spoke: if target.is_some() {
            "Open as an agent".into()
        } else {
            "Start it as an agent".into()
        },
        spoke_hint: format!(
            "{running} keeps running in Main. {sentence} opens in its own agent, and this composer drives it."
        ),
        stop: if target.is_some() {
            "Stop it and switch".into()
        } else {
            "Stop it and start new".into()
        },
        stay: "Stay here".into(),
    }
}

/// A spoke name from a session title: one line, at most 48 characters, never empty.
pub fn spoke_name_for(title: Option<&str>) -> String {
    let t = title
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if t.is_empty() {
        "Session".into()
    } else {
        clip(&t)
    }
}

const TITLE_MAX: usize = 48;

/// Bounds a display title by `char`, the 48th character being an ellipsis.
fn clip(s: &str) -> String {
    clip_to(s, TITLE_MAX)
}

/// Bounds `s` to `max` chars, the last one an ellipsis when it was longer.
fn clip_to(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        let cut: String = s.chars().take(max - 1).collect();
        format!("{cut}\u{2026}")
    }
}
