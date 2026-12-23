// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! "Schedule this Agent" (`agents_rail.ts` schedHtml, paintSchedList, paintSchedNote,
//! saveSchedule) in an Agent's module: its schedules, then the form that writes one engine scheduled job.

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Color32, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::{mix, paint_icon};
use lucid_ui_kit::parts::{Button, ButtonKind, TextInput};
use lucid_ui_kit::type_scale::{CAPTION, MICRO, NOTE, TypeStyle};
use lucid_ui_kit::widgets::tooltip;
use serde_json::{Value, json};

use super::super::super::{AreaCtx, EngineCall};
use super::super::agents::pop;
use super::super::skin::{area_in, check, line_in, select};
use super::Key2;
use super::schedule::{self, Cron, DAY_NAMES, Job, PROMPT_MAX, REPEATS, Repeat, ScheduleForm};

type Inbox = Arc<Mutex<Vec<(Key2, Result<Value, String>)>>>;

/// The form in an Agent's popout, with the calls it makes.
#[derive(Debug, Default)]
pub(in super::super) struct Panel {
    form: Form,
    asked: bool,
    inbox: Inbox,
}

impl Panel {
    /// The form of the Agent `name` in `folder`.
    pub(in super::super) fn new(name: String, folder: String) -> Self {
        let form = Form {
            name,
            folder,
            ..Form::default()
        };
        Self {
            form,
            ..Self::default()
        }
    }

    fn call(&self, ui: &Ui, ctx: &AreaCtx<'_>, key: Key2, call: EngineCall) {
        let (inbox, egui) = (Arc::clone(&self.inbox), ui.ctx().clone());
        ctx.engine().call(
            call,
            Box::new(move |r| {
                let r = super::envelope(r);
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((key, r));
                egui.request_repaint();
            }),
        );
    }

    /// The Agent's schedules in one line (`scheduleSummary`), read from the engine once.
    pub(in super::super) fn summary(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) -> String {
        let now = super::now_ms();
        self.poll(ui, ctx, now);
        match &self.form.jobs {
            Some(Ok(j)) => {
                schedule::schedule_summary(&schedule::agent_jobs(j, &self.form.folder), now)
            }
            _ => schedule::schedule_summary(&[], now),
        }
    }

    fn poll(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, now: i64) {
        let jobs = || EngineCall::get("/api/jobs");
        if !std::mem::replace(&mut self.asked, true) {
            self.call(ui, ctx, Key2::Jobs, jobs());
        }
        let landed: Vec<_> = {
            let mut inbox = self.inbox.lock().unwrap_or_else(PoisonError::into_inner);
            inbox.drain(..).collect()
        };
        for (key, r) in landed {
            self.form.land(key, r, now);
            if key != Key2::Jobs {
                self.call(ui, ctx, Key2::Jobs, jobs());
            }
        }
    }

    /// Draws it under the module's head; true when Back was pressed.
    pub(in super::super) fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, g: Color32) -> bool {
        let now = super::now_ms();
        self.poll(ui, ctx, now);
        let mut calls = Vec::new();
        let back = pop::section(ui, (12, 10), true, |ui| {
            self.form.ui(ui, g, now, &mut calls)
        });
        for (key, call) in calls {
            self.call(ui, ctx, key, call);
        }
        back
    }
}

/// The form and the jobs it lists.
#[derive(Debug, Default)]
struct Form {
    /// The Agent's name and its folder (the job's target).
    name: String,
    folder: String,
    draft: Option<ScheduleForm>,
    prompt: String,
    auto: bool,
    jobs: Option<Result<Vec<Job>, String>>,
    msg: Option<(String, bool)>,
    saving: bool,
    /// The instructions of the save in flight.
    sent: Option<String>,
}

impl Form {
    /// Takes a jobs reply: the list, a created job, or a pause, resume or delete answer.
    fn land(&mut self, key: Key2, r: Result<Value, String>, now: i64) {
        match key {
            Key2::Jobs => {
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
                        if self
                            .sent
                            .take()
                            .is_some_and(|sent| sent == self.prompt.trim())
                        {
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
                        let line = schedule::describe_schedule(&cron, now);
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

    /// Draws the form; true when Back was pressed.
    fn ui(
        &mut self,
        ui: &mut Ui,
        g: Color32,
        now: i64,
        calls: &mut Vec<(Key2, EngineCall)>,
    ) -> bool {
        let l = look(ui.ctx());
        self.draft.get_or_insert_with(|| ScheduleForm {
            repeat: Repeat::Daily,
            time: schedule::default_time(now),
            date: schedule::iso_day(now, 1),
            days: vec![1, 2, 3, 4, 5],
            dom: schedule::day_of_month(now).min(28),
        });
        pop::label(ui, "Schedule this Agent", "");
        ui.add_space(8.0);
        match &self.jobs {
            None => {
                MICRO.label(ui, "Loading schedules...", l.txt_3);
                ui.add_space(8.0);
            }
            Some(Err(e)) => {
                pop::message(ui, &format!("Schedules unavailable: {e}"), false);
                ui.add_space(8.0);
            }
            Some(Ok(j)) => {
                let mine = schedule::agent_jobs(j, &self.folder);
                for j in &mine {
                    // Each row's ids follow its job, not its position: after a delete the next row's
                    // button must not inherit the deleted one's focus.
                    ui.push_id(&j.id, |ui| job_row(ui, g, j, now, calls));
                    ui.add_space(4.0);
                }
                if !mine.is_empty() {
                    ui.add_space(4.0);
                }
            }
        }
        let Some(f) = self.draft.as_mut() else {
            return false;
        };
        fields(ui, g, f);
        let cron = schedule::schedule_cron(f, now);
        self.details(ui, &cron, now);
        ui.add_space(8.0);
        let back = self.save(ui, &cron, calls);
        if let Some((m, ok)) = &self.msg {
            ui.add_space(8.0);
            pop::message(ui, m, *ok);
        }
        back
    }

    /// The instructions, the auto-approve box and the live preview note.
    fn details(&mut self, ui: &mut Ui, cron: &Result<Cron, &'static str>, now: i64) {
        const CHECK: TypeStyle = TypeStyle::new(11.5).line(1.4);
        let l = look(ui.ctx());
        ui.add_space(8.0);
        let name = "Instructions or goal";
        pop::field_label(ui, name);
        let hint = "What should it do, and what counts as done?";
        let r = area_in(
            ui,
            &l.agent_input,
            &mut self.prompt,
            (name, hint),
            (4, 72.5, 160.0),
        );
        if r.changed() && self.prompt.chars().count() > PROMPT_MAX {
            self.prompt = self.prompt.chars().take(PROMPT_MAX).collect();
        }
        ui.add_space(8.0);
        let ask = "Approve its tool calls on its own during the run";
        ui.horizontal(|ui| {
            ui.add_space(2.0);
            check(ui, &mut self.auto, ask, ask, (CHECK, l.txt_2));
        });
        ui.add_space(8.0);
        let (note, warn) = match cron {
            Err(why) => ((*why).to_owned(), true),
            Ok(cr) => {
                let next = schedule::next_run(&cr.cron, now)
                    .filter(|_| !cr.once)
                    .map(|t| format!(" Next: {} (date by UTC).", schedule::fmt_when(t)))
                    .unwrap_or_default();
                let line = schedule::describe_schedule(cr, now);
                // Deliberate: the engine fires the cron on the local clock face, so the time is right;
                // the area has no local zone yet, so the next date is found on the UTC calendar and
                // says so until the shell provides the zone.
                (
                    format!("{line}.{next} LUCID must be open then (minimized is fine)."),
                    false,
                )
            }
        };
        let ink = if warn { l.amber_txt } else { l.txt_3 };
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(2, 0))
            .show(ui, |ui| CAPTION.line(1.45).label(ui, &note, ink));
    }

    /// Back and "Save schedule"; true for Back.
    fn save(
        &mut self,
        ui: &mut Ui,
        cron: &Result<Cron, &'static str>,
        calls: &mut Vec<(Key2, EngineCall)>,
    ) -> bool {
        let back = Button::new("Back");
        let save = Button::new("Save schedule").kind(ButtonKind::Ok);
        let (mut leave, mut go) = (false, false);
        pop::ends(ui, back.measure(ui) + save.measure(ui) + 6.0, |ui| {
            leave = ui.add(back).clicked();
            go = ui.add_enabled(!self.saving, save).clicked();
        });
        if !go {
            return leave;
        }
        let prompt = self.prompt.trim().to_owned();
        self.msg = match cron {
            Err(why) => Some(((*why).to_owned(), false)),
            Ok(_) if prompt.is_empty() => Some((
                "Write what it should do: the instructions or the goal.".into(),
                false,
            )),
            Ok(cr) => {
                let body = json!({
                    "name": schedule::job_name(&self.name, &prompt), "prompt": prompt,
                    "target": { "name": self.name, "cwd": self.folder }, "cron": cr.cron, "once": cr.once,
                    "armed": true, "autoApprove": self.auto, "missed": "run-once",
                });
                self.saving = true;
                self.sent = Some(prompt);
                calls.push((
                    Key2::JobCreate,
                    EngineCall::post("/api/jobs", body.to_string()),
                ));
                None
            }
        };
        leave
    }
}

/// `.agr-sj`: one of this Agent's schedules, with pause or resume and delete.
fn job_row(ui: &mut Ui, g: Color32, j: &Job, now: i64, calls: &mut Vec<(Key2, EngineCall)>) {
    const WHAT: TypeStyle = NOTE.weight(600.0);
    let l = look(ui.ctx());
    let live = j.armed && j.suspended.is_none();
    let height = (WHAT.line_px() + MICRO.line_px()).max(24.0) + 12.0;
    let size = vec2(ui.available_width(), height);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let (fill, edge) = if live {
        (mix(g, 0.07, l.bg_2), mix(g, 0.30, l.line))
    } else {
        (l.bg_2, l.line)
    };
    let edge = Stroke::new(1.0, edge);
    ui.painter().rect(rect, 8.0, fill, edge, StrokeKind::Inside);
    let mut end = rect.right() - 7.0;
    let mut press = |ui: &mut Ui, icon: &str, name: &str, danger: bool| {
        let at = Rect::from_center_size(pos2(end - 12.0, rect.center().y), Vec2::splat(24.0));
        end = at.left() - 6.0;
        row_button(ui, at, icon, name, danger)
    };
    if press(ui, "trash", "Delete this schedule", true) {
        let body = json!({ "id": j.id });
        calls.push((
            Key2::JobChange,
            EngineCall::post("/api/jobs/delete", body.to_string()),
        ));
    }
    if j.ran_once().is_none() {
        let (icon, name) = if live {
            ("", "Pause this schedule")
        } else {
            ("play", "Resume this schedule")
        };
        if press(ui, icon, name, false) {
            let body = json!({ "id": j.id, "patch": { "armed": !live } });
            calls.push((
                Key2::JobChange,
                EngineCall::post("/api/jobs/update", body.to_string()),
            ));
        }
    }
    let top = rect.center().y - f32::midpoint(WHAT.line_px(), MICRO.line_px());
    let left = rect.left() + 10.0;
    let row = |top: f32, h: f32| Rect::from_min_max(pos2(left, top), pos2(end, top + h));
    let ink = |c: Color32| if live { c } else { mix(c, 0.75, fill) };
    let what = schedule::describe_schedule(&j.cron, now);
    let r = line_in(ui, row(top, WHAT.line_px()), WHAT, &what, ink(l.txt));
    tooltip(r, &j.prompt);
    let (when, top) = (j.when(), top + WHAT.line_px());
    line_in(ui, row(top, MICRO.line_px()), MICRO, &when, ink(l.txt_3)).on_hover_text(&when);
}

/// `.agr-sj-b`; without an icon it draws the two bars of a pause.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
fn row_button(ui: &mut Ui, at: Rect, icon: &str, name: &str, danger: bool) -> bool {
    let l = look(ui.ctx());
    let r = ui.interact(at, ui.scope_id().with(name), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, name));
    let (fill, ink) = match (r.hovered(), danger) {
        (true, true) => (l.bg_3, l.red_txt),
        (true, false) => (l.bg_3, l.txt),
        _ => (l.bg_1, l.txt_3),
    };
    let edge = Stroke::new(1.0, l.line);
    let p = ui.painter();
    p.rect(at, 6.0, fill, edge, StrokeKind::Inside);
    if r.has_focus() {
        let ring = Stroke::new(2.0, l.accent);
        p.rect_stroke(at, 6.0, ring, StrokeKind::Inside);
    }
    let mark = Rect::from_center_size(at.center(), Vec2::splat(13.0));
    if icon.is_empty() {
        for dx in [-2.0, 2.0] {
            let bar = Rect::from_center_size(mark.center() + vec2(dx, 0.0), vec2(1.6, 7.5));
            p.rect_filled(bar, 0.5, ink);
        }
    } else {
        paint_icon(p, mark, icon, ink);
    }
    tooltip(r.on_hover_cursor(egui::CursorIcon::PointingHand), name).clicked()
}

/// The repeat choice and the fields it needs, then the time of day.
fn fields(ui: &mut Ui, g: Color32, f: &mut ScheduleForm) {
    let l = look(ui.ctx());
    // Deliberate: Once is left out until the shell provides the local zone. Its date check
    // would compare on the UTC clock and the engine could then fire it a year later.
    let kinds: Vec<_> = REPEATS
        .into_iter()
        .filter(|(r, _)| *r != Repeat::Once)
        .collect();
    let names: Vec<&str> = kinds.iter().map(|k| k.1).collect();
    let chosen = kinds.iter().position(|k| k.0 == f.repeat).unwrap_or(0);
    if let Some(i) = pop::segments(ui, g, &names, chosen) {
        f.repeat = kinds[i].0;
    }
    ui.add_space(8.0);
    match f.repeat {
        Repeat::Once => {
            pop::field_label(ui, "Date");
            // Deliberate: a typed YYYY-MM-DD, no picker; past or over-a-year dates are refused
            // by the preview note (scheduleCron), which the picker's min/max only hinted.
            ui.add(TextInput::new(&mut f.date, "Date").part(&l.agent_input));
            ui.add_space(8.0);
        }
        Repeat::Weekly => {
            pop::field_label(ui, "Days");
            days(ui, g, &mut f.days);
            ui.add_space(8.0);
        }
        Repeat::Monthly => {
            let name = "Day of the month";
            pop::field_label(ui, name);
            let part = &l.agent_input;
            let size = (ui.available_width(), part.outer_height(part.text.line_px()));
            let cb = select(ui, "sched-dom", part, size, &f.dom.to_string(), |ui| {
                for d in 1..=28 {
                    ui.selectable_value(&mut f.dom, d, d.to_string());
                }
            });
            super::named(ui, &cb.response, name);
            ui.add_space(8.0);
        }
        Repeat::Daily | Repeat::Weekdays => {}
    }
    pop::field_label(ui, "Time of day");
    ui.add(TextInput::new(&mut f.time, "Time of day").part(&l.agent_input));
}

/// `.agr-days`: the seven days, side by side.
fn days(ui: &mut Ui, g: Color32, on: &mut Vec<u8>) {
    const DAY: TypeStyle = MICRO.weight(600.0);
    let l = look(ui.ctx());
    let size = vec2(ui.available_width(), DAY.line_px() + 12.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    lucid_ui_kit::clip::report_tight(ui.ctx(), rect, 3.0);
    let w = (rect.width() - 18.0) / 7.0;
    for (i, name) in (0_u8..).zip(DAY_NAMES) {
        let left = rect.left() + f32::from(i) * (w + 3.0);
        let at = Rect::from_min_size(pos2(left, rect.top()), vec2(w, rect.height()));
        let r = ui.interact(at, ui.scope_id().with(("day", i)), Sense::click());
        let lit = on.contains(&i);
        r.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, lit, name));
        let (fill, edge, ink) = if lit {
            (mix(g, 0.18, l.bg_3), mix(g, 0.50, l.line), l.txt)
        } else {
            (l.bg_2, l.line, l.txt_2)
        };
        let p = ui.painter();
        p.rect(at, 6.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
        if r.has_focus() {
            let ring = Stroke::new(2.0, l.accent);
            p.rect_stroke(at, 6.0, ring, StrokeKind::Outside);
        }
        let t = DAY.one_line(ui.ctx(), name, ink, w);
        ui.painter().galley(at.center() - t.size() / 2.0, t, ink);
        if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            if lit {
                on.retain(|d| *d != i);
            } else {
                on.push(i);
            }
        }
    }
}
