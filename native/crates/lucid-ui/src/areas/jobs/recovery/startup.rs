// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the last run left behind (`startupRecovery` and `settleStartupIncident`, `app.ts`): once
//! the engine runs, an unseen unclean exit is named, the previous session is restored, and the
//! incident is settled with what happened. Every other unseen incident gets a notice of its own.
//!
//! Each step owns the reply slot it waits for, so an answer that comes after its deadline has
//! nowhere to land.

use serde_json::{Value as Json, json};

use super::machine::{
    IncidentKind, IncidentOutcome, IncidentView, incident_headline, incident_list, is_incident_id,
};
use super::{Act, RUN_NOTICE, RecoverySupervisor, Slot, mark_seen, send, take};
use crate::areas::{AreaCtx, EngineCall, EngineError, ShellEvent};

/// `getTimed("/api/recovery/state", 10_000)` and `postTimed("/api/incidents/update", .., 10_000)`.
const READ_TIMEOUT_MS: i64 = 10_000;
/// `postTimed("/api/recovery/resume", .., 60_000)`.
const RESUME_TIMEOUT_MS: i64 = 60_000;
/// `STARTUP_GRACE_MS`: the engine may still be coming up, so a failed read is not reported before.
const STARTUP_GRACE_MS: i64 = 60_000;
/// `STARTUP_RETRY_MS`: between two reads in that time.
const STARTUP_RETRY_MS: i64 = 3_000;
/// Other unseen incidents shown at launch (`slice(0, 3)`).
const OTHERS_MAX: usize = 3;
/// The notice that a read gave no valid answer.
const UNREAD_NOTICE: &str = "startupUnread";
/// Why the previous session was left closed.
const TURN_LIVE: &str = "A live turn was open at launch, so the previous session was not restored.";
const IN_USE: &str =
    "The conversation was already in use, so the previous session was not restored.";

/// Whether the conversation started, stopped or left a turn since launch.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Thread {
    #[default]
    Untouched,
    /// It did: the startup recovery leaves its thread alone.
    Used,
}

/// Where the startup recovery stands.
#[derive(Debug, Default)]
pub(super) enum Startup {
    /// Nothing asked yet: the engine is not running.
    #[default]
    Idle,
    /// The state could not be read; asked again at this time.
    Retry { at: i64, grace: i64 },
    /// `GET /api/recovery/state` is out.
    State {
        slot: Slot,
        deadline: i64,
        /// A read that fails from here on is reported.
        grace: i64,
    },
    /// `GET /api/chat/status` is out: a live turn keeps the thread.
    Turn {
        slot: Slot,
        deadline: i64,
        session: String,
        job: Box<Job>,
    },
    /// `POST /api/recovery/resume` is out.
    Resume {
        slot: Slot,
        deadline: i64,
        session: String,
        job: Box<Job>,
    },
    /// `POST /api/incidents/update` is out; `lead` is what the notice will say.
    Settle {
        slot: Slot,
        deadline: i64,
        lead: String,
        job: Box<Job>,
    },
    /// Everything found was shown.
    Done,
}

/// The unseen incidents besides the startup one.
#[derive(Debug)]
struct Others {
    list: Vec<IncidentView>,
    /// Some incidents were malformed.
    unread: bool,
}

/// The startup incident being settled, and what follows it.
#[derive(Debug)]
pub(super) struct Job {
    inc: IncidentView,
    others: Others,
}

impl Job {
    fn headline(&self) -> &'static str {
        incident_headline(self.inc.kind, IncidentOutcome::Pending)
    }
}

/// `data` of an answer the engine marked `ok`; `None` for a refusal, an error or any other shape.
fn answer(r: Result<String, EngineError>) -> Option<Json> {
    let mut j = lucid_base::json::parse(&r.ok()?).ok()?;
    if j.get("ok").and_then(Json::as_bool) != Some(true) {
        return None;
    }
    j.get_mut("data").map(Json::take)
}

/// `data` of `/api/chat/status`, the one route here that answers without an `ok` (`dev.ts`).
fn status_answer(r: Result<String, EngineError>) -> Option<Json> {
    let mut j = lucid_base::json::parse(&r.ok()?).ok()?;
    if j.get("ok").is_some_and(|ok| ok != &Json::Bool(true)) {
        return None;
    }
    j.get_mut("data").map(Json::take)
}

/// What a slot holds, read with `read`: `None` while waiting, `Some(None)` for no valid answer in time.
#[expect(
    clippy::option_option,
    reason = "waiting and no valid answer are two outcomes"
)]
fn poll(
    slot: &Slot,
    deadline: i64,
    now: i64,
    read: fn(Result<String, EngineError>) -> Option<Json>,
) -> Option<Option<Json>> {
    match take(slot) {
        Some(r) => Some(read(r)),
        None if now >= deadline => Some(None),
        None => None,
    }
}

/// `GET /api/recovery/state`, read fail closed.
struct State {
    /// The previous session; `Ok(None)` when the engine says there was none, `Err` when that part
    /// cannot be read.
    previous: Result<Option<String>, ()>,
    unseen: Others,
}

fn read_state(d: &Json) -> Option<State> {
    let list = d.get("incidents")?;
    let rows = list.as_array()?.len();
    let mut found = incident_list(list);
    let unread = found.len() != rows;
    found.retain(|i| !i.seen);
    let previous = match d.get("previous") {
        Some(Json::Null) => Ok(None),
        Some(p) => p
            .get("sessionId")
            .and_then(Json::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| Some(s.to_owned()))
            .ok_or(()),
        None => Err(()),
    };
    Some(State {
        previous,
        unseen: Others {
            list: found,
            unread,
        },
    })
}

impl RecoverySupervisor {
    /// The session of the last run may still take the thread. A state that cannot be read does not
    /// hold anything up.
    pub(crate) fn is_restoring(&self) -> bool {
        matches!(
            self.startup,
            Startup::Idle | Startup::State { .. } | Startup::Turn { .. } | Startup::Resume { .. }
        )
    }

    /// Runs the startup recovery as far as the answers in hand allow.
    pub(super) fn advance_startup(&mut self, ctx: &AreaCtx<'_>, now: i64) {
        loop {
            self.startup = match std::mem::take(&mut self.startup) {
                Startup::Idle if ctx.engine().is_running() => {
                    ask_state(ctx, now, now + STARTUP_GRACE_MS)
                }
                Startup::Retry { at, grace } if now >= at => ask_state(ctx, now, grace),
                Startup::State {
                    slot,
                    deadline,
                    grace,
                } => match poll(&slot, deadline, now, answer) {
                    None => {
                        self.startup = Startup::State {
                            slot,
                            deadline,
                            grace,
                        };
                        return;
                    }
                    Some(d) => match d.as_ref().and_then(read_state) {
                        Some(state) => self.on_state(ctx, now, state),
                        None if now < grace => Startup::Retry {
                            at: now + STARTUP_RETRY_MS,
                            grace,
                        },
                        None => {
                            self.unread("LUCID could not check how its last run ended.");
                            Startup::Done
                        }
                    },
                },
                Startup::Turn {
                    slot,
                    deadline,
                    session,
                    job,
                } => match poll(&slot, deadline, now, status_answer) {
                    None => {
                        self.startup = Startup::Turn {
                            slot,
                            deadline,
                            session,
                            job,
                        };
                        return;
                    }
                    Some(d) => self.on_turn(ctx, now, d.as_ref(), session, job),
                },
                Startup::Resume {
                    slot,
                    deadline,
                    session,
                    job,
                } => match poll(&slot, deadline, now, answer) {
                    None => {
                        self.startup = Startup::Resume {
                            slot,
                            deadline,
                            session,
                            job,
                        };
                        return;
                    }
                    Some(d) => self.on_resume(ctx, now, &d.unwrap_or_default(), session, job),
                },
                Startup::Settle {
                    slot,
                    deadline,
                    lead,
                    job,
                } => match poll(&slot, deadline, now, answer) {
                    None => {
                        self.startup = Startup::Settle {
                            slot,
                            deadline,
                            lead,
                            job,
                        };
                        return;
                    }
                    Some(d) => self.on_settled(ctx, d.as_ref(), &lead, *job),
                },
                waiting @ (Startup::Idle | Startup::Retry { .. } | Startup::Done) => {
                    self.startup = waiting;
                    return;
                }
            };
        }
    }

    fn on_state(&mut self, ctx: &AreaCtx<'_>, now: i64, state: State) -> Startup {
        let State {
            previous,
            unseen: mut others,
        } = state;
        let Some(at) = others.list.iter().position(|i| {
            matches!(
                i.kind,
                IncidentKind::UncleanShutdown | IncidentKind::LeftoverProcesses
            )
        }) else {
            return self.show_others(ctx, others);
        };
        let inc = others.list.remove(at);
        let job = Box::new(Job { inc, others });
        match previous {
            Ok(Some(_)) if self.thread == Thread::Used => thread_kept(ctx, now, IN_USE, job),
            Ok(Some(session)) => {
                // Held from here: a prompt sent after the status was read would be stopped by the
                // resume. One sent before says so itself ([`Thread::Used`]).
                ctx.raise(ShellEvent::SessionSwitching);
                ctx.hold_restore(true);
                Startup::Turn {
                    slot: send(ctx, EngineCall::get("/api/chat/status")),
                    deadline: now + READ_TIMEOUT_MS,
                    session,
                    job,
                }
            }
            Ok(None) => {
                let lead = job.headline().to_owned();
                let note = "There was no previous chat session to restore.";
                settle(ctx, now, "recovered", note, lead, job)
            }
            Err(()) => {
                let lead = format!(
                    "{} Your previous session could not be identified, so it was not restored.",
                    job.headline()
                );
                let note =
                    "The previous chat session could not be identified, so it was not restored.";
                settle(ctx, now, "not-recovered", note, lead, job)
            }
        }
    }

    /// The engine said whether a turn runs. Only a clear "no" lets the old session take the thread.
    fn on_turn(
        &mut self,
        ctx: &AreaCtx<'_>,
        now: i64,
        status: Option<&Json>,
        session: String,
        job: Box<Job>,
    ) -> Startup {
        let running = match status {
            Some(Json::Null) => Some(false),
            Some(d) => d.get("running").and_then(Json::as_bool),
            None => None,
        };
        if running != Some(false) || self.thread == Thread::Used {
            ctx.hold_restore(false);
            ctx.raise(ShellEvent::SessionKept);
        }
        match running {
            _ if self.thread == Thread::Used => thread_kept(ctx, now, IN_USE, job),
            Some(false) => {
                let text = format!("{} Restoring your previous session\u{2026}", job.headline());
                self.notice(RUN_NOTICE.to_owned(), text, Vec::new(), None, None);
                let body = json!({ "sessionId": session }).to_string();
                Startup::Resume {
                    slot: send(ctx, EngineCall::post("/api/recovery/resume", body)),
                    deadline: now + RESUME_TIMEOUT_MS,
                    session,
                    job,
                }
            }
            Some(true) => thread_kept(ctx, now, TURN_LIVE, job),
            None => {
                let lead = format!(
                    "{} LUCID could not check for a running turn, so your previous session was not restored.",
                    job.headline()
                );
                let note = "The turn status could not be read at launch, so the previous session was not restored.";
                settle(ctx, now, "not-recovered", note, lead, job)
            }
        }
    }

    fn on_resume(
        &mut self,
        ctx: &AreaCtx<'_>,
        now: i64,
        d: &Json,
        session: String,
        job: Box<Job>,
    ) -> Startup {
        // A failed resume records an incident of its own; the startup notice covers it.
        if let Some(id) = d.get("incidentId").and_then(Json::as_str)
            && is_incident_id(id)
            && id != job.inc.id
        {
            mark_seen(ctx, id);
        }
        ctx.hold_restore(false);
        if d.get("ok").and_then(Json::as_bool) == Some(true) {
            let id = d
                .get("sessionId")
                .and_then(Json::as_str)
                .filter(|s| !s.is_empty())
                .map_or(session, str::to_owned);
            ctx.raise(ShellEvent::SessionOpened { id });
            let lead = format!("{} Your previous session was restored.", job.headline());
            let note = "The previous chat session was restored after launch.";
            return settle(ctx, now, "recovered", note, lead, job);
        }
        ctx.raise(ShellEvent::SessionKept);
        self.clear(RUN_NOTICE);
        let lead =
            "Your previous session could not be recovered. A new session was started.".to_owned();
        let note = "The previous chat session could not be restored; a new session was started.";
        settle(ctx, now, "not-recovered", note, lead, job)
    }

    /// Names the outcome over the settled report, or over the pending one when the engine did not
    /// confirm.
    fn on_settled(&mut self, ctx: &AreaCtx<'_>, d: Option<&Json>, lead: &str, job: Job) -> Startup {
        let Job { inc, others } = job;
        // The store rewrites the whole record on both calls: seen goes last.
        mark_seen(ctx, &inc.id);
        let settled = d
            .and_then(IncidentView::from_json)
            .filter(|i| i.id == inc.id);
        self.incident_notice(settled.unwrap_or(inc), Some(lead), RUN_NOTICE.to_owned());
        self.show_others(ctx, others)
    }

    /// The other unseen incidents, each with its own notice, and what could not be read.
    fn show_others(&mut self, ctx: &AreaCtx<'_>, others: Others) -> Startup {
        for inc in others.list.into_iter().take(OTHERS_MAX) {
            mark_seen(ctx, &inc.id);
            self.show_incident_notice(inc, None);
        }
        if others.unread {
            self.unread("Some incident reports could not be read.");
        }
        Startup::Done
    }

    fn unread(&mut self, text: &str) {
        self.notice(
            UNREAD_NOTICE.to_owned(),
            text.to_owned(),
            vec![Act::Dismiss],
            None,
            None,
        );
    }
}

fn ask_state(ctx: &AreaCtx<'_>, now: i64, grace: i64) -> Startup {
    Startup::State {
        slot: send(ctx, EngineCall::get("/api/recovery/state")),
        deadline: now + READ_TIMEOUT_MS,
        grace,
    }
}

/// A turn runs, or the user already sent or opened something: the old session never takes the
/// thread from it.
fn thread_kept(ctx: &AreaCtx<'_>, now: i64, note: &str, job: Box<Job>) -> Startup {
    let lead = job.headline().to_owned();
    settle(ctx, now, "not-recovered", note, lead, job)
}

/// `bridge.incidentUpdate`: the notice waits for its answer, so the report it opens is the settled
/// one.
fn settle(
    ctx: &AreaCtx<'_>,
    now: i64,
    outcome: &str,
    note: &str,
    lead: String,
    job: Box<Job>,
) -> Startup {
    let body = json!({ "id": job.inc.id, "outcome": outcome, "note": note }).to_string();
    Startup::Settle {
        slot: send(ctx, EngineCall::post("/api/incidents/update", body)),
        deadline: now + READ_TIMEOUT_MS,
        lead,
        job,
    }
}
