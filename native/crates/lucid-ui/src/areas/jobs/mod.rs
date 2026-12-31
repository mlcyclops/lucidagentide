// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `jobs` area: scheduled jobs (`desktop/renderer/jobs_view.ts` and its wiring in `app.ts`,
//! P-SCHED.1/.2, P-WAKE.1, P-JOBEDIT.1).
//!
//! The original shows a `jobs` tile in the right metrics rail; the Rust shell has no metrics rail
//! yet, so this area's [`Area::ui`] draws the tile itself (with its hover card) and opens the
//! Scheduled jobs sheet from it as a modal over the window. When the shell grows a metrics rail it
//! can host the same tile. The pure half lives in [`view`]; this file holds state, engine calls and
//! drawing. The area holds no security policy: the engine decides what may be armed or run.

pub mod about;
pub mod attention;
pub mod cron;
pub mod recovery;
pub(crate) mod report;
pub mod view;

mod draw;

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use egui::Ui;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

use super::fleet::card_models::CardModels;
use super::fleet::policy::PolicyReads;
use super::{Area, AreaCtx, AreaId, EngineCall, EngineError, ShellEvent};
use report::Reports;
use serde_json::{Value as Json, json};
use view::{Job, JobFormValues, JobSpec, JobTarget, JobsData};

/// Seconds between background refreshes of the tile's snapshot (`startJobsPolling`).
const POLL_SECS: f64 = 60.0;

/// Creates this area (wall clock, system time zone).
pub fn area() -> Box<dyn Area> {
    Box::new(JobsArea::new())
}

/// The jobs area: the tile, its hover card and the Scheduled jobs sheet.
#[derive(Debug, Default)]
pub struct JobsArea {
    /// Pinned `(now ms, tz offset minutes east of UTC)`; `None` reads the wall clock in the system time zone.
    clock: Option<(i64, i32)>,
    /// The tile's snapshot (`state.jobs`).
    data: Option<JobsData>,
    /// Why the last refresh failed, while no snapshot exists.
    list_error: Option<String>,
    /// A list refresh is in flight.
    polling: bool,
    /// egui time of the last refresh.
    last_poll: Option<f64>,
    /// Replies landed by engine callbacks, drained each frame.
    inbox: Arc<Mutex<Vec<Ev>>>,
    /// The sheet is being fetched: the list and targets replies so far.
    opening: Option<Opening>,
    /// The open sheet.
    sheet: Option<Sheet>,
    /// The tile (or "Add a scheduled job") that opens the sheet, and whether it gets the focus
    /// back now that the sheet closed.
    opener: Option<egui::Id>,
    focus_back: bool,
}

#[derive(Debug, Default)]
struct Opening {
    list: Option<Result<JobsData, String>>,
    targets: Option<Vec<JobTarget>>,
}

/// The open sheet's state.
#[derive(Debug)]
struct Sheet {
    data: JobsData,
    targets: Vec<JobTarget>,
    form: JobFormValues,
    /// The id of the job the form edits.
    editing: Option<String>,
    /// The inline error under Save.
    err: String,
    /// Rows whose History is open.
    hist_open: HashSet<String>,
    /// The sheet just opened: the focus goes to its Close button.
    focus_in: bool,
    /// Focus the Name field next frame (Edit pressed).
    focus_name: bool,
    /// Give focus back to this row's Edit button (Cancel or a save).
    focus_edit: Option<String>,
    /// A save is in flight.
    saving: bool,
    /// The models a job can pick, and what the report buttons answered.
    models: CardModels,
    policy: PolicyReads,
    reports: Reports,
}

impl Sheet {
    fn new(data: JobsData, targets: Vec<JobTarget>) -> Self {
        Self {
            data,
            targets,
            form: JobFormValues::default(),
            editing: None,
            err: String::new(),
            hist_open: HashSet::new(),
            focus_in: true,
            focus_name: false,
            focus_edit: None,
            saving: false,
            models: CardModels::default(),
            policy: PolicyReads::default(),
            reports: Reports::default(),
        }
    }

    fn editing_job(&self) -> Option<&Job> {
        let id = self.editing.as_deref()?;
        self.data.jobs.iter().find(|j| j.id == id)
    }

    /// Swap the blank New job form back (`endEdit`).
    fn end_edit(&mut self) {
        self.focus_edit = self.editing.take();
        self.form = JobFormValues::default();
        self.err.clear();
    }
}

/// What a landed reply was for.
#[derive(Debug)]
enum Ev {
    /// `GET /api/jobs` for the background refresh.
    Poll(Result<JobsData, String>),
    /// `GET /api/jobs` while opening the sheet.
    OpenList(Result<JobsData, String>),
    /// `GET /api/jobs/targets` while opening the sheet.
    OpenTargets(Result<Vec<JobTarget>, String>),
    /// `GET /api/jobs` after an action (`redraw`).
    Redraw(Result<JobsData, String>),
    /// An arm, disarm, delete or wake change: redraw whatever the answer.
    Acted,
    /// Run now.
    Ran(Result<Json, String>),
    /// Create answered.
    Created(JobSpec, Result<Json, String>),
    /// Update from the form answered (`None` result: nothing changed, no call made).
    Updated(JobSpec, Result<Json, String>),
}

/// The `{ok, data}` / `{ok: false, error}` envelope to its data or the error text.
fn envelope(r: Result<String, EngineError>) -> Result<Json, String> {
    let body = r.map_err(|e| e.to_string())?;
    let j = lucid_base::json::parse(&body)
        .map_err(|_| "the engine sent an unreadable reply".to_owned())?;
    if j.get("ok").and_then(Json::as_bool) == Some(true) {
        // `post()` answers `data ?? null`, and every caller reads null as a failure.
        j.get("data")
            .filter(|d| !d.is_null())
            .cloned()
            .ok_or_else(|| "the engine sent no data".to_owned())
    } else {
        Err(j
            .get("error")
            .and_then(Json::as_str)
            .unwrap_or("the engine refused the request")
            .to_owned())
    }
}

fn wall_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// The system zone's offset at `ms`, in minutes east of UTC; `None` when the system names no
/// zone jiff can read.
pub(crate) fn local_offset_min(ms: i64) -> Option<i32> {
    let at = jiff::Timestamp::from_millisecond(ms).ok()?;
    let zone = jiff::tz::TimeZone::try_system().ok()?;
    Some(zone.to_offset(at).seconds() / 60)
}

impl JobsArea {
    /// The area on the wall clock, in the system time zone (UTC when it cannot be read).
    pub fn new() -> Self {
        Self::default()
    }

    /// The area with `now` pinned (epoch ms) and local time at `tz_offset_min` minutes east of
    /// UTC, for tests and snapshots.
    pub fn with_clock(now_ms: i64, tz_offset_min: i32) -> Box<dyn Area> {
        let mut a = Self::new();
        a.set_clock(now_ms, tz_offset_min);
        Box::new(a)
    }

    /// Pins the clock (see [`JobsArea::with_clock`]).
    pub fn set_clock(&mut self, now_ms: i64, tz_offset_min: i32) {
        self.clock = Some((now_ms, tz_offset_min));
    }

    /// `(now ms, tz offset minutes, note)`; the note says the offset fell back to UTC.
    fn now(&self) -> (i64, i32, Option<&'static str>) {
        if let Some((now, tz)) = self.clock {
            return (now, tz, None);
        }
        let now = wall_ms();
        match local_offset_min(now) {
            Some(tz) => (now, tz, None),
            None => (now, 0, Some(draw::UTC_NOTE)),
        }
    }

    /// Starts `call`; its reply lands in the inbox as `make(reply)`.
    fn send(
        &self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        make: impl FnOnce(Result<Json, String>) -> Ev + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            call,
            Box::new(move |r| {
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(make(envelope(r)));
            }),
        );
    }

    fn get_list(&self, ctx: &AreaCtx<'_>, make: fn(Result<JobsData, String>) -> Ev) {
        self.send(ctx, EngineCall::get("/api/jobs"), move |r| {
            make(r.map(|d| JobsData::from_json(&d)))
        });
    }

    fn refresh(&mut self, ctx: &AreaCtx<'_>, time: f64) {
        self.last_poll = Some(time);
        self.polling = true;
        self.get_list(ctx, Ev::Poll);
    }

    /// The tile was pressed (`openJobsSheet`).
    fn open_sheet(&mut self, ctx: &AreaCtx<'_>) {
        if self.sheet.is_some() || self.opening.is_some() {
            return;
        }
        self.opening = Some(Opening::default());
        self.get_list(ctx, Ev::OpenList);
        self.send(ctx, EngineCall::get("/api/jobs/targets"), |r| {
            Ev::OpenTargets(r.map(|d| {
                d.get("targets")
                    .and_then(Json::as_array)
                    .map(|a| a.iter().map(JobTarget::from_json).collect())
                    .unwrap_or_default()
            }))
        });
    }

    /// Esc, the backdrop or Close (`close`): drop the sheet and refresh the tile.
    fn close_sheet(&mut self, ctx: &AreaCtx<'_>, time: f64) {
        self.sheet = None;
        self.focus_back = true;
        self.refresh(ctx, time);
    }

    fn redraw(&self, ctx: &AreaCtx<'_>) {
        self.get_list(ctx, Ev::Redraw);
    }

    fn act(&self, ctx: &AreaCtx<'_>, path: &str, body: String) {
        self.send(ctx, EngineCall::post(path, body), |_| Ev::Acted);
    }

    fn run(&self, ctx: &AreaCtx<'_>, id: &str) {
        self.send(
            ctx,
            EngineCall::post("/api/jobs/run", json!({ "id": id }).to_string()),
            Ev::Ran,
        );
    }

    fn delete(&self, ctx: &AreaCtx<'_>, id: &str) {
        self.act(ctx, "/api/jobs/delete", json!({ "id": id }).to_string());
    }

    /// Save job / Save changes (the form's `submit`).
    fn submit(&mut self, ctx: &AreaCtx<'_>) {
        let Some(sh) = self.sheet.as_mut() else {
            return;
        };
        if sh.saving {
            return;
        }
        // The form's `required` Name and Prompt: the browser refuses the submit with its own note.
        if sh.form.name.is_empty() || sh.form.prompt.is_empty() {
            sh.err = "Please fill out the Name and Prompt fields.".into();
            return;
        }
        let editing = sh.editing_job().cloned();
        if sh.editing.is_some() && editing.is_none() {
            sh.err = "This job no longer exists.".into();
            return;
        }
        let spec = match view::job_spec_from(&sh.form, &sh.targets, editing.as_ref()) {
            Ok(s) => s,
            Err(e) => {
                sh.err = e.into();
                return;
            }
        };
        sh.saving = true;
        if let Some(j) = editing {
            let patch = view::job_patch(&j, &spec);
            if patch.as_object().is_some_and(serde_json::Map::is_empty) {
                self.inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(Ev::Updated(spec, Ok(Json::Bool(true))));
                return;
            }
            let body = json!({ "id": j.id, "patch": patch }).to_string();
            self.send(ctx, EngineCall::post("/api/jobs/update", body), move |r| {
                Ev::Updated(spec, r)
            });
        } else {
            let body = spec.to_json().to_string();
            self.send(ctx, EngineCall::post("/api/jobs", body), move |r| {
                Ev::Created(spec, r)
            });
        }
    }

    /// Acts on every landed reply.
    fn drain(&mut self, ctx: &AreaCtx<'_>) {
        let evs = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for ev in evs {
            self.handle(ctx, ev);
        }
    }

    fn handle(&mut self, ctx: &AreaCtx<'_>, ev: Ev) {
        match ev {
            Ev::Poll(r) => {
                self.polling = false;
                match r {
                    Ok(d) => {
                        self.data = Some(d);
                        self.list_error = None;
                    }
                    // Keep the last snapshot, as refreshJobs does.
                    Err(e) => self.list_error = Some(e),
                }
            }
            Ev::OpenList(r) => {
                if let Some(o) = self.opening.as_mut() {
                    o.list = Some(r);
                }
                self.try_open(ctx);
            }
            Ev::OpenTargets(r) => {
                if let Some(o) = self.opening.as_mut() {
                    o.targets = Some(r.unwrap_or_default());
                }
                self.try_open(ctx);
            }
            Ev::Redraw(r) => {
                if let Ok(d) = r {
                    if let Some(sh) = self.sheet.as_mut() {
                        sh.data = d.clone();
                    }
                    self.data = Some(d);
                }
            }
            // post() keeps only `data`: a refusal is silent and the list is redrawn (PORTING.md).
            Ev::Acted => {
                self.redraw(ctx);
            }
            Ev::Ran(r) => {
                let started =
                    r.is_ok_and(|d| d.get("started").and_then(Json::as_bool) == Some(true));
                ctx.toast(if started {
                    ToastOpts::new("Job started", "Watch the agent in Fleet.").timeout(3000.0)
                } else {
                    ToastOpts::new("Job not started", "It may be running already.")
                        .tone(ToastTone::Warn)
                        .timeout(4000.0)
                });
                self.redraw(ctx);
            }
            Ev::Created(spec, r) => self.created(ctx, &spec, r),
            Ev::Updated(spec, r) => {
                let Some(sh) = self.sheet.as_mut() else {
                    return;
                };
                sh.saving = false;
                if r.is_err() {
                    sh.err = "The engine refused the change (see the toast).".into();
                    return;
                }
                sh.end_edit();
                self.redraw(ctx);
                ctx.toast(
                    ToastOpts::new(
                        "Job updated",
                        format!(
                            "{} now fires {}. A run in progress finishes as it started.",
                            spec.name,
                            cron::describe_cron(&spec.cron)
                        ),
                    )
                    .timeout(5000.0),
                );
            }
        }
    }

    fn created(&mut self, ctx: &AreaCtx<'_>, spec: &JobSpec, r: Result<Json, String>) {
        let Some(sh) = self.sheet.as_mut() else {
            return;
        };
        sh.saving = false;
        let Ok(d) = r else {
            sh.err = "The engine refused the job (see the toast).".into();
            return;
        };
        let job = Job::from_json(&d);
        sh.err.clear();
        // `form.reset()` only when the New job form is still the one showing.
        if sh.editing.is_none() {
            sh.form = JobFormValues::default();
        }
        self.redraw(ctx);
        let (title, desc) = if spec.armed {
            (
                "Job armed",
                format!(
                    "{} fires {}. {}",
                    spec.name,
                    cron::describe_cron(&spec.cron),
                    view::os_task_toast(job.os_task.as_ref())
                ),
            )
        } else {
            (
                "Job saved (disarmed)",
                format!(
                    "Arm {} when you are ready; it never fires until then.",
                    spec.name
                ),
            )
        };
        ctx.toast(ToastOpts::new(title, desc).timeout(5000.0));
    }

    /// Opens the sheet once both replies landed (`Promise.all`).
    fn try_open(&mut self, ctx: &AreaCtx<'_>) {
        let Some(o) = self.opening.as_mut() else {
            return;
        };
        if o.list.is_none() || o.targets.is_none() {
            return;
        }
        let o = std::mem::take(o);
        self.opening = None;
        match o.list {
            Some(Ok(d)) => {
                self.data = Some(d.clone());
                self.list_error = None;
                self.sheet = Some(Sheet::new(d, o.targets.unwrap_or_default()));
            }
            _ => ctx.toast(
                ToastOpts::new("Scheduled jobs", "The engine did not answer.")
                    .tone(ToastTone::Warn)
                    .timeout(4000.0),
            ),
        }
    }
}

impl Area for JobsArea {
    fn id(&self) -> AreaId {
        AreaId::Jobs
    }

    fn on_event(&mut self, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        if event.get() == Some(&crate::areas::palette::OpenJobsSheet) {
            self.open_sheet(ctx);
        }
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.drain(ctx);
        let time = ui.input(|i| i.time);
        if !self.polling && self.last_poll.is_none_or(|t| time - t >= POLL_SECS) {
            self.refresh(ctx, time);
            self.drain(ctx);
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(POLL_SECS));
        let (now, tz, zone) = self.now();
        if let Some(sh) = self.sheet.as_mut() {
            sh.policy.pump(time, ctx);
            sh.models.pump(time, ctx, &sh.policy);
            sh.reports.pump(ctx);
        }
        let actions = draw::area(ui, ctx, self, now, tz, zone);
        for a in actions {
            self.apply(ctx, a, time);
        }
        self.drain(ctx);
    }
}

/// What the user did this frame, applied after drawing.
#[derive(Debug)]
enum Action {
    Open,
    Close,
    Wake(bool),
    Arm(String, bool),
    Run(String),
    Edit(String),
    History(String),
    Delete(String),
    Cancel,
    Save,
}

impl JobsArea {
    fn apply(&mut self, ctx: &AreaCtx<'_>, a: Action, time: f64) {
        match a {
            Action::Open => self.open_sheet(ctx),
            Action::Close => self.close_sheet(ctx, time),
            Action::Wake(on) => {
                let body = json!({ "enabled": on }).to_string();
                self.act(ctx, "/api/jobs/external-wake", body);
            }
            Action::Arm(id, to) => {
                let body = json!({ "id": id, "patch": { "armed": to } }).to_string();
                self.act(ctx, "/api/jobs/update", body);
            }
            Action::Run(id) => self.run(ctx, &id),
            Action::Delete(id) => self.delete(ctx, &id),
            Action::Save => self.submit(ctx),
            Action::Edit(id) => {
                if let Some(sh) = self.sheet.as_mut()
                    && let Some(j) = sh.data.jobs.iter().find(|j| j.id == id)
                {
                    sh.form = view::job_form_values(j);
                    sh.editing = Some(id);
                    sh.err.clear();
                    sh.focus_name = true;
                }
            }
            Action::Cancel => {
                if let Some(sh) = self.sheet.as_mut() {
                    sh.end_edit();
                }
            }
            Action::History(id) => {
                if let Some(sh) = self.sheet.as_mut()
                    && !sh.hist_open.remove(&id)
                {
                    sh.hist_open.insert(id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
