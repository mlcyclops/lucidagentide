// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Jobs sheet: scheduled jobs that wake a Fleet lane (`openJobsSheet` in
//! `desktop/renderer/app.ts`, builders in `desktop/renderer/jobs_view.ts`).
//!
//! The sheet reads `GET /api/jobs` and `GET /api/jobs/targets` when it opens and after every
//! write, and writes through the bridge's routes: `POST /api/jobs` (create),
//! `/api/jobs/update` (edit, arm, disarm), `/api/jobs/run`, `/api/jobs/delete` and
//! `/api/jobs/external-wake`. Firing, OS tasks, wake nonces and the arm key are the engine's;
//! the sheet shows what it reports.

pub mod cron;
pub mod model;
mod view;

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Id, Ui};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::json;

use super::super::{AreaCtx, EngineCall};
use super::card_models::CardModels;
use super::policy::PolicyReads;
use crate::areas::jobs::report::Reports;
use cron::{FixedZone, describe_cron};
use model::{FormValues, JobSpec, JobsData, TargetView, os_task_toast, parse_jobs, parse_targets};

/// Where a read of the jobs list stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Load {
    /// Not asked yet.
    #[default]
    Idle,
    /// Asked, no answer yet.
    Loading,
    /// The engine did not answer.
    Failed,
    /// Shown.
    Ready,
}

/// A write's answer, landed from the engine.
#[derive(Debug)]
enum Landed {
    /// `POST /api/jobs` from form number `.0` saved the job; its OS task, from an engine with
    /// P-WAKE.1.
    Created(u64, Option<model::OsTask>, JobSpec),
    /// `POST /api/jobs` from form number `.0` refused.
    Refused(u64),
    /// `/api/jobs/update` from form number `.0`: accepted or not.
    Updated(u64, bool, JobSpec),
    /// `/api/jobs/run`: started or not.
    Ran(bool),
    /// Arm, disarm, delete or the wake switch: just redraw.
    Redraw,
}

#[derive(Debug, Default)]
struct Inbox {
    jobs: Option<JobsData>,
    jobs_failed: bool,
    targets: Option<Vec<TargetView>>,
    /// The newest read number whose list landed here; older answers are dropped.
    jobs_seq: u64,
    /// The same for the targets read.
    targets_seq: u64,
    landed: Vec<Landed>,
}

fn lock(m: &Mutex<Inbox>) -> std::sync::MutexGuard<'_, Inbox> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The wall clock, epoch ms.
fn system_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// The Jobs sheet's state, kept by the Fleet area between frames.
#[derive(Debug)]
pub struct JobsSheet {
    open: bool,
    /// The control that opened the sheet; focus returns to it on close.
    opener: Option<Id>,
    /// Focus moves into the sheet on its first frame.
    focus_in: bool,
    clock: fn() -> i64,
    zone: FixedZone,
    load: Load,
    data: Option<JobsData>,
    targets: Vec<TargetView>,
    form: FormValues,
    /// Bumped each time the form is swapped (new, edit, reset), so a save's answer only
    /// touches the form it came from.
    form_gen: u64,
    /// Bumped per list read, so only the newest read's answer lands.
    read_seq: u64,
    /// The id of the job the form edits.
    editing: Option<String>,
    /// The Edit button to focus when the edit ends.
    edit_opener: Option<Id>,
    /// Focus to move on the next frame.
    focus_to: Option<Id>,
    /// Edit opened: scroll to the form and focus its Name field.
    focus_name: bool,
    /// The form's error line.
    err: String,
    /// The form number whose save waits for its answer; Save is off while that form shows.
    saving: Option<u64>,
    /// Rows whose history is shown.
    hist_open: HashSet<String>,
    /// The models a job can pick.
    models: CardModels,
    policy: PolicyReads,
    /// What the report buttons answered.
    reports: Reports,
    inbox: Arc<Mutex<Inbox>>,
}

impl Default for JobsSheet {
    fn default() -> Self {
        // Deliberate: times read in UTC until the shell hands areas the local zone (no
        // time-zone source in this crate yet); [`JobsSheet::with_clock`] takes one.
        Self::with_clock(system_now, FixedZone(0))
    }
}

impl JobsSheet {
    /// A closed sheet reading time from `clock` (epoch ms) in `zone`.
    pub fn with_clock(clock: fn() -> i64, zone: FixedZone) -> Self {
        Self {
            open: false,
            opener: None,
            focus_in: false,
            clock,
            zone,
            load: Load::Idle,
            data: None,
            targets: Vec::new(),
            form: FormValues::default(),
            form_gen: 0,
            read_seq: 0,
            editing: None,
            edit_opener: None,
            focus_to: None,
            focus_name: false,
            err: String::new(),
            saving: None,
            hist_open: HashSet::new(),
            models: CardModels::default(),
            policy: PolicyReads::default(),
            reports: Reports::default(),
            inbox: Arc::default(),
        }
    }

    /// Opens the sheet (a second open while it shows does nothing, as `#jobsModal` does);
    /// `opener` gets focus back on close.
    pub fn open(&mut self, opener: Option<Id>) {
        if self.open {
            return;
        }
        self.open = true;
        self.opener = opener;
        self.focus_in = true;
        self.load = Load::Idle;
        self.new_form(FormValues::default());
        self.editing = None;
        self.err.clear();
        self.hist_open.clear();
        self.policy.reset();
        self.models.reread();
    }

    /// Whether the sheet shows.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The header button's label suffix and tip (`jobsTile`), from the last list read.
    pub fn tile(&self) -> Option<(String, String)> {
        model::jobs_tile(self.data.as_ref()?, (self.clock)(), &self.zone)
    }

    /// Its row in the Fleet's More menu: `Jobs`, then the tile's count (`in 12h`, `1 live`, `off`) once a
    /// list has been read. A press opens the sheet, which gives the focus back to `opener`. True when
    /// picked.
    pub fn menu_item(&mut self, ui: &mut Ui, opener: Id) -> bool {
        let tile = self.tile();
        let label = tile
            .as_ref()
            .map_or_else(|| "Jobs".to_owned(), |(n, _)| format!("Jobs \u{b7} {n}"));
        let tip = tile.map_or_else(
            || "Scheduled jobs|Wake a Fleet agent on a schedule. Click to manage.".to_owned(),
            |(_, t)| format!("Scheduled jobs|{t}"),
        );
        let r = super::dock::menu_row(ui, "calendar", &label, false);
        let picked = lucid_ui_kit::widgets::tooltip(r, &tip).clicked();
        if picked {
            self.open(Some(opener));
        }
        picked
    }

    /// Swaps in a new form; answers to saves from the old one no longer touch it.
    fn new_form(&mut self, v: FormValues) {
        self.form = v;
        self.form_gen += 1;
    }

    /// Whether the shown form's save waits for its answer.
    fn is_saving(&self) -> bool {
        self.saving == Some(self.form_gen)
    }

    /// Reads the list and the targets.
    fn refresh(&mut self, ctx: &AreaCtx<'_>) {
        if self.load != Load::Ready {
            self.load = Load::Loading;
        }
        self.read_seq += 1;
        let seq = self.read_seq;
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::get("/api/jobs"),
            Box::new(move |r| {
                let mut i = lock(&inbox);
                // Reads can answer out of order; an older one never replaces a newer list.
                if seq < i.jobs_seq {
                    return;
                }
                i.jobs_seq = seq;
                match r.ok().as_deref().and_then(parse_jobs) {
                    Some(d) => {
                        i.jobs = Some(d);
                        i.jobs_failed = false;
                    }
                    None => i.jobs_failed = true,
                }
            }),
        );
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::get("/api/jobs/targets"),
            Box::new(move |r| {
                let mut i = lock(&inbox);
                if seq < i.targets_seq {
                    return;
                }
                i.targets_seq = seq;
                // A failed targets read is an empty list, as `targets?.targets ?? []`.
                i.targets = Some(
                    r.ok()
                        .as_deref()
                        .and_then(parse_targets)
                        .unwrap_or_default(),
                );
            }),
        );
    }

    /// Posts `body` to `path`; `then` turns the reply's `data` (or `None`) into a [`Landed`].
    fn post(
        &self,
        ctx: &AreaCtx<'_>,
        path: &str,
        body: &serde_json::Value,
        then: impl FnOnce(Option<serde_json::Value>) -> Landed + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::post(path, body.to_string()),
            Box::new(move |r| {
                let data = r.ok().as_deref().and_then(model::reply_data);
                lock(&inbox).landed.push(then(data));
            }),
        );
    }

    fn land(&mut self, ctx: &AreaCtx<'_>) {
        let (jobs, failed, targets, landed) = {
            let mut i = lock(&self.inbox);
            (
                i.jobs.take(),
                std::mem::take(&mut i.jobs_failed),
                i.targets.take(),
                std::mem::take(&mut i.landed),
            )
        };
        if let Some(t) = targets {
            self.targets = t;
        }
        if let Some(d) = jobs {
            // An edit whose job is gone (deleted here or elsewhere) ends, so the form saves
            // as New job again.
            if self
                .editing
                .as_ref()
                .is_some_and(|id| !d.jobs.iter().any(|j| &j.id == id))
            {
                self.end_edit();
            }
            self.data = Some(d);
            self.load = Load::Ready;
        } else if failed && self.load != Load::Ready {
            // A failed redraw keeps the rows shown, as `redraw` returns early.
            self.load = Load::Failed;
        }
        let mut redraw = false;
        for l in landed {
            redraw = true;
            match l {
                Landed::Refused(g) => {
                    // PORT-QUIRK: `post()` drops the engine's `error`, so the reason never
                    // reaches the user and "see the toast" points at no toast.
                    if g == self.form_gen {
                        self.saving = None;
                        "The engine refused the job (see the toast).".clone_into(&mut self.err);
                    }
                }
                Landed::Created(g, os, spec) => {
                    if g == self.form_gen {
                        self.err.clear();
                        self.new_form(FormValues::default());
                    }
                    let (title, desc) = if spec.armed {
                        (
                            "Job armed",
                            format!(
                                "{} fires {}. {}",
                                spec.name,
                                describe_cron(&spec.cron),
                                os_task_toast(os.as_ref())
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
                Landed::Updated(g, false, _) => {
                    if g == self.form_gen {
                        self.saving = None;
                        "The engine refused the change (see the toast).".clone_into(&mut self.err);
                    }
                }
                Landed::Updated(g, true, spec) => {
                    if g == self.form_gen {
                        self.end_edit();
                    }
                    ctx.toast(
                        ToastOpts::new(
                            "Job updated",
                            format!(
                                "{} now fires {}. A run in progress finishes as it started.",
                                spec.name,
                                describe_cron(&spec.cron)
                            ),
                        )
                        .timeout(5000.0),
                    );
                }
                Landed::Ran(true) => ctx.toast(
                    ToastOpts::new("Job started", "Watch the agent in Fleet.").timeout(3000.0),
                ),
                Landed::Ran(false) => {
                    let mut t = ToastOpts::new("Job not started", "It may be running already.")
                        .timeout(4000.0);
                    t.tone = ToastTone::Warn;
                    ctx.toast(t);
                }
                Landed::Redraw => {}
            }
        }
        if redraw {
            self.refresh(ctx);
        }
    }

    /// Swaps the blank New job form back and focuses the Edit button that opened the edit.
    fn end_edit(&mut self) {
        self.new_form(FormValues::default());
        self.editing = None;
        self.err.clear();
        self.focus_to = self.edit_opener.take();
    }

    /// Draws the sheet when open, and handles its replies.
    pub fn show(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if let Some(id) = self.focus_to.take() {
            ui.ctx().memory_mut(|m| m.request_focus(id));
        }
        if !self.open {
            // The close-time read lands here, so the header count follows it.
            self.land(ctx);
            return;
        }
        if self.load == Load::Idle {
            self.refresh(ctx);
        }
        self.land(ctx);
        let now = ui.input(|i| i.time);
        self.policy.pump(now, ctx);
        self.models.pump(now, ctx, &self.policy);
        self.reports.pump(ctx);
        let close = view::sheet(ui, ctx, self);
        if close {
            self.open = false;
            // `close` reads the list again (`refreshJobs`) for the header tile.
            self.refresh(ctx);
            // Next frame, when the sheet no longer holds the input back from the opener.
            self.focus_to = self.opener.take();
            ui.ctx().request_repaint();
        }
    }

    /// Arm or Disarm: an armed, unsuspended job disarms; any other arms.
    fn toggle_arm(&self, ctx: &AreaCtx<'_>, j: &model::Job) {
        let to = !(j.armed && j.suspended.is_none());
        let body = json!({ "id": j.id, "patch": { "armed": to } });
        self.post(ctx, "/api/jobs/update", &body, |_| Landed::Redraw);
    }

    fn run(&self, ctx: &AreaCtx<'_>, id: &str) {
        self.post(ctx, "/api/jobs/run", &json!({ "id": id }), |d| {
            Landed::Ran(
                d.and_then(|d| d.get("started").and_then(serde_json::Value::as_bool))
                    .unwrap_or(false),
            )
        });
    }

    fn delete(&self, ctx: &AreaCtx<'_>, id: &str) {
        self.post(ctx, "/api/jobs/delete", &json!({ "id": id }), |_| {
            Landed::Redraw
        });
    }

    /// Flips the external wake switch from what it shows.
    fn toggle_wake(&self, ctx: &AreaCtx<'_>, w: &model::ExternalWake) {
        let on = !model::external_wake(w).0;
        self.post(
            ctx,
            "/api/jobs/external-wake",
            &json!({ "enabled": on }),
            |_| Landed::Redraw,
        );
    }

    fn start_edit(&mut self, id: &str, opener: Id) {
        let Some(j) = self
            .data
            .as_ref()
            .and_then(|d| d.jobs.iter().find(|j| j.id == id))
        else {
            return;
        };
        let v = model::job_form_values(j);
        self.new_form(v);
        self.editing = Some(id.to_owned());
        self.edit_opener = Some(opener);
        self.focus_name = true;
        self.err.clear();
    }

    fn save(&mut self, ctx: &AreaCtx<'_>) {
        if self.is_saving() {
            return;
        }
        // The form's `required` fields, with the sentences the engine refuses them with
        // (`normalizeJobSpec`), so the reason shows before any POST.
        let prompt = self.form.prompt.trim();
        let refusal = if self.form.name.trim().is_empty() {
            Some("a job needs a name")
        } else if prompt.is_empty() {
            Some("a job needs the prompt it sends to the agent")
        } else if prompt.encode_utf16().count() > 8000 {
            Some("the prompt is longer than 8000 characters")
        } else {
            None
        };
        if let Some(r) = refusal {
            r.clone_into(&mut self.err);
            return;
        }
        let editing = self.editing.as_ref().map(|id| {
            self.data
                .as_ref()
                .and_then(|d| d.jobs.iter().find(|j| &j.id == id).cloned())
        });
        if editing.as_ref().is_some_and(Option::is_none) {
            "This job no longer exists.".clone_into(&mut self.err);
            return;
        }
        let editing = editing.flatten();
        let spec = match model::job_spec_from(&self.form, &self.targets, editing.as_ref()) {
            Ok(s) => s,
            Err(e) => {
                e.clone_into(&mut self.err);
                return;
            }
        };
        let g = self.form_gen;
        self.saving = Some(g);
        if let Some(j) = editing {
            let patch = model::job_patch(&j, &spec);
            if patch.is_empty() {
                lock(&self.inbox)
                    .landed
                    .push(Landed::Updated(g, true, spec));
                return;
            }
            let body = json!({ "id": j.id, "patch": patch });
            self.post(ctx, "/api/jobs/update", &body, move |d| {
                Landed::Updated(g, d.is_some(), spec)
            });
            return;
        }
        let body = model::spec_json(&spec);
        self.post(ctx, "/api/jobs", &body, move |d| {
            d.map_or(Landed::Refused(g), |d| {
                Landed::Created(g, model::parse_job(&d).os_task, spec)
            })
        });
    }
}
