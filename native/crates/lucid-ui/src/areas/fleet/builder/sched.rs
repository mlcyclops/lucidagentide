// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! "Schedule this Agent" (`agents_rail.ts` schedHtml, paintSchedList, paintSchedNote,
//! saveSchedule): the Agent's schedules, then the form that writes one engine scheduled job.

use egui::{Button, Color32, Frame, Label, Margin, RichText, TextEdit, Ui, vec2};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{clipboard_menu, field_id, one_line_label, text_field, tooltip};
use serde_json::{Value, json};

use super::super::super::{AreaCtx, EngineCall};
use super::super::card_models::CardModels;
use super::super::policy::PolicyReads;
use super::super::sched::cron::Zone;
use super::Key2;
use super::schedule::{self, Cron, DAY_NAMES, Job, PROMPT_MAX, REPEATS, Repeat, ScheduleForm};
use crate::areas::jobs::local_offset_min;
use crate::areas::jobs::report::{OWN_MODEL, REPORT_LABEL, Reports, run_state};
use crate::areas::jobs::view::Running;
use crate::areas::settings::form::clicked_once;

/// The zone the engine's instants are shown in: the UTC offset (minutes east) at each one, `None`
/// when the system names no zone, which reads as UTC.
#[derive(Debug, Clone, Copy)]
pub(super) struct LocalZone(pub(super) fn(i64) -> Option<i32>);

impl Default for LocalZone {
    fn default() -> Self {
        Self(local_offset_min)
    }
}

impl LocalZone {
    /// Says the times read in UTC, when the system names no zone.
    pub(super) fn utc_note(self, ui: &mut Ui, p: &Palette, now: i64) {
        if (self.0)(now).is_none() {
            ui.label(
                RichText::new("Times shown in UTC.")
                    .small()
                    .color(c(p, "txt-3")),
            );
        }
    }
}

impl Zone for LocalZone {
    fn offset_min(&self, utc_ms: i64) -> i64 {
        i64::from((self.0)(utc_ms).unwrap_or(0))
    }
}

/// The form and the jobs it lists.
#[derive(Debug, Default)]
pub(super) struct Form {
    /// The Agent's folder (the job's target).
    pub folder: String,
    draft: Option<ScheduleForm>,
    prompt: String,
    auto: bool,
    jobs: Option<Result<Vec<Job>, String>>,
    /// Ids of the jobs running now.
    running: Vec<String>,
    /// The picked model; `None` sends the session's (`draft.model = models.current()`).
    model: Option<String>,
    report: bool,
    /// The schedule whose runs are unfolded.
    runs_open: Option<String>,
    models: CardModels,
    policy: PolicyReads,
    reports: Reports,
    pub(super) zone: LocalZone,
    msg: Option<(String, bool)>,
    saving: bool,
    /// The (folder, instructions) of the save in flight.
    sent: Option<(String, String)>,
}

fn c(p: &Palette, t: &str) -> Color32 {
    p.color(t).unwrap_or(Color32::GRAY)
}

/// The Agent's name: the folder's last segment.
// Deliberate: the rail names the job by the Agent's name (else its path); this form has only
// the typed folder, so its last segment stands in.
fn agent_name(folder: &str) -> &str {
    folder
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(folder)
}

impl Form {
    /// Takes a jobs reply: the list, a created job, or a pause, resume or delete answer.
    pub(super) fn land(&mut self, key: Key2, r: Result<Value, String>, now: i64) {
        match key {
            Key2::Jobs => {
                self.running = r
                    .as_ref()
                    .ok()
                    .and_then(|d| d.get("running")?.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                self.jobs = Some(r.map(|d| {
                    d.get("jobs")
                        .and_then(Value::as_array)
                        .map_or(&[][..], Vec::as_slice)
                        .iter()
                        .filter_map(Job::from_value)
                        .collect()
                }));
            }
            Key2::JobCreate => {
                self.saving = false;
                self.msg = Some(match r {
                    Ok(j) => {
                        // Clear only the draft this answer is for; a newer one stays.
                        let draft = (self.folder.trim().to_owned(), self.prompt.trim().to_owned());
                        if self.sent.take().is_some_and(|sent| sent == draft) {
                            self.prompt.clear();
                        }
                        let cron = Cron {
                            cron: j
                                .get("cron")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                            once: j.get("once").and_then(Value::as_bool) == Some(true),
                        };
                        let line = schedule::describe_schedule(&cron, now, &self.zone);
                        (format!("Scheduled: {line}."), true)
                    }
                    Err(_) => (
                        "The engine did not accept that schedule. Check the time and try again."
                            .into(),
                        false,
                    ),
                });
            }
            _ => {}
        }
    }

    /// The screen was opened: runs start folded and the model list is read again.
    pub(super) fn opened(&mut self) {
        self.runs_open = None;
        self.policy.reset();
        self.models.reread();
    }

    /// Draws the screen; returns the engine calls to send.
    pub(super) fn ui(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        now: i64,
    ) -> Vec<(Key2, EngineCall)> {
        let p = ctx.palette();
        let time = ui.input(|i| i.time);
        self.policy.pump(time, ctx);
        self.models.pump(time, ctx, &self.policy);
        self.reports.pump(ctx);
        let mut calls = Vec::new();
        self.draft.get_or_insert_with(|| ScheduleForm {
            repeat: Repeat::Daily,
            time: schedule::default_time(now, &self.zone),
            date: schedule::iso_day(now, 1, &self.zone),
            days: vec![1, 2, 3, 4, 5],
            dom: schedule::day_of_month(now, &self.zone).min(28),
        });
        ui.horizontal(|ui| {
            ui.label("Agent folder");
            text_field(ui, &mut self.folder, "Agent folder");
        });
        let folder = self.folder.trim().to_owned();
        let mine: Vec<&Job> = match &self.jobs {
            Some(Ok(j)) => schedule::agent_jobs(j, &folder),
            _ => Vec::new(),
        };
        let summary = match &self.jobs {
            None => "Loading schedules...".to_owned(),
            Some(Err(e)) => format!("Schedules unavailable: {e}"),
            Some(Ok(_)) => schedule::schedule_summary(&mine, now, &self.zone),
        };
        ui.add(Label::new(RichText::new(summary).small().color(c(p, "txt-3"))).truncate());
        if !mine.is_empty() {
            self.zone.utc_note(ui, p, now);
        }
        for j in &mine {
            // Each row's ids follow its job, not its position: after a delete the next row's
            // button must not inherit the deleted one's focus.
            ui.push_id(&j.id, |ui| {
                job_row(ui, p, j, now, self.zone, &mut calls);
                run_toggle(
                    ui,
                    ctx,
                    j,
                    &self.running,
                    &mut self.runs_open,
                    (&self.reports, &self.zone),
                );
            });
        }
        let Some(f) = self.draft.as_mut() else {
            return calls;
        };
        fields(ui, f);
        let cron = schedule::schedule_cron(f, now);
        self.details(ui, p, &cron, now);
        self.save(ui, p, &cron, &folder, &mut calls);
        calls
    }

    /// The instructions, the auto-approve box and the live preview note.
    fn details(&mut self, ui: &mut Ui, p: &Palette, cron: &Result<Cron, &'static str>, now: i64) {
        ui.label("Instructions or goal");
        let mut r = ui.add(
            TextEdit::multiline(&mut self.prompt)
                .id(field_id(ui, "Instructions or goal"))
                .hint_text("What should it do, and what counts as done?")
                .char_limit(PROMPT_MAX)
                .desired_rows(4)
                .desired_width(f32::INFINITY),
        );
        clipboard_menu(&mut r, &mut self.prompt);
        ui.ctx()
            .accesskit_node_builder(r.id, |n| n.set_label("Instructions or goal"));
        self.model_pick(ui);
        ui.checkbox(&mut self.report, REPORT_LABEL);
        ui.checkbox(
            &mut self.auto,
            "Approve its tool calls on its own during the run",
        );
        let (note, warn) = match cron {
            Err(why) => ((*why).to_owned(), true),
            Ok(cr) => {
                // Without a readable zone the next date is found on the UTC calendar.
                let by = if (self.zone.0)(now).is_none() {
                    " (date by UTC)"
                } else {
                    ""
                };
                let next = schedule::next_run(&cr.cron, now, &self.zone)
                    .filter(|_| !cr.once)
                    .map(|t| {
                        let when = schedule::fmt_when(&self.zone, t);
                        format!(" Next: {when}{by}.")
                    })
                    .unwrap_or_default();
                let line = schedule::describe_schedule(cr, now, &self.zone);
                (
                    format!("{line}.{next} LUCID must be open then (minimized is fine)."),
                    false,
                )
            }
        };
        let color = c(p, if warn { "amber" } else { "txt-3" });
        ui.add(
            Label::new(RichText::new(note).small().color(color))
                .truncate()
                .show_tooltip_when_elided(true),
        );
    }

    /// The model the run uses: the session's until another is picked.
    fn model_pick(&mut self, ui: &mut Ui) {
        let current = self.models.current();
        let picked = self.model.as_deref().unwrap_or(current).to_owned();
        let choices = self.models.choices(&picked);
        let shown = choices
            .iter()
            .find(|o| o.0 == picked)
            .map_or(OWN_MODEL, |o| o.1.as_str());
        let mut next = picked.clone();
        ui.horizontal(|ui| {
            ui.label("Model");
            let cb = egui::ComboBox::from_id_salt("sched-model")
                .selected_text(shown)
                .truncate()
                .width(ui.available_width().min(360.0))
                .show_ui(ui, |ui| {
                    if current.is_empty() {
                        ui.selectable_value(&mut next, String::new(), OWN_MODEL);
                    }
                    for (id, label) in &choices {
                        ui.selectable_value(&mut next, id.clone(), label);
                    }
                });
            super::named(ui, &cb.response, "Model");
        });
        if next != picked {
            self.model = Some(next);
        }
    }

    /// "Save schedule" and the message under it.
    fn save(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        cron: &Result<Cron, &'static str>,
        folder: &str,
        calls: &mut Vec<(Key2, EngineCall)>,
    ) {
        if ui
            .add_enabled(!self.saving, Button::new("Save schedule"))
            .clicked()
        {
            let prompt = self.prompt.trim().to_owned();
            self.msg = match cron {
                Err(why) => Some(((*why).to_owned(), false)),
                Ok(_) if prompt.is_empty() => Some((
                    "Write what it should do: the instructions or the goal.".into(),
                    false,
                )),
                // Deliberate: the rail always has an Agent; here the folder is typed, so say so.
                Ok(_) if folder.is_empty() => {
                    Some(("Pick the Agent's folder first.".into(), false))
                }
                Ok(cr) => {
                    let name = agent_name(folder);
                    let body = json!({
                        "name": schedule::job_name(name, &prompt), "prompt": prompt,
                        "target": { "name": name, "cwd": folder }, "cron": cr.cron, "once": cr.once,
                        "armed": true, "autoApprove": self.auto, "missed": "run-once",
                        "model": self.model.as_deref().unwrap_or(self.models.current()),
                        "report": self.report,
                    });
                    self.saving = true;
                    self.sent = Some((folder.to_owned(), prompt));
                    calls.push((
                        Key2::JobCreate,
                        EngineCall::post("/api/jobs", body.to_string()),
                    ));
                    None
                }
            };
        }
        if let Some((m, ok)) = &self.msg {
            ui.add(
                Label::new(RichText::new(m).color(c(p, if *ok { "green" } else { "red" })))
                    .truncate()
                    .show_tooltip_when_elided(true),
            );
        }
    }
}

/// One of this Agent's schedules, with pause or resume and delete.
fn job_row(
    ui: &mut Ui,
    p: &Palette,
    j: &Job,
    now: i64,
    zone: LocalZone,
    calls: &mut Vec<(Key2, EngineCall)>,
) {
    let live = j.armed && j.suspended.is_none();
    Frame::new()
        .stroke(egui::Stroke::new(1.0, c(p, "line")))
        .corner_radius(4)
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let room = ui.available_width() - 150.0;
                ui.allocate_ui(vec2(room.max(60.0), 36.0), |ui| {
                    ui.vertical(|ui| {
                        let d = schedule::describe_schedule(&j.cron, now, &zone);
                        let tip = if j.model.is_empty() {
                            j.prompt.clone()
                        } else {
                            format!("{}\n\nModel: {}", j.prompt, j.model)
                        };
                        tooltip(one_line_label(ui, &d), &tip);
                        let color = c(p, if live { "txt-2" } else { "txt-4" });
                        ui.add(
                            Label::new(RichText::new(j.when(&zone)).small().color(color))
                                .truncate()
                                .show_tooltip_when_elided(true),
                        );
                    });
                });
                if j.ran_once().is_none() {
                    let label = if live { "Pause" } else { "Resume" };
                    if tooltip(ui.button(label), &format!("{label} this schedule")).clicked() {
                        let body = json!({ "id": j.id, "patch": { "armed": !live } });
                        calls.push((
                            Key2::JobChange,
                            EngineCall::post("/api/jobs/update", body.to_string()),
                        ));
                    }
                }
                if clicked_once(&tooltip(ui.button("Delete"), "Delete this schedule")) {
                    let body = json!({ "id": j.id });
                    calls.push((
                        Key2::JobChange,
                        EngineCall::post("/api/jobs/delete", body.to_string()),
                    ));
                }
            });
        });
}

/// "Last run ...: Succeeded", unfolding the runs (`paintSchedList`).
fn run_toggle(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    j: &Job,
    running: &[String],
    open: &mut Option<String>,
    (reports, zone): (&Reports, &LocalZone),
) {
    let Some(last) = j.history.first() else {
        return;
    };
    let running = Running::from(running.contains(&j.id));
    let shown = open.as_ref() == Some(&j.id);
    let text = format!(
        "Last run {}: {}",
        schedule::fmt_when(zone, last.started_at),
        run_state(last, running).0
    );
    let r = ui.add(Button::new(RichText::new(text).small()).selected(shown));
    ui.ctx()
        .accesskit_node_builder(r.id, |n| n.set_expanded(shown));
    if r.clicked() {
        *open = (!shown).then(|| j.id.clone());
    }
    if shown {
        reports.runs(ui, ctx, &j.history, running, zone);
    }
}

/// The repeat choice and the fields it needs, then the time of day.
fn fields(ui: &mut Ui, f: &mut ScheduleForm) {
    ui.horizontal_wrapped(|ui| {
        // Deliberate: Once is left out: its date check compares on the UTC clock and the engine
        // could then fire it a year later.
        for (r, label) in REPEATS.into_iter().filter(|(r, _)| *r != Repeat::Once) {
            if ui.selectable_label(f.repeat == r, label).clicked() {
                f.repeat = r;
            }
        }
    });
    match f.repeat {
        Repeat::Once => {
            ui.horizontal(|ui| {
                ui.label("Date");
                text_field(ui, &mut f.date, "Date");
                // Deliberate: a typed YYYY-MM-DD, no picker; past or over-a-year dates are refused
                // by the preview note (scheduleCron), which the picker's min/max only hinted.
            });
        }
        Repeat::Weekly => {
            ui.horizontal_wrapped(|ui| {
                ui.label("Days");
                for (i, n) in (0u8..).zip(DAY_NAMES) {
                    let on = f.days.contains(&i);
                    if ui.add(Button::new(n).selected(on)).clicked() {
                        if on {
                            f.days.retain(|d| *d != i);
                        } else {
                            f.days.push(i);
                        }
                    }
                }
            });
        }
        Repeat::Monthly => {
            ui.horizontal(|ui| {
                ui.label("Day of the month");
                let cb = egui::ComboBox::from_id_salt("sched-dom")
                    .selected_text(f.dom.to_string())
                    .show_ui(ui, |ui| {
                        for d in 1..=28 {
                            ui.selectable_value(&mut f.dom, d, d.to_string());
                        }
                    });
                super::named(ui, &cb.response, "Day of the month");
            });
        }
        Repeat::Daily | Repeat::Weekdays => {}
    }
    ui.horizontal(|ui| {
        ui.label("Time of day");
        text_field(ui, &mut f.time, "Time of day");
    });
}
