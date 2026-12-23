// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Recent Creator jobs (`creator_studio.ts` `creatorJobsHtml`): what ran, what it produced and what
//! the resource governor measured when it started. A Stop is a request; the engine settles the job.

use egui::{Align, Frame, Label, Layout, RichText, Role, Ui, WidgetInfo};
use lucid_api::creator::{JobStatsView, JobView};
use lucid_ui_kit::widgets::button;
use serde::Deserialize;

use super::Action;
use super::integrations::{Fill, chip, color};
use crate::areas::AreaCtx;

/// Jobs shown, newest first.
const SHOWN: usize = 12;
const EMPTY: &str = "No Creator jobs yet. A generation, sheet, GIF, or probe is recorded here with \
                     what the resource governor measured when it started.";

/// `GET /api/creator/jobs`'s `data`.
#[derive(Debug, Deserialize)]
pub(super) struct Ledger {
    jobs: Vec<JobView>,
    stats: Option<JobStatsView>,
}

fn state_label(state: &str) -> &str {
    match state {
        "cancelled" => "canceled",
        other => other,
    }
}

/// Seconds to one decimal, to `now` while the job still runs; `None` when it never started.
fn duration(job: &JobView, now: f64) -> Option<String> {
    let started = job.started_at?;
    let tenths = ((job.ended_at.unwrap_or(now) - started) / 100.0).round();
    Some(format!("{}s", (tenths / 10.0).max(0.0)))
}

/// The governor's line: why it refused, or what it measured at admission.
fn measured(job: &JobView) -> Option<String> {
    let admission = job.admission.as_ref()?;
    if !admission.ok {
        return Some(admission.reason.clone());
    }
    let pct = |v: Option<f64>| v.map_or_else(|| "--".to_owned(), |v| v.to_string());
    Some(format!(
        "admitted at cpu {}%, mem {}%, gpu {}%",
        pct(admission.cpu_pct),
        pct(admission.mem_pct),
        pct(admission.gpu_pct)
    ))
}

fn row(ui: &mut Ui, ctx: &AreaCtx<'_>, job: &JobView, now: f64) -> Option<Action> {
    let live = job.state == "running" || job.state == "queued";
    let mut action = None;
    Frame::group(ui.style()).inner_margin(8).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if live && !job.cancel_requested {
                    let resp = button(ui, "Stop");
                    let label = format!("Stop {}", job.label);
                    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
                    if resp.clicked() {
                        action = Some(Action::CancelJob(job.id.clone()));
                    }
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(
                        Label::new(RichText::new(&job.label).strong())
                            .truncate()
                            .show_tooltip_when_elided(true),
                    );
                });
            });
        });
        ui.horizontal_wrapped(|ui| {
            chip(ui, &job.kind, color(ui, ctx, "txt-3"), Fill::Outline);
            let token = match job.state.as_str() {
                "done" => "green-txt",
                "failed" | "refused" => "red-txt",
                "running" | "queued" => "blue-txt",
                _ => "txt-3",
            };
            let mut state = state_label(&job.state).to_owned();
            if job.cancel_requested && live {
                state.push_str(" (stopping)");
            }
            ui.label(RichText::new(state).color(color(ui, ctx, token)));
            if let Some(duration) = duration(job, now) {
                ui.label(RichText::new(duration).weak());
            }
            let count = job.artifacts.len();
            if count > 0 {
                let s = if count == 1 { "" } else { "s" };
                ui.label(RichText::new(format!("{count} artifact{s}")).weak());
            }
        });
        if !job.error.is_empty() {
            let tone = color(ui, ctx, "red-txt");
            ui.add(Label::new(RichText::new(&job.error).color(tone).small()).wrap());
        } else if let Some(line) = measured(job) {
            ui.add(Label::new(RichText::new(line).weak().small()).wrap());
        }
    });
    action
}

/// Draws the section. `ledger` is `None` while the first read runs, an `Err` when it failed.
pub(super) fn show(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    ledger: Option<&Result<Ledger, String>>,
    now: f64,
) -> Option<Action> {
    ui.add_space(10.0);
    ui.label(RichText::new("Recent jobs").strong().weak());
    let ledger = match ledger {
        None => return None,
        Some(Err(why)) => {
            ui.add(Label::new(why).wrap());
            return None;
        }
        Some(Ok(ledger)) => ledger,
    };
    if ledger.jobs.is_empty() {
        ui.add(Label::new(EMPTY).wrap());
        return None;
    }
    if let Some(stats) = &ledger.stats {
        ui.horizontal_wrapped(|ui| {
            let counts = [
                (stats.active, "active"),
                (stats.done, "done"),
                (stats.failed, "failed"),
                (stats.refused, "refused"),
            ];
            for (n, what) in counts {
                // "failed" and "refused" only when there are some.
                if n > 0 || what == "active" || what == "done" {
                    let tone = color(ui, ctx, "txt-3");
                    chip(ui, &format!("{n} {what}"), tone, Fill::Outline);
                }
            }
        });
    }
    let mut action = None;
    for job in ledger.jobs.iter().take(SHOWN) {
        action = ui
            .push_id(&job.id, |ui| row(ui, ctx, job, now))
            .inner
            .or(action);
    }
    action
}
