// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The conversation: user turns, assistant turns built from streamed events, and the notices
//! `desktop/renderer/app.ts` writes into the thread (blocks, permission asks, connection drops,
//! no-response, send failures).
//!
//! Each assistant turn caches its parsed markdown with the generation it was parsed at. A token
//! bumps only the live turn's generation, so settled turns are never parsed or laid out again.

use egui::{Align, Frame, Layout, RichText, ScrollArea, Ui};
use lucid_ui_kit::markdown::{self, Doc};
use lucid_ui_kit::widgets::one_line_label;

use super::events::ChatEvent;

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
    /// What the user sent.
    User(String),
    /// The agent's turn.
    Assistant(AssistantTurn),
    /// A notice.
    Notice(Notice),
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
        self.entries.push(Entry::User(text.into()));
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
        }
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
                }
            }
            ChatEvent::Thinking(t) => {
                if let Some(turn) = self.live_turn() {
                    turn.thinking.push_str(t);
                }
            }
            ChatEvent::Tool {
                id, name, detail, ..
            } => {
                if let Some(turn) = self.live_turn() {
                    turn.tools.push(ToolStep {
                        id: id.clone(),
                        name: name.clone(),
                        detail: detail.clone(),
                        ok: None,
                    });
                }
            }
            ChatEvent::ToolMeta { id, name, ok, .. } => {
                if let Some(step) = self
                    .live_turn()
                    .and_then(|t| t.tools.iter_mut().find(|s| s.id.as_deref() == Some(id)))
                {
                    // app.ts: a coarse kind never replaces a real name, and a report without a
                    // result keeps the earlier one.
                    if !is_coarse(name) || is_coarse(&step.name) {
                        step.name.clone_from(name);
                    }
                    if ok.is_some() {
                        step.ok = *ok;
                    }
                }
            }
            ChatEvent::Block {
                tool,
                reason,
                quarantined,
                ..
            } => {
                let notice = if *quarantined == Some(false) {
                    Notice::new(NoticeKind::ToolFailed, format!("{tool} failed: {reason}"))
                } else {
                    // app.ts onBlock: `Blocked <b>tool</b> ·` then the reason.
                    Notice::new(
                        NoticeKind::Blocked,
                        format!("Blocked {tool} \u{b7} {reason}"),
                    )
                };
                self.push_notice(notice);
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
            _ => {}
        }
    }

    /// Parses every turn whose text changed since its last parse. [`Transcript::ui`] calls it.
    pub fn refresh_layout(&mut self) {
        for e in &mut self.entries {
            if let Entry::Assistant(t) = e {
                t.doc();
            }
        }
    }

    /// Draws the conversation, newest at the bottom.
    pub fn ui(&mut self, ui: &mut Ui) {
        if self.entries.is_empty() {
            ui.with_layout(Layout::top_down(Align::Center), |ui| {
                ui.add_space(ui.available_height() * 0.35);
                ui.heading(EMPTY_TITLE);
                one_line_label(ui, EMPTY_DETAIL);
            });
            return;
        }
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for e in &mut self.entries {
                    entry_ui(ui, e);
                    ui.add_space(8.0);
                }
            });
    }
}

/// omp's coarse ACP kinds (app.ts `COARSE_KINDS`): a `tool-meta` name that is one of these is
/// only a fallback label.
fn is_coarse(name: &str) -> bool {
    const COARSE_KINDS: [&str; 11] = [
        "edit", "execute", "read", "search", "fetch", "think", "other", "tool", "run", "delete",
        "move",
    ];
    COARSE_KINDS.iter().any(|k| name.eq_ignore_ascii_case(k))
}

fn entry_ui(ui: &mut Ui, e: &mut Entry) {
    match e {
        Entry::User(text) => {
            ui.with_layout(Layout::top_down(Align::Max), |ui| {
                Frame::new()
                    .fill(ui.visuals().widgets.inactive.weak_bg_fill)
                    .corner_radius(8.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.set_max_width(ui.available_width() * 0.8);
                        ui.label(text.as_str());
                    });
            });
        }
        Entry::Assistant(t) => {
            if t.live && !t.thinking.is_empty() {
                let last = t.thinking.lines().last().unwrap_or_default();
                one_line_label(ui, &format!("Thinking: {last}"));
            }
            for step in &t.tools {
                let mark = match step.ok {
                    Some(true) => "ok",
                    Some(false) => "failed",
                    None => "running",
                };
                one_line_label(ui, &format!("{} {} ({mark})", step.name, step.detail));
            }
            if t.text.is_empty() {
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
    }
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

    #[test]
    fn coarse_report_keeps_real_name_and_result() {
        let mut t = Transcript::new();
        t.push_user("x");
        for line in [
            r#"{"type":"tool","id":"c1","name":"other","detail":"q"}"#,
            r#"{"type":"tool-meta","id":"c1","name":"knowledge_search","ok":true}"#,
            r#"{"type":"tool-meta","id":"c1","name":"other"}"#,
        ] {
            t.apply(&ChatEvent::parse(line).unwrap());
        }
        assert_eq!(turn(&t, 1).tools()[0].name, "knowledge_search");
        assert_eq!(turn(&t, 1).tools()[0].ok, Some(true));
    }
}
