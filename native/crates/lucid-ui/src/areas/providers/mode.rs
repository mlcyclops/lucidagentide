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
use lucid_ui_kit::parts::{segmented_menu, settling};
use lucid_ui_kit::type_scale::{ROW_TITLE, SMALL, TypeStyle};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, one_line_label};
use serde_json::{Value, json};

use super::ChatMode;
use super::full_auto::{FullAutoState, NoteAnswer, ORG_OFF, Refocus, RiskNote, loop_owns};
use super::picker::reply_data;
use crate::areas::{AreaCtx, EngineCall, EngineError, ModeMark, ShellEvent};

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
    /// No engine took the question: nothing can run either.
    NoEngine,
    /// A loop or schedule drives the chat and the engine says another mode than the chat's last one: it may
    /// be the loop's.
    Scheduled,
    /// The engine says another mode than the chat's last one, and not whether a loop drives the chat.
    Unsure,
    Is(UiMode),
}

/// Why the picker shows no mode then.
const SCHEDULE_HERE: &str = "Couldn't read the mode: a goal or schedule is running";

#[derive(Debug)]
enum Answer {
    /// The confirmed mode and full auto's state, or why there is none.
    Mode(Result<(UiMode, FullAutoState), EngineError>),
    /// Whether a loop or schedule owns the chat; `None` when the engine did not say.
    Busy(Option<bool>),
}

/// The answers that came in, each with the number of its request.
type Inbox = Arc<Mutex<Vec<(u64, Answer)>>>;

fn push(inbox: &Inbox, n: u64, answer: Answer) {
    inbox
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((n, answer));
}

/// The switch's state across frames.
#[derive(Debug, Default)]
pub(super) struct ModeSwitch {
    known: Known,
    /// The last mode the engine confirmed as the chat's, until that engine is gone.
    last: Option<UiMode>,
    /// A mode that differs from `last`, until the engine says that no loop answered it.
    pending: Option<UiMode>,
    full: FullAutoState,
    /// The change on its way to the engine.
    asked: Option<UiMode>,
    /// Number of the last request; an older answer says nothing.
    sent: u64,
    /// Whether the engine ran on the last look: one that came back is asked again.
    up: bool,
    /// When a failed read is due again.
    retry_at: Option<f64>,
    /// Failed reads asked again since the mode was last known.
    retries: u8,
    /// Agent's two kinds are shown.
    kinds: bool,
    /// The pass the row was last drawn in.
    seen: Option<u64>,
    kinds_h: f32,
    /// The Agent segment, as last drawn: it opens the risk note.
    agent_id: Option<egui::Id>,
    refocus: Refocus,
    /// The risk note, before full auto is asked for the first time.
    note: Option<RiskNote>,
    inbox: Inbox,
}

impl ModeSwitch {
    /// What the badge says. A mode that could not be read is never shown as off.
    pub(super) fn mark(&self) -> ModeMark {
        let was_full = self.last == Some(UiMode::Auto);
        match self.known {
            Known::Is(UiMode::Auto) => ModeMark::Full,
            Known::Is(_) => ModeMark::Off,
            _ if was_full => ModeMark::UnreadWasFull,
            Known::Scheduled | Known::Unsure => ModeMark::Unread,
            // A first read may come before the engine is ready: it says so once asking again failed too.
            Known::Failed if self.retries > 1 => ModeMark::Unread,
            Known::Failed | Known::Reading | Known::NoEngine => ModeMark::Off,
        }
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
                self.confirm(ctx, None);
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
            if self.known == Known::Scheduled {
                self.ask_busy(ctx);
            } else {
                self.read(ctx);
            }
        }
    }

    /// Another engine answers now: what the last one said holds no more.
    pub(super) fn replaced(&mut self, ctx: &AreaCtx<'_>) {
        self.known = Known::Reading;
        self.confirm(ctx, None);
        self.asked = None;
        self.note = None;
        self.read(ctx);
    }

    /// Keeps `mode` as the chat's and tells the goal form.
    fn confirm(&mut self, ctx: &AreaCtx<'_>, mode: Option<UiMode>) {
        let full = |m: Option<UiMode>| m.map(|m| m == UiMode::Auto);
        if full(mode) != full(self.last) {
            ctx.raise(ShellEvent::of(ChatMode(full(mode))));
        }
        self.last = mode;
        self.pending = None;
        self.retries = 0;
    }

    /// Asks again in a while, a few times.
    fn retry(&mut self, ctx: &AreaCtx<'_>) {
        if self.retries < RETRIES {
            self.retries += 1;
            self.retry_at = Some(ctx.time() + RETRY_S);
        }
    }

    fn send(&mut self, ctx: &AreaCtx<'_>, call: EngineCall) {
        self.sent += 1;
        self.retry_at = None;
        let (n, inbox) = (self.sent, Arc::clone(&self.inbox));
        ctx.engine().call(
            call,
            Box::new(move |r| {
                let answer = reply_data(r).and_then(|d| {
                    let unreadable = || EngineError::Failed("unreadable reply".to_owned());
                    let mode = UiMode::from_answer(&d).ok_or_else(unreadable)?;
                    let full = FullAutoState::of(d.get("fullAuto").unwrap_or(&Value::Null));
                    Ok((mode, full))
                });
                push(&inbox, n, Answer::Mode(answer));
            }),
        );
    }

    fn ask_busy(&mut self, ctx: &AreaCtx<'_>) {
        self.sent += 1;
        let (n, inbox) = (self.sent, Arc::clone(&self.inbox));
        ctx.engine().call(
            EngineCall::get("/api/session/busy"),
            Box::new(move |r| {
                let runs = reply_data(r).ok().map(|d| loop_owns(&d));
                push(&inbox, n, Answer::Busy(runs));
            }),
        );
    }

    fn drain(&mut self, ctx: &AreaCtx<'_>) {
        let answers =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for (n, answer) in answers {
            if n != self.sent {
                continue;
            }
            match answer {
                Answer::Mode(mode) => self.land(ctx, mode),
                // Nothing is in doubt when the answer was the chat's own mode.
                Answer::Busy(Some(true)) => {
                    self.retries = 0;
                    if self.pending.take().is_some() || self.known == Known::Scheduled {
                        self.known = Known::Scheduled;
                        self.retry_at = Some(ctx.time() + RETRY_S);
                    }
                }
                Answer::Busy(None) => {
                    if self.pending.take().is_some() {
                        self.known = Known::Unsure;
                        self.retry(ctx);
                    } else if self.known == Known::Scheduled {
                        self.retry(ctx);
                    }
                }
                Answer::Busy(Some(false)) => {
                    if let Some(mode) = self.pending {
                        self.known = Known::Is(mode);
                        self.confirm(ctx, Some(mode));
                    } else if self.known == Known::Scheduled {
                        // The run ended: what the chat is in is asked anew.
                        self.known = Known::Reading;
                        self.read(ctx);
                    }
                }
            }
        }
    }

    fn land(&mut self, ctx: &AreaCtx<'_>, answer: Result<(UiMode, FullAutoState), EngineError>) {
        let asked = self.asked.take();
        self.pending = None;
        let mode = if let Ok((mode, full)) = &answer {
            self.full = *full;
            Some(*mode)
        } else {
            self.known = if matches!(answer, Err(EngineError::NotStarted)) {
                Known::NoEngine
            } else {
                Known::Failed
            };
            if asked.is_none() {
                self.retry(ctx);
            }
            None
        };
        let Some(asked) = asked else {
            // A loop that owns the chat answers with its own choice, Agent or full auto.
            if let Some(mode @ (UiMode::Agent | UiMode::Auto)) = mode {
                if self.last == Some(mode) {
                    self.known = Known::Is(mode);
                    self.retries = 0;
                } else {
                    self.pending = Some(mode);
                }
                self.ask_busy(ctx);
            } else if let Some(mode) = mode {
                self.known = Known::Is(mode);
                self.confirm(ctx, Some(mode));
            }
            return;
        };
        if let Some(mode) = mode {
            self.known = Known::Is(mode);
        }
        if mode == Some(asked) {
            self.confirm(ctx, mode);
            ctx.toast(
                ToastOpts::new(format!("Mode: {}", asked.name()), asked.what()).timeout(2400.0),
            );
            return;
        }
        let why = answer.err().map_or_else(String::new, |e| format!(": {e}"));
        ctx.toast(
            ToastOpts::new(
                format!("{} mode is not confirmed", asked.name()),
                format!(
                    "The engine did not take the change{why}. The switch shows the mode that is on."
                ),
            )
            .tone(ToastTone::Warn)
            .timeout(6000.0),
        );
        // While a schedule runs the engine keeps the choice and answers with its own mode: what is
        // on after the run is not known, and the badge does not claim the old one.
        if mode.is_some() {
            self.confirm(ctx, None);
        }
        // Read again, by the rule for a loop.
        self.known = Known::Reading;
        self.read(ctx);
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
        // The kinds close with their window: a gap in the passes means it was away.
        let pass = ui.ctx().cumulative_pass_nr();
        if self.seen.replace(pass).is_some_and(|p| pass > p + 1) {
            self.kinds = false;
        }
        // Not while a change is out: the switch is locked then and takes no focus.
        if self.asked.is_none() {
            self.refocus.run(ui);
        }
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
                    (
                        None,
                        known
                        @ (Known::Failed | Known::NoEngine | Known::Scheduled | Known::Unsure),
                    ) => {
                        let ink = ctx.palette().color("red").unwrap_or(egui::Color32::RED);
                        let why = if known == Known::Scheduled {
                            SCHEDULE_HERE
                        } else {
                            MODE_FAILED
                        };
                        ui.label(RichText::new(why).color(ink));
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
                    let group = segmented_menu(ui, "Mode", &mut i, &names, &TIPS, 0);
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
                });
                if self.asked.is_some() {
                    ui.spinner();
                    one_line_label(ui, "applying\u{2026}");
                }
            },
        );
        if let Some(kind) = self.pick_kind(ui) {
            pressed = Some(kind);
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

    /// Draws Agent's two kinds while they are open; the mode to ask for.
    fn pick_kind(&mut self, ui: &mut Ui) -> Option<UiMode> {
        let (true, None, Known::Is(on)) = (self.kinds, self.asked, self.known) else {
            // Opened again, they are scrolled to again.
            self.kinds_h = 0.0;
            return None;
        };
        let top = ui.cursor().top();
        // They push the row up under a resting pointer: a second click must not land on Full auto.
        let rule = settling(ui.ctx(), egui::Id::unique("mode-kinds"), ());
        let chosen = rule.answers(ui, |ui| self.kinds_ui(ui, on));
        let h = ui.cursor().top() - top;
        if (h - self.kinds_h).abs() > 0.5 {
            self.kinds_h = h;
            // Into view, where the page is higher than the dialog.
            let kinds = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=top + h);
            ui.scroll_to_rect(kinds, None);
            ui.ctx().request_repaint();
        }
        let kind = chosen?;
        self.kinds = false;
        // The pressed kind is gone with the list: the focus goes back to what opened it.
        if let Some(id) = self.agent_id {
            self.refocus.later(ui.ctx(), id);
        }
        if kind == UiMode::Auto && !self.full.accepted {
            self.note = self.agent_id.map(RiskNote::opened_by);
            return None;
        }
        (kind != on).then_some(kind)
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
