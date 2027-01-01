// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/session_owner.ts`: one omp session, one owner.

/// Whether a lane in `status` still holds its session.
#[must_use]
pub fn lane_holds_session(status: &str) -> bool {
    status != "stopped" && status != "error"
}

/// A fleet lane that may own a session.
#[derive(Debug)]
pub struct OwnerLane {
    /// Lane id.
    pub id: String,
    /// Lane name.
    pub name: String,
    /// Session the lane holds.
    pub session_id: Option<String>,
    /// Lane status.
    pub status: String,
}

/// The main chat's session state.
#[derive(Debug)]
pub struct MainState {
    /// Main session id.
    pub session_id: Option<String>,
    /// Whether a turn is running.
    pub busy: bool,
}

/// Who currently owns a session.
#[derive(Clone, Debug, PartialEq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS port; callers match it exhaustively"
)]
pub enum SessionLive {
    /// The main chat.
    Main {
        /// Whether a turn is running.
        busy: bool,
    },
    /// A fleet lane.
    Spoke {
        /// Lane id.
        lane_id: String,
        /// Lane name.
        name: String,
        /// Lane status.
        status: String,
    },
}

/// Owner of session `id`, lanes first.
#[must_use]
pub fn session_live(id: &str, main: &MainState, lanes: &[OwnerLane]) -> Option<SessionLive> {
    if let Some(l) = lanes
        .iter()
        .find(|l| l.session_id.as_deref() == Some(id) && lane_holds_session(&l.status))
    {
        return Some(SessionLive::Spoke {
            lane_id: l.id.clone(),
            name: l.name.clone(),
            status: l.status.clone(),
        });
    }
    (main.session_id.as_deref() == Some(id)).then_some(SessionLive::Main { busy: main.busy })
}

/// Pairs each session with its live owner.
pub fn with_live_state<S>(
    sessions: Vec<S>,
    id_of: impl Fn(&S) -> &str,
    main: &MainState,
    lanes: &[OwnerLane],
) -> Vec<(S, Option<SessionLive>)> {
    sessions
        .into_iter()
        .map(|s| {
            let live = session_live(id_of(&s), main, lanes);
            (s, live)
        })
        .collect()
}
