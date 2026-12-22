// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The conversation: user turns, assistant turns built from streamed events, and the notices
//! `desktop/renderer/app.ts` writes into the thread (blocks, permission asks, connection drops,
//! no-response, send failures).
//!
//! Each assistant turn caches its parsed markdown with the generation it was parsed at. A token
//! bumps only the live turn's generation, so settled turns are never parsed or laid out again.

use egui::{Align, Frame, Id, Layout, RichText, ScrollArea, Ui};
use lucid_ui_kit::markdown::{self, Doc};
use lucid_ui_kit::widgets::one_line_label;

use super::events::ChatEvent;
use super::images::ChatImage;
use super::judgment::JudgmentReport;
use super::stall::SlowPending;
use super::toolfail::ToolFailEntry;
use super::views::answer::{Part, build_parts, parts_ui};
use super::views::images::{Download, accept, card_title, images_ui};
use super::views::judgment::{TurnPhase, judgment_ui, parse_report};
use super::views::stall::stall_ui;
use super::views::steps::steps_ui;
use super::views::subagent::{Delegation, RunView, card_ui};
use super::views::toolfail::toolfail_ui;

/// The thread hint of an empty conversation (`seedThread` in app.ts).
pub const EMPTY_TITLE: &str = "Ask the agent anything";
/// The line under [`EMPTY_TITLE`].
pub const EMPTY_DETAIL: &str = "Secure prompting and code generation";

/// One tool call of an assistant turn.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ToolStep {
    /// omp's call id, if sent.
    pub id: Option<String>,
    /// Tool name (the real one once `tool-meta` arrives).
    pub name: String,
    /// One-line description.
    pub detail: String,
    /// Pass or fail, once settled.
    pub ok: Option<bool>,
    /// Serialized arguments, if sent.
    pub input: Option<String>,
    /// The agent's own intent, if sent.
    pub intent: Option<String>,
    /// How long it ran, once `tool-meta` said.
    pub elapsed_ms: Option<f64>,
    /// Answer length (bytes) when the call fired; places its chip.
    pub offset: usize,
}

impl ToolStep {
    /// An open call.
    pub(crate) fn new(
        id: Option<String>,
        name: &str,
        detail: &str,
        input: Option<String>,
        intent: Option<String>,
    ) -> Self {
        Self {
            id,
            name: name.to_owned(),
            detail: detail.to_owned(),
            ok: None,
            input,
            intent,
            elapsed_ms: None,
            offset: 0,
        }
    }

    /// The call with its outcome.
    #[cfg(test)]
    pub(crate) fn settled(mut self, ok: Option<bool>, elapsed_ms: Option<f64>) -> Self {
        self.ok = ok;
        self.elapsed_ms = elapsed_ms;
        self
    }
}

/// What a notice reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum NoticeKind {
    /// The gate quarantined a call.
    Blocked,
    /// A tool failed or did not run (not a security event).
    ToolFailed,
    /// The agent asks before a tool call.
    Permission,
    /// The stream dropped.
    Connection,
    /// The model returned nothing.
    NoResponse,
    /// A send, a stop or the stream failed.
    Error,
    /// A quiet record (a prompt pushed mid-turn).
    Note,
}

/// A line the thread shows outside the answer text.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Notice {
    /// What it reports.
    pub kind: NoticeKind,
    /// The text as app.ts writes it.
    pub text: String,
}

impl Notice {
    /// A notice of `kind` saying `text`.
    pub fn new(kind: NoticeKind, text: impl Into<String>) -> Self {
        Self {
            kind,
            text: text.into(),
        }
    }
}

/// An assistant turn.
#[derive(Debug, Default)]
pub struct AssistantTurn {
    text: String,
    thinking: String,
    tools: Vec<ToolStep>,
    live: bool,
    generation: u64,
    doc: Option<(u64, Doc)>,
    parses: u64,
    judgments: Vec<JudgmentReport>,
    /// The provider's silence while live: how long, and the open calls.
    slow: Option<(f64, Vec<SlowPending>)>,
    /// The settled answer's sections and chips, built once at settle.
    parts: Option<Vec<Part>>,
}

impl AssistantTurn {
    /// The answer so far.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The reasoning so far.
    pub fn thinking(&self) -> &str {
        &self.thinking
    }

    /// Tool calls, in order.
    pub fn tools(&self) -> &[ToolStep] {
        &self.tools
    }

    /// Judgments reported this turn.
    pub fn judgments(&self) -> &[JudgmentReport] {
        &self.judgments
    }

    /// Still streaming.
    pub fn is_live(&self) -> bool {
        self.live
    }

    /// Bumped on every change to the answer text.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// How many times the answer was parsed for layout.
    pub fn parses(&self) -> u64 {
        self.parses
    }

    fn set_text(&mut self, text: String) {
        self.text = text;
        self.generation += 1;
    }

    fn doc(&mut self) -> &Doc {
        if self.doc.as_ref().is_none_or(|(g, _)| *g != self.generation) {
            self.parses += 1;
            self.doc = Some((self.generation, markdown::parse(&self.text)));
        }
        &self.doc.get_or_insert_with(|| (0, Doc::default())).1
    }
}

/// One entry of the thread.
#[derive(Debug)]
#[non_exhaustive]
pub enum Entry {
    /// What the user sent, parsed once for its inline markdown (APPA-209).
    User {
        /// The prompt as sent.
        text: String,
        /// Its markdown.
        doc: Doc,
    },
    /// The agent's turn.
    Assistant(AssistantTurn),
    /// A notice.
    Notice(Notice),
    /// Consecutive failed tool calls behind one badge.
    ToolFails(Vec<ToolFailEntry>),
    /// Images a tool produced.
    Images {
        /// Card title.
        title: String,
        /// The valid images.
        images: Vec<ChatImage>,
    },
    /// A delegation card.
    Delegation(Delegation),
}

/// The conversation.
#[derive(Debug, Default)]
pub struct Transcript {
    entries: Vec<Entry>,
    /// Index of the live assistant turn in `entries`.
    live: Option<usize>,
}

impl Transcript {
    /// An empty conversation.
    pub fn new() -> Self {
        Self::default()
    }

    /// Every entry, oldest first.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// A turn is streaming.
    pub fn is_running(&self) -> bool {
        self.live.is_some()
    }

    /// Adds the user's prompt and opens the assistant turn that answers it.
    pub fn push_user(&mut self, text: impl Into<String>) {
        self.settle();
        let text = text.into();
        let doc = markdown::parse(&text);
        self.entries.push(Entry::User { text, doc });
        self.live = Some(self.entries.len());
        self.entries.push(Entry::Assistant(AssistantTurn {
            live: true,
            ..AssistantTurn::default()
        }));
    }

    /// Adds a notice after everything so far.
    pub fn push_notice(&mut self, notice: Notice) {
        self.entries.push(Entry::Notice(notice));
    }

    /// Ends the live turn, if any.
    pub fn settle(&mut self) {
        if let Some(Entry::Assistant(t)) = self.live.take().and_then(|i| self.entries.get_mut(i)) {
            t.live = false;
            t.slow = None;
            t.parses += 1;
            t.parts = Some(build_parts(&t.text, &t.tools));
        }
    }

    /// The delegation cards of the latest turn (the ones `/api/subagents` polling feeds).
    pub fn has_delegation(&self) -> bool {
        self.entries
            .iter()
            .rev()
            .take_while(|e| !matches!(e, Entry::User { .. }))
            .any(|e| matches!(e, Entry::Delegation(_)))
    }

    /// The run states of the latest turn's delegation cards (their own batches only).
    pub fn delegation_runs(&self) -> Vec<super::subagent::RunState> {
        let mut out = Vec::new();
        for e in self.entries.iter().rev() {
            match e {
                Entry::User { .. } => break,
                Entry::Delegation(d) => out.extend(
                    super::subagent::filter_runs_for_batch(&d.runs, &d.batch)
                        .into_iter()
                        .map(|r| super::subagent::RunState {
                            done: r.timed.done,
                            last_at: r.timed.last_at,
                        }),
                ),
                _ => {}
            }
        }
        out
    }

    /// Hands the polled runs to every delegation card of the latest turn.
    pub fn set_runs(&mut self, runs: &[RunView]) {
        for e in self.entries.iter_mut().rev() {
            match e {
                Entry::User { .. } => break,
                Entry::Delegation(d) => d.runs = runs.to_vec(),
                _ => {}
            }
        }
    }

    fn push_delegation(&mut self, mut d: Delegation) {
        // The sole-card fallback (P-TASK.5a) holds only while one card exists this turn.
        let mut others = false;
        for e in self.entries.iter_mut().rev() {
            match e {
                Entry::User { .. } => break,
                Entry::Delegation(o) => {
                    o.batch.sole_card = false;
                    others = true;
                }
                _ => {}
            }
        }
        d.batch.sole_card = !others;
        self.entries.push(Entry::Delegation(d));
    }

    /// The streaming turn; `None` when no turn runs (a late event then has nowhere to go).
    fn live_turn(&mut self) -> Option<&mut AssistantTurn> {
        match self.entries.get_mut(self.live?) {
            Some(Entry::Assistant(t)) => Some(t),
            _ => None,
        }
    }

    /// Applies one stream event. Events other modules own (progress, usage, goal, ...) are
    /// ignored here.
    pub fn apply(&mut self, event: &ChatEvent) {
        match event {
            ChatEvent::Token(t) => {
                if let Some(turn) = self.live_turn() {
                    turn.text.push_str(t);
                    turn.generation += 1;
                    turn.slow = None;
                }
            }
            ChatEvent::Thinking(t) => {
                if let Some(turn) = self.live_turn() {
                    turn.thinking.push_str(t);
                }
            }
            ChatEvent::Permission { tool, detail, .. } => {
                // createPermissionCard: head "Approve tool call?", body `<b>tool</b> · detail`.
                let body = if detail.is_empty() {
                    tool.clone()
                } else {
                    format!("{tool} \u{b7} {detail}")
                };
                self.push_notice(Notice::new(
                    NoticeKind::Permission,
                    format!(
                        "Approve tool call? {body}. Answer it in the Electron app, or press Stop."
                    ),
                ));
            }
            // app.ts shows the connection message as the turn's phase.
            ChatEvent::Connection { message, .. } => {
                self.push_notice(Notice::new(NoticeKind::Connection, message.clone()));
            }
            ChatEvent::NoResponse {
                model,
                stop_reason,
                reason,
                ..
            } => {
                // renderNoResponseNotice, without its switch buttons. Quirk kept: the TS text ends
                // in a colon that introduced those buttons.
                let text = match (reason, stop_reason) {
                    (Some(r), _) => format!(
                        "{model} didn't respond ({r}). The provider may be overloaded, or this model may be unavailable right now. Switch to another model and try again:"
                    ),
                    (None, sr) => format!(
                        "{model} returned nothing. The provider may be overloaded or oversubscribed right now{}. Switch to another model and try again:",
                        sr.as_ref().map(|s| format!(" ({s})")).unwrap_or_default()
                    ),
                };
                self.push_notice(Notice::new(NoticeKind::NoResponse, text));
            }
            ChatEvent::Error(message) => {
                self.push_notice(Notice::new(NoticeKind::Error, message.clone()));
            }
            ChatEvent::Done { text, .. } => {
                // `done.text` is the authoritative reply; it reconciles lossy streaming.
                if let (Some(text), Some(turn)) = (text, self.live_turn())
                    && turn.text != *text
                {
                    turn.set_text(text.clone());
                }
                self.settle();
            }
            other => self.apply_views(other),
        }
    }

    /// The events the step window, stall notice, judgment window, image card and delegation card
    /// read.
    fn apply_views(&mut self, event: &ChatEvent) {
        match event {
            ChatEvent::Tool {
                id,
                name,
                detail,
                input,
                intent,
            } => {
                if let Some(turn) = self.live_turn() {
                    let mut step =
                        ToolStep::new(id.clone(), name, detail, input.clone(), intent.clone());
                    step.offset = turn.text.len();
                    turn.tools.push(step);
                    turn.slow = None;
                }
            }
            ChatEvent::ToolMeta {
                id,
                name,
                ok,
                elapsed_ms,
            } => {
                if let Some(step) = self
                    .live_turn()
                    .and_then(|t| t.tools.iter_mut().find(|s| s.id.as_deref() == Some(id)))
                {
                    step.name.clone_from(name);
                    step.ok = *ok;
                    step.elapsed_ms = *elapsed_ms;
                }
            }
            ChatEvent::Block {
                tool,
                reason,
                quarantined,
                command,
                detail,
                ..
            } => {
                if *quarantined == Some(false) {
                    // addToolFailure: consecutive failures share the badge of the last entry.
                    let entry = ToolFailEntry {
                        tool: tool.clone(),
                        reason: reason.clone(),
                        command: command.clone(),
                        detail: detail.clone(),
                    };
                    match self.entries.last_mut() {
                        Some(Entry::ToolFails(g)) => g.push(entry),
                        _ => self.entries.push(Entry::ToolFails(vec![entry])),
                    }
                } else {
                    // app.ts onBlock: `Blocked <b>tool</b> ·` then the reason.
                    self.push_notice(Notice::new(
                        NoticeKind::Blocked,
                        format!("Blocked {tool} \u{b7} {reason}"),
                    ));
                }
            }
            ChatEvent::Slow { waited_ms, pending } => {
                if let Some(turn) = self.live_turn() {
                    turn.slow = Some((
                        *waited_ms,
                        pending
                            .iter()
                            .map(|p| SlowPending {
                                label: p.label.clone(),
                                elapsed_ms: p.elapsed_ms,
                            })
                            .collect(),
                    ));
                }
            }
            ChatEvent::Judgment(line) => {
                if let (Some(r), Some(turn)) = (parse_report(line), self.live_turn()) {
                    turn.judgments.push(r);
                }
            }
            ChatEvent::ToolImage { images, title, .. } => {
                let images = accept(images);
                if self.live.is_some() && !images.is_empty() {
                    let title = card_title(title.as_deref(), images.len());
                    self.entries.push(Entry::Images { title, images });
                }
            }
            ChatEvent::Subagent {
                agent,
                title,
                assignments,
                names,
                ..
            } if self.live.is_some() => {
                self.push_delegation(Delegation::new(
                    agent.clone(),
                    title.clone(),
                    assignments.clone(),
                    names.clone(),
                ));
            }
            _ => {}
        }
    }

    /// Parses every turn whose text changed since its last parse. [`Transcript::ui`] calls it.
    pub fn refresh_layout(&mut self) {
        for e in &mut self.entries {
            if let Entry::Assistant(t) = e
                && t.parts.is_none()
            {
                t.doc();
            }
        }
    }

    /// Draws the conversation, newest at the bottom; returns an image Download pressed this frame.
    /// `now` is epoch ms (delegation run lengths).
    pub fn ui(&mut self, ui: &mut Ui, now: f64) -> Option<Download> {
        if self.entries.is_empty() {
            ui.with_layout(Layout::top_down(Align::Center), |ui| {
                ui.add_space(ui.available_height() * 0.35);
                ui.heading(EMPTY_TITLE);
                one_line_label(ui, EMPTY_DETAIL);
            });
            return None;
        }
        let mut out = None;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for (i, e) in self.entries.iter_mut().enumerate() {
                    let id = Id::unique(("chat-entry", i));
                    if let Some(d) = entry_ui(ui, id, e, now) {
                        out = Some(d);
                    }
                    ui.add_space(8.0);
                }
            });
        out
    }
}

fn entry_ui(ui: &mut Ui, id: Id, e: &mut Entry, now: f64) -> Option<Download> {
    match e {
        Entry::User { text, doc } => {
            // The bubble hugs short prompts: markdown fills its width, so cap it at the text's.
            let natural = ui
                .painter()
                .layout_no_wrap(
                    text.clone(),
                    egui::TextStyle::Body.resolve(ui.style()),
                    ui.visuals().text_color(),
                )
                .size()
                .x
                + 4.0;
            ui.with_layout(Layout::top_down(Align::Max), |ui| {
                Frame::new()
                    .fill(ui.visuals().widgets.inactive.weak_bg_fill)
                    .corner_radius(8.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.set_max_width((ui.available_width() * 0.8).min(natural));
                        markdown::show(ui, doc);
                    });
            });
        }
        Entry::Assistant(t) => {
            if t.live && !t.thinking.is_empty() {
                let last = t.thinking.lines().last().unwrap_or_default();
                one_line_label(ui, &format!("Thinking: {last}"));
            }
            let phase = if t.live {
                TurnPhase::Live
            } else {
                TurnPhase::Settled
            };
            judgment_ui(ui, id.with("judgment"), &t.judgments, phase);
            // APPA-270: chips between prose replace the activity window.
            let chips_between = t
                .parts
                .as_ref()
                .is_some_and(|p| super::views::answer::chips_between(p));
            if !chips_between {
                steps_ui(ui, id.with("steps"), &t.tools);
            }
            if let Some((waited, pending)) = &t.slow {
                stall_ui(ui, *waited, pending);
            }
            if let Some(parts) = &t.parts {
                parts_ui(ui, id.with("parts"), parts);
            } else if t.text.is_empty() {
                if t.live {
                    ui.label(RichText::new("Working").weak());
                }
            } else {
                markdown::show(ui, t.doc());
            }
        }
        Entry::Notice(n) => {
            one_line_label(ui, &n.text);
        }
        Entry::ToolFails(g) => toolfail_ui(ui, id, g),
        Entry::Images { title, images } => return images_ui(ui, title, images),
        Entry::Delegation(d) => card_ui(ui, id, d, now),
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tok(s: &str) -> ChatEvent {
        ChatEvent::Token(s.into())
    }

    fn turn(t: &Transcript, i: usize) -> &AssistantTurn {
        match &t.entries()[i] {
            Entry::Assistant(a) => a,
            other => panic!("entry {i} is {other:?}"),
        }
    }

    #[test]
    fn tokens_build_the_live_turn_and_done_settles() {
        let mut t = Transcript::new();
        t.push_user("hi");
        t.apply(&tok("Hel"));
        t.apply(&tok("lo"));
        assert_eq!(turn(&t, 1).text(), "Hello");
        assert!(t.is_running());
        t.apply(&ChatEvent::Done {
            text: Some("Hello!".into()),
            model: None,
            usage_limit: false,
        });
        assert_eq!(turn(&t, 1).text(), "Hello!");
        assert!(!t.is_running());
    }

    #[test]
    fn thousand_tokens_never_relayout_settled_turns() {
        let mut t = Transcript::new();
        t.push_user("one");
        t.apply(&tok("first answer"));
        t.apply(&ChatEvent::Done {
            text: None,
            model: None,
            usage_limit: false,
        });
        t.refresh_layout();
        let (g, p) = (turn(&t, 1).generation(), turn(&t, 1).parses());
        t.push_user("two");
        for _ in 0..1000 {
            t.apply(&tok("x"));
            t.refresh_layout();
        }
        assert_eq!(turn(&t, 1).generation(), g);
        assert_eq!(turn(&t, 1).parses(), p);
        assert_eq!(turn(&t, 3).text().len(), 1000);
        assert_eq!(turn(&t, 3).parses(), 1000);
    }

    #[test]
    fn notices_use_app_ts_strings() {
        let mut t = Transcript::new();
        t.apply(&ChatEvent::parse(r#"{"type":"block","tool":"bash","reason":"secret in args","severity":"high","findings":""}"#).unwrap());
        t.apply(
            &ChatEvent::parse(
                r#"{"type":"permission","id":"p","tool":"edit","detail":"a.ts","options":[]}"#,
            )
            .unwrap(),
        );
        t.apply(
            &ChatEvent::parse(
                r#"{"type":"connection","state":"reconnecting","message":"Reconnecting"}"#,
            )
            .unwrap(),
        );
        let texts: Vec<_> = t
            .entries()
            .iter()
            .filter_map(|e| match e {
                Entry::Notice(n) => Some(n.text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            texts,
            [
                "Blocked bash \u{b7} secret in args",
                "Approve tool call? edit \u{b7} a.ts. Answer it in the Electron app, or press Stop.",
                "Reconnecting"
            ]
        );
    }

    #[test]
    fn late_events_without_a_live_turn_add_nothing() {
        let mut t = Transcript::new();
        t.apply(&tok("stale"));
        t.apply(&ChatEvent::Thinking("x".into()));
        t.apply(&ChatEvent::parse(r#"{"type":"tool","id":"c","name":"n","detail":"d"}"#).unwrap());
        t.apply(&ChatEvent::parse(r#"{"type":"done","text":"late"}"#).unwrap());
        assert!(t.entries().is_empty(), "{:?}", t.entries());
    }

    #[test]
    fn tool_meta_names_the_step() {
        let mut t = Transcript::new();
        t.push_user("x");
        t.apply(
            &ChatEvent::parse(r#"{"type":"tool","id":"c1","name":"other","detail":"read a"}"#)
                .unwrap(),
        );
        t.apply(
            &ChatEvent::parse(r#"{"type":"tool-meta","id":"c1","name":"read","ok":true}"#).unwrap(),
        );
        assert_eq!(turn(&t, 1).tools()[0].name, "read");
        assert_eq!(turn(&t, 1).tools()[0].ok, Some(true));
    }
}
