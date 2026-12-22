// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/session_owner.ts: one omp session, one owner.

pub fn lane_holds_session(status: &str) -> bool {
    status != "stopped" && status != "error"
}

pub struct OwnerLane {
    pub id: String,
    pub name: String,
    pub session_id: Option<String>,
    pub status: String,
}

pub struct MainState {
    pub session_id: Option<String>,
    pub busy: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SessionLive {
    Main {
        busy: bool,
    },
    Spoke {
        lane_id: String,
        name: String,
        status: String,
    },
}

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
