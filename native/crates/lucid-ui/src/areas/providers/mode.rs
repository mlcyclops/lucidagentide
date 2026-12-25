// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agent / Ask / Plan switch of the model picker (`app.ts` `MODE_UI_OPTS`, `syncMode`, `applyConfig("mode")`).
//!
//! Stricter than the original, which keeps showing the pressed mode when the engine did not answer. This switch says
//! how much the agent may do without asking, so it shows only what the engine confirmed: while a change is out it is
//! locked, and after a failed one the mode is read again.
//!
//! A Creator build's "creator" has the permissions of Agent and shows as Agent; its studio is not ported (ADR-R010).

use std::sync::{Arc, Mutex, PoisonError};

use egui::{RichText, Ui};
use lucid_ui_kit::parts::segmented_tips;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, one_line_label};
use serde_json::{Value, json};

use super::picker::reply_data;
use crate::areas::{AreaCtx, EngineCall, EngineError};

/// How much the agent may do without asking (`UiMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UiMode {
    Agent,
    Ask,
    Plan,
}

/// In the order they are drawn.
const MODES: [UiMode; 3] = [UiMode::Agent, UiMode::Ask, UiMode::Plan];
const NAMES: [&str; 3] = ["Agent", "Ask", "Plan"];
/// `MODE_DESC`, as tips. Ask does not say "each tool call", as the original does: omp asks only for some tools.
const TIPS: [&str; 3] = [
    "Agent|Edits files and runs tools autonomously.",
    "Ask|Asks you about file edits and risky commands. Some tools still run without asking.",
    "Plan|Read-only - drafts a plan, makes no changes.",
];

/// Height of the row.
const ROW_H: f32 = 32.0;

/// Shown when the engine did not say which mode is on.
const MODE_FAILED: &str = "Couldn't read the mode";

impl UiMode {
    fn index(self) -> usize {
        MODES.iter().position(|m| *m == self).unwrap_or_default()
    }

    fn wire(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Ask => "ask",
            Self::Plan => "plan",
        }
    }

    /// The `ui` field of a mode answer. An unknown word is no answer: it must not read as a mode.
    fn from_answer(r: Result<Value, EngineError>) -> Option<Self> {
        match r.ok()?.get("ui")?.as_str()? {
            "agent" | "creator" => Some(Self::Agent),
            "ask" => Some(Self::Ask),
            "plan" => Some(Self::Plan),
            _ => None,
        }
    }
}

/// What the engine last said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Known {
    #[default]
    Reading,
    Failed,
    Is(UiMode),
}

/// The answers that came in: which request, and the mode the engine confirmed.
type Inbox = Arc<Mutex<Vec<(u64, Option<UiMode>)>>>;

/// The switch's state across frames.
#[derive(Debug, Default)]
pub(super) struct ModeSwitch {
    known: Known,
    /// The change on its way to the engine.
    asked: Option<UiMode>,
    /// Number of the last request; an older answer says nothing.
    sent: u64,
    inbox: Inbox,
}

impl ModeSwitch {
    /// Asks which mode is on: omp changes it by itself, for example when a plan is done.
    pub(super) fn read(&mut self, ctx: &AreaCtx<'_>) {
        // The answer to a change says it too.
        if self.asked.is_none() {
            self.send(ctx, EngineCall::get("/api/modes"));
        }
    }

    fn send(&mut self, ctx: &AreaCtx<'_>, call: EngineCall) {
        self.sent += 1;
        let (n, inbox) = (self.sent, Arc::clone(&self.inbox));
        ctx.engine().call(
            call,
            Box::new(move |r| {
                let mode = UiMode::from_answer(reply_data(r));
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((n, mode));
            }),
        );
    }

    fn drain(&mut self, ctx: &AreaCtx<'_>) {
        let answers =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for (n, mode) in answers {
            if n == self.sent {
                self.land(ctx, mode);
            }
        }
    }

    fn land(&mut self, ctx: &AreaCtx<'_>, mode: Option<UiMode>) {
        self.known = mode.map_or(Known::Failed, Known::Is);
        let Some(asked) = self.asked.take() else {
            return;
        };
        let i = asked.index();
        if mode == Some(asked) {
            let desc = TIPS[i].split_once('|').map_or("", |t| t.1);
            ctx.toast(ToastOpts::new(format!("Mode: {}", NAMES[i]), desc).timeout(2400.0));
            return;
        }
        ctx.toast(
            ToastOpts::new(
                format!("{} mode is not confirmed", NAMES[i]),
                "The engine did not take the change. The switch shows the mode that is on.",
            )
            .tone(ToastTone::Warn)
            .timeout(6000.0),
        );
        if mode.is_none() {
            self.known = Known::Reading;
            self.read(ctx);
        }
    }

    /// Draws the row.
    pub(super) fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.drain(ctx);
        let mut pressed = None;
        let mut retry = false;
        // As high as the switch, so that the label stands beside its middle.
        let row = egui::vec2(ui.available_width(), ROW_H);
        ui.allocate_ui_with_layout(
            row,
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_height(ROW_H);
                ui.spacing_mut().item_spacing.x = 8.0;
                one_line_label(ui, "Mode");
                let shown = match (self.asked, self.known) {
                    (Some(m), _) | (None, Known::Is(m)) => m,
                    (None, Known::Reading) => {
                        ui.spinner();
                        one_line_label(ui, "Reading the mode\u{2026}");
                        return;
                    }
                    (None, Known::Failed) => {
                        let ink = ctx.palette().color("red").unwrap_or(egui::Color32::RED);
                        ui.label(RichText::new(MODE_FAILED).color(ink));
                        retry = button(ui, "Retry").clicked();
                        return;
                    }
                };
                let mut i = shown.index();
                ui.add_enabled_ui(self.asked.is_none(), |ui| {
                    if segmented_tips(ui, "Mode", &mut i, &NAMES, &TIPS).changed() {
                        pressed = Some(MODES[i]);
                    }
                });
                if self.asked.is_some() {
                    ui.spinner();
                    one_line_label(ui, "applying\u{2026}");
                }
            },
        );
        if retry {
            self.known = Known::Reading;
            self.read(ctx);
        }
        if let Some(m) = pressed {
            self.asked = Some(m);
            let body = json!({ "uiMode": m.wire() }).to_string();
            self.send(ctx, EngineCall::post("/api/uimode", body));
        }
    }
}
