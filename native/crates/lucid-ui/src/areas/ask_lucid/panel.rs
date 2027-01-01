// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Ask Lucid panel body (`createAskLucid` in `desktop/renderer/ask_lucid_panel.ts`): header
//! and status line, the welcome with its fixed questions, the conversation, the "Brief me" chip
//! and the composer. The shell owns where it sits (`dock.rs` geometry); this draws into the `Ui`
//! it is given.

use std::sync::Arc;
use std::time::Duration;

use egui::{
    Align, Button, CentralPanel, Color32, Frame, Key, Layout, Margin, Modifiers, Panel, RichText,
    ScrollArea, TextEdit, TextWrapMode, Ui, vec2,
};
use lucid_ui_kit::markdown::{self, Doc};
use lucid_ui_kit::widgets::tip_text::tip_value;
use lucid_ui_kit::widgets::{button, clipboard_menu, keep_clear, one_line_label, tooltip};

use super::attach::{self, Attach, Picker, Sent};
use super::cards::{self, Cards};
use super::recs::{Asked, Picked, Recs, WelcomeItem, welcome_items};
use super::screen::Captured;
use super::wire::{
    ASK_PATH, ASK_SUGGESTIONS, Ask, BRIEF_QUESTION, COULD_NOT_REACH, Phase, Reply, Role, Turn,
    bare_model, parse_answer, phase_line, request_body, seen_line, wait_clock,
};
use crate::areas::{Area, AreaCtx, AreaId, EngineStream, StreamCall, StreamItem};
use crate::shell::AtRisk;

/// The header's status line when nothing is happening (`stateLine("idle")`).
// Screen context is not sent yet, so "your screen" is left out until it is (review #965).
pub const IDLE_LINE: &str = "A side conversation. He can see your fleet.";
/// The welcome's description, word for word.
pub const WELCOME_TEXT: &str = "A side conversation that does not interrupt your session. Lucid can see every fleet agent and what it last did, your recent sessions, the Fleet Orbit and the knowledge graph. He can propose things, and nothing changes until you confirm it.";
/// How long "Answered" or "Something went wrong" stays before the idle line returns (s).
const FLASH_S: f64 = 1.6;
/// How long a Copy button reads "Copied" (s).
const COPIED_S: f64 = 1.4;
/// Width of the "Ask" button.
const ASK_W: f32 = 56.0;
/// How often the waiting line's timer ticks (`setInterval(.., 500)`).
const TICK: Duration = Duration::from_millis(500);
/// The line left in the conversation by Stop.
const STOPPED_NOTE: &str = "Stopped.";

/// The header state (`MiniState`).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Status {
    Idle,
    Working,
    /// Answered at this time.
    Done(f64),
    /// Failed at this time.
    Error(f64),
}

#[derive(Debug)]
enum Entry {
    User(String, Sent),
    /// A small line in the conversation (`al-meta`): attachment notes, no-picture notes.
    Note(String),
    Lucid {
        markdown: String,
        doc: Doc,
        meta: String,
        copied_at: Option<f64>,
    },
    Error(String),
    /// Action cards under the answer before.
    Cards(Cards),
}

#[derive(Debug)]
struct Pending {
    /// The answer's NDJSON lines; dropping it ends this question's read and nothing else.
    /// `None` while the screen is being read.
    stream: Option<EngineStream>,
    /// The question's JSON until it is posted.
    body: String,
    asked_at: f64,
    sent: Sent,
}

/// The Ask Lucid side conversation.
#[derive(Debug)]
pub struct AskLucid {
    turns: Vec<Turn>,
    log: Vec<Entry>,
    input: String,
    pending: Option<Pending>,
    status: Status,
    /// The live waiting line (`phaseLine`), also the status line while working.
    phase: String,
    /// The model the phases named, without its provider prefix.
    model: String,
    shown: bool,
    unread: bool,
    close_requested: bool,
    attach: Attach,
    recs: Recs,
    /// The dock window around the panel (`window.rs`).
    pub(super) window: super::window::DockWindow,
    /// Reads the screen that goes with a question.
    screen: super::screen::ScreenReader,
    /// Kept from the last draw: [`Area::background`] gets no `egui` to ask for a repaint.
    egui: Option<egui::Context>,
}

impl Default for AskLucid {
    fn default() -> Self {
        Self::new()
    }
}

impl AskLucid {
    /// An empty panel, shown, with the welcome.
    pub fn new() -> Self {
        Self {
            egui: None,
            screen: super::screen::ScreenReader::default(),
            turns: Vec::new(),
            log: Vec::new(),
            input: String::new(),
            pending: None,
            status: Status::Idle,
            phase: String::new(),
            model: String::new(),
            shown: true,
            unread: false,
            close_requested: false,
            attach: Attach::default(),
            recs: Recs::default(),
            window: super::window::DockWindow::default(),
        }
    }

    /// The suggestions: the shell feeds them the screen (surfaces, preview, trail, features).
    pub fn recs_mut(&mut self) -> &mut Recs {
        &mut self.recs
    }

    /// The panel came up: clears the unread flag and reads fresh suggestions.
    pub fn open(&mut self) {
        if !self.shown {
            self.recs.refresh();
        }
        self.shown = true;
        self.window.focus_pending = true;
        self.unread = false;
    }

    /// The panel was hidden; an answer that lands now sets the unread flag.
    pub fn close(&mut self) {
        if self.shown {
            self.recs.settle();
        }
        self.shown = false;
    }

    /// Whether the panel is shown (as far as it was told by [`Self::open`] and [`Self::close`]).
    pub fn is_open(&self) -> bool {
        self.shown
    }

    /// An answer landed while the panel was hidden (the pill's unread dot).
    pub fn is_unread(&self) -> bool {
        self.unread
    }

    /// A question is out (the pill's working state).
    pub fn is_working(&self) -> bool {
        self.pending.is_some()
    }

    /// Takes the user's Escape inside the panel: the shell closes its dock when this is true.
    pub fn take_close_request(&mut self) -> bool {
        std::mem::take(&mut self.close_requested)
    }

    /// The header's status line at time `now` (egui seconds).
    fn status_line(&self, now: f64) -> &str {
        match self.status {
            Status::Working => &self.phase,
            Status::Done(t) if now - t < FLASH_S => "Answered",
            Status::Error(t) if now - t < FLASH_S => "Something went wrong",
            _ => IDLE_LINE,
        }
    }

    /// Posts `raw` (`send` in the TS). Blank input or a question already out does nothing.
    /// `by` says whether a suggestion asked it (the TS `fromRec`).
    fn send(&mut self, raw: &str, ask: Ask, by: Asked, ctx: &AreaCtx<'_>, now: f64) {
        // Images or files alone are a question too.
        let text = attach::question_text(raw, self.attach.image_count(), self.attach.file_count());
        if text.is_empty() || self.pending.is_some() {
            return;
        }
        if self.attach.pending() > 0 {
            self.log.push(Entry::Note(attach::STILL_STAGING.to_owned()));
            return;
        }
        // The files stay on the bar (as sending) until Lucid answers.
        let sent = self.attach.take_for_send();
        self.open();
        self.recs.asked(by);
        self.input.clear();
        self.log.push(Entry::User(text.clone(), sent.clone()));
        self.status = Status::Working;
        self.model.clear();
        self.phase = phase_line("reading", "");
        let body = request_body(&text, &self.turns, ask);
        self.turns.push(Turn {
            role: Role::User,
            text,
        });
        // The screen is read at the moment of asking, so "this" means what the user sees now:
        // the question goes out once this frame's text and picture are in.
        self.pending = Some(Pending {
            stream: None,
            body,
            asked_at: now,
            sent,
        });
        match &self.egui {
            Some(egui) => {
                self.screen.arm(egui, ctx.prefs(), now);
            }
            None => self.post(ctx, &Captured::default(), now),
        }
    }

    /// Sends the question that waits for the screen, once it has been read.
    pub(super) fn poll_screen(&mut self, ctx: &AreaCtx<'_>, now: f64) {
        if self.pending.as_ref().is_none_or(|p| p.stream.is_some()) {
            return;
        }
        let Some(egui) = &self.egui else { return };
        match self.screen.take(egui, now) {
            Some(captured) => self.post(ctx, &captured, now),
            None => egui.request_repaint_after(TICK),
        }
    }

    fn post(&mut self, ctx: &AreaCtx<'_>, captured: &Captured, now: f64) {
        let Some(p) = &mut self.pending else { return };
        let body = p
            .sent
            .add_to_body(captured.add_to_body(std::mem::take(&mut p.body)));
        p.stream = Some(ctx.engine().stream(StreamCall::Lines {
            path: ASK_PATH.to_owned(),
            body,
        }));
        // A reply that came back before `stream` returned lands this frame.
        self.poll(now);
    }

    /// Where Ask Lucid is drawn: left out of what Lucid reads, painted over in the picture.
    pub(super) fn set_screen_own(&self, rect: egui::Rect) {
        self.screen.set_own(rect);
    }

    /// The header figure's state at `now` (ASK-013).
    pub(super) fn figure(&self, now: f64) -> super::window::Figure {
        use super::window::Figure;
        match self.status {
            Status::Idle => Figure::Idle,
            Status::Working => Figure::Working,
            Status::Done(t) => Figure::Done.flash(t, now),
            Status::Error(t) => Figure::Error.flash(t, now),
        }
    }

    /// Lands the replies that must not wait for the panel to be drawn: confirmed card actions
    /// run on, and the engine's copy of a file removed during its scan is dropped. True while
    /// replies are still out.
    pub(super) fn poll_hidden(&mut self, ctx: &AreaCtx<'_>) -> bool {
        self.attach.poll(ctx);
        let mut busy = self.attach.busy();
        for e in &mut self.log {
            if let Entry::Cards(c) = e {
                c.poll(ctx);
                busy |= c.is_working();
            }
        }
        busy
    }

    /// Lands what arrived since the last frame: phase lines as they come, then the reply.
    pub(super) fn poll(&mut self, now: f64) {
        let Some(p) = &self.pending else { return };
        let Some(stream) = &p.stream else { return };
        for item in stream.poll() {
            match item {
                StreamItem::Line(line) => {
                    let answer = parse_answer(&line);
                    for ph in &answer.phases {
                        self.on_phase(ph);
                    }
                    if answer.reply.is_some() {
                        return self.settle(answer.reply, now);
                    }
                }
                // quirk: every failed call reads as "could not be reached", as the bridge's `catch` returns null.
                StreamItem::End(_) => return self.settle(None, now),
                StreamItem::Event(_) | StreamItem::Stopped(_) => {}
            }
        }
    }

    /// Stops waiting for the question that is out. The chat turn is not touched.
    fn stop(&mut self) {
        let Some(p) = self.pending.take() else { return };
        if let Some(egui) = &self.egui {
            self.screen.cancel(egui);
        }
        self.turns.pop(); // never answered, so not history
        self.attach.unanswered(p.sent);
        self.log.push(Entry::Note(STOPPED_NOTE.to_owned()));
        self.status = Status::Idle;
    }

    /// Ends the question that is out with `reply`; `None` when none came.
    fn settle(&mut self, reply: Option<Reply>, now: f64) {
        let sent = self.pending.take().map(|p| p.sent).unwrap_or_default();
        let answered = reply.as_ref().is_some_and(|r| r.answer().is_some());
        // Each card keeps the images of the question it answers, for edit_image.
        let images: Vec<Arc<str>> = sent
            .images
            .iter()
            .map(|i| Arc::clone(&i.data_url))
            .collect();
        // Unanswered: the files are ready again and the images come back to retry.
        if answered {
            self.attach.answered(&sent);
        } else {
            self.attach.unanswered(sent);
        }
        match reply {
            Some(r) if r.answer().is_some() => {
                let text = r.answer().unwrap_or_default().to_owned();
                // ponytail: the app names models through its picker (`modelName`); no picker here yet, so the id as sent.
                let meta = seen_line(&r);
                self.turns.push(Turn {
                    role: Role::Lucid,
                    text: text.clone(),
                });
                self.add_lucid(text, meta);
                if let Some(c) = Cards::new(&r, images) {
                    self.log.push(Entry::Cards(c));
                }
                for note in [
                    attach::shot_skip_line(r.picture.as_deref()),
                    attach::attached_line(r.attached.as_deref()),
                ] {
                    if !note.is_empty() {
                        self.log.push(Entry::Note(note.to_owned()));
                    }
                }
                // After the picture and images notes, as the TS appends it.
                let dropped = cards::dropped_line(r.actions_dropped);
                if !dropped.is_empty() {
                    self.log.push(Entry::Note(dropped));
                }
                self.recs.answered(&r.followups);
                self.status = Status::Done(now);
            }
            r => {
                self.turns.pop(); // a question that was never answered is not history
                // quirk: `r?.error ?? ..`: an empty error string shows as an empty bubble.
                let msg = r
                    .and_then(|r| r.error)
                    .unwrap_or_else(|| COULD_NOT_REACH.to_owned());
                self.log.push(Entry::Error(msg));
                self.status = Status::Error(now);
            }
        }
    }

    fn on_phase(&mut self, ph: &Phase) {
        if let Some(id) = &ph.model {
            bare_model(id).clone_into(&mut self.model);
        }
        self.phase = phase_line(&ph.phase, &self.model);
    }

    fn add_lucid(&mut self, markdown: String, meta: String) {
        self.log.push(Entry::Lucid {
            doc: markdown::parse(&markdown),
            markdown,
            meta,
            copied_at: None,
        });
        if !self.shown {
            self.unread = true;
        }
    }

    /// Draws the panel into `ui`, filling it.
    pub fn show(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let now = ui.input(|i| i.time);
        self.egui.get_or_insert_with(|| ui.ctx().clone());
        self.screen.attach(ui.ctx());
        self.screen.set_own(ui.max_rect());
        if let Some(surfaces) = super::screen::rec_surfaces(ui.ctx()) {
            self.recs.surfaces = surfaces;
        }
        self.poll_screen(ctx, now);
        self.poll(now);
        self.attach.poll(ctx);
        self.recs.tick(ui, ctx, now);
        let pal = ctx.palette();
        let color = |t: &str, fallback: Color32| pal.color(t).unwrap_or(fallback);
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let input_id = ui.scope_id().with("ask-lucid-input");

        // Escape with focus inside the panel closes it (app.ts keydown on `.ald`). egui drops
        // focus on Escape before this runs, so the input's focus is the one remembered from the
        // last frame.
        let had_focus_id = input_id.with("had-focus");
        let had_focus = ui.data(|d| d.get_temp::<bool>(had_focus_id).unwrap_or_default());
        if had_focus
            && !self.attach.menu_open()
            && !self.attach.path_focused()
            // His right-click menu takes it first.
            && !egui::Popup::is_any_open(ui.ctx())
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.close();
            self.close_requested = true;
        }

        let head = Panel::top("ask-lucid-head")
            .frame(Frame::new().inner_margin(Margin::symmetric(0, 6)))
            .show(ui, |ui| {
                let line = self.status_line(now).to_owned();
                let figure = self.figure(now);
                let share = match self.status {
                    Status::Done(t) | Status::Error(t) => super::window::flash_share(t, now),
                    Status::Idle | Status::Working => 0.0,
                };
                super::window::head(self, ui, now, (figure, share), |ui| {
                    ui.add(
                        egui::Label::new(RichText::new("Ask Lucid").strong().size(16.0)).extend(),
                    );
                    ui.add(egui::Label::new(&line).wrap());
                });
            });
        keep_clear(ui.ctx(), head.response.rect);

        // (question, kind, asked by a suggestion)
        let red = color("red-txt", ui.visuals().error_fg_color);
        let mut to_send = self.composer_ui(ui, ctx, input_id, red);

        CentralPanel::no_frame().show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("ask-lucid-log")
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.add_space(4.0);
                    if let Some(w) = self.log_ui(ui, ctx, now, &color) {
                        to_send = Some(match w.rec {
                            Some(r) => {
                                self.recs.used(&r);
                                (r.question, Ask::Question, Asked::Rec)
                            }
                            None => (w.text, Ask::Question, Asked::Own),
                        });
                    }
                });
        });

        // The panel draws inside the dock window, so its rect is the dock's drop zone.
        self.attach.mount(ctx);
        self.attach.input(ui, ctx, ui.max_rect(), input_id);
        let notes = self.attach.take_notes();
        self.log.extend(notes.into_iter().map(Entry::Note));
        if let Some((text, ask, by)) = to_send {
            self.send(&text, ask, by, ctx, now);
        }
        // Any focused widget inside the panel counts, as `closest(".ald")` does (chip, Copy, Ask).
        let area = ui.max_rect();
        let focused = ui
            .memory(egui::Memory::focused)
            .and_then(|id| ui.ctx().read_response(id))
            .is_some_and(|r| area.contains_rect(r.rect));
        ui.data_mut(|d| d.insert_temp(had_focus_id, focused));
        self.schedule_repaint(ui, now);
    }

    /// The quick row (Brief me, suggestions) and the composer; returns what to send.
    fn composer_ui(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        input_id: egui::Id,
        red: Color32,
    ) -> Option<(String, Ask, Asked)> {
        let mut to_send = None;
        let busy = self.pending.is_some();
        Panel::bottom("ask-lucid-composer")
            .frame(Frame::new().inner_margin(Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    let brief = tooltip(
                        button(ui, "Brief me"),
                        "What needs you, what is running, what finished, and what Lucid would do next",
                    );
                    if brief.clicked() {
                        to_send = Some((BRIEF_QUESTION.to_owned(), Ask::Brief, Asked::Own));
                    }
                    if let Some(Picked::Rec(r)) = self.recs.chips_ui(ui, busy, red) {
                        to_send = Some((r.question, Ask::Question, Asked::Rec));
                    }
                });
                self.attach.tray_ui(ui, ctx);
                // Back to the input after a pick, as the old app does.
                if self.attach.picker_ui(ui, ctx) == Picker::Added {
                    self.window.focus_pending = true;
                }
                // The input, then "Ask" at its right.
                ui.horizontal(|ui| {
                    // Enter sends, Shift+Enter is a newline (IME composition never sends Key
                    // events). The key is taken before the input sees it (no newline), and the
                    // text is read after the input applied this frame's typing.
                    let focused = ui.memory(|m| m.has_focus(input_id));
                    if focused {
                        self.attach.shortcut(ui, ctx);
                    }
                    self.attach.plus_ui(ui, ctx);
                    let enter = focused
                        && ui.input_mut(|i| {
                            // Any Enter without Shift sends, Ctrl/Cmd/Alt included (Electron).
                            let m = i.modifiers;
                            !m.shift && i.consume_key(m, Key::Enter)
                        });
                    let w = ui.available_width() - ASK_W - ui.spacing().item_spacing.x;
                    ScrollArea::vertical()
                        .id_salt("ask-lucid-input-scroll")
                        .max_height(160.0)
                        .show(ui, |ui| {
                            let mut resp = ui.add(
                                TextEdit::multiline(&mut self.input)
                                    .id(input_id)
                                    .hint_text("Ask Lucid anything")
                                    .desired_rows(1)
                                    .desired_width(w)
                                    .min_size(vec2(w, 38.0)),
                            );
                            clipboard_menu(&mut resp, &mut self.input);
                            ui.ctx()
                                .accesskit_node_builder(resp.id, |n| n.set_label("Ask Lucid"));
                            // The policy is asked again whenever the input takes focus.
                            if resp.gained_focus() {
                                self.attach.ask_policy(ctx);
                            }
                            // Electron focuses the field each time the panel is shown.
                            // Not in the unseen first pass of a new window: nothing keeps the
                            // focus there.
                            if !ui.is_sizing_pass()
                                && std::mem::take(&mut self.window.focus_pending)
                            {
                                resp.request_focus();
                            }
                        });
                    if enter {
                        to_send = Some((self.input.clone(), Ask::Question, Asked::Own));
                    }
                    let ask = ui.add_enabled(!busy, Button::new("Ask").min_size(vec2(ASK_W, 38.0)));
                    if ask.clicked() {
                        to_send = Some((self.input.clone(), Ask::Question, Asked::Own));
                    }
                });
            });
        to_send
    }

    /// The conversation; returns a welcome question the user picked.
    fn log_ui(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        now: f64,
        color: &dyn Fn(&str, Color32) -> Color32,
    ) -> Option<WelcomeItem> {
        let mut picked = None;
        let bubble = |fill: Color32| {
            Frame::new()
                .fill(fill)
                .corner_radius(10.0)
                .inner_margin(Margin::same(10))
        };
        // Notes sit under the welcome, as `attachNote` appends them after it.
        if self.log.iter().all(|e| matches!(e, Entry::Note(_))) && self.pending.is_none() {
            ui.label(RichText::new("Ask Lucid").strong().size(15.0));
            ui.label(WELCOME_TEXT);
            ui.horizontal_wrapped(|ui| {
                for w in welcome_items(self.recs.shown(), &ASK_SUGGESTIONS) {
                    // Keyed by the question (as the chips): a set replaced mid-click hits nothing.
                    let b = ui
                        .push_id(&w.text, |ui| {
                            ui.add(
                                Button::new(w.text.as_str())
                                    .wrap_mode(TextWrapMode::Truncate)
                                    .min_size(vec2(0.0, 28.0)),
                            )
                        })
                        .inner;
                    if tooltip(b, &tip_value(&w.text, None)).clicked() {
                        picked = Some(w);
                    }
                }
            });
        }
        let bg_user = color("bg-3", ui.visuals().faint_bg_color);
        let bg_lucid = color("bg-2", ui.visuals().extreme_bg_color);
        let red = color("red-txt", ui.visuals().error_fg_color);
        let mut notes = Vec::new();
        for e in &mut self.log {
            match e {
                Entry::Cards(c) => notes.extend(c.ui(ui, ctx, now)),
                Entry::User(t, sent) => {
                    bubble(bg_user).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        attach::sent_images_ui(ui, sent);
                        ui.label(t.as_str());
                        attach::sent_files_ui(ui, sent);
                    });
                }
                Entry::Note(t) => {
                    ui.label(RichText::new(t.as_str()).small().weak());
                }
                Entry::Lucid {
                    markdown,
                    doc,
                    meta,
                    copied_at,
                } => {
                    bubble(bg_lucid).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        // A refused URL is not opened.
                        if let Some(url) = markdown::show_links(ui, doc) {
                            let _ = ctx.open_external(&url);
                        }
                        let copied = copied_at.is_some_and(|at| now - at < COPIED_S);
                        let label = if copied { "Copied" } else { "Copy" };
                        if tooltip(button(ui, label), "Copy this answer").clicked() {
                            // ponytail: egui's clipboard cannot report a refusal, so no "Copy blocked".
                            ui.ctx().copy_text(markdown.clone());
                            *copied_at = Some(now);
                        }
                    });
                    if !meta.is_empty() {
                        ui.label(RichText::new(meta.as_str()).small().weak());
                    }
                }
                Entry::Error(t) => {
                    Frame::new()
                        .stroke((1.0, red))
                        .corner_radius(10.0)
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new(t.as_str()).color(red));
                        });
                }
            }
        }
        for n in notes {
            self.turns.push(Turn {
                role: Role::Lucid,
                text: n.clone(),
            });
            self.add_lucid(n, String::new());
        }
        self.waiting_ui(ui, now);
        picked
    }

    /// The waiting line under the question that is out: the timer, the phase and Stop.
    fn waiting_ui(&mut self, ui: &mut Ui, now: f64) {
        let mut stop = false;
        if let Some(p) = &self.pending {
            // Laid out from the right: Stop takes its room first, so a long phase truncates
            // instead of pushing it out, and the labels center on its height.
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    stop = tooltip(button(ui, "Stop"), "Stop waiting for this answer").clicked();
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.label(RichText::new("...").weak());
                        ui.label(RichText::new(wait_clock((now - p.asked_at) * 1000.0)).weak());
                        one_line_label(ui, &self.phase);
                    });
                });
            });
        }
        if stop {
            self.stop();
        }
    }

    fn schedule_repaint(&self, ui: &Ui, now: f64) {
        let cards_busy = self
            .log
            .iter()
            .any(|e| matches!(e, Entry::Cards(c) if c.is_working()));
        let mut next: Option<f64> = (self.pending.is_some() || self.attach.busy() || cards_busy)
            .then(|| TICK.as_secs_f64());
        let mut wake = |left: f64| {
            if left > 0.0 {
                next = Some(next.map_or(left, |n| n.min(left)));
            }
        };
        // Files are read on threads of their own: keep drawing until they land.
        if self.attach.is_reading() {
            wake(0.05);
        }
        if let Status::Done(t) | Status::Error(t) = self.status {
            wake(t + FLASH_S - now);
        }
        for e in &self.log {
            if let Entry::Lucid {
                copied_at: Some(at),
                ..
            } = e
            {
                wake(at + COPIED_S - now);
            }
        }
        if let Some(s) = next {
            ui.ctx().request_repaint_after(Duration::from_secs_f64(s));
        }
    }
}

impl Area for AskLucid {
    fn id(&self) -> AreaId {
        AreaId::AskLucid
    }

    fn at_risk(&self) -> Vec<AtRisk> {
        let unsent = !self.input.trim().is_empty() || self.attach.unsent();
        unsent.then_some(AtRisk::AskLucid).into_iter().collect()
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.egui.get_or_insert_with(|| ui.ctx().clone());
        super::window::show(self, ui, ctx);
    }

    fn floating_rect(&mut self, window: egui::Rect, ctx: &AreaCtx<'_>) -> Option<egui::Rect> {
        Some(super::window::float_rect(self, window, ctx))
    }

    fn floating_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> bool {
        self.egui.get_or_insert_with(|| ui.ctx().clone());
        super::window::float(self, ui, ctx)
    }

    fn background(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(egui) = self.egui.clone() {
            let now = egui.input(|i| i.time);
            super::window::drop_float(self, egui.cumulative_pass_nr());
            self.poll_screen(ctx, now);
            // Sampled whether or not the panel is shown (`followScreenForLucid`).
            if let Some(surfaces) = super::screen::rec_surfaces(&egui) {
                self.recs.surfaces = surfaces;
                if let Some(wait) = self.recs.sample(now) {
                    egui.request_repaint_after(Duration::from_secs_f64(wait));
                }
            }
        }
        if self.poll_hidden(ctx)
            && let Some(egui) = &self.egui
        {
            egui.request_repaint_after(TICK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_flash_reverts_after_1_6_s() {
        let mut p = AskLucid::new();
        assert_eq!(p.status_line(0.0), IDLE_LINE);
        p.status = Status::Done(10.0);
        assert_eq!(p.status_line(11.5), "Answered");
        assert_eq!(p.status_line(11.7), IDLE_LINE);
        p.status = Status::Error(10.0);
        assert_eq!(p.status_line(11.0), "Something went wrong");
        assert_eq!(p.status_line(12.0), IDLE_LINE);
    }

    #[test]
    fn phases_name_the_bare_model() {
        let mut p = AskLucid::new();
        p.on_phase(&Phase {
            phase: "asking".to_owned(),
            model: Some("anthropic/claude-haiku-4-5".to_owned()),
        });
        assert_eq!(p.phase, "Asking claude-haiku-4-5");
        p.on_phase(&Phase {
            phase: "writing".to_owned(),
            model: None,
        });
        assert_eq!(p.phase, "claude-haiku-4-5 is writing");
    }
}
