// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The timer that fires scheduled jobs, and the wake of one (port of
//! `desktop/job_scheduler.ts`). Everything outside the list is the [`Host`]'s.
//!
//! One fire runs once, whoever owns the list: the engine must own it when the run is claimed, the
//! claim file is held for the whole run, and under the claim the list is read again, so a fire the
//! cursor has passed is not run. Both languages take the same claim and move the same cursor.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use serde_json::{Map, Value};

use super::arm::{ArmKey, Signed};
use super::store::{Due, FireClaim, HISTORY_MAX, Job, Store, due_verdict, local};
use crate::redact::redact_secrets;

/// How often the list is looked at.
pub const JOB_TICK: Duration = Duration::from_secs(30);

/// The note of a run whose end was never recorded, as `desktop/job_scheduler.ts` writes it.
const CUT_OFF: &str =
    "the run's end was not recorded: LUCID was restarted or the job changed hands while it ran";

/// A history row of a run that is on, or was when its engine last wrote it.
fn unended(row: &Value) -> bool {
    row["note"] == "running" && row.get("endedAt").is_none()
}

/// What managed policy allows now.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the caller fills every input")]
pub struct Allowed {
    /// Scheduled jobs run at all.
    pub enabled: bool,
    /// A wake from outside runs.
    pub wake: bool,
    /// A job may switch its agent's auto-approve on.
    pub auto: bool,
}

/// An agent that runs now.
#[derive(Debug, Clone)]
#[expect(clippy::exhaustive_structs, reason = "the host fills every field")]
pub struct Lane {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its folder.
    pub cwd: String,
    /// The model it runs on.
    pub model: String,
    /// `stopped` once it has ended.
    pub status: String,
    /// Whether it runs tools without asking.
    pub auto_approve: bool,
}

/// An agent that is gone, as the ledger has it.
#[derive(Debug, Clone, Default)]
#[expect(clippy::exhaustive_structs, reason = "the host fills every field")]
pub struct Recorded {
    /// Empty when the ledger has no line for it.
    pub lane_id: String,
    /// Its name.
    pub name: String,
    /// Its folder.
    pub cwd: String,
    /// The model it last ran on.
    pub model: Option<String>,
    /// Its recorded session.
    pub session_id: Option<String>,
}

/// What a run's turn came to.
#[derive(Debug, Default)]
#[expect(clippy::exhaustive_structs, reason = "the host fills every field")]
pub struct Turn {
    /// The last error of the turn.
    pub error: Option<String>,
    /// What the agent said, for the report.
    pub answer: String,
}

/// A run that has ended, as a report tells it.
#[derive(Debug)]
#[expect(clippy::exhaustive_structs, reason = "the scheduler fills every field")]
pub struct Ended<'a> {
    /// When the run began, in milliseconds.
    pub started_at: i64,
    /// When it ended.
    pub ended_at: i64,
    /// `ok`, `error` or `timeout`.
    pub outcome: &'a str,
    /// Why it did not end well.
    pub error: Option<&'a str>,
    /// The model it ran on.
    pub model: &'a str,
}

/// Something that happened to a job, for the audit.
#[derive(Debug)]
#[expect(clippy::exhaustive_structs, reason = "the scheduler fills every field")]
pub struct Audit<'a> {
    /// The job.
    pub job_id: &'a str,
    /// Its name.
    pub name: &'a str,
    /// What happened.
    pub outcome: &'a str,
    /// The agent.
    pub lane_id: Option<&'a str>,
    /// More about it.
    pub note: Option<&'a str>,
}

/// What the scheduler reaches outside the list. Every call may block.
pub trait Host: Send + Sync + 'static {
    /// Writes a line to the engine's log.
    fn log(&self, line: &str);
    /// Held while the list is changed: no change of owner is made meanwhile.
    type Hold;
    /// `None` when this engine does not own the list now.
    fn hold(&self) -> Option<Self::Hold>;
    /// Milliseconds since 1970.
    fn now(&self) -> i64;
    /// Managed policy as it is now.
    fn allowed(&self) -> Allowed;
    /// The key that signs what is armed.
    ///
    /// # Errors
    /// It cannot be read now; no job is run without it.
    fn arm_key(&self) -> Result<ArmKey, String>;
    /// The agents that run now.
    fn lanes(&self) -> Vec<Lane>;
    /// Whether a turn runs on this agent.
    fn busy(&self, lane_id: &str) -> bool;
    /// Another engine's holder still runs the agent of this lane.
    fn held_elsewhere(&self, lane_id: &str) -> bool;
    /// Another running engine has this session open.
    fn session_elsewhere(&self, session_id: &str) -> bool;
    /// The newest ledger line of an agent, by id, else by name and folder.
    fn recorded(&self, lane_id: Option<&str>, name: &str, cwd: &str) -> Option<Recorded>;
    /// Bring a recorded agent back.
    ///
    /// # Errors
    /// Why it did not come back.
    fn recover(&self, recorded: &Recorded) -> Result<Lane, String>;
    /// A run has ended on an agent that was brought back for it.
    fn brought_back_done(&self, _lane_id: &str) {}
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "as the TypeScript function takes it"
    )]
    /// Switches an agent's auto-approve.
    fn set_auto(&self, lane_id: &str, on: bool);
    /// # Errors
    /// Why the agent keeps its model.
    fn set_model(&self, lane_id: &str, model: &str) -> Result<(), String>;
    /// Sends the prompt and returns when the turn has ended.
    fn prompt(&self, lane_id: &str, job: &Job) -> Turn;
    /// Ends the agent's turn.
    fn cancel(&self, lane_id: &str);
    /// The report of a run: its file and headline.
    ///
    /// # Errors
    /// Why there is none.
    fn report(
        &self,
        job: &Job,
        ended: &Ended<'_>,
        answer: &str,
    ) -> Result<(String, String), String>;
    /// A report the run itself left in the agent's folder.
    fn own_report(&self, folder: &str, since: i64) -> Option<String>;
    /// The scheduler switched `job` off, so its OS task goes off too. What became of that is recorded on the job.
    fn disarmed(&self, job: &Job) -> Value;
    /// Records what happened.
    fn audit(&self, audit: &Audit<'_>);
}

#[derive(Default)]
struct Busy {
    woken: HashSet<String>,
    firing: HashSet<String>,
}

/// A job marked as at work until this is dropped: a run that panics leaves no mark behind.
struct Mark<'a> {
    busy: &'a Mutex<Busy>,
    id: String,
    woken: bool,
}

impl Drop for Mark<'_> {
    fn drop(&mut self) {
        let mut busy = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        let marks = if self.woken {
            &mut busy.woken
        } else {
            &mut busy.firing
        };
        marks.remove(&self.id);
    }
}

/// The one tick that is on, until this is dropped.
struct Ticking<'a>(&'a AtomicBool);

impl Drop for Ticking<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

struct Inner<H> {
    store: Store,
    host: H,
    busy: Mutex<Busy>,
    /// The list is read, changed and written by one thread of this engine at a time.
    writes: Mutex<()>,
    ticking: AtomicBool,
}

/// The scheduler of one list.
pub struct Scheduler<H>(Arc<Inner<H>>);

impl<H> Clone for Scheduler<H> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<H> std::fmt::Debug for Scheduler<H> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scheduler").finish_non_exhaustive()
    }
}

/// `samePath`: two folders compared as Windows would.
fn same_path(a: &str, b: &str) -> bool {
    let norm = |p: &str| {
        p.trim_end_matches(['\\', '/'])
            .replace('/', "\\")
            .to_lowercase()
    };
    norm(a) == norm(b)
}

fn row(fields: Vec<(&str, Value)>) -> Map<String, Value> {
    fields
        .into_iter()
        .filter(|(_, v)| !v.is_null())
        .map(|(k, v)| (k.to_owned(), v))
        .collect()
}

impl<H: Host> Scheduler<H> {
    /// Jobs in `store`, run through `host`.
    #[must_use]
    pub fn new(store: Store, host: H) -> Self {
        Self(Arc::new(Inner {
            store,
            host,
            busy: Mutex::default(),
            writes: Mutex::default(),
            ticking: AtomicBool::new(false),
        }))
    }

    /// Whether this engine owns the list now.
    #[must_use]
    pub fn owned(&self) -> bool {
        self.0.host.hold().is_some()
    }

    /// The list.
    #[must_use]
    pub fn store(&self) -> &Store {
        &self.0.store
    }

    /// What it runs through.
    #[must_use]
    pub fn host(&self) -> &H {
        &self.0.host
    }

    fn busy(&self) -> std::sync::MutexGuard<'_, Busy> {
        self.0.busy.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The jobs with a run in progress.
    #[must_use]
    pub fn running(&self) -> Vec<String> {
        let busy = self.busy();
        let mut ids: Vec<String> = busy.woken.union(&busy.firing).cloned().collect();
        ids.sort();
        ids
    }

    /// Reads the list, lets `change` edit it, and writes it when it says so. Only while this engine
    /// owns the list.
    ///
    /// # Errors
    /// Why nothing was written.
    pub fn edit<T>(&self, change: impl FnOnce(&mut Vec<Job>) -> (bool, T)) -> Result<T, String> {
        let _one = self.0.writes.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(_owner) = self.0.host.hold() else {
            return Err("this engine does not own the scheduled jobs".to_owned());
        };
        let mut jobs = self.0.store.read().map_err(|e| e.to_string())?;
        let (write, out) = change(&mut jobs);
        if write {
            self.0.store.save(&jobs).map_err(|e| e.to_string())?;
        }
        Ok(out)
    }

    /// `#patch`: one job changed; its OS task follows a disarm.
    fn patch(&self, id: &str, change: impl FnOnce(&mut Job)) {
        let disarmed = self.edit(|jobs| {
            let Some(job) = jobs.iter_mut().find(|j| j.id() == id) else {
                return (false, None);
            };
            let armed = job.armed();
            change(job);
            (true, (armed && !job.armed()).then(|| job.clone()))
        });
        match disarmed {
            Ok(Some(job)) => {
                let task = self.0.host.disarmed(&job);
                let told = self.edit(|jobs| {
                    let job = jobs.iter_mut().find(|j| j.id() == id);
                    job.map_or((false, ()), |job| {
                        job.set("osTask", task);
                        (true, ())
                    })
                });
                if let Err(why) = told {
                    self.0
                        .host
                        .log(&format!("jobs: the task of {id} was not recorded: {why}"));
                }
            }
            Ok(None) => {}
            Err(why) => self
                .0
                .host
                .log(&format!("jobs: {id} was not recorded: {why}")),
        }
    }

    fn audit(&self, job: &Job, outcome: &str, lane_id: Option<&str>, note: Option<&str>) {
        self.0.host.audit(&Audit {
            job_id: job.id(),
            name: job.text("name"),
            outcome,
            lane_id,
            note,
        });
    }

    /// Closes the runs whose end was never recorded: their engine went, or the list changed hands under them. Nobody
    /// holds the claim of such a run.
    fn close_cut_off(&self) {
        for job in self.0.store.load() {
            let id = job.id();
            if !job.history().iter().any(unended) || self.busy().firing.contains(id) {
                continue;
            }
            let Some(claim) = self.0.store.claim_fire(id) else {
                continue;
            };
            let now = self.0.host.now();
            let mut closed = false;
            self.patch(id, |j| {
                let mut history = j.history().to_vec();
                if history.first().is_some_and(unended) {
                    j.set("lastOutcome", "interrupted");
                }
                for row in &mut history {
                    if unended(row)
                        && let Value::Object(row) = row
                    {
                        row.insert("endedAt".to_owned(), now.into());
                        row.insert("outcome".to_owned(), "interrupted".into());
                        row.insert("note".to_owned(), CUT_OFF.into());
                        closed = true;
                    }
                }
                j.set("history", history);
            });
            if closed {
                self.audit(&job, "interrupted", None, Some(CUT_OFF));
            }
            drop(claim);
        }
    }

    /// One look at the list: every job that is due is fired, one after the other.
    pub fn tick(&self) {
        let host = &self.0.host;
        if !self.owned() {
            return;
        }
        self.close_cut_off();
        if !host.allowed().enabled {
            return;
        }
        if self.0.ticking.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ticking = Ticking(&self.0.ticking);
        let now = host.now();
        for job in self.0.store.load() {
            let id = job.id().to_owned();
            let taken = {
                let busy = self.busy();
                busy.woken.contains(&id) || busy.firing.contains(&id)
            };
            if taken || !self.owned() {
                continue;
            }
            // A list edit that did not re-arm leaves the signature behind: the job is suspended.
            if job.armed() && job.suspended().is_none() {
                match host.arm_key() {
                    Err(why) => {
                        host.log(&format!("jobs: {id} not checked: {why}"));
                        continue;
                    }
                    Ok(key) => match key.state(&job) {
                        Signed::Ok => {}
                        Signed::OtherKey => continue,
                        Signed::Edited => {
                            let note = "the job changed outside LUCID after it was armed; re-arm it to run it";
                            self.patch(&id, |j| {
                                j.set("armed", false);
                                j.set("suspended", note);
                            });
                            self.audit(&job, "suspended", None, Some(note));
                            continue;
                        }
                    },
                }
            }
            match due_verdict(&job, now) {
                Due::No => {}
                Due::Skipped(fire_at) => self.skip(&job, fire_at, now),
                Due::Yes { fire_at, .. } => self.fire(&job, fire_at, now, false),
            }
        }
    }

    /// A missed fire nothing makes up for: recorded, and the cursor moves past it.
    fn skip(&self, job: &Job, fire_at: i64, now: i64) {
        #[expect(
            clippy::cast_precision_loss,
            clippy::as_conversions,
            reason = "a time in ms"
        )]
        let when = local(fire_at as f64)
            .map(|z| z.strftime("%-m/%-d/%Y, %-I:%M:%S %p").to_string())
            .unwrap_or_default();
        let note = format!("missed fire at {when} skipped (policy: skip)");
        self.patch(job.id(), |j| {
            let run = row(vec![
                ("startedAt", now.into()),
                ("endedAt", now.into()),
                ("outcome", "cancelled".into()),
                ("note", note.into()),
            ]);
            j.with_run(run, fire_at);
        });
    }

    /// `wake`: claims the job now and fires it at `fire_at`, if all that made the wake good still
    /// holds then.
    pub fn wake(&self, job: Job, fire_at: i64, now: i64) {
        let id = job.id().to_owned();
        {
            let mut busy = self.busy();
            if busy.firing.contains(&id) || !busy.woken.insert(id.clone()) {
                return;
            }
        }
        let scheduler = self.clone();
        let wait = u64::try_from(fire_at - now).unwrap_or(0);
        let started = thread::Builder::new()
            .name("job wake".into())
            .spawn(move || {
                let _mark = Mark {
                    busy: &scheduler.0.busy,
                    id: job.id().to_owned(),
                    woken: true,
                };
                thread::sleep(Duration::from_millis(wait));
                scheduler.woken(&job, fire_at);
            });
        if let Err(e) = started {
            self.0
                .host
                .log(&format!("jobs: wake for {id} dropped: {e}"));
            self.busy().woken.remove(&id);
        }
    }

    fn woken(&self, job: &Job, fire_at: i64) {
        let host = &self.0.host;
        if !self.owned() {
            return;
        }
        let allowed = host.allowed();
        let current = self.0.store.load().into_iter().find(|j| j.id() == job.id());
        let why = match &current {
            _ if !allowed.enabled || !allowed.wake => {
                Some("managed policy turned external wake off")
            }
            None => Some("the job was deleted"),
            Some(c) if !c.armed() || c.suspended().is_some() => {
                Some("the job was disarmed or suspended")
            }
            Some(c) => {
                let same = c.text("wakeNonce") == job.text("wakeNonce")
                    && host.arm_key().is_ok_and(|key| key.state(c) == Signed::Ok);
                (!same).then_some("the job changed after the wake was accepted")
            }
        };
        if let Some(why) = why {
            let note = format!("wake dropped at fire time: {why}");
            self.audit(job, "cancelled", None, Some(&note));
        } else if let Some(current) = current {
            self.fire(&current, fire_at, host.now(), false);
        }
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "as the TypeScript function takes it"
    )]
    /// `fire`: runs one job now; `manual` is the sheet's "Run now". A job already firing, here or
    /// in another engine, is left alone.
    pub fn fire(&self, job: &Job, fire_at: i64, now: i64, manual: bool) {
        let host = &self.0.host;
        if !self.owned() || !host.allowed().enabled {
            return;
        }
        let id = job.id().to_owned();
        if !self.busy().firing.insert(id.clone()) {
            return;
        }
        let _mark = Mark {
            busy: &self.0.busy,
            id: id.clone(),
            woken: false,
        };
        // Marked, then asked again: a change of owner either sees the mark and waits, or has been made by now.
        if !self.owned() {
            return;
        }
        let claim: Option<FireClaim> = self.0.store.claim_fire(&id);
        if claim.is_some() {
            // Read again under the claim, and run what is there now: the look that found the job may have run others
            // for minutes since. One that was deleted, switched off or changed by hand meanwhile does not run, and a
            // fire another engine has acted on is not owed.
            let current = self.0.store.load().into_iter().find(|j| j.id() == id);
            let current = current.filter(|current| manual || self.still_owed(current, fire_at));
            if let Some(current) = current {
                self.run(&current, fire_at, now, manual);
            }
        }
        drop(claim);
    }

    /// Armed, not suspended, signed as it reads, and the fire at `fire_at` not yet acted on.
    fn still_owed(&self, job: &Job, fire_at: i64) -> bool {
        #[expect(clippy::cast_precision_loss, clippy::as_conversions, reason = "ms")]
        let passed = job
            .num("lastFireAt")
            .is_some_and(|last| last >= fire_at as f64);
        job.armed()
            && job.suspended().is_none()
            && !passed
            && self
                .0
                .host
                .arm_key()
                .is_ok_and(|key| key.state(job) == Signed::Ok)
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        clippy::too_many_lines,
        reason = "one run, step by step as the original"
    )]
    fn run(&self, job: &Job, fire_at: i64, now: i64, manual: bool) {
        let host = &self.0.host;
        let (id, cwd) = (job.id(), job.target("cwd").unwrap_or_default());
        let name = job.target("name").unwrap_or_default();
        let wanted_lane = job.target("laneId").filter(|l| !l.is_empty());
        let model = Some(job.text("model")).filter(|m| !m.is_empty());
        if !std::path::Path::new(cwd).exists() {
            let note = format!("folder not found: {cwd}");
            self.patch(id, |j| {
                let run = row(vec![
                    ("startedAt", now.into()),
                    ("endedAt", now.into()),
                    ("outcome", "suspended".into()),
                    ("note", note.clone().into()),
                ]);
                j.with_run(run, fire_at);
                j.set("armed", false);
                j.set(
                    "suspended",
                    format!("the agent's folder no longer exists: {cwd}"),
                );
            });
            self.audit(job, "suspended", None, Some(&note));
            return;
        }
        // A live agent first: by id, then by name and folder.
        let mut live = host.lanes().into_iter().find(|l| {
            l.status != "stopped"
                && (wanted_lane == Some(l.id.as_str())
                    || (l.name == name && same_path(&l.cwd, cwd)))
        });
        if let Some(lane) = &live
            && host.busy(&lane.id)
        {
            let note = "the agent is busy; the run starts when it is idle";
            return self.waiting(job, &lane.id, note, now, manual);
        }
        let brought_back = live.is_none();
        if live.is_none() {
            let target_model = job.target("model").map(str::to_owned);
            let mut hit = host
                .recorded(wanted_lane, name, cwd)
                .unwrap_or_else(|| Recorded {
                    name: name.to_owned(),
                    cwd: cwd.to_owned(),
                    model: target_model.clone(),
                    ..Recorded::default()
                });
            if host.held_elsewhere(&hit.lane_id) {
                let note =
                    "another engine's holder runs the agent; the run starts when that has ended";
                return self.waiting(job, &hit.lane_id, note, now, manual);
            }
            if hit
                .session_id
                .as_deref()
                .is_some_and(|s| host.session_elsewhere(s))
            {
                let note = "another LUCID has the agent's session open; the run starts when it is closed there";
                return self.waiting(job, &hit.lane_id, note, now, manual);
            }
            hit.model = model.map(str::to_owned).or(hit.model).or(target_model);
            match host.recover(&hit) {
                Ok(lane) => live = Some(lane),
                Err(why) => {
                    let why = redact_secrets(&why);
                    let note = format!("could not bring the lane back: {why}");
                    self.patch(id, |j| {
                        let run = row(vec![
                            ("startedAt", now.into()),
                            ("endedAt", now.into()),
                            ("outcome", "error".into()),
                            ("note", note.into()),
                        ]);
                        j.with_run(run, fire_at);
                    });
                    self.audit(job, "error", None, Some(&why));
                    return;
                }
            }
        }
        let Some(lane) = live else { return };
        let done = || {
            if brought_back {
                host.brought_back_done(&lane.id);
            }
        };
        // The picked model or nothing: another one could send the work where the user did not.
        let switched = model.is_some_and(|m| lane.model != m);
        if switched
            && let Some(model) = model
            && let Err(why) = host.set_model(&lane.id, model)
        {
            let note = format!(
                "could not switch the agent to {model}: {}",
                redact_secrets(&why)
            );
            self.patch(id, |j| {
                let run = row(vec![
                    ("startedAt", now.into()),
                    ("endedAt", now.into()),
                    ("outcome", "error".into()),
                    ("laneId", lane.id.clone().into()),
                    ("note", note.clone().into()),
                ]);
                j.with_run(run, fire_at);
            });
            self.audit(job, "error", Some(&lane.id), Some(&note));
            return done();
        }
        let auto = job.flag("autoApprove") && host.allowed().auto;
        let restore = (lane.auto_approve != auto).then_some(lane.auto_approve);
        if restore.is_some() {
            host.set_auto(&lane.id, auto);
        }
        // Now, not `now`: bringing the agent back may have taken a while.
        let started = host.now();
        self.patch(id, |j| {
            let run = row(vec![
                ("startedAt", started.into()),
                ("outcome", "ok".into()),
                ("laneId", lane.id.clone().into()),
                ("note", "running".into()),
            ]);
            j.with_run(run, fire_at);
        });
        self.audit(job, "started", Some(&lane.id), None);
        let turn = self.capped(job, &lane.id);
        if let Some(on) = restore {
            host.set_auto(&lane.id, on);
        }
        if switched {
            // The agent keeps the job's model; its card shows it.
            let _ = host.set_model(&lane.id, &lane.model);
        }
        done();
        self.record(job, &lane, started, &turn);
    }

    /// The turn, cancelled after the job's `maxMinutes`.
    fn capped(&self, job: &Job, lane_id: &str) -> Turn {
        let cap = Duration::try_from_secs_f64(job.max_minutes() * 60.0).unwrap_or_default();
        let (done, ended) = mpsc::channel::<()>();
        let (scheduler, lane) = (self.clone(), lane_id.to_owned());
        let watch = thread::Builder::new()
            .name("job cap".into())
            .spawn(move || {
                if ended.recv_timeout(cap) == Err(mpsc::RecvTimeoutError::Timeout) {
                    scheduler.0.host.cancel(&lane);
                }
            });
        if let Err(e) = watch {
            return Turn {
                error: Some(format!("the run's time limit cannot be kept: {e}")),
                answer: String::new(),
            };
        }
        let turn = self.0.host.prompt(lane_id, job);
        drop(done);
        turn
    }

    /// The end of a run on its history row.
    fn record(&self, job: &Job, lane: &Lane, started: i64, turn: &Turn) {
        let host = &self.0.host;
        let ended = host.now();
        #[expect(clippy::cast_precision_loss, clippy::as_conversions, reason = "ms")]
        let timed_out = (ended - started) as f64 >= job.max_minutes() * 60_000.0 - 1000.0;
        let outcome = if timed_out {
            "timeout"
        } else if turn.error.is_some() {
            "error"
        } else {
            "ok"
        };
        // An agent's error may quote what it was given to work with; the history and the audit keep it masked.
        let error = turn.error.as_deref().map(redact_secrets);
        let why = if timed_out {
            let minutes = crate::js::number_to_string(job.max_minutes());
            Some(format!("canceled after {minutes} min"))
        } else {
            error.clone()
        };
        let mut report = None;
        let mut note = why.clone();
        if job.flag("report") {
            let model = Some(job.text("model")).filter(|m| !m.is_empty());
            let about = Ended {
                started_at: started,
                ended_at: ended,
                outcome,
                error: why.as_deref(),
                model: model.unwrap_or(&lane.model),
            };
            match host.report(job, &about, &turn.answer) {
                Ok((path, headline)) => {
                    report = Some(path);
                    note.get_or_insert(headline);
                }
                Err(e) => {
                    let before = why.as_deref().map(|w| format!("{w}; ")).unwrap_or_default();
                    note = Some(format!("{before}the report was not written: {e}"));
                }
            }
        } else {
            report = host.own_report(job.target("cwd").unwrap_or_default(), started);
        }
        self.patch(job.id(), |j| {
            j.set("lastOutcome", outcome);
            let mut history = j.history().to_vec();
            if let Some(Value::Object(first)) = history.first_mut()
                && first.get("startedAt").and_then(Value::as_i64) == Some(started)
            {
                first.insert("endedAt".to_owned(), ended.into());
                first.insert("outcome".to_owned(), outcome.into());
                match note {
                    Some(note) => first.insert("note".to_owned(), note.into()),
                    None => first.shift_remove("note"),
                };
                if let Some(report) = report {
                    first.insert("report".to_owned(), report.into());
                }
            }
            j.set("history", history);
        });
        self.audit(job, outcome, Some(&lane.id), error.as_deref());
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "as the TypeScript function takes it"
    )]
    /// The fire stays owed and is tried again; recorded once.
    fn waiting(&self, job: &Job, lane_id: &str, note: &str, now: i64, manual: bool) {
        if job.text("lastOutcome") == "waiting" && !manual {
            return;
        }
        self.patch(job.id(), |j| {
            let run = row(vec![
                ("startedAt", now.into()),
                ("endedAt", now.into()),
                ("outcome", "waiting".into()),
                ("laneId", lane_id.into()),
                ("note", note.into()),
            ]);
            let mut history = vec![Value::Object(run)];
            history.extend(j.history().iter().take(HISTORY_MAX - 1).cloned());
            j.set("lastOutcome", "waiting");
            j.set("history", history);
        });
    }
}
