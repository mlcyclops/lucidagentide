// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A schedule's run history and HTML report (`runState`, `runListHtml` in `jobs_view.ts`,
//! `runFileAction` in `app.ts`), shared by the two Jobs sheets and "Schedule this Agent".

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Align, Label, Layout, RichText, Ui, vec2};
use lucid_ui_kit::parts::{IconButton, IconButtonKind};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};

use super::view::{JobRun, Running};
use crate::areas::AreaCtx;
use crate::areas::fleet::sched::cron::{Zone, wall};
use crate::areas::preview::{Desktop, PathCall};
use crate::areas::settings::form::clicked_once;

/// The report checkbox of every schedule form.
pub(crate) const REPORT_LABEL: &str = "Write an HTML report of each run and open it in the browser";
/// The model choice that sends no model.
pub(crate) const OWN_MODEL: &str = "The agent's own model";

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// A run's state in words, and the palette color it takes. A run with no end is running, or
/// was cut off when LUCID closed (`runState`).
pub(crate) fn run_state(r: &JobRun, running: Running) -> (&str, &'static str) {
    if r.ended_at.is_none() {
        return if running == Running::Yes {
            ("Running", "txt-3")
        } else {
            ("Interrupted", "red")
        };
    }
    match r.outcome.as_str() {
        "ok" => ("Succeeded", "green"),
        "error" => ("Failed", "red"),
        "timeout" => ("Timed out", "red"),
        "interrupted" => ("Interrupted", "red"),
        "suspended" => ("Not run", "red"),
        "cancelled" => ("Missed", "txt-3"),
        "waiting" => ("Waiting for the agent", "txt-3"),
        other => (other, "txt-3"),
    }
}

/// "Thu, Oct 8, 2026, 2:00 PM".
fn when(at: i64, zone: &dyn Zone) -> String {
    let w = wall(zone, at);
    let pick = |list: &[&'static str], i: i64| {
        usize::try_from(i)
            .ok()
            .and_then(|i| list.get(i))
            .copied()
            .unwrap_or_default()
    };
    let h12 = match w.hour % 12 {
        0 => 12,
        h => h,
    };
    format!(
        "{}, {} {}, {}, {h12}:{:02} {}",
        pick(&DAYS, w.dow),
        pick(&MONTHS, w.month - 1),
        w.day,
        w.year,
        w.minute,
        if w.hour < 12 { "AM" } else { "PM" }
    )
}

/// One run as the list writes it, without its report.
#[derive(Debug)]
pub(crate) struct RunLine<'a> {
    pub when: String,
    pub word: &'a str,
    /// Palette color of `word`.
    pub tone: &'static str,
    /// "7 min", or "" for a run with no length.
    pub took: String,
    pub note: Option<&'a str>,
}

pub(crate) fn run_line<'a>(r: &'a JobRun, running: Running, zone: &dyn Zone) -> RunLine<'a> {
    let (word, tone) = run_state(r, running);
    let took = r.ended_at.filter(|&e| e > r.started_at).map(|end| {
        let min = (end.saturating_sub(r.started_at).saturating_add(30_000) / 60_000).max(1);
        format!("{min} min")
    });
    RunLine {
        when: when(r.started_at, zone),
        word,
        tone,
        took: took.unwrap_or_default(),
        note: r
            .note
            .as_deref()
            .filter(|n| !n.is_empty() && *n != "running"),
    }
}

/// Only an `.html` or `.htm` path gets an Open button, so a job store someone edited cannot
/// turn it into a program launcher.
fn openable(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, e)| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
}

/// The report buttons' answers: an open or reveal that failed, waiting to be said.
#[derive(Debug, Default)]
pub(crate) struct Reports {
    failed: Arc<Mutex<Option<String>>>,
    copied: Mutex<Option<String>>,
}

impl Reports {
    /// Says what a press did ("Path copied", "Report not found"). Call once per frame.
    pub(crate) fn pump(&self, ctx: &AreaCtx<'_>) {
        let copied = self
            .copied
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(path) = copied {
            ctx.toast(ToastOpts::new("Path copied", path).timeout(2600.0));
        }
        let failed = self
            .failed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(path) = failed {
            ctx.toast(
                ToastOpts::new(
                    "Report not found",
                    format!("It may have been moved or deleted: {path}"),
                )
                .tone(ToastTone::Warn)
                .timeout(6000.0),
            );
        }
    }

    /// Asks the system on a thread of its own: its opener can wait for the program it starts.
    fn ask(&self, egui: &egui::Context, call: PathCall, path: &str) {
        let (failed, egui, path) = (Arc::clone(&self.failed), egui.clone(), path.to_owned());
        std::thread::spawn(move || {
            if !call(&path) {
                *failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(path);
                egui.request_repaint();
            }
        });
    }

    /// The runs of one job, newest first: when, how it went, how long it took, and where its
    /// report is (`runListHtml`). Open and Show in folder need the desktop shell; Copy does not.
    pub(crate) fn runs(
        &self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        runs: &[JobRun],
        running: Running,
        zone: &dyn Zone,
    ) {
        let color = |t: &str| ctx.palette().color(t).unwrap_or(egui::Color32::GRAY);
        let small = |t: String, c: &'static str| RichText::new(t).small().color(color(c));
        if runs.is_empty() {
            ui.label(small("No runs yet.".into(), "txt-3"));
            return;
        }
        let desktop = Desktop::of(ui.ctx());
        for (i, r) in runs.iter().enumerate() {
            ui.push_id(("run", i), |ui| {
                // Only the newest run can still be going.
                let line = run_line(r, if i == 0 { running } else { Running::No }, zone);
                ui.horizontal_wrapped(|ui| {
                    ui.label(small(line.when, "txt-3"));
                    ui.label(small(line.word.to_owned(), line.tone).strong());
                    if !line.took.is_empty() {
                        ui.label(small(line.took, "txt-3"));
                    }
                });
                if let Some(n) = line.note {
                    let label = Label::new(small(n.to_owned(), "txt-3")).truncate();
                    tooltip(ui.add(label), n);
                }
                if let Some(path) = r.report.as_deref() {
                    self.file_row(ui, desktop.as_ref(), path, color("txt-2"));
                }
            });
        }
    }

    fn file_row(&self, ui: &mut Ui, desktop: Option<&Desktop>, path: &str, ink: egui::Color32) {
        let button = |icon, tip| IconButton::new(icon, tip).kind(IconButtonKind::Small);
        let size = vec2(ui.available_width(), 24.0);
        ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
            if ui.add(button("copy", "Copy this report's path")).clicked() {
                // egui cannot report a refused clipboard, so there is no failure to say.
                ui.ctx().copy_text(path.to_owned());
                *self.copied.lock().unwrap_or_else(PoisonError::into_inner) = Some(path.to_owned());
                ui.ctx().request_repaint();
            }
            if let Some(d) = desktop {
                if clicked_once(&ui.add(button("folder", "Show this report in its folder"))) {
                    self.ask(ui.ctx(), Arc::clone(&d.show_in_folder), path);
                }
                if openable(path)
                    && clicked_once(&ui.add(button("link", "Open this report in your browser")))
                {
                    self.ask(ui.ctx(), Arc::clone(&d.open_file), path);
                }
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let label = Label::new(RichText::new(path).small().color(ink)).truncate();
                tooltip(ui.add(label), path);
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::areas::fleet::sched::cron::FixedZone;

    fn run(outcome: &str, ended_at: Option<i64>) -> JobRun {
        JobRun {
            outcome: outcome.to_owned(),
            ended_at,
            ..JobRun::default()
        }
    }

    #[test]
    fn a_run_reads_as_the_old_window_writes_it() {
        assert_eq!(run_state(&run("ok", None), Running::Yes).0, "Running");
        assert_eq!(run_state(&run("ok", None), Running::No).0, "Interrupted");
        assert_eq!(
            run_state(&run("interrupted", Some(1)), Running::No),
            ("Interrupted", "red")
        );
        assert_eq!(
            run_state(&run("cancelled", Some(1)), Running::No).0,
            "Missed"
        );
        assert_eq!(
            run_state(&run("suspended", Some(1)), Running::No).0,
            "Not run"
        );
        assert_eq!(
            when(1_791_468_000_000, &FixedZone(-240)),
            "Thu, Oct 8, 2026, 10:00 AM"
        );
        assert!(openable("/r/a.HTM") && openable("/r/a.html"));
        assert!(!openable("/r/a.html.sh") && !openable("/r/html"));
    }
}
