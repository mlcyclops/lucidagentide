// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The chat as the app around it sees it between and during turns: what runs, how long nobody has used omp, and the
//! ways to let omp go while the conversation stays (`desktop/acp_backend.ts`: `fallAsleep`, `restart`,
//! `restartKeepingSession`, `healthStatus`, `stopOpenCall`).

use std::time::{Duration, Instant};

use lucid_base::health_watch::{HealthAction, HealthInput, health_verdict};

use serde_json::Value;

use super::{Chat, Gone, Inner, PENDING_SHOWN, Starts, epoch_ms, locked};
use crate::turn_pending::{PendingView, pending_snapshot};

/// How the line begins that the agent is told once after its process was replaced under a session that goes on
/// (`desktop/interject_store.ts`). omp keeps the line inside the user's turn, so `desktop/sessions.ts` looks for it.
pub const RESTART_MARKER: &str = "[LUCID] The agent process was restarted";
/// Said in the window when a change ended the conversation.
pub(super) const LEFT: &str = "The agent process was restarted after a change of settings or of the folder. This message starts a new chat session; the agent does not know what was said before.";
pub(super) const HELD: &str =
    "The folder of this chat is being changed. Send your message again in a moment.";
/// How long a recovery that a person asked for waits until the turn goes on in the new omp.
const GOES_ON: Duration = Duration::from_mins(3);

pub(super) fn restart_line(why: &str) -> String {
    let gap = if why.is_empty() { "" } else { " " };
    format!(
        "{RESTART_MARKER}{gap}{why}. What it held in memory is gone: shell variables, functions and activated environments, variables of eval cells, background jobs. MCP servers were connected again. Set up again what you need before you rely on it."
    )
}

/// When omp was used last, and how often it was.
#[derive(Debug)]
pub(super) struct Use {
    last: Instant,
    count: u64,
}

impl Default for Use {
    fn default() -> Self {
        Self {
            last: Instant::now(),
            count: 0,
        }
    }
}

/// Where the last prompt went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Prompted {
    /// The number of its omp.
    pub omp: u64,
    pub session: String,
}

/// The first prompt of an omp, by both clocks.
#[derive(Debug, Clone, Copy)]
pub(super) struct FirstPrompt {
    pub omp: u64,
    pub at: f64,
    pub since: Instant,
}

/// The omp that runs, for who decides whether it may be ended.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Resting {
    /// Its process.
    pub pid: Option<u32>,
    /// The chat's session in it.
    pub session: Option<String>,
    /// How long ago it got its first prompt, by the clock that says more. None: it had none.
    pub first_prompt: Option<Duration>,
    /// Since it was used last.
    pub idle: Duration,
    /// Say it to [`Chat::rest`]: omp is not ended when it was used since.
    pub uses: u64,
    /// A turn, a start or a change of session runs.
    pub busy: bool,
}

/// The open calls of the turn that runs.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct OpenCall {
    /// omp's process.
    pub pid: u32,
    /// omp's session.
    pub session: String,
    /// The longest-running call, as the window names it.
    pub label: String,
    /// How long that has run.
    pub elapsed: Duration,
    /// Since the last sign of life.
    pub silent: Duration,
    /// Since the turn began.
    pub turn: Duration,
}

/// What LUCID thinks of the chat (`healthStatus`).
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Health {
    /// What it would do.
    pub action: HealthAction,
    /// Since the last sign of life.
    pub silent_ms: f64,
    /// Why.
    pub reason: String,
    /// The open calls.
    pub pending: Vec<PendingView>,
    /// What LUCID did last, and how long ago.
    pub acted: Option<(HealthAction, f64)>,
    /// And why.
    pub acted_why: String,
    /// It does nothing more by itself.
    pub exhausted: bool,
    /// omp is gone.
    pub dead: bool,
}

fn millis(ms: f64) -> Duration {
    Duration::try_from_secs_f64(ms / 1000.0).unwrap_or_default()
}

impl Inner {
    pub(super) fn used(&self) {
        let mut used = locked(&self.used);
        used.last = Instant::now();
        used.count += 1;
    }

    /// The line for the agent when omp number `omp` is not the one that got the last prompt of `session`.
    pub(super) fn restarted(&self, omp: u64, session: &str) -> Option<String> {
        let state = locked(&self.state);
        let before = state.prompted.as_ref()?;
        (before.session == session && before.omp != omp).then(|| restart_line(state.why))
    }

    /// The user goes to another session: its last turn is not this one's, and no change took it away.
    pub(super) fn choose_session(&self) {
        let mut state = locked(&self.state);
        state.forget_turn();
        state.gone = None;
        state.in_place = false;
    }

    /// Whether the window is told that a change ended the conversation.
    pub(super) fn left_behind(&self) -> bool {
        let gone = &mut locked(&self.state).gone;
        gone.take_if(|g| *g == Gone::Left).is_some()
    }

    /// A prompt goes to omp number `omp`. Gives where the one before went.
    pub(super) fn prompting(&self, omp: u64, session: &str) -> Option<Prompted> {
        let mut state = locked(&self.state);
        state.why = "";
        state.fresh = false;
        if state.first_prompt.is_none_or(|first| first.omp != omp) {
            state.first_prompt = Some(FirstPrompt {
                omp,
                at: epoch_ms(),
                since: Instant::now(),
            });
        }
        state.prompted.replace(Prompted {
            omp,
            session: session.to_owned(),
        })
    }
}

impl Chat {
    /// Somebody needs omp: the idle time begins again.
    pub fn used(&self) {
        self.inner.used();
    }

    /// The omp that runs, or none.
    pub fn resting(&self) -> Option<Resting> {
        let opening = self.opening();
        let state = locked(&self.inner.state);
        let live = state.omp.as_ref().filter(|o| !o.client().is_dead())?;
        let used = locked(&self.inner.used);
        let first = state.first_prompt.filter(|first| first.omp == live.number);
        Some(Resting {
            pid: live.client().pid(),
            session: state.session.clone(),
            first_prompt: first.map(|f| f.since.elapsed().max(millis(epoch_ms() - f.at))),
            idle: used.last.elapsed(),
            uses: used.count,
            busy: opening
                || live.client().is_waiting()
                || state.turn.as_ref().is_some_and(|turn| !*locked(&turn.over)),
        })
    }

    /// End an omp nobody uses. The next use starts one again, in the same session. False: it was used since `uses` was
    /// counted, or its end is not confirmed. One that had died just then stays, as after any other death.
    pub fn rest(&self, uses: u64) -> bool {
        let inner = &self.inner;
        let Ok(_work) = inner.work.try_lock() else {
            return false;
        };
        let omp = {
            let mut state = locked(&inner.state);
            let busy = state.turn.as_ref().is_some_and(|t| !*locked(&t.over));
            if busy || locked(&inner.used).count != uses {
                return false;
            }
            state.why = "after an idle time";
            state.forget_fresh();
            let session = state.session.clone();
            state.rested = session;
            state.omp.take()
        };
        let Some(omp) = omp else { return true };
        let gone = inner.let_go(omp.omp.clone());
        let mut state = locked(&inner.state);
        if gone && omp.client().ended_before() && state.rested.is_some() {
            state.why = "";
            state.rested = None;
            // No other was started: `work` is held.
            state.omp = Some(omp);
        }
        gone
    }

    /// End omp after a change that only a new one knows, and stop a turn. With `keep` the conversation goes on in the
    /// next one, without it the next prompt begins a new one and its window is told so. False: omp's end is not
    /// confirmed, and none starts beside it.
    pub fn let_go(&self, keep: Keep) -> bool {
        self.stop_and_wait();
        let inner = &self.inner;
        let _work = locked(&inner.work);
        let old = {
            let mut state = locked(&inner.state);
            state.forget_turn();
            state.forget_fresh();
            match keep {
                Keep::Session => state.why = "because the account in use changed",
                Keep::Nothing => {
                    state.in_place = false;
                    let session = state.session.take();
                    let last = state
                        .prompted
                        .take_if(|p| Some(&p.session) == session.as_ref());
                    if last.is_some() {
                        state.gone = Some(Gone::Left);
                    }
                }
            }
            [state.omp.take().map(|live| live.omp), state.leaving.take()]
        };
        let mut gone = true;
        for omp in old.into_iter().flatten() {
            gone &= inner.let_go(omp);
        }
        inner.app.changed();
        gone
    }

    /// While `held`, no omp starts: the folder it would work in is being moved.
    pub fn hold(&self, held: Held) {
        let mut state = locked(&self.inner.state);
        if state.starts != Starts::Shut {
            state.starts = match held {
                Held::Yes => Starts::Held,
                Held::No => Starts::Free,
            };
        }
    }

    /// The open calls of the turn that runs in omp, or none.
    pub fn open_call(&self) -> Option<OpenCall> {
        let turn = self.turn().filter(|turn| turn.running())?;
        let omp = locked(&turn.in_omp).clone()?;
        let pulse = locked(&self.inner.pulse);
        let (_, session) = pulse.of.as_ref()?;
        let now = self.inner.now();
        let oldest = pending_snapshot(&pulse.calls, now, 1).into_iter().next()?;
        Some(OpenCall {
            pid: omp.client().pid()?,
            session: session.clone(),
            label: oldest.label,
            elapsed: millis(oldest.elapsed_ms),
            silent: millis(now - pulse.active_at),
            turn: millis(now - pulse.began),
        })
    }

    /// Where the turn that runs stands, as the app says it. None: no turn runs.
    pub fn progress(&self) -> Option<Value> {
        let turn = self.turn().filter(|turn| turn.running())?;
        self.inner.stands(&turn)
    }

    /// What LUCID thinks of the chat now. Looks only.
    pub fn health(&self) -> Health {
        let inner = &self.inner;
        let running = self.turn().is_some_and(|turn| turn.running());
        let dead = (locked(&inner.state).omp.as_ref()).is_some_and(|omp| omp.client().is_dead());
        let pulse = locked(&inner.pulse);
        let now = inner.now();
        let input = HealthInput {
            busy: running && pulse.of.is_some(),
            dead,
            last_activity_at: pulse.active_at,
            now,
            open_calls: f64::from(u32::try_from(pulse.calls.len()).unwrap_or(u32::MAX)),
            compacting: pulse.compaction.active(),
            episode: pulse.episode,
        };
        let limits = &inner.clocks.health;
        let verdict = health_verdict(&input, limits);
        let spent = pulse.episode.recovers >= limits.max_recovers;
        let still = input.busy
            && !input.compacting
            && pulse.calls.is_empty()
            && verdict.silent_ms >= limits.recover_ms;
        Health {
            exhausted: verdict.action == HealthAction::Quiet && spent && (dead || still),
            action: verdict.action,
            silent_ms: verdict.silent_ms,
            reason: verdict.reason,
            pending: pending_snapshot(&pulse.calls, now, PENDING_SHOWN),
            acted: pulse.acted.map(|(action, at)| (action, now - at)),
            acted_why: pulse.acted_why.clone(),
            dead,
        }
    }

    /// Waits until the turn that was interrupted goes on in another omp than `before`, or is over.
    pub(super) fn wait_for_next(&self, before: u64) {
        let end = Instant::now() + GOES_ON;
        while Instant::now() < end {
            let Some(turn) = self.turn().filter(|turn| turn.running()) else {
                return;
            };
            let next = locked(&turn.in_omp).as_ref().map(|omp| omp.number);
            if next.is_some_and(|number| number != before) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// What stays of the chat when omp is let go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "one or the other")]
pub enum Keep {
    /// The conversation.
    Session,
    /// Nothing: a new one begins.
    Nothing,
}

/// Whether omp may start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "one or the other")]
pub enum Held {
    /// It may not.
    Yes,
    /// It may.
    No,
}
