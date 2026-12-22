// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the Jobs sheet (`jobsSheetHtml`, `jobRowHtml`, `externalWakeHtml`,
//! `jobFormHtml`). Every label is one ellipsized line with its full text on hover.

use egui::{
    Button, Checkbox, Color32, ComboBox, DragValue, Frame, Id, Label, Margin, Modal, RichText,
    ScrollArea, Stroke, TextEdit, Ui, vec2,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{icon_button, text_field};

use super::super::super::AreaCtx;
use super::cron::{DOW, FixedZone};
use super::model::{
    Cadence, Job, Tone, cadence_to_cron, external_wake, jobs_sub_text, next_three, os_task_line,
    outcome_pill, repo_label, row_meta, row_target, run_line,
};
use super::{JobsSheet, Load};

/// Deliberate: no local zone reaches areas yet, so clock times read in the sheet's fixed zone
/// (UTC by default) and say which; the shell must pass the local zone (`JobsSheet::with_clock`).
fn zone_tag(z: FixedZone) -> String {
    let m = z.0;
    if m == 0 {
        return "UTC".to_owned();
    }
    let sign = if m < 0 { '-' } else { '+' };
    format!("UTC{sign}{:02}:{:02}", m.abs() / 60, m.abs() % 60)
}
const EMPTY: &str = "No jobs yet. Add one below; it starts disarmed.";
const AUTO_LABEL: &str = "Full auto-mode for the run (the gate still scans every call; without it, an ask parks the run until you answer)";

fn c(p: &Palette, token: &str) -> Color32 {
    p.color(token).unwrap_or(Color32::GRAY)
}

/// One line, cut with an ellipsis, full text on hover.
fn line(ui: &mut Ui, text: RichText) {
    ui.add(Label::new(text).truncate().show_tooltip_when_elided(true));
}

/// Gives a control with no visible text its accessible name.
fn named(ui: &Ui, r: &egui::Response, name: &str) {
    ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(name));
}

fn mini(ui: &mut Ui, text: &str) -> egui::Response {
    ui.add(Button::new(text).min_size(vec2(0.0, 24.0)))
}

/// Draws the sheet; `true` when it should close (Esc, a click outside, or Close).
pub(super) fn sheet(ui: &mut Ui, ctx: &AreaCtx<'_>, s: &mut JobsSheet) -> bool {
    let p = ctx.palette();
    let screen = ui.ctx().content_rect();
    let w = (screen.width() - 48.0).min(760.0);
    let h = screen.height() * 0.86;
    let mut close = false;
    let modal = Modal::new(Id::unique("fleet-jobs-sheet")).show(ui.ctx(), |ui| {
        ui.set_width(w);
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let ctx_close = head(ui, p, s);
        close |= ctx_close;
        ui.separator();
        ScrollArea::vertical()
            .max_height(h - 80.0)
            .min_scrolled_height(h - 80.0)
            .auto_shrink([false, true])
            .show(ui, |ui| body(ui, ctx, p, s));
    });
    close || modal.should_close()
}

fn head(ui: &mut Ui, p: &Palette, s: &mut JobsSheet) -> bool {
    let mut close = false;
    ui.horizontal(|ui| {
        ui.add(Label::new(RichText::new("Scheduled jobs").strong().size(15.0)).selectable(false));
        let sub = s
            .data
            .as_ref()
            .map_or_else(|| jobs_sub_text(&[]), |d| jobs_sub_text(&d.jobs));
        let room = ui.available_width() - 36.0;
        ui.allocate_ui(vec2(room, 20.0), |ui| {
            ui.set_width(room);
            line(ui, RichText::new(sub).size(11.5).color(c(p, "txt-3")));
        });
        let resp = icon_button(ui, "\u{d7}", "Close");
        if std::mem::take(&mut s.focus_in) {
            resp.request_focus();
        }
        close = resp.clicked();
    });
    close
}

fn body(ui: &mut Ui, ctx: &AreaCtx<'_>, p: &Palette, s: &mut JobsSheet) {
    match s.load {
        Load::Idle | Load::Loading => {
            ui.horizontal(|ui| {
                ui.spinner();
                line(
                    ui,
                    RichText::new("Loading scheduled jobs\u{2026}").color(c(p, "txt-3")),
                );
            });
            return;
        }
        Load::Failed => {
            line(
                ui,
                RichText::new("Scheduled jobs: the engine did not answer.").color(c(p, "red")),
            );
            if mini(ui, "Try again").clicked() {
                s.refresh(ctx);
            }
            return;
        }
        Load::Ready => {}
    }
    wake(ui, ctx, p, s);
    let now = (s.clock)();
    line(
        ui,
        RichText::new(format!("Times shown in {}.", zone_tag(s.zone)))
            .size(11.0)
            .color(c(p, "txt-4")),
    );
    // Rows read the list in place; a press is applied after the loop.
    let mut act = None;
    if let Some(d) = &s.data {
        if d.jobs.is_empty() {
            line(ui, RichText::new(EMPTY).color(c(p, "txt-3")));
        }
        for j in &d.jobs {
            ui.push_id(("job", &j.id), |ui| {
                if let Some(a) = row(ui, p, s, j, now, &d.running) {
                    act = Some(a);
                }
            });
        }
    }
    match act {
        Some(Act::Arm(j)) => s.toggle_arm(ctx, &j),
        Some(Act::Run(id)) => s.run(ctx, &id),
        Some(Act::Edit(id, opener)) => s.start_edit(&id, opener),
        Some(Act::History(id)) => {
            if !s.hist_open.remove(&id) {
                s.hist_open.insert(id);
            }
        }
        Some(Act::Delete(id)) => s.delete(ctx, &id),
        None => {}
    }
    ui.separator();
    // Each opened form gets its own ids, so egui's per-id undo never carries one job's text into another.
    let form_id = ("job-form", s.form_gen);
    ui.push_id(form_id, |ui| form(ui, ctx, p, s, now));
}

fn wake(ui: &mut Ui, ctx: &AreaCtx<'_>, p: &Palette, s: &JobsSheet) {
    let Some(w) = s.data.as_ref().and_then(|d| d.external_wake.clone()) else {
        return;
    };
    let (mut checked, disabled, note) = external_wake(&w);
    let resp = ui.add_enabled(
        !disabled,
        Checkbox::new(&mut checked, "Run armed jobs while LUCID is closed"),
    );
    if resp.changed() {
        s.toggle_wake(ctx, &w);
    }
    let tone = if w.on { c(p, "txt-3") } else { c(p, "txt-4") };
    line(ui, RichText::new(note).size(11.5).color(tone));
}

fn pill(ui: &mut Ui, p: &Palette, text: &str, tone: Tone) {
    let col = match tone {
        Tone::Plain => c(p, "accent-2"),
        Tone::Bad => c(p, "red"),
        Tone::Muted => c(p, "txt-4"),
    };
    Frame::new()
        .stroke(Stroke::new(1.0, col.gamma_multiply(0.6)))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.add(Label::new(RichText::new(text).size(10.5).color(col)).selectable(false));
        });
}

/// A press in a job row.
enum Act {
    Arm(Box<Job>),
    Run(String),
    Edit(String, Id),
    History(String),
    Delete(String),
}

/// One job row; returns the press made in it, if any.
fn row(
    ui: &mut Ui,
    p: &Palette,
    s: &JobsSheet,
    j: &Job,
    now: i64,
    running: &[String],
) -> Option<Act> {
    let mut act = None;
    Frame::new()
        .fill(c(p, "bg-2"))
        .stroke(Stroke::new(1.0, c(p, "line")))
        .corner_radius(8)
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            ui.horizontal(|ui| {
                let (text, tone) = outcome_pill(j, running);
                let name_w = (ui.available_width() * 0.35).min(220.0);
                ui.allocate_ui(vec2(name_w, 20.0), |ui| {
                    ui.set_max_width(name_w);
                    line(ui, RichText::new(&j.name).strong().color(c(p, "txt")));
                });
                pill(ui, p, &text, tone);
                line(
                    ui,
                    RichText::new(row_meta(j, now, &s.zone))
                        .size(11.5)
                        .color(c(p, "txt-3")),
                );
            });
            line(
                ui,
                RichText::new(row_target(j)).size(11.5).color(c(p, "txt-3")),
            );
            if let Some((text, on)) = os_task_line(j) {
                let col = if on { c(p, "txt-3") } else { c(p, "amber") };
                line(ui, RichText::new(text).size(11.5).color(col));
            }
            // Invariant 11: the prompt is one line here; the TS shows up to 180 characters.
            line(ui, RichText::new(&j.prompt).size(12.0).color(c(p, "txt-2")));
            let live = j.armed && j.suspended.is_none();
            let open = s.hist_open.contains(&j.id);
            ui.horizontal(|ui| {
                if mini(ui, if live { "Disarm" } else { "Arm" }).clicked() {
                    act = Some(Act::Arm(Box::new(j.clone())));
                }
                if ui
                    .add_enabled(
                        !running.contains(&j.id),
                        Button::new("Run now").min_size(vec2(0.0, 24.0)),
                    )
                    .clicked()
                {
                    act = Some(Act::Run(j.id.clone()));
                }
                let edit = mini(ui, "Edit");
                if edit.clicked() {
                    act = Some(Act::Edit(j.id.clone(), edit.id));
                }
                if ui
                    .add(Button::selectable(open, "History").min_size(vec2(0.0, 24.0)))
                    .clicked()
                {
                    act = Some(Act::History(j.id.clone()));
                }
                if ui
                    .add(
                        Button::new(RichText::new("Delete").color(c(p, "red")))
                            .min_size(vec2(0.0, 24.0)),
                    )
                    .clicked()
                {
                    act = Some(Act::Delete(j.id.clone()));
                }
            });
            if open {
                if j.history.is_empty() {
                    line(
                        ui,
                        RichText::new("No runs yet.")
                            .size(11.5)
                            .color(c(p, "txt-4")),
                    );
                }
                for r in j.history.iter().take(5) {
                    line(
                        ui,
                        RichText::new(run_line(r, &s.zone))
                            .size(11.5)
                            .color(c(p, "txt-3")),
                    );
                }
            }
        });
    act
}

/// A labelled form row: a fixed label column, then the control.
fn field(ui: &mut Ui, p: &Palette, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.add_sized(
            vec2(70.0, 20.0),
            Label::new(RichText::new(label).color(c(p, "txt-3"))).selectable(false),
        );
        add(ui);
    });
}

fn form(ui: &mut Ui, ctx: &AreaCtx<'_>, p: &Palette, s: &mut JobsSheet, now: i64) {
    let editing = s
        .editing
        .as_ref()
        .and_then(|id| s.data.as_ref()?.jobs.iter().find(|j| &j.id == id).cloned());
    ui.horizontal(|ui| {
        let head = if editing.is_some() {
            "Edit job"
        } else {
            "New job"
        };
        ui.add(Label::new(RichText::new(head).strong()).selectable(false));
        if editing.is_some() {
            line(
                ui,
                RichText::new(
                    "Changes apply from the next run; a run in progress finishes as it started.",
                )
                .size(11.0)
                .color(c(p, "txt-4")),
            );
        }
    });
    let wide = ui.available_width() - 90.0;
    field(ui, p, "Name", |ui| {
        ui.spacing_mut().text_edit_width = wide;
        let r = text_field(ui, &mut s.form.name, "Name");
        if std::mem::take(&mut s.focus_name) {
            r.request_focus();
            r.scroll_to_me(Some(egui::Align::Center));
        }
        // The engine cuts names at 80 UTF-16 units; cutting by whole chars here keeps an
        // emoji from being split into a lone surrogate.
        super::model::cap_name(&mut s.form.name);
        r.on_hover_text("Nightly ticket triage");
    });
    field(ui, p, "Agent", |ui| {
        agent_pick(ui, s, editing.as_ref(), wide);
    });
    field(ui, p, "Prompt", |ui| {
        let r = ui.add(
            TextEdit::multiline(&mut s.form.prompt)
                .desired_rows(3)
                .desired_width(wide)
                .hint_text("What the agent should do when the job fires"),
        );
        ui.ctx()
            .accesskit_node_builder(r.id, |n| n.set_label("Prompt"));
    });
    when(ui, p, s, now);
    options(ui, p, s, editing.as_ref());
    ui.horizontal(|ui| {
        let save = if editing.is_some() {
            "Save changes"
        } else {
            "Save job"
        };
        if ui
            .add(Button::new(RichText::new(save).color(c(p, "green"))).min_size(vec2(0.0, 24.0)))
            .clicked()
        {
            s.save(ctx);
        }
        if editing.is_some() && mini(ui, "Cancel").clicked() {
            s.end_edit();
        }
        if !s.err.is_empty() {
            line(
                ui,
                RichText::new(s.err.clone()).size(11.5).color(c(p, "red")),
            );
        }
    });
}

/// The cadence builder and its next-three readout.
fn when(ui: &mut Ui, p: &Palette, s: &mut JobsSheet, now: i64) {
    field(ui, p, "When", |ui| {
        let kinds = [
            (Cadence::Daily, "Every day at"),
            (Cadence::Weekly, "Weekly at"),
            (Cadence::Cron, "Cron expression"),
        ];
        let shown = kinds
            .iter()
            .find(|k| k.0 == s.form.kind)
            .map_or("", |k| k.1);
        let r = ComboBox::from_id_salt("job-kind")
            .selected_text(shown)
            .show_ui(ui, |ui| {
                for (k, label) in kinds {
                    ui.selectable_value(&mut s.form.kind, k, label);
                }
            });
        named(ui, &r.response, "When");
        if s.form.kind == Cadence::Cron {
            ui.spacing_mut().text_edit_width = 160.0;
            text_field(ui, &mut s.form.cron, "Cron expression").on_hover_text("0 2 * * 1-5");
        } else {
            ui.spacing_mut().text_edit_width = 56.0;
            text_field(ui, &mut s.form.at, "Time (hh:mm)");
        }
    });
    if s.form.kind == Cadence::Weekly {
        field(ui, p, "", |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (i, d) in (0u8..).zip(DOW) {
                let mut on = s.form.days.contains(&i);
                if ui.checkbox(&mut on, d).changed() {
                    s.form.days.retain(|&x| x != i);
                    if on {
                        s.form.days.push(i);
                    }
                }
            }
        });
    }
    let next = match cadence_to_cron(s.form.kind, &s.form.at, &s.form.days, &s.form.cron) {
        Some(cron) => {
            let three = next_three(&cron, now, &s.zone);
            format!(
                "Next ({}): {}",
                zone_tag(s.zone),
                if three.is_empty() {
                    "never".to_owned()
                } else {
                    three.join(" \u{b7} ")
                }
            )
        }
        None => "Pick a time (and at least one day).".to_owned(),
    };
    field(ui, p, "", |ui| {
        line(ui, RichText::new(next).size(11.5).color(c(p, "txt-3")));
    });
}

/// Auto-mode, the cap, the missed-fire policy and the arm box.
fn options(ui: &mut Ui, p: &Palette, s: &mut JobsSheet, editing: Option<&Job>) {
    field(ui, p, "Options", |ui| {
        let r = ui.add(Checkbox::without_text(&mut s.form.auto_approve));
        named(ui, &r, "Full auto-mode for the run");
        r.on_hover_text(AUTO_LABEL);
        line(ui, RichText::new(AUTO_LABEL).size(11.5));
    });
    field(ui, p, "", |ui| {
        ui.label("Cap");
        let r = ui.add(
            DragValue::new(&mut s.form.max_minutes)
                .range(1.0..=720.0)
                .fixed_decimals(0)
                .speed(1.0),
        );
        named(ui, &r, "Cap in minutes");
        ui.label("min");
        ui.label("If missed");
        let shown = if s.form.missed == "skip" {
            "skip"
        } else {
            "run once within 2 h"
        };
        let r = ComboBox::from_id_salt("job-missed")
            .selected_text(shown)
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut s.form.missed,
                    "run-once".to_owned(),
                    "run once within 2 h",
                );
                ui.selectable_value(&mut s.form.missed, "skip".to_owned(), "skip");
            });
        named(ui, &r.response, "If missed");
        ui.checkbox(
            &mut s.form.armed,
            if editing.is_some() {
                "Armed"
            } else {
                "Arm now"
            },
        );
    });
}

fn agent_pick(ui: &mut Ui, s: &mut JobsSheet, editing: Option<&Job>, w: f32) {
    let known = s.targets.iter().any(|t| t.lane_id == s.form.target_lane_id);
    let mut opts: Vec<(String, String)> = Vec::new();
    if let Some(e) = editing.filter(|_| !known) {
        opts.push((
            s.form.target_lane_id.clone(),
            format!(
                "{} \u{b7} {} (saved)",
                e.target.name,
                repo_label(e.target.repo.as_deref(), &e.target.cwd)
            ),
        ));
    }
    for t in &s.targets {
        let gone = if t.live { "" } else { " (remembered)" };
        opts.push((
            t.lane_id.clone(),
            format!(
                "{} \u{b7} {}{gone}",
                t.name,
                repo_label(t.repo.as_deref(), &t.cwd)
            ),
        ));
    }
    // A select shows its first option, but only while nothing was chosen: a chosen agent that
    // left a refreshed list is never swapped for another one; the user picks again.
    if s.form.target_lane_id.is_empty()
        && let Some(first) = opts.first()
    {
        s.form.target_lane_id.clone_from(&first.0);
    }
    let shown = opts
        .iter()
        .find(|o| o.0 == s.form.target_lane_id)
        .map_or_else(
            || {
                if opts.is_empty() {
                    "no agents yet (spawn one in Fleet)".to_owned()
                } else {
                    "Pick an agent".to_owned()
                }
            },
            |o| o.1.clone(),
        );
    let r = ComboBox::from_id_salt("job-target")
        .width(w)
        .truncate()
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for (id, label) in opts {
                ui.selectable_value(&mut s.form.target_lane_id, id, label);
            }
        });
    named(ui, &r.response, "Agent");
}
