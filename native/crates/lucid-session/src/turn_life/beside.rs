// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the app adds to a turn: its own events, and where the turn stands.

use std::fmt;
use std::sync::{Arc, Weak};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use lucid_base::health_watch::HealthAction;
use serde_json::Value;

use super::{ChatEvent, Inner, PENDING_SHOWN, Turn, locked};
use crate::agent_turn::Turns;
use crate::session_steps::{StepEventLike, note_step_event};
use crate::turn_pending::{PendingView, pending_snapshot};

/// The way for the app to put its events into the turn that runs. It does not keep the chat alive.
#[derive(Clone)]
pub struct Say(pub(super) Weak<Inner>);

impl fmt::Debug for Say {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Say")
    }
}

impl Say {
    /// Shows `event`, a `ChatEvent` of the window's stream, in the turn that runs, and takes it as a sign of life
    /// unless it says that something waits. False: no turn runs.
    pub fn event(&self, event: Value) -> bool {
        self.0.upgrade().is_some_and(|chat| chat.app_event(event))
    }

    /// The turn that runs in omp, for a call omp does not ask about itself ([`Turns::decide`]). None when none runs.
    pub fn in_omp(&self) -> Option<Turns> {
        let turn = locked(&self.0.upgrade()?.state).turn.clone()?;
        let omp = locked(&turn.in_omp).clone()?;
        Some(omp.turns)
    }

    /// Whether a turn runs, also while omp does not have its prompt yet.
    pub fn runs(&self) -> bool {
        let turn = (self.0.upgrade()).and_then(|chat| locked(&chat.state).turn.clone());
        turn.is_some_and(|turn| turn.running())
    }

    /// The agent still writes the arguments of a call. False: no turn runs.
    pub fn beat(&self) -> bool {
        let Some(chat) = self.0.upgrade() else {
            return false;
        };
        let mut pulse = locked(&chat.pulse);
        let runs = pulse.of.is_some();
        if runs {
            pulse.alive(chat.now());
        }
        runs
    }
}

/// Where a turn stands, for the app to make its view of it.
#[derive(Debug)]
#[non_exhaustive]
pub struct Standing<'a> {
    /// Since it began.
    pub elapsed_ms: f64,
    /// Since the last sign of life.
    pub silent_ms: f64,
    /// Calls that ended.
    pub steps_done: u32,
    /// Calls that are open, the oldest first, each with the tool's own name where omp's extension told it.
    pub open: Vec<(PendingView, Option<String>)>,
    /// omp shortens its context.
    pub compacting: bool,
    /// What LUCID did last about a silent turn, and how long ago.
    pub acted: Option<(HealthAction, f64)>,
    /// Its model.
    pub model: &'a str,
    /// omp's session.
    pub session: &'a str,
}

impl Inner {
    fn app_event(&self, event: Value) -> bool {
        let Some(turn) = locked(&self.state).turn.clone().filter(|t| t.running()) else {
            return false;
        };
        let text = |key: &str| event[key].as_str().map(str::to_owned);
        let kind = event["type"].as_str();
        {
            let mut pulse = locked(&self.pulse);
            if kind != Some("waiting") {
                pulse.alive(self.now());
            }
            if let (Some("tool-meta"), Some(id), Some(name)) = (kind, text("id"), text("name")) {
                pulse.names.insert(id, name);
            }
        }
        if kind == Some("block") && self.files.steps {
            let step = StepEventLike {
                event_type: "block".into(),
                tool: text("tool"),
                reason: text("reason"),
                command: text("command"),
                detail: text("detail"),
                quarantined: event["quarantined"].as_bool(),
                ..StepEventLike::default()
            };
            let session = locked(&turn.live).session_id.clone();
            note_step_event(session.as_deref(), &step);
        }
        turn.tell(ChatEvent::App(event));
        true
    }

    /// Tells the windows where the turn stands. That is no sign of life.
    pub(super) fn tick(&self, turn: &Turn) {
        if let Some(progress) = self.stands(turn) {
            turn.tell(ChatEvent::Progress(progress));
        }
    }

    /// Where the turn stands, as the app says it.
    pub(super) fn stands(&self, turn: &Turn) -> Option<Value> {
        let (session, elapsed) = {
            let live = locked(&turn.live);
            let began = Duration::from_millis(live.started_at);
            let elapsed = UNIX_EPOCH.elapsed().unwrap_or_default();
            let session = live.session_id.clone().unwrap_or_default();
            (session, elapsed.saturating_sub(began))
        };
        let (view, model) = {
            let pulse = locked(&self.pulse);
            let now = self.now();
            let open = pending_snapshot(&pulse.calls, now, PENDING_SHOWN);
            let name = |label: &str| {
                let id = pulse.calls.id_of(label)?;
                pulse.names.get(id).cloned()
            };
            let view = Standing {
                elapsed_ms: elapsed.as_secs_f64() * 1000.0,
                silent_ms: (now - pulse.active_at).max(0.0),
                steps_done: pulse.steps_done,
                open: open
                    .into_iter()
                    .map(|p| (p.clone(), name(&p.label)))
                    .collect(),
                compacting: pulse.compaction.active(),
                acted: pulse
                    .acted
                    .map(|(action, at)| (action, (now - at).max(0.0))),
                model: "",
                session: &session,
            };
            (view, pulse.model.clone())
        };
        let view = Standing {
            model: &model,
            ..view
        };
        self.app.progress(&view)
    }

    /// Does that every `every`, until the turn is over.
    pub(super) fn keep_ticking(self: &Arc<Self>, turn: &Arc<Turn>, every: Duration) {
        let (chat, turn) = (Arc::downgrade(self), Arc::clone(turn));
        let ticks = move || {
            loop {
                let over = locked(&turn.over);
                let waited = turn.ended.wait_timeout_while(over, every, |over| !*over);
                if waited.is_ok_and(|(over, _)| *over) {
                    return;
                }
                let Some(chat) = chat.upgrade() else { return };
                chat.tick(&turn);
            }
        };
        // Without the thread the turn runs all the same, and its windows see less of it.
        let _ = thread::Builder::new()
            .name("chat progress".into())
            .spawn(ticks);
    }
}
