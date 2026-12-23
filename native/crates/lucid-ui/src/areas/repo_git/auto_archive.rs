// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The auto-archive rule (`desktop/renderer/app.ts` `openArchiveRule`, P-SESS-ARCHIVE.1): the
//! popover on the Archived header, saving the rule, and "Save and archive now".
//!
//! The engine holds the rule, clamps it, counts what matches and moves the sessions.

use egui::{Align, DragValue, Label, Layout, Rect, RichText, Ui, vec2};
use lucid_api::sessions::{ArchivePolicy, ArchivePolicyState, ArchiveRun};
use lucid_ui_kit::widgets::{Popover, ToastAction, ToastOpts, button};

use super::sessions::rel_time;
use super::transfer::{Slot, Unanswered, ask, no_answer, sessions, take};
use crate::areas::{AreaCtx, EngineCall};

const TITLE: &str = "Auto-archive";
const AUTO: &str = "Archive automatically (at start, then every 6 hours)";
const COVERS: &str = "Covers every workspace. Sessions open in Main or any agent are never moved, and nothing is deleted.";
const POLICY: &str = "/api/sessions/archive-policy";
/// A second question replaces the first.
const CONFIRM_KEY: &str = "session-archive-now";
const ROW_H: f32 = 28.0;

#[derive(Debug, Default)]
pub(super) struct AutoArchive {
    /// The rule being read before the popover opens, with the button's rect.
    reading: Option<(Rect, Slot<ArchivePolicyState>)>,
    open: Option<Rule>,
    /// "Save" in flight.
    saving: Option<Slot<ArchivePolicyState>>,
    /// "Save and archive now" saving, before it asks.
    saving_to_run: Option<Slot<ArchivePolicyState>>,
    /// The question's Archive button.
    confirm: Option<ToastAction>,
    running: Vec<Slot<ArchiveRun>>,
}

/// The open popover.
#[derive(Debug)]
struct Rule {
    anchor: Rect,
    /// The fields.
    policy: ArchivePolicy,
    would_archive: u32,
    last_run: Option<ArchiveRun>,
    note: Note,
}

/// The line under the fields.
#[derive(Debug, Clone, Copy)]
enum Note {
    /// What the saved rule matches, and the last pass.
    Saved,
    /// "Save" just answered.
    Confirmed,
    Failed,
}

impl Rule {
    fn note(&self, now_ms: f64) -> String {
        let count = sessions(self.would_archive);
        match self.note {
            Note::Failed => "Not saved: the engine did not answer.".to_owned(),
            Note::Confirmed => format!("Saved. {count} match the rule now."),
            Note::Saved => {
                let last = self.last_run.map_or_else(
                    || "No pass has run since LUCID started.".to_owned(),
                    |run| {
                        let skipped = match run.skipped {
                            0 => String::new(),
                            n => format!(", {n} in use and skipped"),
                        };
                        let ago = rel_time(now_ms, Some(run.at));
                        format!("Last pass {ago}: {} archived{skipped}.", run.archived)
                    },
                );
                format!("{count} match the saved rule now. {last}")
            }
        }
    }
}

fn save(policy: ArchivePolicy, ctx: &AreaCtx<'_>) -> Slot<ArchivePolicyState> {
    let body = serde_json::to_string(&policy).unwrap_or_default();
    ask(ctx, EngineCall::post(POLICY, body))
}

impl AutoArchive {
    /// A press on the rule button.
    pub(super) fn toggle(&mut self, anchor: Rect, ctx: &AreaCtx<'_>) {
        if self.open.take().is_none() {
            self.reading = Some((anchor, ask(ctx, EngineCall::get(POLICY))));
        }
    }

    /// Lands replies and the question's answer, drawn or not. True when sessions moved, so the
    /// list should reload.
    pub(super) fn land(&mut self, ctx: &AreaCtx<'_>) -> bool {
        if let Some((anchor, slot)) = &self.reading
            && let Some(reply) = take(slot)
        {
            let anchor = *anchor;
            self.reading = None;
            match reply {
                Ok(state) => {
                    self.open = Some(Rule {
                        anchor,
                        policy: state.policy,
                        would_archive: state.would_archive,
                        last_run: state.last_run,
                        note: Note::Saved,
                    });
                }
                Err(Unanswered) => ctx.toast(no_answer(TITLE)),
            }
        }
        if let Some(reply) = self.saving.as_ref().and_then(take) {
            self.saving = None;
            if let Some(rule) = &mut self.open {
                match reply {
                    Ok(state) => {
                        rule.would_archive = state.would_archive;
                        rule.note = Note::Confirmed;
                    }
                    Err(Unanswered) => rule.note = Note::Failed,
                }
            }
        }
        if let Some(reply) = self.saving_to_run.as_ref().and_then(take) {
            self.saving_to_run = None;
            match reply {
                Ok(state) => self.ask_to_run(&state, ctx),
                Err(Unanswered) => ctx.toast(no_answer(TITLE)),
            }
        }
        self.pressed(ctx);
        let mut reload = false;
        self.running.retain(|slot| {
            let Some(reply) = take(slot) else { return true };
            let (title, desc) = match reply {
                Ok(run) => {
                    let skipped = match run.skipped {
                        0 => String::new(),
                        n => format!("{n} were in use and stay where they are."),
                    };
                    (format!("Archived {}", sessions(run.archived)), skipped)
                }
                Err(Unanswered) => ("Archive did not run".to_owned(), String::new()),
            };
            ctx.toast(ToastOpts::new(title, desc).timeout(4000.0));
            reload = true;
            false
        });
        reload
    }

    fn ask_to_run(&mut self, state: &ArchivePolicyState, ctx: &AreaCtx<'_>) {
        let archive = ToastAction::new("Archive");
        self.confirm = Some(archive.clone());
        let ArchivePolicy {
            days, spoke_days, ..
        } = state.policy;
        // No timeout: it waits for an answer.
        ctx.toast(
            ToastOpts::new(
                format!("Archive {}?", sessions(state.would_archive)),
                format!(
                    "Sessions untouched for {days} days (agent and empty ones after {spoke_days}) move to the Archived group, in every workspace. Nothing is deleted."
                ),
            )
            .key(CONFIRM_KEY)
            .action(ToastAction::new("Cancel"))
            .action(archive),
        );
    }

    fn pressed(&mut self, ctx: &AreaCtx<'_>) {
        let Some(archive) = &self.confirm else { return };
        if archive.take_press() {
            self.confirm = None;
            let run = EngineCall::post("/api/sessions/archive-now", "{}");
            self.running.push(ask(ctx, run));
        } else if !archive.is_offered() {
            self.confirm = None;
        }
    }

    /// The popover.
    pub(super) fn ui(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, now_ms: f64) {
        let Some(rule) = &mut self.open else { return };
        let mut open = true;
        let (mut keep, mut run) = (false, false);
        Popover::new("lucid-auto-archive").show(ui.ctx(), rule.anchor, &mut open, |ui| {
            ui.set_width(320.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label(RichText::new(TITLE).strong());
            ui.checkbox(&mut rule.policy.auto, AUTO);
            days(ui, "Sessions untouched for", &mut rule.policy.days);
            days(
                ui,
                "Agent and empty sessions after",
                &mut rule.policy.spoke_days,
            );
            ui.add(Label::new(RichText::new(rule.note(now_ms)).small().weak()).wrap());
            ui.add(Label::new(RichText::new(COVERS).small().weak()).wrap());
            let size = vec2(ui.available_width(), ROW_H);
            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                run = button(ui, "Save and archive now").clicked();
                keep = button(ui, "Save").clicked();
            });
        });
        if keep {
            self.saving = Some(save(rule.policy, ctx));
        } else if run {
            self.saving_to_run = Some(save(rule.policy, ctx));
        }
        if !open || run {
            self.open = None;
        }
    }
}

/// `label [n] days`, 1 to 3650.
fn days(ui: &mut Ui, label: &str, value: &mut u32) {
    ui.horizontal(|ui| {
        let name = ui.label(label);
        ui.add(DragValue::new(value).range(1..=3650).speed(0.2))
            .labelled_by(name.id);
        ui.label("days");
    });
}
