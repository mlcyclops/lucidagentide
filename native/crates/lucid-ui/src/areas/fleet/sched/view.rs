// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the Jobs sheet (`jobsSheetHtml`, `jobRowHtml`, `externalWakeHtml`,
//! `jobFormHtml`). Every label is one ellipsized line with its full text on hover.

use egui::{Id, Rect, Sense, Ui, Vec2, pos2, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::{Button, ButtonKind, TextInput, Tone as Hue, pill, surface};
use lucid_ui_kit::type_scale::{CAPTION, NOTE, SMALL, TypeStyle};

use super::super::super::AreaCtx;
use super::super::skin::{
    IconBtn, at, line, line_in, plain_check, select, sheet as frame, text_area, text_width,
};
use super::cron::{DOW, FixedZone};
use super::model::{
    Cadence, Job, Tone, cadence_to_cron, external_wake, jobs_sub_text, next_three, os_task_line,
    outcome_pill, repo_label, row_meta, row_target,
};
use super::{JobsSheet, Load};
use crate::areas::jobs::report::{OWN_MODEL, REPORT_LABEL};
use crate::areas::jobs::view::Running;
use crate::areas::settings::form::clicked_once;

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

/// `.job-meta`, `.job-target`, `.job-prompt`, `.job-run` and the form's words.
const META: TypeStyle = TypeStyle::new(11.5);
const NEXT: TypeStyle = META.mono();
const PROMPT: TypeStyle = SMALL.line(1.5);
const OPTION: TypeStyle = SMALL.line(1.6);
/// `.job-f { grid-template-columns: 72px 1fr; gap: 8px }`.
const LABEL_W: f32 = 80.0;
/// The browser's own height of a select in `.prov-key`.
const SELECT_H: f32 = 35.6;

/// Gives a control with no visible text its accessible name.
fn named(ui: &Ui, r: &egui::Response, name: &str) {
    ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(name));
}

/// Draws the sheet; `true` when it should close (Esc, a click outside, or Close).
pub(super) fn sheet(ui: &mut Ui, ctx: &AreaCtx<'_>, s: &mut JobsSheet) -> bool {
    let part = &look(ui.ctx()).jobs_card;
    let id = Id::unique("fleet-jobs-sheet");
    let mut close = false;
    let out = frame(ui, id, "Jobs", part, (760.0, 0.86), |ui| {
        close = head(ui, s);
        ui.add_space(12.0);
        body(ui, ctx, s);
    });
    close || out
}

/// `.jobs-head`: the title, what the sheet does over up to two lines, Close.
fn head(ui: &mut Ui, s: &mut JobsSheet) -> bool {
    const TITLE: TypeStyle = TypeStyle::new(15.0).weight(650.0);
    const SUB: TypeStyle = SMALL.line(1.4);
    let l = look(ui.ctx());
    let sub = s
        .data
        .as_ref()
        .map_or_else(|| jobs_sub_text(&[]), |d| jobs_sub_text(&d.jobs));
    let full = ui.available_width();
    let title_w = 23.0 + text_width(ui, TITLE, "Scheduled jobs");
    let left = title_w + 10.0;
    let g = SUB.wrapped(ui.ctx(), &sub, l.txt_3, (full - left - 40.0).max(60.0));
    let size = vec2(full, g.size().y.max(30.0));
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let title = Rect::from_min_size(rect.min, vec2(title_w, TITLE.line_px()));
    let glyph =
        Rect::from_center_size(pos2(rect.left() + 8.0, title.center().y), Vec2::splat(16.0));
    paint_icon(ui.painter(), glyph, "calendar", l.txt);
    let words = title.with_min_x(rect.left() + 23.0);
    line_in(ui, words, TITLE, "Scheduled jobs", l.txt);
    let at_sub = Rect::from_min_size(rect.min + vec2(left, 0.0), g.size());
    let r = ui.interact(at_sub, id_of(ui, "sub"), Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &sub));
    ui.painter().galley(at_sub.min, g, l.txt_3);
    let btn = IconBtn {
        part: &l.sheet_close,
        icon: ("close", 16.0),
        name: "Close",
        tip: "Close",
        ink: None,
    };
    let spot = Rect::from_min_size(rect.right_top() - vec2(30.0, 0.0), Vec2::splat(30.0));
    let resp = at(ui, spot, "close", |ui| btn.show(ui));
    if std::mem::take(&mut s.focus_in) {
        resp.request_focus();
    }
    resp.clicked()
}

fn id_of(ui: &Ui, key: &str) -> Id {
    ui.scope_id().with(key)
}

fn body(ui: &mut Ui, ctx: &AreaCtx<'_>, s: &mut JobsSheet) {
    let l = look(ui.ctx());
    match s.load {
        Load::Idle | Load::Loading => {
            line(ui, SMALL, "Loading scheduled jobs\u{2026}", l.txt_3, "");
            return;
        }
        Load::Failed => {
            let text = "Scheduled jobs: the engine did not answer.";
            line(ui, SMALL, text, l.red_txt, text);
            ui.add_space(8.0);
            if ui.add(Button::new("Try again").icon("refresh")).clicked() {
                s.refresh(ctx);
            }
            return;
        }
        Load::Ready => {}
    }
    wake(ui, ctx, s);
    let now = (s.clock)();
    // Rows read the list in place; a press is applied after the loop.
    let mut act = None;
    if let Some(d) = &s.data {
        if d.jobs.is_empty() {
            // `.cfg-empty`.
            let (rect, _) = ui.allocate_exact_size(
                vec2(ui.available_width(), SMALL.line_px() + 28.0),
                Sense::hover(),
            );
            let w = text_width(ui, SMALL, EMPTY).min(rect.width());
            let words = Rect::from_center_size(rect.center(), vec2(w + 1.0, SMALL.line_px()));
            line_in(ui, words, SMALL, EMPTY, l.txt_4);
        } else {
            // Not in the original, which shows this computer's own time.
            let zone = format!("Times shown in {}.", zone_tag(s.zone));
            line(ui, CAPTION, &zone, l.txt_4, "");
            ui.add_space(6.0);
        }
        for (i, j) in d.jobs.iter().enumerate() {
            if i > 0 {
                ui.add_space(8.0);
            }
            ui.push_id(("job", &j.id), |ui| {
                if let Some(a) = row(ui, ctx, s, j, now, &d.running) {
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
    ui.add_space(14.0);
    // Each opened form gets its own ids, so egui's per-id undo never carries one job's text into another.
    let form_id = ("job-form", s.form_gen);
    ui.push_id(form_id, |ui| {
        surface(ui, &l.job_form, &l.job_form.rest, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            form(ui, ctx, s, now);
        });
    });
}

/// `.jobs-wake`: run armed jobs while LUCID is closed, and what that means here.
fn wake(ui: &mut Ui, ctx: &AreaCtx<'_>, s: &JobsSheet) {
    let Some(w) = s.data.as_ref().and_then(|d| d.external_wake.clone()) else {
        return;
    };
    let l = look(ui.ctx());
    let (mut checked, disabled, note) = external_wake(&w);
    let text = "Run armed jobs while LUCID is closed";
    ui.add_space(5.0);
    let resp = ui
        .add_enabled_ui(!disabled, |ui| {
            plain_check(ui, &mut checked, text, text, (SMALL, l.txt_2))
        })
        .inner;
    ui.add_space(5.0);
    if resp.changed() {
        s.toggle_wake(ctx, &w);
    }
    marked(
        ui,
        if w.on { "clock" } else { "info" },
        META,
        &note,
        l.txt_2,
    );
    ui.add_space(14.0);
}

/// `.job-target`: a small glyph and one line.
fn marked(ui: &mut Ui, icon: &str, style: TypeStyle, text: &str, ink: egui::Color32) {
    let size = vec2(ui.available_width(), style.line_px());
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let glyph = Rect::from_center_size(pos2(rect.left() + 5.5, rect.center().y), Vec2::splat(11.0));
    paint_icon(ui.painter(), glyph, icon, look(ui.ctx()).txt_4);
    line_in(ui, rect.with_min_x(rect.left() + 17.0), style, text, ink).on_hover_text(text);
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
    ctx: &AreaCtx<'_>,
    s: &JobsSheet,
    j: &Job,
    now: i64,
    running: &[String],
) -> Option<Act> {
    let l = look(ui.ctx());
    let mut act = None;
    surface(ui, &l.job_row, &l.job_row.rest, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing = vec2(8.0, 5.0);
        let (text, tone) = outcome_pill(j, running);
        let hue = match tone {
            Tone::Plain => Hue::Neutral,
            Tone::Bad => Hue::Red,
            Tone::Muted => Hue::Amber,
        };
        let part = &l.pill_neutral;
        let (head, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), part.height()), Sense::hover());
        let name = NOTE.weight(700.0);
        let w = text_width(ui, name, &j.name).min(head.width() * 0.5);
        let spot = head.with_max_x(head.left() + w + 1.0);
        line_in(ui, spot, name, &j.name, l.txt).on_hover_text(&j.name);
        let left = spot.right() + 8.0;
        let w = text_width(ui, part.text, &text) + part.margin().sum().x + 2.0;
        let spot = Rect::from_min_size(pos2(left, head.top()), vec2(w, head.height()));
        at(ui, spot, "state", |ui| pill(ui, &text, hue));
        let meta = row_meta(j, now, &s.zone);
        let spot = head.with_min_x(spot.right() + 8.0);
        line_in(ui, spot, META, &meta, l.txt_3).on_hover_text(&meta);
        marked(ui, "folder", META, &row_target(j), l.txt_2);
        if let Some((text, on)) = os_task_line(j) {
            marked(ui, if on { "clock" } else { "info" }, META, &text, l.txt_2);
        }
        let prompt = if j.prompt.chars().count() > 180 {
            format!("{}\u{2026}", j.prompt.chars().take(180).collect::<String>())
        } else {
            j.prompt.clone()
        };
        PROMPT.label(ui, &prompt, l.txt_2);
        let live = j.armed && j.suspended.is_none();
        let open = s.hist_open.contains(&j.id);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(6.0);
            let small = |text| Button::new(text).icon_size(11.0);
            let arm = if live {
                small("Disarm").icon("close")
            } else {
                small("Arm").icon("check").kind(ButtonKind::Ok)
            };
            if ui.add(arm).clicked() {
                act = Some(Act::Arm(Box::new(j.clone())));
            }
            let run = small("Run now").icon("bolt");
            if ui.add_enabled(!running.contains(&j.id), run).clicked() {
                act = Some(Act::Run(j.id.clone()));
            }
            let edit = ui.add(small("Edit").icon("pen"));
            if edit.clicked() {
                act = Some(Act::Edit(j.id.clone(), edit.id));
            }
            let hist = ui.add(small("History").icon("clock"));
            ui.ctx()
                .accesskit_node_builder(hist.id, |n| n.set_expanded(open));
            if hist.clicked() {
                act = Some(Act::History(j.id.clone()));
            }
            let del = small("Delete").icon("trash").kind(ButtonKind::Danger);
            if clicked_once(&ui.add(del)) {
                act = Some(Act::Delete(j.id.clone()));
            }
        });
        if open {
            history(ui, ctx, s, j, Running::from(running.contains(&j.id)));
        }
    });
    act
}

/// `.job-hist`: the runs under a dashed line.
fn history(ui: &mut Ui, ctx: &AreaCtx<'_>, s: &JobsSheet, j: &Job, running: Running) {
    let l = look(ui.ctx());
    let (rule, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    let y = rule.center().y;
    let ends = [pos2(rule.left(), y), pos2(rule.right(), y)];
    let line_soft = egui::Stroke::new(1.0, l.line_soft);
    ui.painter()
        .extend(egui::Shape::dashed_line(&ends, line_soft, 3.0, 3.0));
    ui.spacing_mut().item_spacing.y = 2.0;
    s.reports.runs(ui, ctx, &j.history, running, &s.zone);
}

/// `.job-f`: a label column, then the control; 8 px to the next row.
fn field(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    let l = look(ui.ctx());
    let all = ui.available_rect_before_wrap();
    if !label.is_empty() {
        let words = Rect::from_min_size(all.min + vec2(0.0, 7.0), vec2(72.0, SMALL.line_px()));
        line_in(ui, words, SMALL, label, l.txt_3);
    }
    let room = all.with_min_x(all.left() + LABEL_W);
    ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        ui.vertical(add);
    });
    ui.add_space(8.0);
}

fn form(ui: &mut Ui, ctx: &AreaCtx<'_>, s: &mut JobsSheet, now: i64) {
    const HEAD: TypeStyle = NOTE.weight(650.0);
    let l = look(ui.ctx());
    let editing = s
        .editing
        .as_ref()
        .and_then(|id| s.data.as_ref()?.jobs.iter().find(|j| &j.id == id).cloned());
    let (icon, head) = if editing.is_some() {
        ("pen", "Edit job")
    } else {
        ("plus", "New job")
    };
    let size = vec2(ui.available_width(), HEAD.line_px());
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let glyph = Rect::from_center_size(pos2(rect.left() + 6.5, rect.center().y), Vec2::splat(13.0));
    paint_icon(ui.painter(), glyph, icon, l.txt);
    let words = rect.with_min_x(rect.left() + 19.0);
    line_in(ui, words, HEAD, head, l.txt);
    if editing.is_some() {
        let sub = "Changes apply from the next run; a run in progress finishes as it started.";
        let words = words.with_min_x(words.left() + text_width(ui, HEAD, head) + 6.0);
        line_in(ui, words, META, sub, l.txt_2).on_hover_text(sub);
    }
    ui.add_space(8.0);
    field(ui, "Name", |ui| {
        let r = ui.add(TextInput::new(&mut s.form.name, "Name").hint("Nightly ticket triage"));
        if std::mem::take(&mut s.focus_name) {
            r.request_focus();
            r.scroll_to_me(Some(egui::Align::Center));
        }
        // The engine cuts names at 80 UTF-16 units; cutting by whole chars here keeps an
        // emoji from being split into a lone surrogate.
        super::model::cap_name(&mut s.form.name);
    });
    field(ui, "Agent", |ui| {
        let w = ui.available_width();
        agent_pick(ui, s, editing.as_ref(), w);
    });
    field(ui, "Model", |ui| {
        let w = ui.available_width();
        model_pick(ui, s, w);
    });
    field(ui, "Prompt", |ui| {
        let hint = "What the agent should do when the job fires";
        text_area(ui, &mut s.form.prompt, "Prompt", hint, (3, f32::INFINITY));
    });
    when(ui, s, now);
    options(ui, s, editing.as_ref());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let save = if editing.is_some() {
            "Save changes"
        } else {
            "Save job"
        };
        let save = Button::new(save).icon("check").kind(ButtonKind::Ok);
        if ui.add_enabled(!s.is_saving(), save).clicked() {
            s.save(ctx);
        }
        if editing.is_some() && ui.add(Button::new("Cancel").icon("close")).clicked() {
            s.end_edit();
        }
        if !s.err.is_empty() {
            line(ui, SMALL, &s.err, l.red_txt, &s.err);
        }
    });
}

/// The cadence builder and its next-three readout.
fn when(ui: &mut Ui, s: &mut JobsSheet, now: i64) {
    let l = look(ui.ctx());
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
    field(ui, "When", |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(6.0);
            let kinds = [
                (Cadence::Daily, "Every day at"),
                (Cadence::Weekly, "Weekly at"),
                (Cadence::Cron, "Cron expression"),
            ];
            let shown = kinds
                .iter()
                .find(|k| k.0 == s.form.kind)
                .map_or("", |k| k.1);
            let r = select(ui, "job-kind", &l.input, (126.0, SELECT_H), shown, |ui| {
                for (k, label) in kinds {
                    ui.selectable_value(&mut s.form.kind, k, label);
                }
            });
            named(ui, &r.response, "When");
            if s.form.kind == Cadence::Cron {
                ui.add(
                    TextInput::new(&mut s.form.cron, "Cron expression")
                        .hint("0 2 * * 1-5")
                        .mono()
                        .width(200.0),
                );
            } else {
                ui.add(TextInput::new(&mut s.form.at, "Time (hh:mm)").width(110.0));
            }
            if s.form.kind == Cadence::Weekly {
                ui.add_space(2.0);
                for (i, d) in (0u8..).zip(DOW) {
                    let mut on = s.form.days.contains(&i);
                    if plain_check(ui, &mut on, d, d, (META, l.txt_2)).changed() {
                        s.form.days.retain(|&x| x != i);
                        if on {
                            s.form.days.push(i);
                        }
                    }
                }
            }
        });
        ui.add_space(8.0);
        line(ui, NEXT, &next, l.txt_3, &next);
    });
}

/// Auto-mode, the cap, the missed-fire policy and the arm box.
fn options(ui: &mut Ui, s: &mut JobsSheet, editing: Option<&Job>) {
    let l = look(ui.ctx());
    field(ui, "Options", |ui| {
        ui.add_space(5.0);
        let name = "Full auto-mode for the run";
        let words = (OPTION, l.txt_2);
        plain_check(ui, &mut s.form.auto_approve, name, AUTO_LABEL, words);
        ui.add_space(8.0);
        plain_check(ui, &mut s.form.report, REPORT_LABEL, REPORT_LABEL, words);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            word(ui, "Cap");
            let mut text = format!("{:.0}", s.form.max_minutes);
            let r = ui.add(TextInput::new(&mut text, "Cap in minutes").width(70.0));
            if r.changed() {
                let digits: String = text.chars().filter(char::is_ascii_digit).collect();
                s.form.max_minutes = digits.parse::<f64>().unwrap_or(1.0).clamp(1.0, 720.0);
            }
            word(ui, "min");
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            word(ui, "If missed");
            let shown = if s.form.missed == "skip" {
                "skip"
            } else {
                "run once within 2 h"
            };
            let r = select(ui, "job-missed", &l.input, (161.0, SELECT_H), shown, |ui| {
                ui.selectable_value(
                    &mut s.form.missed,
                    "run-once".to_owned(),
                    "run once within 2 h",
                );
                ui.selectable_value(&mut s.form.missed, "skip".to_owned(), "skip");
            });
            named(ui, &r.response, "If missed");
        });
        ui.add_space(13.0);
        let arm = if editing.is_some() {
            "Armed"
        } else {
            "Arm now"
        };
        plain_check(ui, &mut s.form.armed, arm, arm, words);
    });
}

/// A word beside a control of the options.
fn word(ui: &mut Ui, text: &str) {
    let l = look(ui.ctx());
    let w = text_width(ui, SMALL, text);
    let (rect, _) = ui.allocate_exact_size(vec2(w, SMALL.line_px()), Sense::hover());
    line_in(
        ui,
        rect.with_max_x(rect.right() + 1.0),
        SMALL,
        text,
        l.txt_2,
    );
}

/// The model the job runs with; the agent's own unless one is picked.
fn model_pick(ui: &mut Ui, s: &mut JobsSheet, w: f32) {
    let choices = s.models.choices(&s.form.model);
    let shown = choices
        .iter()
        .find(|o| o.0 == s.form.model)
        .map_or(OWN_MODEL, |o| o.1.as_str());
    let part = &look(ui.ctx()).input;
    let r = select(ui, "job-model", part, (w, SELECT_H), shown, |ui| {
        ui.selectable_value(&mut s.form.model, String::new(), OWN_MODEL);
        for (id, label) in &choices {
            ui.selectable_value(&mut s.form.model, id.clone(), label);
        }
    });
    named(ui, &r.response, "Model");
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
    let part = &look(ui.ctx()).input;
    let r = select(ui, "job-target", part, (w, SELECT_H), &shown, |ui| {
        for (id, label) in opts {
            ui.selectable_value(&mut s.form.target_lane_id, id, label);
        }
    });
    named(ui, &r.response, "Agent");
}
