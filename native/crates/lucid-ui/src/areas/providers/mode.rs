// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agent / Ask / Plan switch of the model picker (`app.ts` `MODE_UI_OPTS`, `syncMode`, `applyConfig("mode")`).
//! Agent opens its two kinds, Agent and Full auto (P-AUTO.FULL2).
//!
//! Stricter than the original, which keeps showing the pressed mode when the engine did not answer. This switch says
//! how much the agent may do without asking, so it shows only what the engine confirmed: while a change is out it is
//! locked, and after a failed one the mode is read again.
//!
//! A Creator build's "creator" has the permissions of Agent and shows as Agent; its studio is not ported (ADR-R010).

use std::sync::{Arc, Mutex, PoisonError};

use egui::{RichText, Ui};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::segmented_tips;
use lucid_ui_kit::type_scale::{ROW_TITLE, SMALL, TypeStyle};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, one_line_label};
use serde_json::{Value, json};

use super::full_auto::{FullAutoState, NoteAnswer, ORG_OFF, Refocus, RiskNote};
use super::picker::reply_data;
use crate::areas::{AreaCtx, EngineCall};

/// How much the agent may do without asking (`UiMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UiMode {
    Agent,
    /// Agent that asks about nothing. A mode of its own, so that Ask and Plan are never full auto.
    Auto,
    Ask,
    Plan,
}

/// In the order they are drawn.
const MODES: [UiMode; 3] = [UiMode::Agent, UiMode::Ask, UiMode::Plan];
const NAMES: [&str; 3] = ["Agent", "Ask", "Plan"];
/// `MODE_DESC`, as tips. Ask does not say "each tool call", as the original does: omp asks only for some tools.
const TIPS: [&str; 3] = [
    "Agent|Works on its own and asks before a risky command or a new site.",
    "Ask|Asks you about file edits and risky commands. Some tools still run without asking.",
    "Plan|Read-only - drafts a plan, makes no changes.",
];

/// Height of the row.
const ROW_H: f32 = 32.0;
/// Height of one of Agent's two kinds, and the space above it.
const KIND_H: f32 = 50.0;
const KIND_GAP: f32 = 6.0;

const AUTO_WHAT: &str = "Never asks. Runs every command and opens every site; only CUI lockdown and your organization's policy stop it.";

/// Failed reads are asked again after this many seconds: a chat that was left in full auto must not
/// show as off for good because the first read came too early.
const RETRY_S: f64 = 5.0;
/// Then it waits for a turn, a session or the picker: a window at rest does not poll.
const RETRIES: u8 = 3;

/// Shown when the engine did not say which mode is on.
const MODE_FAILED: &str = "Couldn't read the mode";

impl UiMode {
    /// The segment it is drawn on: full auto is a kind of Agent.
    fn index(self) -> usize {
        MODES.iter().position(|m| *m == self).unwrap_or_default()
    }

    fn name(self) -> &'static str {
        match self {
            Self::Auto => "Full auto",
            m => NAMES[m.index()],
        }
    }

    fn what(self) -> &'static str {
        match self {
            Self::Auto => AUTO_WHAT,
            m => TIPS[m.index()].split_once('|').map_or("", |t| t.1),
        }
    }

    fn wire(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Auto => "auto",
            Self::Ask => "ask",
            Self::Plan => "plan",
        }
    }

    /// The `ui` field of a mode answer. An unknown word is no answer: it must not read as a mode.
    fn from_answer(data: &Value) -> Option<Self> {
        match data.get("ui")?.as_str()? {
            "agent" | "creator" => Some(Self::Agent),
            "auto" => Some(Self::Auto),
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

/// One answer: the confirmed mode and full auto's state, or why there is none.
type Answer = Result<(UiMode, FullAutoState), String>;

/// The answers that came in, each with the number of its request.
type Inbox = Arc<Mutex<Vec<(u64, Answer)>>>;

/// The switch's state across frames.
#[derive(Debug, Default)]
pub(super) struct ModeSwitch {
    known: Known,
    full: FullAutoState,
    /// The change on its way to the engine.
    asked: Option<UiMode>,
    /// Number of the last request; an older answer says nothing.
    sent: u64,
    /// Whether the engine ran on the last look: one that came back is asked again.
    up: bool,
    /// When a failed read is due again.
    retry_at: Option<f64>,
    /// Failed reads asked again since the last good answer.
    retries: u8,
    /// Agent's two kinds are shown.
    kinds: bool,
    kinds_h: f32,
    /// The Agent segment, as last drawn: it opens the risk note.
    agent_id: Option<egui::Id>,
    refocus: Refocus,
    /// The risk note, before full auto is asked for the first time.
    note: Option<RiskNote>,
    inbox: Inbox,
}

impl ModeSwitch {
    /// Whether the engine said the main chat is in full auto. No answer and a failed one are a no.
    pub(super) fn full_auto(&self) -> bool {
        self.known == Known::Is(UiMode::Auto)
    }

    /// The room the row takes.
    pub(super) fn height(&self) -> f32 {
        if self.kinds {
            // As last drawn: the description wraps with the width.
            ROW_H + 8.0 + self.kinds_h.max(2.0 * (KIND_H + KIND_GAP))
        } else {
            ROW_H + 8.0
        }
    }

    /// Asks which mode is on: omp changes it by itself, for example when a plan is done.
    pub(super) fn read(&mut self, ctx: &AreaCtx<'_>) {
        // The answer to a change says it too.
        if self.asked.is_none() {
            self.send(ctx, EngineCall::get("/api/modes"));
        }
    }

    /// Every frame, drawn or not: the badge shows full auto wherever the user is.
    pub(super) fn follow(&mut self, ctx: &AreaCtx<'_>) {
        if !ctx.engine().is_running() {
            // What the engine that left said holds no more.
            if std::mem::take(&mut self.up) {
                self.known = Known::Reading;
                self.asked = None;
                self.note = None;
                self.sent += 1;
            }
            return;
        }
        if !std::mem::replace(&mut self.up, true) {
            self.retries = 0;
            self.read(ctx);
        }
        self.drain(ctx);
        if self.retry_at.is_some_and(|at| ctx.time() >= at) {
            self.retry_at = None;
            self.read(ctx);
        }
    }

    /// Another engine answers now: what the last one said holds no more.
    pub(super) fn replaced(&mut self, ctx: &AreaCtx<'_>) {
        self.known = Known::Reading;
        self.asked = None;
        self.note = None;
        self.read(ctx);
    }

    fn send(&mut self, ctx: &AreaCtx<'_>, call: EngineCall) {
        self.sent += 1;
        self.retry_at = None;
        let (n, inbox) = (self.sent, Arc::clone(&self.inbox));
        ctx.engine().call(
            call,
            Box::new(move |r| {
                let answer = reply_data(r).map_err(|e| e.to_string()).and_then(|d| {
                    let mode = UiMode::from_answer(&d).ok_or("unreadable reply")?;
                    let full = FullAutoState::of(d.get("fullAuto").unwrap_or(&Value::Null));
                    Ok((mode, full))
                });
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((n, answer));
            }),
        );
    }

    fn drain(&mut self, ctx: &AreaCtx<'_>) {
        let answers =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for (n, answer) in answers {
            if n == self.sent {
                self.land(ctx, answer);
            }
        }
    }

    fn land(&mut self, ctx: &AreaCtx<'_>, answer: Answer) {
        let asked = self.asked.take();
        let mode = if let Ok((mode, full)) = &answer {
            self.retries = 0;
            self.known = Known::Is(*mode);
            self.full = *full;
            Some(*mode)
        } else {
            self.known = Known::Failed;
            if asked.is_none() && self.retries < RETRIES {
                self.retries += 1;
                self.retry_at = Some(ctx.time() + RETRY_S);
            }
            None
        };
        let Some(asked) = asked else {
            return;
        };
        if mode == Some(asked) {
            ctx.toast(
                ToastOpts::new(format!("Mode: {}", asked.name()), asked.what()).timeout(2400.0),
            );
            return;
        }
        let why = answer.err().unwrap_or_default();
        ctx.toast(
            ToastOpts::new(
                format!("{} mode is not confirmed", asked.name()),
                format!(
                    "The engine did not take the change{}{why}. The switch shows the mode that is on.",
                    if why.is_empty() { "" } else { ": " }
                ),
            )
            .tone(ToastTone::Warn)
            .timeout(6000.0),
        );
        if mode.is_none() {
            self.known = Known::Reading;
            self.read(ctx);
        }
    }

    fn ask(&mut self, ctx: &AreaCtx<'_>, m: UiMode) {
        self.asked = Some(m);
        let mut body = json!({ "uiMode": m.wire() });
        if m == UiMode::Auto {
            // Asked only after the note, or when the engine said it was accepted before.
            body["acceptRisk"] = true.into();
        }
        self.send(ctx, EngineCall::post("/api/uimode", body.to_string()));
    }

    /// Draws the row, Agent's two kinds under it and the risk note over the window.
    pub(super) fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.drain(ctx);
        self.refocus.run(ui);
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
                let auto = shown == UiMode::Auto;
                let mut i = if auto {
                    UiMode::Agent.index()
                } else {
                    shown.index()
                };
                let mut names = NAMES;
                if auto {
                    names[0] = UiMode::Auto.name();
                }
                ui.add_enabled_ui(self.asked.is_none(), |ui| {
                    let group = segmented_tips(ui, "Mode", &mut i, &names, &TIPS);
                    // The kit numbers the segments under the group; a press on Agent opens its kinds,
                    // also when it is the chosen one.
                    let agent = ui.ctx().read_response(group.id.with(0));
                    self.agent_id = Some(group.id.with(0));
                    if agent.as_ref().is_some_and(egui::Response::clicked) {
                        self.kinds = !self.kinds;
                    } else if group.changed() {
                        self.kinds = false;
                        pressed = Some(MODES[i]);
                    }
                    if let Some(a) = agent {
                        let at = egui::Rect::from_center_size(
                            egui::pos2(a.rect.right() - 9.0, a.rect.center().y),
                            egui::Vec2::splat(10.0),
                        );
                        paint_icon(ui.painter(), at, "chevron", ui.visuals().weak_text_color());
                    }
                });
                if self.asked.is_some() {
                    ui.spinner();
                    one_line_label(ui, "applying\u{2026}");
                }
            },
        );
        let mut chosen = None;
        if self.kinds
            && let (None, Known::Is(on)) = (self.asked, self.known)
        {
            let top = ui.cursor().top();
            chosen = self.kinds_ui(ui, on).map(|kind| (on, kind));
            let h = ui.cursor().top() - top;
            if (h - self.kinds_h).abs() > 0.5 {
                self.kinds_h = h;
                ui.ctx().request_repaint();
            }
        }
        if let Some((on, kind)) = chosen {
            self.kinds = false;
            if kind == UiMode::Auto && !self.full.accepted {
                self.note = self.agent_id.map(RiskNote::opened_by);
            } else if kind != on {
                pressed = Some(kind);
            }
        }
        if let Some(note) = &mut self.note {
            let answer = note.show(ui.ctx(), ctx);
            if answer != NoteAnswer::Open {
                self.refocus.later(ui.ctx(), note.opener);
                self.note = None;
            }
            if answer == NoteAnswer::Accept {
                pressed = Some(UiMode::Auto);
            }
        }
        if retry {
            self.known = Known::Reading;
            self.read(ctx);
        }
        if let Some(m) = pressed {
            self.ask(ctx, m);
        }
    }

    /// Agent's two kinds (`.mode-kinds`); the one that was pressed.
    fn kinds_ui(&self, ui: &mut Ui, on: UiMode) -> Option<UiMode> {
        let l = look(ui.ctx());
        let mut pressed = None;
        for kind in [UiMode::Agent, UiMode::Auto] {
            ui.add_space(KIND_GAP);
            let off = kind == UiMode::Auto && !self.full.allowed;
            let what = if off { ORG_OFF } else { kind.what() };
            let width = ui.available_width();
            let mut job = egui::text::LayoutJob::default();
            let part = |style: TypeStyle, ink| style.format(ui.ctx(), ink);
            job.append(kind.name(), 0.0, part(ROW_TITLE, l.txt));
            job.append(&format!("\n{what}"), 0.0, part(SMALL, l.txt_3));
            job.halign = egui::Align::LEFT;
            let choice = egui::Button::selectable(kind == on, job)
                .wrap()
                .min_size(egui::vec2(width, KIND_H));
            let r = ui.add_enabled(!off, choice);
            r.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::RadioButton,
                    !off,
                    kind == on,
                    format!("{}: {what}", kind.name()),
                )
            });
            if r.clicked() {
                pressed = Some(kind);
            }
        }
        pressed
    }
}
