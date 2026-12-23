// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The workspace setup offer (`desktop/renderer/app.ts` `maybeOfferWorkspaceSetup`): after a folder
//! with no `.agents` framework is opened, offer to lay one down. The engine profiles the folder,
//! writes the files and remembers, per folder, that it was offered (`desktop/workspace_setup.ts`).

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Key, Label, Modifiers, Rect, RichText, Ui, pos2, vec2};
use lucid_api::workspace::{AgentsInitResult, WorkspaceSetupProfile};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button};
use serde_json::{Value, json};

use super::sessions::reply_data;
use super::switch::DIALOG_W;
use crate::areas::fleet::{Purpose, purpose_of};
use crate::areas::{AreaCtx, EngineCall};

/// The height assumed before the dialog was measured once.
const DIALOG_H: f32 = 260.0;
/// Characters of an engine error a toast shows.
const ERROR_CHARS: usize = 180;
const NO_FILES: &str = "Could not create the .agents files.";

/// Replies not yet landed: `None` is still waiting.
type Slot<T> = Arc<Mutex<Option<T>>>;

fn take<T>(slot: &Slot<T>) -> Option<T> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).take()
}

fn put<T>(slot: &Slot<T>, value: T) {
    *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(value);
}

/// What the dialog shows.
#[derive(Debug)]
enum Step {
    /// The profile landed; the variant is picked on the first draw.
    Landed(Box<WorkspaceSetupProfile>),
    /// A code project: one step, scan and set up.
    Existing { stack: Vec<String> },
    /// An empty or non-code folder: what is it for?
    Choose { empty: bool },
    /// Explain the framework, then set it up.
    Framework(Purpose),
}

#[derive(Debug, Clone, Copy)]
enum Choice {
    Dismiss,
    Pick(Purpose),
    Accept(Purpose, Scan),
}

/// Whether the engine pre-fills `AGENTS.md` from the project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scan {
    Yes,
    No,
}

#[derive(Debug, Default)]
pub(super) struct SetupOffer {
    /// Replaced on every ask, so a late profile of the folder left behind is dropped.
    profile: Slot<WorkspaceSetupProfile>,
    /// Kept across asks: the result is reported even after another folder was opened.
    result: Slot<Result<AgentsInitResult, String>>,
    step: Option<Step>,
    height: Option<f32>,
}

impl SetupOffer {
    /// Another folder was opened: ask what kind it is.
    pub(super) fn ask(&mut self, ctx: &AreaCtx<'_>) {
        self.profile = Slot::default();
        self.step = None;
        self.height = None;
        let slot = Arc::clone(&self.profile);
        ctx.engine().call(
            EngineCall::get("/api/workspace/setup-profile"),
            Box::new(move |r| {
                let profile = r.ok().as_deref().and_then(reply_data);
                if let Some(p) = profile.and_then(|d| serde_json::from_value(d).ok()) {
                    put(&slot, p);
                }
            }),
        );
    }

    /// Takes a landed profile. True while the offer is to be shown.
    pub(super) fn wants_dialog(&mut self) -> bool {
        if let Some(p) = take(&self.profile)
            && !p.asked
            && !p.content.has_agents_framework
        {
            self.step = Some(Step::Landed(Box::new(p)));
        }
        self.step.is_some()
    }

    /// Reports a finished setup (`accept`).
    pub(super) fn land(&mut self, ctx: &AreaCtx<'_>) {
        let Some(result) = take(&self.result) else {
            return;
        };
        ctx.toast(match result {
            Ok(r) => ToastOpts::new(
                "Workspace initialized",
                format!(
                    "AGENTS.md and .agents/ created ({} files).",
                    r.created.len()
                ),
            )
            .timeout(4000.0),
            Err(why) => ToastOpts::new(
                "Workspace setup failed",
                why.chars().take(ERROR_CHARS).collect::<String>(),
            )
            .tone(ToastTone::Danger)
            .timeout(6000.0),
        });
    }

    /// Where the dialog floats: centered.
    pub(super) fn rect(&self, window: Rect) -> Option<Rect> {
        self.step.as_ref()?;
        let width = DIALOG_W.min(window.width() - 32.0);
        let height = self.height.unwrap_or(DIALOG_H);
        let top = (window.center().y - height / 2.0).max(window.min.y + 8.0);
        Some(Rect::from_min_size(
            pos2(window.center().x - width / 2.0, top),
            vec2(width, window.max.y - top),
        ))
    }

    /// Draws the dialog and acts on its answer. True when it closed.
    pub(super) fn dialog_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> bool {
        if let Some(Step::Landed(p)) = &self.step {
            self.step = Some(first_step(ui, p));
        }
        let Some(step) = &self.step else {
            return true;
        };
        ui.set_width(ui.available_width());
        let escaped = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let choice = draw(ui, step).or(escaped.then_some(Choice::Dismiss));
        let height = ui.min_rect().height() + 16.0;
        if self.height.replace(height) != Some(height) {
            ui.ctx().request_repaint();
        }
        match choice {
            Some(Choice::Pick(purpose)) => {
                self.step = Some(Step::Framework(purpose));
                ui.ctx().request_repaint();
            }
            Some(Choice::Dismiss) => {
                self.step = None;
                ctx.engine().call(
                    EngineCall::post("/api/workspace/setup-dismiss", "{}"),
                    Box::new(|_| {}),
                );
            }
            Some(Choice::Accept(purpose, scan)) => {
                self.step = None;
                self.accept(purpose, scan, ctx);
            }
            None => {}
        }
        self.step.is_none()
    }

    fn accept(&self, purpose: Purpose, scan: Scan, ctx: &AreaCtx<'_>) {
        let body = json!({ "purpose": purpose.key(), "scan": scan == Scan::Yes });
        let slot = Arc::clone(&self.result);
        ctx.engine().call(
            EngineCall::post("/api/workspace/agents-init", body.to_string()),
            Box::new(move |r| put(&slot, init_result(r.ok().as_deref()))),
        );
    }
}

/// The engine sends `data` also when scaffolding failed, so `ok` is read from the result.
fn init_result(body: Option<&str>) -> Result<AgentsInitResult, String> {
    let mut v: Value = body
        .and_then(|b| serde_json::from_str(b).ok())
        .ok_or(NO_FILES)?;
    let data = v.get_mut("data").map(Value::take);
    match data.and_then(|d| serde_json::from_value::<AgentsInitResult>(d).ok()) {
        Some(r) if r.ok => Ok(r),
        Some(AgentsInitResult { error: Some(e), .. }) => Err(e),
        _ => Err(v
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or(NO_FILES)
            .to_owned()),
    }
}

/// Which dialog a folder gets. A folder added as an Agent with a purpose is not asked again.
fn first_step(ui: &Ui, p: &WorkspaceSetupProfile) -> Step {
    if !p.layout.is_empty && p.content.has_code {
        return Step::Existing {
            stack: p.stack.clone(),
        };
    }
    match purpose_of(ui.ctx(), &p.path) {
        Some(purpose) => Step::Framework(purpose),
        None => Step::Choose {
            empty: p.layout.is_empty,
        },
    }
}

fn title(ui: &mut Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).heading()).wrap());
}

fn para(ui: &mut Ui, text: impl Into<String>) {
    ui.add(Label::new(text.into()).wrap());
}

/// The "Not now" and set-up buttons, side by side.
fn actions(ui: &mut Ui, go: &str, accept: Choice) -> Option<Choice> {
    ui.horizontal(|ui| {
        let mut choice = None;
        if button(ui, "Not now").clicked() {
            choice = Some(Choice::Dismiss);
        }
        if button(ui, go).clicked() {
            choice = Some(accept);
        }
        choice
    })
    .inner
}

fn draw(ui: &mut Ui, step: &Step) -> Option<Choice> {
    ui.spacing_mut().item_spacing.y = 8.0;
    match step {
        // Resolved before drawing.
        Step::Landed(_) => None,
        Step::Existing { stack } => {
            title(ui, "Existing project detected");
            let detected = if stack.is_empty() {
                String::new()
            } else {
                format!(" (detected: {})", stack.join(", "))
            };
            para(
                ui,
                format!("This folder already contains an application{detected}."),
            );
            para(
                ui,
                "The .agents folder saves context, progress, decisions, and skills as plain files inside the workspace, so other agents and future developers inherit that record instead of starting cold.",
            );
            para(
                ui,
                "LUCID can scan the project and pre-fill AGENTS.md with the detected stack and commands. Nothing existing is overwritten.",
            );
            actions(
                ui,
                "Scan and set up .agents",
                Choice::Accept(Purpose::App, Scan::Yes),
            )
        }
        Step::Framework(purpose) => {
            title(ui, "Set up the .agents framework?");
            para(
                ui,
                "The .agents folder is a portable context layer that lives inside the workspace: agents record their context, progress, decisions, and skills there as plain files.",
            );
            para(
                ui,
                "Any agent on any system, and any person who works on this project later, inherits that record instead of starting cold.",
            );
            para(
                ui,
                "LUCID will create AGENTS.md plus .agents/ with CONTEXT, PROGRESS, DECISIONS, and skills files. Nothing existing is overwritten.",
            );
            actions(
                ui,
                "Set up .agents framework",
                Choice::Accept(*purpose, Scan::No),
            )
        }
        Step::Choose { empty } => {
            title(
                ui,
                if *empty {
                    "Set up this new workspace"
                } else {
                    "Set up this workspace"
                },
            );
            para(
                ui,
                "What will you use this folder for? LUCID can lay down a starting structure.",
            );
            let mut order = Purpose::ALL;
            // Documents lead when the folder already holds non-code content.
            if !*empty {
                order.swap(0, 1);
            }
            let mut choice = None;
            for purpose in order {
                let label = match purpose {
                    Purpose::App => "Build a new application",
                    other => other.label(),
                };
                if ui
                    .vertical_centered_justified(|ui| button(ui, label))
                    .inner
                    .clicked()
                {
                    choice = Some(Choice::Pick(purpose));
                }
            }
            if button(ui, "Skip").clicked() {
                choice = Some(Choice::Dismiss);
            }
            choice
        }
    }
}
