// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The stall ladder over the lanes and the watch over a call that shows no sign of life: `healthTick`, `healthReport`,
//! `pulseTargets`, `observePulse` and `stopOpenCall`. Nothing here holds a timer: the caller sets the pace, as
//! `desktop/dev.ts` does.

use std::panic::{AssertUnwindSafe, catch_unwind};

use lucid_base::health_watch::{
    HEALTH_DEFAULTS, HEALTH_PROBE_NOTE, HealthAction, HealthInput, HealthVerdict, health_verdict,
    on_probe, on_recover,
};
use lucid_base::leftover_reaper::{ProcRow, ProcessOps};
use serde::Serialize;

use super::{Lane, LaneManager, State, ms_f64};
use crate::call_pulse::{PulseLook, SubagentSignal, pulse_verdict, stopped_call_note};
use crate::call_pulse_proc::{ages, stop_call_processes, worker_processes};
use crate::lanes::view::{LaneEvent, LaneSessionRecord, LaneStatus};
use crate::turn_progress::QUIET_MS;

/// What the ladder did about one lane.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct HealthActed {
    /// The lane.
    pub lane_id: String,
    /// `probe` or `recover`.
    pub action: &'static str,
    /// Why, in a sentence.
    pub reason: String,
}

/// What the ladder thinks of one lane now.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct LaneHealth {
    /// The lane.
    pub lane_id: String,
    /// `ok`, `quiet`, `probe` or `recover`.
    pub action: &'static str,
    /// How long nothing was heard.
    pub silent_ms: f64,
    /// Why, in a sentence.
    pub reason: String,
    /// The calls the turn waits for.
    pub open_calls: Vec<OpenCallView>,
}

/// One call a turn waits for.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct OpenCallView {
    /// Short name of the call.
    pub label: String,
    /// Since it started.
    pub elapsed_ms: f64,
}

/// A lane whose processes are worth a look.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct PulseTarget {
    /// The lane.
    pub lane_id: String,
    /// Its session, where sub-agents write.
    pub session_id: Option<String>,
    /// When its turn began, epoch ms.
    pub since: f64,
}

/// The answer to "Stop command".
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct StoppedCommand {
    /// Whether a process was ended.
    pub ok: bool,
    /// The names of the ended ones.
    pub stopped: Vec<String>,
    /// What happened, for the user.
    pub reason: String,
}

fn verdict(state: &State, now: f64) -> HealthVerdict {
    let omp = state.omp.as_ref();
    health_verdict(
        &HealthInput {
            // A wait for another worker's file is no stall, as in the chat.
            busy: state.busy && state.waiting.is_none(),
            dead: omp.is_some_and(|omp| omp.client().is_dead()),
            last_activity_at: ms_f64(state.last_activity_at),
            now,
            open_calls: f64::from(u32::try_from(state.open_calls).unwrap_or(u32::MAX)),
            compacting: state.compaction.active(),
            episode: state.episode,
        },
        &HEALTH_DEFAULTS,
    )
}

impl LaneManager {
    /// Run the stall ladder over every lane and do what it says: a note to a silent turn, then a fresh omp. A lane
    /// with an open call is never restarted. Blocks while a lane is restarted.
    pub fn health_tick(&self) -> Vec<HealthActed> {
        let inner = &self.inner;
        let mut acted = Vec::new();
        for lane in inner.all() {
            let now = inner.host.now();
            let (action, reason, record) = {
                let mut state = lane.state();
                if state.status == LaneStatus::Stopped || state.recovering {
                    continue;
                }
                let v = verdict(&state, ms_f64(now));
                let (action, name) = match v.action {
                    HealthAction::Probe => (HealthAction::Probe, "probe"),
                    HealthAction::Recover => (HealthAction::Recover, "recover"),
                    HealthAction::Ok | HealthAction::Quiet => continue,
                };
                state.last_health = Some((action, v.reason.clone(), now));
                if action == HealthAction::Probe {
                    state.episode = on_probe(&state.episode, ms_f64(now));
                } else {
                    state.episode = on_recover(&state.episode, ms_f64(now));
                    // The turn that runs ends because of this, however omp words its end.
                    state.restarted = state.busy;
                }
                let record = state
                    .session_id
                    .clone()
                    .map(|session_id| LaneSessionRecord {
                        at: now,
                        lane_id: lane.id.clone(),
                        name: state.name.clone(),
                        cwd: lane.cwd.clone(),
                        session_id,
                        event: name,
                        model: Some(state.model.clone()),
                        note: Some(v.reason.clone()),
                        hub: None,
                    });
                (name, v.reason, record)
            };
            inner.emit(
                &lane,
                &LaneEvent::Health {
                    action,
                    reason: reason.clone(),
                    needs_user: false,
                },
            );
            if let Some(record) = record {
                // A broken ledger never blocks a recovery.
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    inner.host.record_lane_session(&record);
                }));
            }
            if action == "probe" {
                // A note, not a prompt: the session has a turn already.
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    inner.host.interject(&lane.id, HEALTH_PROBE_NOTE);
                }));
            } else if let Err(why) = inner.recover(&lane) {
                inner.host.log(&why);
            }
            acted.push(HealthActed {
                lane_id: lane.id.clone(),
                action,
                reason,
            });
        }
        acted
    }

    /// What the ladder thinks of each lane. Looks only.
    #[must_use]
    pub fn health_report(&self) -> Vec<LaneHealth> {
        let inner = &self.inner;
        let now = ms_f64(inner.host.now());
        inner
            .all()
            .iter()
            .map(|lane| {
                let state = lane.state();
                if state.status == LaneStatus::Stopped {
                    return LaneHealth {
                        lane_id: lane.id.clone(),
                        action: "ok",
                        silent_ms: 0.0,
                        reason: "You stopped this agent, so the harness leaves it alone. Respawn it to continue."
                            .to_owned(),
                        open_calls: Vec::new(),
                    };
                }
                let v = verdict(&state, now);
                drop(state);
                LaneHealth {
                    lane_id: lane.id.clone(),
                    action: v.action.as_str(),
                    silent_ms: v.silent_ms,
                    reason: v.reason,
                    open_calls: open_calls(lane),
                }
            })
            .collect()
    }

    /// The lanes whose processes the caller should look at now: a turn with an open call that has said nothing for a
    /// while. Every other lane forgets its watch.
    pub fn pulse_targets(&self) -> Vec<PulseTarget> {
        let inner = &self.inner;
        let now = ms_f64(inner.host.now());
        inner
            .all()
            .iter()
            .filter_map(|lane| {
                let mut state = lane.state();
                let wanted = state.busy
                    && state.waiting.is_none()
                    && state.open_calls > 0
                    && pid(&state).is_some()
                    && now - ms_f64(state.last_activity_at) >= QUIET_MS;
                if !wanted {
                    state.pulse.reset();
                    return None;
                }
                Some(PulseTarget {
                    lane_id: lane.id.clone(),
                    session_id: state.session_id.clone(),
                    since: state.turn_started_at.map_or(now, ms_f64),
                })
            })
            .collect()
    }

    /// Fold one look at the process table (`None`: it failed) into a lane's watch.
    pub fn observe_pulse(
        &self,
        lane_id: &str,
        rows: Option<&[ProcRow]>,
        platform: &str,
        at: f64,
        subagent: SubagentSignal,
    ) {
        let Some(lane) = self.inner.lane(lane_id) else {
            return;
        };
        let started = oldest_start(&lane, ms_f64(self.inner.host.now()));
        let mut state = lane.state();
        let (Some(pid), Some(call_started_at)) = (pid(&state), started) else {
            state.pulse.reset();
            return;
        };
        let work = rows.and_then(|rows| worker_processes(rows, pid, platform, at, ages()));
        state.pulse.observe(&PulseLook {
            at,
            work: work.as_ref(),
            call_started_at,
            subagent,
        });
    }

    /// The user's "Stop command": end what the oldest open call started, tell the agent why, and leave the turn
    /// running. Blocks.
    pub fn stop_open_call(
        &self,
        lane_id: &str,
        ops: &mut impl ProcessOps,
        platform: &str,
    ) -> StoppedCommand {
        let none = |reason: &str| StoppedCommand {
            ok: false,
            stopped: Vec::new(),
            reason: reason.to_owned(),
        };
        let idle = "No tool call is running in this agent.";
        let Some(lane) = self.inner.lane(lane_id) else {
            return none(idle);
        };
        let now = ms_f64(self.inner.host.now());
        let Some(call) = open_calls(&lane).into_iter().next() else {
            return none(idle);
        };
        let (pid, flat) = {
            let state = lane.state();
            let Some(pid) = pid(&state).filter(|_| state.busy) else {
                return none(idle);
            };
            let flat = state.pulse.evidence().map_or(0.0, |seen| {
                pulse_verdict(seen, ms_f64(state.last_activity_at), call.elapsed_ms).flat_ms
            });
            (pid, flat)
        };
        let ended = stop_call_processes(ops, pid, now - call.elapsed_ms, platform);
        let failed = (!ended.failed.is_empty())
            .then(|| format!("Could not stop {}.", ended.failed.join(", ")));
        if ended.stopped.is_empty() {
            return none(failed.as_deref().unwrap_or(
                "The running call has no process of its own to stop. Use Stop to end the turn.",
            ));
        }
        // The kill ended the call already: a note that cannot be kept changes nothing.
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let told = stopped_call_note(&call.label, flat);
            self.inner.host.interject(&lane.id, &told);
        }));
        lane.state().pulse.reset();
        let names = ended.stopped.join(", ");
        let failed = failed.map(|f| format!(" {f}")).unwrap_or_default();
        StoppedCommand {
            ok: true,
            reason: format!("Stopped {names}. The agent is told why and continues.{failed}"),
            stopped: ended.stopped,
        }
    }
}

/// The calls the lane's turn waits for, the longest running first.
fn open_calls(lane: &Lane) -> Vec<OpenCallView> {
    lane.turns
        .open_calls()
        .into_iter()
        .map(|call| OpenCallView {
            label: call.label,
            elapsed_ms: call.elapsed_ms,
        })
        .collect()
}

/// When the oldest open call started.
fn oldest_start(lane: &Lane, now: f64) -> Option<f64> {
    let oldest = lane.turns.open_calls().into_iter().next()?;
    Some(now - oldest.elapsed_ms)
}

/// The omp of the lane, as a process.
fn pid(state: &State) -> Option<u32> {
    state.omp.as_ref()?.client().pid()
}
