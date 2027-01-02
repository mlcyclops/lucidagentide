// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The conversation: user turns, assistant turns built from streamed events, and the notices
//! `desktop/renderer/app.ts` writes into the thread (blocks, permission asks, connection drops,
//! no-response, send failures).
//!
//! Each assistant turn caches its parsed markdown with the generation it was parsed at. A token
//! bumps only the live turn's generation, so settled turns are never parsed or laid out again.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

use egui::{
    Color32, ColorImage, CursorIcon, Id, Key, Modifiers, Rect, Role, ScrollArea, Sense, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Ui, UiBuilder, Vec2, pos2, vec2,
};
use lucid_ui_kit::look::look;
use lucid_ui_kit::markdown::prose::{self, Ends};
use lucid_ui_kit::markdown::{self, Doc};
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::thread::{Speaker, THREAD_GAP, THREAD_PAD, THREAD_WIDTH, message};
use lucid_ui_kit::type_scale::CAPTION;
use lucid_ui_kit::widgets::tooltip;

use super::copy_menu;
use super::cull::Cull;
use super::events::ChatEvent;
use super::images::ChatImage;
use super::judgment::JudgmentReport;
use super::steps::{RestoredTurn, restored_thinking_label, restored_tools_label};
use super::toolfail::ToolFailEntry;
use super::turn_end::Reasoning;
use super::views::answer::{Part, build_parts, parts_ui};
use super::views::common::{block_row, event_row, named};
use super::views::images::{Download, accept, card_title, decode_base64, images_ui};
use super::views::judgment::{TurnPhase, judgment_ui, parse_report};
use super::views::steps::{restored_ui, steps_ui};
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
    /// The name the call was announced with: it says which kind of tool it is.
    pub kind: String,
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
    /// What the call writes, if sent.
    pub code: Option<super::answer::ChipCode>,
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
            kind: name.to_owned(),
            detail: detail.to_owned(),
            ok: None,
            input,
            intent,
            elapsed_ms: None,
            code: None,
            offset: 0,
        }
    }

    /// What the step window calls it: a coarse kind reported later never replaces the first name
    /// (`relabel` in app.ts), only the chip shows it.
    #[must_use]
    pub fn label(&self) -> &str {
        if is_coarse(&self.name) {
            &self.kind
        } else {
            &self.name
        }
    }

    /// Lands a `tool-meta` report (app.ts): a coarse kind never replaces a real name, and a
    /// report without a result keeps the earlier one.
    fn report(&mut self, name: &str, ok: Option<bool>, elapsed_ms: Option<f64>) {
        if !is_coarse(name) || is_coarse(&self.name) {
            name.clone_into(&mut self.name);
        }
        self.ok = ok.or(self.ok);
        self.elapsed_ms = elapsed_ms.or(self.elapsed_ms);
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
    /// How long the turn took, once it ended.
    took_ms: Option<f64>,
    /// The settled answer's sections and chips, built once at settle.
    parts: Option<Vec<Part>>,
    /// The goal loop this turn shows (`goal/run.rs`).
    goal: Option<Box<super::goal::run::RunView>>,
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
        /// The images that went with it.
        images: Vec<SentImage>,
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
    /// What the agent did in a turn of a reopened session.
    Restored(RestoredSteps),
}

/// The recorded activity of one turn of a reopened session: its thinking, its calls and the ones that
/// failed, each collapsed (`steps_restore.ts`).
#[derive(Debug)]
pub struct RestoredSteps {
    thinking: String,
    /// The block over `thinking`; `None` without any.
    reasoning: Option<Reasoning>,
    /// The head of the step window; `None` when no call was made.
    head: Option<String>,
    tools: Vec<ToolStep>,
    fails: Vec<ToolFailEntry>,
    /// The pixels per point and the width the step window was measured at.
    measured: Option<(f32, f32)>,
}

impl RestoredSteps {
    fn new(turn: RestoredTurn) -> Self {
        Self {
            reasoning: restored_thinking_label(&turn).map(Reasoning::restored),
            head: restored_tools_label(&turn),
            tools: turn
                .tools
                .iter()
                .map(|t| ToolStep::new(None, &t.name, &t.detail, None, None))
                .collect(),
            thinking: turn.thinking,
            fails: turn.fails,
            measured: None,
        }
    }

    fn ui(&mut self, ui: &mut Ui, id: Id) {
        if let Some(reasoning) = &mut self.reasoning {
            ui.add_space(2.0);
            reasoning.ui(ui, &self.thinking, id);
        }
        ui.add_space(8.0);
        if let Some(head) = &self.head {
            let (tools, fails) = (&self.tools, &self.fails);
            restored_ui(ui, id.with("steps"), head, tools, fails, &mut self.measured);
            ui.add_space(2.0);
        }
    }
}

/// Numbers the conversations of a run.
static SERIAL: AtomicU64 = AtomicU64::new(0);

/// One image sent with a prompt. Its pixels are decoded once, the first time it is drawn.
pub struct SentImage {
    data_url: String,
    /// `None` until the first draw; `Some(None)` when it cannot be decoded.
    #[expect(clippy::option_option, reason = "not yet tried, or tried and failed")]
    texture: Option<Option<TextureHandle>>,
}

impl SentImage {
    pub(super) fn new(data_url: String) -> Self {
        Self {
            data_url,
            texture: None,
        }
    }
}

impl std::fmt::Debug for SentImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The data URL is the whole picture: its size is enough.
        f.debug_struct("SentImage")
            .field("bytes", &self.data_url.len())
            .finish_non_exhaustive()
    }
}

/// The conversation.
#[derive(Debug)]
pub struct Transcript {
    entries: Vec<Entry>,
    /// Index of the live assistant turn in `entries`.
    live: Option<usize>,
    /// A line above the first entry (the tail-page note).
    head_note: Option<String>,
    /// What the user's messages are signed with.
    asker: String,
    /// Something waits under the thread that is not one of its entries.
    pub(super) holds: bool,
    /// Tells this conversation from every other one drawn in the run. What the user folded is kept
    /// under it, so the next conversation starts with its own folds.
    serial: u64,
    cull: Cull,
}

impl Default for Transcript {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            live: None,
            head_note: None,
            asker: "You".to_owned(),
            holds: false,
            serial: SERIAL.fetch_add(1, Ordering::Relaxed),
            cull: Cull::default(),
        }
    }
}

impl Transcript {
    /// An empty conversation.
    pub fn new() -> Self {
        Self::default()
    }

    /// The number of this conversation in the run, for the ids of what is drawn in it.
    pub(super) fn serial(&self) -> u64 {
        self.serial
    }

    /// How many entries the last frame drew; the rest stood too far from the window.
    #[must_use]
    pub fn drawn(&self) -> usize {
        self.cull.drawn()
    }

    /// Every entry, oldest first.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// A turn is streaming.
    pub fn is_running(&self) -> bool {
        self.live.is_some()
    }

    /// Index in [`Transcript::entries`] of the streaming turn.
    pub fn live_index(&self) -> Option<usize> {
        self.live
    }

    /// Adds the user's prompt and opens the assistant turn that answers it.
    pub fn push_user(&mut self, text: impl Into<String>) {
        self.settle();
        let text = text.into();
        let doc = markdown::parse(&text);
        self.entries.push(Entry::User {
            text,
            doc,
            images: Vec::new(),
        });
        self.live = Some(self.entries.len());
        self.entries.push(Entry::Assistant(AssistantTurn {
            live: true,
            ..AssistantTurn::default()
        }));
    }

    /// Adds `line` as the user's message and opens the turn that shows a goal loop.
    pub(super) fn push_goal(&mut self, line: String) -> usize {
        self.push_user(line);
        let at = self.entries.len() - 1;
        if let Some(Entry::Assistant(t)) = self.entries.get_mut(at) {
            t.goal = Some(Box::default());
        }
        at
    }

    /// The goal loop of the turn at `entry`.
    pub(super) fn goal_mut(&mut self, entry: usize) -> Option<&mut super::goal::run::RunView> {
        match self.entries.get_mut(entry) {
            Some(Entry::Assistant(t)) => t.goal.as_deref_mut(),
            _ => None,
        }
    }

    /// Ends the turn at `entry`, if it is still the live one.
    pub(super) fn settle_at(&mut self, entry: usize) {
        if self.live == Some(entry) {
            self.settle();
        }
    }

    /// Shows the images of `data_urls` under the latest prompt.
    pub fn set_sent_images(&mut self, data_urls: impl IntoIterator<Item = String>) {
        let user = self.entries.iter_mut().rev().find_map(|e| match e {
            Entry::User { images, .. } => Some(images),
            _ => None,
        });
        if let Some(images) = user {
            images.extend(data_urls.into_iter().map(SentImage::new));
        }
    }

    /// Adds a settled message of a saved transcript; `role` is `user` or `assistant`.
    pub fn push_restored(&mut self, role: &str, text: &str) {
        self.entries.push(if role == "user" {
            Entry::User {
                text: text.to_owned(),
                doc: markdown::parse(text),
                images: Vec::new(),
            }
        } else {
            Entry::Assistant(AssistantTurn {
                text: text.to_owned(),
                parts: Some(build_parts(text, &[])),
                ..AssistantTurn::default()
            })
        });
    }

    /// Adds what the agent did in a turn of a saved transcript, under everything so far.
    pub fn push_restored_steps(&mut self, turn: RestoredTurn) {
        self.entries.push(Entry::Restored(RestoredSteps::new(turn)));
    }

    /// Signs the user's messages with `name` ("You" until the profile has one).
    pub fn set_asker(&mut self, name: &str) {
        name.clone_into(&mut self.asker);
    }

    /// The name that signs the user's messages.
    pub(super) fn asker(&self) -> &str {
        &self.asker
    }

    /// Says `note` above the first entry.
    pub fn set_head_note(&mut self, note: String) {
        self.head_note = Some(note);
    }

    /// The line above the first entry.
    pub fn head_note(&self) -> Option<&str> {
        self.head_note.as_deref()
    }

    /// Opens the live turn of an adopted stream and returns its index. Saved answers to the
    /// last prompt go: the turn's snapshot carries the whole answer (`priorTurnContext`). So does the
    /// restored activity of that turn, which the live turn stands for; older turns keep theirs.
    pub fn resume_live(&mut self) -> usize {
        self.settle();
        // Activity at the very end is the running turn's. When its prompt is not in the transcript yet,
        // the answer above belongs to the turn before.
        if !self.pop_restored_steps() {
            while matches!(self.entries.last(), Some(Entry::Assistant(_))) {
                self.entries.pop();
            }
            self.pop_restored_steps();
        }
        let at = self.entries.len();
        self.live = Some(at);
        self.entries.push(Entry::Assistant(AssistantTurn {
            live: true,
            ..AssistantTurn::default()
        }));
        at
    }

    /// Takes away restored activity that ends the thread; false when something else does.
    fn pop_restored_steps(&mut self) -> bool {
        let ends = matches!(self.entries.last(), Some(Entry::Restored(_)));
        if ends {
            self.entries.pop();
        }
        ends
    }

    /// Adds a notice after everything so far.
    pub fn push_notice(&mut self, notice: Notice) {
        self.entries.push(Entry::Notice(notice));
    }

    /// Adds a card of pictures after everything so far.
    pub(super) fn push_images(&mut self, title: String, images: Vec<ChatImage>) {
        self.entries.push(Entry::Images { title, images });
    }

    /// Ends the live turn, if any.
    pub fn settle(&mut self) {
        if let Some(Entry::Assistant(t)) = self.live.take().and_then(|i| self.entries.get_mut(i)) {
            t.live = false;
            t.parses += 1;
            t.parts = Some(build_parts(&t.text, &t.tools));
        }
    }

    /// Says how long the turn at `entry` took.
    pub fn set_took(&mut self, entry: usize, ms: f64) {
        if let Some(Entry::Assistant(t)) = self.entries.get_mut(entry) {
            t.took_ms = Some(ms);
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
                }
            }
            // A snapshot (every attach opens with one) carries the whole answer so far.
            ChatEvent::TurnSnapshot(raw) => {
                let text = serde_json::from_str::<serde_json::Value>(raw)
                    .ok()
                    .and_then(|v| v["snapshot"]["text"].as_str().map(str::to_owned));
                if let (Some(text), Some(turn)) = (text, self.live_turn())
                    && turn.text != text
                {
                    turn.set_text(text);
                }
            }
            ChatEvent::Thinking(t) => {
                if let Some(turn) = self.live_turn() {
                    turn.thinking.push_str(t);
                }
            }
            // Permission asks and no-response are cards (`approvals`, `turn_end`). A reconnecting
            // connection is only the HUD phase; a failed one also leaves its line here.
            ChatEvent::Connection { state, message } if state == "failed" => {
                self.push_notice(Notice::new(NoticeKind::Connection, message.clone()));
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
                code,
            } => {
                if let Some(turn) = self.live_turn() {
                    let mut step =
                        ToolStep::new(id.clone(), name, detail, input.clone(), intent.clone());
                    step.code.clone_from(code);
                    step.offset = turn.text.len();
                    turn.tools.push(step);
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
                    step.report(name, *ok, *elapsed_ms);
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
        self.ui_with(ui, now, &mut |_, _| {})
    }

    /// [`Transcript::ui`] with `hook` drawing around each assistant answer and at the tail.
    pub fn ui_with(
        &mut self,
        ui: &mut Ui,
        now: f64,
        hook: &mut dyn FnMut(&mut Ui, Slot<'_>),
    ) -> Option<Download> {
        // A first prompt held offline stands where the greeting would, laid out as a thread.
        if self.entries.is_empty() && !self.holds {
            super::hero::ui(ui, EMPTY_TITLE, EMPTY_DETAIL);
            return None;
        }
        let mut out = None;
        let l = look(ui.ctx());
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                lucid_ui_kit::clip::report_clip(ui);
                let click = copy_menu::right_click(ui);
                // The finished reply under the right click.
                let mut answer = None;
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                // `.thread`: centered, `max-width: min(1320px, 96vw)`, 22px at its sides.
                let all = ui.available_rect_before_wrap();
                let window = ui.ctx().content_rect().width();
                let width = all.width().min(THREAD_WIDTH).min(window * 0.96);
                let left = (all.center().x - width / 2.0).round();
                let column = Rect::from_min_max(
                    pos2(left + THREAD_PAD, all.top()),
                    pos2(left + width - THREAD_PAD, all.bottom()),
                );
                ui.scope_builder(UiBuilder::new().max_rect(column), |ui| {
                    ui.add_space(22.0);
                    if let Some(note) = &self.head_note {
                        ui.vertical_centered(|ui| {
                            ui.add_space(6.0);
                            CAPTION.spacing(0.22).line_label(ui, note, l.txt_4);
                            ui.add_space(10.0);
                        });
                        ui.add_space(THREAD_GAP);
                    }
                    let count = self.entries.len();
                    let serial = self.serial;
                    self.cull.begin(ui, count, ui.available_width());
                    // The last turn, and the running one when a prompt was steered into it.
                    let prompt = |e: &Entry| matches!(e, Entry::User { .. });
                    let last = self.entries.iter().rposition(prompt).unwrap_or(0);
                    let last = self.live.map_or(last, |live| live.min(last));
                    let mut first = true;
                    for i in 0..self.entries.len() {
                        let (before, rest) = self.entries.split_at_mut(i);
                        let Some((e, after)) = rest.split_first_mut() else {
                            break;
                        };
                        // A delegation is drawn inside the turn that started it.
                        if matches!(e, Entry::Delegation(_)) && in_a_turn(before) {
                            continue;
                        }
                        if !first {
                            ui.add_space(THREAD_GAP);
                        }
                        first = false;
                        let at = At {
                            i,
                            serial,
                            asker: &self.asker,
                        };
                        if i < last && self.cull.skip(ui, (i, at.id(i)), || words(e)) {
                            continue;
                        }
                        let top = ui.cursor().top();
                        let drawn = self.cull.draw(ui, (i, at.id(i)), |ui| {
                            entry_ui(ui, at, e, after, now, hook)
                        });
                        if drawn.is_some() {
                            out = drawn;
                        }
                        if let Entry::Assistant(t) = e
                            && !t.live
                            && click.is_some_and(|p| (top..ui.cursor().top()).contains(&p.y))
                        {
                            answer = Some(i);
                        }
                    }
                    hook(ui, Slot::Tail);
                    ui.add_space(8.0);
                });
                let answer = answer.and_then(|i| match self.entries.get(i) {
                    Some(Entry::Assistant(t)) => Some(t.text.trim()),
                    _ => None,
                });
                copy_menu::show(ui, click, answer);
                scroll_keys(ui);
            });
        out
    }
}

/// Whether an answer came since the last prompt.
fn in_a_turn(before: &[Entry]) -> bool {
    before
        .iter()
        .rev()
        .take_while(|e| !matches!(e, Entry::User { .. }))
        .any(|e| matches!(e, Entry::Assistant(_)))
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

/// Draws a parsed reply. A clicked link leaves as egui `OpenUrl`, which `ChatArea::ui` takes
/// back and routes through `AreaCtx::open_external`.
pub(super) fn prose(ui: &mut Ui, doc: &Doc, ends: Ends) {
    let pressed = prose::prose(ui, doc, ends);
    if let Some(url) = pressed.link {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
    if let Some(code) = pressed.code {
        ui.ctx().data_mut(|d| d.insert_temp(view_code_id(), code));
    }
}

/// Where [`prose`] leaves a pressed "View in IDE"; `ChatArea::ui` takes it back and raises it.
pub(super) fn view_code_id() -> Id {
    Id::unique("lucid-chat-view-code")
}

/// Where [`Transcript::ui_with`] calls its hook.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum Slot<'a> {
    /// Above the answer of the turn at this entry index.
    BeforeAnswer(usize, &'a AssistantTurn),
    /// Right under its text.
    AfterText(usize, &'a AssistantTurn),
    /// Under its text, delegations and windows.
    AfterAnswer(usize, &'a AssistantTurn),
    /// The top right of a finished reply, drawn in this rect: the hook draws its own buttons from
    /// the right edge and adds the width they take; Copy and Save go left of them.
    Actions(usize, &'a AssistantTurn, Rect, &'a Cell<f32>),
    /// Under the whole message, at the thread's own edge.
    AfterMessage(usize),
    /// After every entry.
    Tail,
}

/// An entry's words, for a screen reader while the entry is not drawn.
fn words(e: &Entry) -> String {
    match e {
        Entry::User { text, .. } => text.clone(),
        Entry::Assistant(t) => t
            .goal
            .as_ref()
            .map_or_else(|| t.text.clone(), |run| run.words()),
        Entry::Notice(n) => n.text.clone(),
        Entry::ToolFails(g) => {
            let lines: Vec<&str> = g.iter().map(|f| f.reason.as_str()).collect();
            lines.join("\n")
        }
        Entry::Images { title, .. } => title.clone(),
        Entry::Delegation(d) => d.title.clone(),
        Entry::Restored(r) => {
            let heads = r.reasoning.as_ref().map(Reasoning::head).into_iter();
            heads.chain(r.head.clone()).collect::<Vec<_>>().join("\n")
        }
    }
}

/// Which entry is drawn.
#[derive(Clone, Copy)]
struct At<'a> {
    i: usize,
    /// [`Transcript::serial`].
    serial: u64,
    asker: &'a str,
}

impl At<'_> {
    /// The id of entry `i` of this conversation.
    fn id(&self, i: usize) -> Id {
        Id::unique(("chat-entry", self.serial, i))
    }
}

fn entry_ui(
    ui: &mut Ui,
    at: At<'_>,
    e: &mut Entry,
    after: &mut [Entry],
    now: f64,
    hook: &mut dyn FnMut(&mut Ui, Slot<'_>),
) -> Option<Download> {
    let id = at.id(at.i);
    match e {
        Entry::User { text, doc, images } => {
            let row = ui.scope(|ui| {
                message(ui, Speaker::User, at.asker, |ui| {
                    prose(ui, doc, Ends::Trim);
                    sent_images_ui(ui, images);
                });
            });
            // Wider than the text by the two buttons, so they stand beside a short message and not on it.
            // No farther: the thread's right edge is where the staged prompts stand.
            let mut row = row.response.rect;
            row.max.x = (row.max.x + 68.0).min(ui.max_rect().right());
            return actions_ui(ui, id, row, 0.0, text);
        }
        Entry::Assistant(t) => {
            let heading = t.text.trim_start().starts_with('#');
            let row = ui.scope(|ui| {
                message(ui, Speaker::Agent, "LucidAgent", |ui| {
                    // In a narrow column the buttons at the top right would lie on a heading, so
                    // they get a line of their own.
                    if heading && ui.available_width() < NARROW_REPLY {
                        ui.add_space(ACTIONS_LINE);
                    }
                    turn_ui(ui, at, t, after, now, hook);
                });
            });
            // `.msg` is as wide as the thread, so three buttons stay clear of a short reply.
            let mut row = row.response.rect;
            row.max.x = row.max.x.max(ui.max_rect().right());
            // app.ts: a reply still streaming has nothing to copy yet.
            let out = (!t.live)
                .then(|| {
                    let taken = Cell::new(0.0);
                    hook(ui, Slot::Actions(at.i, t, row, &taken));
                    actions_ui(ui, id, row, taken.get(), &t.text)
                })
                .flatten();
            hook(ui, Slot::AfterMessage(at.i));
            return out;
        }
        Entry::Notice(n) => notice_ui(ui, n),
        Entry::ToolFails(g) => toolfail_ui(ui, id, g),
        Entry::Images { title, images } => return images_ui(ui, title, images),
        Entry::Delegation(d) => card_ui(ui, id, d, now),
        Entry::Restored(r) => r.ui(ui, id),
    }
    None
}

/// What the agent's text column holds, top to bottom: reasoning, answer, delegations, steps, judgments,
/// then what the area adds (questions, the status line, the run's footer).
fn turn_ui(
    ui: &mut Ui,
    at: At<'_>,
    t: &mut AssistantTurn,
    after: &mut [Entry],
    now: f64,
    hook: &mut dyn FnMut(&mut Ui, Slot<'_>),
) {
    let i = at.i;
    let id = at.id(i);
    hook(ui, Slot::BeforeAnswer(i, t));
    let phase = if t.live {
        TurnPhase::Live
    } else {
        TurnPhase::Settled
    };
    // APPA-270: chips between prose replace the activity window.
    let chips_between = t
        .parts
        .as_ref()
        .is_some_and(|p| super::views::answer::chips_between(p));
    if let Some(parts) = &t.parts {
        parts_ui(ui, id.with("parts"), parts);
    } else if !t.text.is_empty() {
        prose(ui, t.doc(), Ends::Trim);
    }
    if let Some(goal) = &mut t.goal {
        goal.ui(ui, id.with("goal"));
    }
    hook(ui, Slot::AfterText(i, t));
    // Each new card lands right under the text, so the newest is first.
    let cards = after
        .iter()
        .enumerate()
        .take_while(|(_, e)| !matches!(e, Entry::User { .. } | Entry::Assistant(_)));
    let mut cards: Vec<_> = cards
        .filter_map(|(n, e)| match e {
            Entry::Delegation(d) => Some((n, d)),
            _ => None,
        })
        .collect();
    cards.reverse();
    for (n, d) in cards {
        ui.add_space(8.0);
        card_ui(ui, at.id(i + 1 + n), d, now);
    }
    if !chips_between && !t.tools.is_empty() {
        ui.add_space(8.0);
        steps_ui(ui, id.with("steps"), &t.tools, phase, t.took_ms);
    }
    if !t.judgments.is_empty() {
        ui.add_space(8.0);
        judgment_ui(ui, id.with("judgment"), &t.judgments, phase);
    }
    hook(ui, Slot::AfterAnswer(i, t));
}

/// `PageUp`, `PageDown`, the arrows, Home, End and Space scroll the thread while nothing else holds the
/// keyboard (app.ts `initChatFollow`).
fn scroll_keys(ui: &Ui) {
    let ctx = ui.ctx();
    if ctx.memory(|m| m.focused().is_some() || m.top_modal_layer().is_some())
        || egui::Popup::is_any_open(ctx)
    {
        return;
    }
    let page = ui.clip_rect().height() * 0.875;
    let delta = ui.input_mut(|i| {
        let mut hit = |mods, key| i.consume_key(mods, key);
        let none = Modifiers::NONE;
        // Shift first: `consume_key` lets Shift through on a plain key.
        if hit(Modifiers::SHIFT, Key::Space) || hit(none, Key::PageUp) {
            Some(page)
        } else if hit(none, Key::Space) || hit(none, Key::PageDown) {
            Some(-page)
        } else if hit(none, Key::ArrowUp) {
            Some(40.0)
        } else if hit(none, Key::ArrowDown) {
            Some(-40.0)
        } else if hit(none, Key::Home) {
            Some(1e7)
        } else if hit(none, Key::End) {
            Some(-1e7)
        } else {
            None
        }
    });
    if let Some(y) = delta {
        ui.scroll_with_delta(vec2(0.0, y));
    }
}

/// Under this text width a reply that opens with a heading starts below its action buttons.
const NARROW_REPLY: f32 = 560.0;
/// The buttons' height.
const ACTIONS_LINE: f32 = 27.0;

/// `.msg-actions`: Copy markdown and Save as .md at the message's top right, seen while the pointer
/// is over the message or one of them has the focus; `taken` of the right edge is another's.
/// Returns a pressed Save.
fn actions_ui(ui: &mut Ui, id: Id, row: Rect, taken: f32, markdown: &str) -> Option<Download> {
    const SIZE: f32 = 27.0;
    const GAP: f32 = 6.0;
    let md = markdown.trim();
    if md.is_empty() {
        return None;
    }
    let l = look(ui.ctx());
    let at = |from_right: f32| {
        Rect::from_min_size(
            pos2(row.right() - taken - from_right, row.top() - 3.0),
            Vec2::splat(SIZE),
        )
    };
    let (copy, save) = (at(2.0 * SIZE + GAP), at(SIZE));
    let copy_r = ui.interact(copy, id.with("msg-copy"), Sense::click());
    let save_r = ui.interact(save, id.with("msg-save"), Sense::click());
    named(&copy_r, Role::Button, "Copy markdown");
    named(&save_r, Role::Button, "Save as .md");
    let shown = ui.rect_contains_pointer(row) || copy_r.has_focus() || save_r.has_focus();
    let done = id.with("msg-copied");
    let now = ui.input(|i| i.time);
    let copied = ui
        .data(|d| d.get_temp::<f64>(done))
        .is_some_and(|t| now - t < 1.2);
    if shown {
        let paint = |r: &egui::Response, rect: Rect, icon: &str, ink: Option<Color32>| {
            let hot = r.hovered() || r.has_focus();
            let (fill, edge, text) = if hot {
                (l.bg_3, l.line_strong, l.txt)
            } else {
                (l.bg_2, l.line, l.txt_2)
            };
            let p = ui.painter();
            p.rect(
                rect,
                7.0,
                fill,
                Stroke::new(1.0, ink.unwrap_or(edge)),
                StrokeKind::Inside,
            );
            let glyph = Rect::from_center_size(rect.center(), Vec2::splat(13.0));
            paint_icon(p, glyph, icon, ink.unwrap_or(text));
        };
        if copied {
            paint(&copy_r, copy, "check", Some(l.green));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(200));
        } else {
            paint(&copy_r, copy, "copy", None);
        }
        paint(&save_r, save, "download", None);
    }
    if tooltip(
        copy_r.on_hover_cursor(CursorIcon::PointingHand),
        "Copy markdown",
    )
    .clicked()
    {
        ui.ctx().copy_text(md.to_owned());
        ui.data_mut(|d| d.insert_temp(done, now));
    }
    tooltip(
        save_r.on_hover_cursor(CursorIcon::PointingHand),
        "Save as .md",
    )
    .clicked()
    .then(|| Download::markdown("lucid-reply.md", md))
}

/// `.msg-imgs`: the images that went with a prompt, at most 260 px on a side.
pub(super) fn sent_images_ui(ui: &mut Ui, images: &mut [SentImage]) {
    const SIDE: f32 = 260.0;
    if images.is_empty() {
        return;
    }
    let l = look(ui.ctx());
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(8.0);
        for (n, image) in images.iter_mut().enumerate() {
            let texture = image.texture.get_or_insert_with(|| {
                let picture = decode(&image.data_url)?;
                Some(ui.ctx().load_texture(
                    format!("sent-image-{n}"),
                    picture,
                    TextureOptions::LINEAR,
                ))
            });
            let Some(texture) = texture else {
                CAPTION.line_label(ui, "attached image (cannot be shown)", l.txt_3);
                continue;
            };
            let size = texture.resolution_vec2();
            let size = size * (SIDE / size.x.max(size.y)).min(1.0);
            let r = ui.add(
                egui::Image::new((texture.id(), size))
                    .corner_radius(8)
                    .alt_text("attached image"),
            );
            ui.painter()
                .rect_stroke(r.rect, 8.0, Stroke::new(1.0, l.line), StrokeKind::Inside);
        }
    });
}

/// The pixels of an image data URL, shrunk to what 260 px on a 2x screen can show.
fn decode(data_url: &str) -> Option<ColorImage> {
    let parsed = super::images::parse_image_data_url(data_url)?;
    let mut picture = image::load_from_memory(&decode_base64(parsed.base64)?).ok()?;
    if picture.width() > 520 || picture.height() > 520 {
        picture = picture.thumbnail(520, 520);
    }
    let rgba = picture.into_rgba8();
    let size = [rgba.width(), rgba.height()].map(|n| usize::try_from(n).unwrap_or_default());
    Some(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

/// A line of the thread that is not a message.
fn notice_ui(ui: &mut Ui, n: &Notice) {
    let icon = match n.kind {
        NoticeKind::Blocked => {
            let rest = n.text.strip_prefix("Blocked ").unwrap_or(&n.text);
            let (tool, why) = rest.split_once(" \u{b7} ").unwrap_or((rest, ""));
            block_row(ui, tool, why, &n.text);
            return;
        }
        NoticeKind::Note => "send",
        NoticeKind::ToolFailed => "toolbox",
        _ => "info",
    };
    event_row(ui, icon, &n.text, None);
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
            provider_status: None,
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
            provider_status: None,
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
        t.apply(
            &ChatEvent::parse(r#"{"type":"connection","state":"failed","message":"Gone"}"#)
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
        assert_eq!(texts, ["Blocked bash \u{b7} secret in args", "Gone"]);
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
    fn coarse_report_keeps_real_name_and_result() {
        let mut t = Transcript::new();
        t.push_user("x");
        for line in [
            r#"{"type":"tool","id":"c1","name":"other","detail":"q","code":{"path":"a","content":"x\ny"}}"#,
            r#"{"type":"tool-meta","id":"c1","name":"knowledge_search","ok":true}"#,
            r#"{"type":"tool-meta","id":"c1","name":"other"}"#,
        ] {
            t.apply(&ChatEvent::parse(line).unwrap());
        }
        let Some(Entry::Assistant(turn)) = t.entries().last() else {
            panic!("no turn");
        };
        let step = &turn.tools()[0];
        assert_eq!(step.name, "knowledge_search");
        assert_eq!(step.ok, Some(true));
        assert!(step.code.as_ref().is_some_and(|c| c.content.is_some()));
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
