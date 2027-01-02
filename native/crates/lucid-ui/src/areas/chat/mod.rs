// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `chat` area: transcript and main composer. Porting notes: `PORTING.md` here.

pub mod agent_browser;
pub mod answer;
pub mod approvals;
mod cards;
pub mod composer;
mod copy_menu;
mod cull;
pub mod events;
pub(crate) mod goal;
#[cfg(test)]
mod held_tests;
mod hero;
pub mod hud;
pub mod images;
mod jsnum;
pub mod judgment;
pub(in crate::areas) mod links;
mod media_player;
mod omp_needed;
pub(crate) mod parts;
pub mod queue;
mod report;
mod session;
pub mod stall;
pub mod steps;
pub mod stop_guard;
pub mod subagent;
pub mod timeline;
pub mod timeline_model;
pub mod toolfail;
mod tools;
pub mod transcript;
pub mod turn_end;
pub mod views;
pub mod voice;

use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use egui::{Key, OutputCommand, Ui, vec2};
use lucid_api::{ImageInput, SendPrompt};

use super::providers::PromptSent;
use lucid_ui_kit::look::{look, reduced_motion};
use lucid_ui_kit::markdown::prose::PROSE;
use lucid_ui_kit::paint::alpha;
use lucid_ui_kit::parts::thread::THREAD_GAP;
use lucid_ui_kit::type_scale::CAPTION;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, one_line_label};
use serde_json::Value as Json;

use self::approvals::{Answer, Approvals, RADAR_URL};
use self::composer::attach_menu::PlusMenuConfig;
use self::composer::slash::Prepared;
use self::composer::{Composer, ComposerAction, ComposerOpts};
use self::events::ChatEvent;
use self::hud::{Hud, HudAction, STATUS_ASK};
use self::queue::{
    EditRefusal, PushCtx, PushKeep, PushRefusalCode, QueueEntry, QueueMode, QueuedItem,
    edit_queued, next_hold, push_recovery,
};
use self::report::Report;
use self::stall::{SlowPending, SnapshotView, StreamJoin, slow_toast_copy, snapshot_phase_label};
use self::stop_guard::{StopClick, StopIntent, stop_click_intent};
use self::subagent::delegation_settled;
use self::timeline::TimelineDock;
use self::transcript::{Notice, NoticeKind, Slot, Transcript};
use self::turn_end::{
    BACK_IN_COMPOSER, CONNECTION_LOST, MAY_STILL_RUN, NOT_SENT_BUSY, Reasoning, SEND_REFUSED_BUSY,
};
use self::views::images::{Dest, Download, downloads_dir, save};
use self::views::queue::{QueueAct, stack_ui};
use self::views::subagent::{RunView, parse_runs};
use super::context_meter::share_usage;
use super::jobs::recovery::machine::Trigger;
use super::jobs::recovery::{Outcome, RunOpts};
use super::{
    Area, AreaCtx, AreaId, EngineCall, EngineError, EngineStream, RecoveryEvent, ShellEvent,
    StreamCall, StreamItem,
};
use crate::shell::AtRisk;
use composer::attachments::Attachment;
use composer::kinds::StagedAttachment;

/// Status checks after a refused send, one a second.
const RECHECKS: u32 = 60;

/// What an engine reply lands in the area's inbox.
#[derive(Debug)]
enum Incoming {
    /// `/api/chat/status` for Reconnect.
    ReconnectStatus(Result<String, String>),
    /// `/api/chat/status` after a refused send: whether the engine is idle.
    RecoveryChecked(bool),
    /// `/api/interject` answered.
    Interject(Result<String, String>),
    /// The transcript page of an opened session, by request number.
    Page(u64, Option<String>),
    /// `/api/chat/status` after that page.
    OpenStatus(u64, Option<String>),
    /// `/api/session/busy` after the old window closed.
    Back(Option<String>),
    /// A `/api/subagents` poll answered.
    Runs(Vec<RunView>),
    /// A Steer (`/api/interject`) was refused; the text, its old stack slot and the engine's reason.
    /// It ends with how often the session had changed when it was pushed.
    SteerRefused(String, usize, PushRefusalCode, String, u64),
    /// A Steer landed.
    Steered(String),
    /// The name in the user's profile.
    Asker(String),
}

/// How often delegation cards poll their runs (app.ts `setInterval(..., 2500)`).
const RUNS_POLL_MS: f64 = 2_500.0;

impl Incoming {
    /// Answers about a prompt, not about the turn: they count after Stop or a newer send.
    fn outlives_turn(&self) -> bool {
        matches!(
            self,
            Self::Steered(_)
                | Self::SteerRefused(..)
                | Self::RecoveryChecked(_)
                | Self::Page(..)
                | Self::Back(_)
                | Self::Asker(_)
        )
    }
}

/// Inbox items tagged with the send they belong to; [`ChatArea::drain`] drops older ones.
type Inbox = Arc<Mutex<VecDeque<(u64, Incoming)>>>;

/// What stays free for the thread over a full approvals dock.
const THREAD_LEFT: f32 = 40.0;

/// Per-turn views around an assistant answer.
#[derive(Debug)]
struct TurnView {
    hud: Hud,
    reasoning: Reasoning,
    /// What replaces or follows a reply that failed.
    card: Option<cards::Card>,
    notes: Vec<String>,
    /// Replaces the empty answer of a turn that was never sent.
    end_text: Option<String>,
    /// The report offered under the settled turn, and what it is about.
    report: Report,
    run: String,
    failures: Vec<report::Failure>,
    agents: usize,
    /// The model that answered.
    model: String,
}

impl TurnView {
    fn new(hud: Hud) -> Self {
        Self {
            hud,
            reasoning: Reasoning::default(),
            card: None,
            notes: Vec::new(),
            end_text: None,
            report: Report::default(),
            run: format!("run-{:.0}", epoch_ms()),
            failures: Vec::new(),
            agents: 0,
            model: String::new(),
        }
    }
}

/// What a guest's prompt is known by: its words, or with none, its first picture.
fn guest_key(text: &str, pictures: &[Attachment]) -> String {
    match pictures.first() {
        Some(first) if text.trim().is_empty() => {
            let mut h = std::hash::DefaultHasher::new();
            std::hash::Hash::hash(&first.data_url, &mut h);
            format!("picture:{:016x}", std::hash::Hasher::finish(&h))
        }
        _ => text.trim().to_owned(),
    }
}

/// The egui id of the message box.
pub(crate) fn message_box() -> egui::Id {
    egui::Id::unique(ComposerOpts::default().id_salt)
}

/// The conversation area.
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent per-turn flags (snapshot, rejoin, loss, Stop, run edge, slow toast)"
)]
pub struct ChatArea {
    /// The slices of the conversation (`parts/mod.rs`). A new slice goes there, not here.
    parts: Vec<Box<dyn parts::ChatPart>>,
    /// A part's hook runs: the list is out of the area (`each_part`).
    parts_out: bool,
    /// The thread started over inside a part's hook: the parts hear of it once that round ends.
    reset_pending: bool,
    transcript: Transcript,
    composer: Composer,
    inbox: Inbox,
    /// Bumped on every Send and Stop; replies tagged with an older value are stale.
    seq: u64,
    /// The latest turn's stream. It outlives its read, because Stop goes through it.
    stream: Option<EngineStream>,
    /// The files sent with that turn, until the engine took or refused them.
    sent_files: Vec<StagedAttachment>,
    /// Images sent with that turn, until the engine took them or they are given back.
    sent_images: Vec<Attachment>,
    turn_id: Option<String>,
    turns: HashMap<usize, TurnView>,
    cards: cards::Cards,
    approvals: Approvals,
    /// The turn-reconnect banner (`#turnReconnect`).
    banner: Option<String>,
    /// A recovery run serves the live turn view: the banner is held (`active.deferred`).
    recovering: bool,
    saw_snapshot: bool,
    rejoined: bool,
    /// The stream already said why it was lost.
    lost: bool,
    /// Stop was pressed and the engine has not answered it yet.
    stopping: bool,
    last_prompt: String,
    /// That prompt's turn carried pictures or files.
    last_files: cards::Files,
    last_author: cards::Author,
    /// The share is stopping: no guest's prompt that waits runs.
    guests_held: bool,
    /// Prompts guests wrote and who did, so one that goes out again is still theirs
    /// (app.ts `guestPrompts`). Edited by the user, it is the user's. The oldest go first.
    guests: VecDeque<(String, String)>,
    /// A prompt the engine refused, with its pictures and files, until a status check gives it back.
    refused: Option<QueueEntry>,
    /// When to ask `/api/chat/status` again for [`Self::refused`].
    recheck_at: Option<f64>,
    rechecks: u32,
    /// The latest turn ended for real (app.ts `terminal`): only then does a staged prompt run.
    turn_done: bool,
    /// The Timeline dock; its open state lives here.
    timeline: TimelineDock,
    /// Prompts staged while a turn runs, in run order.
    staged: Vec<QueueEntry>,
    /// The prompt sent mid-turn whose hold-or-push chooser is open (`#queueChooser`).
    chooser: Option<String>,
    /// The composer takes focus at its next draw (the chooser was canceled).
    focus_composer: bool,
    /// The size of the queue and the height of what stands under it, last frame.
    queue: egui::Vec2,
    under_queue: f32,
    /// The user pressed Stop: staged prompts wait until they send again.
    stop_holds: bool,
    /// The engine's goal loop is still read, and its turn is not in the thread.
    loop_unshown: bool,
    /// Staged prompts that only Send now runs: from before the session changed, one whose wait the
    /// user stopped, a guest's after the share ended.
    from_before: Vec<QueueEntry>,
    /// Prompts the old window handed over: they were staged for the session Main is on, which this
    /// window opens next.
    came_along: Vec<QueueEntry>,
    /// How often the session on screen changed.
    moves: u64,
    /// A turn ran at the last composer draw.
    was_running: bool,
    /// The staged prompts that were sent before the engine was up, oldest first.
    waits_for_engine: Vec<QueueEntry>,
    /// The height of what the last frame drew under the docked approvals.
    under_dock: f32,
    /// When the button last turned from Send to Stop, ms on the egui clock.
    stop_shown_at: f64,
    /// When the pointer last went down, ms on the egui clock.
    pressed_at: Option<f64>,
    /// The slow-provider toast showed this turn.
    slow_toasted: bool,
    /// When delegation runs were last polled, ms on the egui clock.
    runs_polled_at: f64,
    /// Where Download saves; `None` resolves the user's Downloads folder.
    downloads: Option<PathBuf>,
    /// The item an Update pulled out sat before this one; re-staging keeps its place.
    restage_before: Option<QueueEntry>,
    /// When the latest turn ended, epoch ms; arms the delegation settle check.
    turn_ended_at: Option<f64>,
    /// Keeps omp while prompts are staged.
    keep_omp: omp_needed::KeepOmp,
    /// The session opened from the list.
    opened: session::Opened,
    /// The model the last turn ran on.
    model: String,
    /// The profile was asked for the name that signs the user's messages.
    asked_name: bool,
}

impl Default for ChatArea {
    fn default() -> Self {
        Self {
            parts: parts::all(),
            parts_out: false,
            reset_pending: false,
            transcript: Transcript::new(),
            composer: Composer::new(
                ComposerOpts::default()
                    .with_attachments(PlusMenuConfig::full())
                    .with_slash(),
            ),
            inbox: Arc::default(),
            seq: 0,
            stream: None,
            sent_files: Vec::new(),
            sent_images: Vec::new(),
            turn_id: None,
            turns: HashMap::new(),
            cards: cards::Cards::default(),
            approvals: Approvals::default(),
            banner: None,
            recovering: false,
            saw_snapshot: false,
            rejoined: false,
            lost: false,
            stopping: false,
            last_prompt: String::new(),
            last_files: cards::Files::None,
            last_author: cards::Author::User,
            guests_held: false,
            guests: VecDeque::new(),
            refused: None,
            recheck_at: None,
            rechecks: 0,
            turn_done: false,
            timeline: TimelineDock::default(),
            staged: Vec::new(),
            chooser: None,
            focus_composer: false,
            queue: egui::Vec2::ZERO,
            under_queue: 0.0,
            stop_holds: false,
            loop_unshown: false,
            from_before: Vec::new(),
            came_along: Vec::new(),
            moves: 0,
            was_running: false,
            waits_for_engine: Vec::new(),
            under_dock: 120.0,
            stop_shown_at: 0.0,
            pressed_at: None,
            slow_toasted: false,
            runs_polled_at: f64::NEG_INFINITY,
            downloads: None,
            restage_before: None,
            turn_ended_at: None,
            keep_omp: omp_needed::KeepOmp::default(),
            opened: session::Opened::default(),
            model: String::new(),
            asked_name: false,
        }
    }
}

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(ChatArea::default())
}

/// Now, epoch ms.
fn epoch_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

fn push(inbox: &Inbox, seq: u64, items: impl IntoIterator<Item = Incoming>) {
    inbox
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .extend(items.into_iter().map(|i| (seq, i)));
}

/// The error's own message, as app.ts shows `error.message` (no "engine call failed" prefix).
fn err_text(e: EngineError) -> String {
    match e {
        EngineError::Failed(why) => why,
        other => other.to_string(),
    }
}

fn failure_notice(e: &EngineError) -> Notice {
    Notice::new(
        NoticeKind::Error,
        format!("Could not reach the engine: {e}."),
    )
}

/// Whether a `/api/chat/status` reply says no turn runs. An unreadable reply does not.
pub(super) fn is_idle(body: &str) -> bool {
    serde_json::from_str::<Json>(body)
        .is_ok_and(|v| v.get("data").is_some() && v["data"]["running"].as_bool() != Some(true))
}

/// The `data` of a `/api/chat/status` reply, when it names `turn_id` (`canAdoptTurn`).
fn can_adopt(body: &str, turn_id: &str) -> bool {
    serde_json::from_str::<Json>(body)
        .ok()
        .and_then(|v| v["data"]["turnId"].as_str().map(|t| t == turn_id))
        .unwrap_or(false)
}

/// The toast of a quarantined call (app.ts `onBlock`); a tool that only failed raises none.
fn tell_quarantined(e: &ChatEvent, ctx: &AreaCtx<'_>) {
    let ChatEvent::Block {
        tool,
        reason,
        severity,
        findings,
        quarantined,
        ..
    } = e
    else {
        return;
    };
    if *quarantined == Some(false) {
        return;
    }
    let mut meta = format!("tool={tool} \u{b7} severity={severity}");
    if !findings.is_empty() {
        let _ = write!(meta, " \u{b7} {findings}");
    }
    let mut t = ToastOpts::new("Tool call quarantined", format!("{reason}."));
    t.meta = Some(meta);
    ctx.toast(t);
}

/// A snapshot's fields the HUD reads: `startedAt`, `running`, `sessionId`, `pending`.
fn snapshot_fields(raw: &str) -> Option<(f64, bool, Option<String>, Vec<SlowPending>)> {
    let v: Json = serde_json::from_str(raw).ok()?;
    let s = v.get("snapshot")?;
    let pending = s["pending"]
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .map(|p| SlowPending {
            label: p["label"].as_str().unwrap_or_default().to_owned(),
            elapsed_ms: p["elapsedMs"].as_f64().unwrap_or(0.0),
        })
        .collect();
    Some((
        s["startedAt"].as_f64()?,
        s["running"].as_bool().unwrap_or(false),
        s["sessionId"].as_str().map(str::to_owned),
        pending,
    ))
}

impl ChatArea {
    fn call(
        &self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        map: fn(Result<String, EngineError>) -> Vec<Incoming>,
    ) {
        let (inbox, seq) = (Arc::clone(&self.inbox), self.seq);
        ctx.engine()
            .call(call, Box::new(move |reply| push(&inbox, seq, map(reply))));
    }

    /// Applies what the turn's stream delivered since the last frame.
    fn drain_stream(&mut self, ctx: &AreaCtx<'_>, now: f64) {
        let items = self
            .stream
            .as_ref()
            .map(EngineStream::poll)
            .unwrap_or_default();
        for item in items {
            match item {
                StreamItem::Event(e) => {
                    let e = e.into();
                    self.on_event(&e, ctx, now);
                    Self::tell_left_out(&e, ctx);
                    self.each_part(|p, chat| p.on_turn_event(chat, &e, ctx, now));
                }
                StreamItem::End(r) => self.on_end(r, ctx, now),
                StreamItem::Stopped(r) => self.on_stopped(r, ctx, now),
                // The chat opens turn streams only.
                StreamItem::Line(_) => {}
            }
        }
    }

    /// The read ended. A turn still live then ended without a terminal event (app.ts `run`).
    fn on_end(&mut self, r: Result<(), EngineError>, ctx: &AreaCtx<'_>, now: f64) {
        // Stop ends the read at once; the engine's answer to it decides.
        if self.stopping || !self.transcript.is_running() {
            self.settle_files(false);
            return;
        }
        match r {
            // With no engine the prompt never left, so the turn ends.
            Err(e @ EngineError::NotStarted) if !self.rejoined => {
                self.transcript.push_notice(failure_notice(&e));
                self.finish_turn(ctx, now);
                // A restore may replace the thread: the prompt returns to the composer.
                let unsent = self.take_unsent();
                self.give_back(unsent);
                return;
            }
            Err(e) if !self.lost => self.transcript.push_notice(failure_notice(&e)),
            _ => {}
        }
        self.settle_files(false);
        self.hold_turn(now);
    }

    /// The engine answered Stop.
    fn on_stopped(&mut self, r: Result<(), EngineError>, ctx: &AreaCtx<'_>, now: f64) {
        self.stopping = false;
        match r {
            Ok(()) => {
                ctx.recovery_moved_on();
                self.recovering = false;
                // Anything after the confirmed cancel belongs to the stopped turn.
                self.seq += 1;
                self.stream = None;
                self.settle_files(false);
                self.finish_turn(ctx, now);
            }
            Err(e) if self.transcript.is_running() => {
                self.hold_turn(now);
                self.banner = Some(format!(
                    "Stop was not confirmed: {}. Reconnect or try Stop again.",
                    err_text(e)
                ));
            }
            Err(_) => {}
        }
    }

    /// The sent files leave the bar once the engine took the turn (its snapshot); a refused or
    /// failed send puts them back, ready. Only the first call counts (app.ts `settleFiles`).
    #[expect(clippy::fn_params_excessive_bools, reason = "the TS `accepted` flag")]
    fn settle_files(&mut self, accepted: bool) {
        if accepted {
            self.sent_images.clear();
        }
        let sent = std::mem::take(&mut self.sent_files);
        let ids: Vec<String> = sent.into_iter().map(|f| f.id).collect();
        self.composer.tray_mut().settle(&ids, accepted);
    }

    /// The prompt just sent, which the engine did not take, with its pictures and files: they leave
    /// the bar.
    fn take_unsent(&mut self) -> QueueEntry {
        let files = self.sent_files.clone();
        let images = std::mem::take(&mut self.sent_images);
        self.settle_files(true);
        next_turn(self.last_prompt.clone(), images, files)
    }

    fn drain(&mut self, ctx: &AreaCtx<'_>, now: f64) {
        self.drain_stream(ctx, now);
        for t in self.approvals.land() {
            ctx.toast(t);
        }
        let items: Vec<_> = self
            .inbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .collect();
        for (seq, item) in items {
            if seq != self.seq && !item.outlives_turn() {
                continue;
            }
            match item {
                Incoming::ReconnectStatus(r) => {
                    let id = self.turn_id.clone().unwrap_or_default();
                    match r {
                        Ok(body) if can_adopt(&body, &id) => self.attach(ctx),
                        Ok(_) => {
                            self.banner = Some("Unable to reconnect: The original turn is no longer available; Stop to release this composer".to_owned());
                        }
                        Err(e) => {
                            self.banner = Some(format!("Unable to reconnect: {e}"));
                            // The engine did not answer: find out why.
                            ctx.recovery_trigger(
                                Trigger::ConnectionFailed,
                                RunOpts {
                                    waiting: false,
                                    can_retry: true,
                                },
                            );
                        }
                    }
                }
                Incoming::RecoveryChecked(idle) => self.on_recovery_checked(idle, now),
                Incoming::Page(ask, body) => self.on_page(ask, body, ctx),
                Incoming::OpenStatus(ask, body) => self.on_open_status(ask, body, ctx, now),
                Incoming::Back(body) => self.on_back(body, ctx),
                Incoming::Interject(r) => self.on_interject(r, ctx),
                Incoming::Asker(name) => self.transcript.set_asker(&name),
                Incoming::Runs(runs) => self.transcript.set_runs(&runs),
                Incoming::Steered(text) => self.transcript.push_notice(Notice::new(
                    NoticeKind::Note,
                    format!("Pushed mid-turn: {text}"),
                )),
                Incoming::SteerRefused(text, at, _, _, moves) if moves != self.moves => {
                    restage(&mut self.staged, at, text);
                    let at = at.min(self.staged.len() - 1);
                    self.from_before.push(Arc::clone(&self.staged[at]));
                    ctx.toast(
                        ToastOpts::new(
                            "Push not delivered",
                            "The session changed. Your note is staged; press Send now to run it here.",
                        )
                        .tone(ToastTone::Warn),
                    );
                }
                Incoming::SteerRefused(text, at, code, reason, _) => {
                    self.steer_refused(text, at, code, &reason, ctx, now);
                }
            }
        }
        self.tick_cards(ctx, now);
    }

    /// The engine moved Main to another folder and restarted it (`adoptWorkspace`,
    /// `seedThread`): the thread, its turns and their usage start over. Typed and staged prompts
    /// stay; staged ones wait for the next turn the user sends.
    fn reset(&mut self) {
        self.seq += 1;
        self.stream = None;
        self.settle_files(false);
        self.composer.resume();
        self.drop_cards();
        self.transcript = Transcript::new();
        self.asked_name = false;
        self.turns.clear();
        self.approvals = Approvals::default();
        self.banner = None;
        self.turn_id = None;
        self.saw_snapshot = false;
        self.rejoined = false;
        self.lost = false;
        self.stopping = false;
        self.return_refused();
        self.cancel_chooser();
        self.recheck_at = None;
        self.rechecks = 0;
        self.turn_done = false;
        self.was_running = false;
        self.slow_toasted = false;
        self.turn_ended_at = None;
    }

    fn live_view(&mut self) -> Option<&mut TurnView> {
        let i = self.transcript.live_index()?;
        self.turns.get_mut(&i)
    }

    /// A note chip on the newest turn (app.ts `addNoteChip`).
    fn add_note(&mut self, text: String) {
        let last = self
            .transcript
            .live_index()
            .or_else(|| self.turns.keys().max().copied());
        if let Some(v) = last.and_then(|i| self.turns.get_mut(&i)) {
            v.notes.push(text);
        }
    }

    /// The session goes on, and the window says which part of LUCID it has not.
    fn tell_left_out(e: &ChatEvent, ctx: &AreaCtx<'_>) {
        let ChatEvent::ExtensionLeftOut(name) = e else {
            return;
        };
        ctx.toast(
            ToastOpts::new(
                "A part of LUCID did not load",
                format!(
                    "Not available in this session: {name}. Everything that protects the session is. Reinstall LUCID to repair it."
                ),
            )
            .tone(ToastTone::Warn)
            .timeout(15_000.0),
        );
    }

    /// The live turn asks: a card.
    fn on_ask(&mut self, raw: &str, options: &[events::PermOption], live: Option<usize>) {
        if let Some(i) = live {
            self.approvals.add(raw, i, options.to_vec());
        }
    }

    /// An ask was answered in another window that shows this turn: its card goes (app.ts
    /// `permission-resolved`).
    fn on_resolved(&mut self, id: &str, now: f64) {
        if self.approvals.resolved(id)
            && let Some(v) = self.live_view()
        {
            v.hud.set_phase("", now);
        }
    }

    fn on_event(&mut self, e: &ChatEvent, ctx: &AreaCtx<'_>, now: f64) {
        let live = self.transcript.live_index();
        if let Some(id) = e.turn_id() {
            self.turn_id = Some(id);
        }
        share_usage(e, ctx);
        if self.ended_by_error(e, ctx, now) {
            return;
        }
        match e {
            ChatEvent::TurnSnapshot(raw) => {
                self.settle_files(true);
                self.on_snapshot(raw, now);
            }
            ChatEvent::Connection { state, .. } => {
                // The next snapshot arrives on the re-attach stream.
                self.rejoined = true;
                self.lost = state == "failed";
                let trigger = if self.lost {
                    Trigger::ConnectionFailed
                } else {
                    Trigger::Reconnecting
                };
                ctx.recovery_trigger(
                    trigger,
                    RunOpts {
                        waiting: true,
                        can_retry: true,
                    },
                );
            }
            ChatEvent::Permission { options, raw, .. } => self.on_ask(raw, options, live),
            ChatEvent::PermissionResolved { id } => self.on_resolved(id, now),
            ChatEvent::Health { .. } => {
                if let Some(n) = turn_end::health_note(e) {
                    self.add_note(n);
                }
            }
            ChatEvent::Note(text) if !text.is_empty() => self.add_note(text.clone()),
            ChatEvent::Returned(text) => {
                let unsent = self.take_unsent();
                self.put_back(unsent);
                self.add_note(text.clone());
            }
            ChatEvent::NoResponse { .. } => self.on_no_response(e, ctx, now),
            ChatEvent::Token(_) => {
                if let Some(v) = self.live_view() {
                    let ms = v.hud.elapsed_ms(now);
                    v.reasoning.finish(Some(ms));
                }
            }
            ChatEvent::Block { .. } => tell_quarantined(e, ctx),
            ChatEvent::Slow { waited_ms, pending } if !self.slow_toasted => {
                // stall_notice.ts: the once-per-turn toast; Stop is the way out.
                self.slow_toasted = true;
                let pending: Vec<SlowPending> = pending
                    .iter()
                    .map(|p| SlowPending {
                        label: p.label.clone(),
                        elapsed_ms: p.elapsed_ms,
                    })
                    .collect();
                let c = slow_toast_copy(*waited_ms, &pending);
                ctx.toast(ToastOpts::new(c.title, c.desc).tone(ToastTone::Info));
            }
            _ => {}
        }
        self.note_run(e);
        if let Some(v) = self.live_view() {
            v.hud.apply(e, now);
        }
        let terminal = e.is_terminal();
        self.transcript.apply(e);
        if terminal && let Some(i) = live {
            self.turn_done = true;
            self.finish_view(i, ctx, now);
            self.on_done_card(i, e, ctx, now);
        }
    }

    /// The two errors that end the turn at once. Any other one leaves its status unknown.
    fn ended_by_error(&mut self, e: &ChatEvent, ctx: &AreaCtx<'_>, now: f64) -> bool {
        match e {
            // The session did not start: nothing runs, and the card says why.
            ChatEvent::Error(why) if turn_end::did_not_start(why) => {
                let live = self.transcript.live_index();
                self.turn_done = true;
                self.finish_turn(ctx, now);
                if let Some(v) = live.and_then(|i| self.turns.get_mut(&i)) {
                    v.card = Some(cards::Card::refused(why));
                    v.hud.set_phase("Not started", now);
                }
                true
            }
            // Before any snapshot: the engine refused the send.
            ChatEvent::Error(why) if !self.saw_snapshot => {
                if why == SEND_REFUSED_BUSY {
                    self.refused_send(ctx, now);
                } else {
                    self.not_sent(format!("Not sent: {why}"), ctx, now);
                }
                true
            }
            _ => false,
        }
    }

    /// Keeps what the turn's report tells: failed calls, delegations, the model.
    fn note_run(&mut self, e: &ChatEvent) {
        if let ChatEvent::Done { model: Some(m), .. } = e {
            self.model.clone_from(m);
        }
        let Some(v) = self.live_view() else { return };
        match e {
            ChatEvent::Block {
                tool,
                reason,
                command,
                quarantined: Some(false),
                ..
            } => v.failures.push(report::Failure {
                tool: tool.clone(),
                reason: reason.clone(),
                command: command.clone(),
            }),
            ChatEvent::Subagent { .. } => v.agents += 1,
            _ => {}
        }
    }

    fn on_snapshot(&mut self, raw: &str, now: f64) {
        self.saw_snapshot = true;
        // A rejoin replays what still waits; older open cards were answered or dropped.
        if self.rejoined
            && let Some(i) = self.transcript.live_index()
        {
            self.approvals.drop_open(i);
        }
        let join = if self.rejoined {
            StreamJoin::Rejoined
        } else {
            StreamJoin::Fresh
        };
        let fields = snapshot_fields(raw);
        if let Some((_, _, Some(session), _)) = &fields {
            self.opened.id = Some(session.clone());
        }
        if let (Some((started, running, session, pending)), Some(v)) = (fields, self.live_view()) {
            let at = epoch_ms();
            v.hud.restart_from(at - started, now);
            let snap = SnapshotView {
                running,
                session_id: session.as_deref(),
                started_at: started,
                pending: &pending,
            };
            let phase = snapshot_phase_label(&snap, join, v.hud.phase(), at);
            v.hud.set_phase(phase, now);
            v.hud.set_pending(pending);
        }
    }

    /// app.ts `finishHud` for the turn at entry `i`.
    fn finish_view(&mut self, i: usize, ctx: &AreaCtx<'_>, now: f64) {
        ctx.raise(ShellEvent::TurnEnded);
        if let Some(v) = self.turns.get_mut(&i) {
            let ms = v.hud.elapsed_ms(now);
            v.hud.finish(now);
            v.reasoning.finish(Some(ms));
            v.model.clone_from(&self.model);
            self.transcript.set_took(i, ms);
        }
        for a in self.approvals.finalize(i) {
            respond(ctx, a);
        }
        self.banner = None;
    }

    /// Settles the live turn (a confirmed Stop, a refused or failed send).
    fn finish_turn(&mut self, ctx: &AreaCtx<'_>, now: f64) {
        if let Some(i) = self.transcript.live_index() {
            self.finish_view(i, ctx, now);
        }
        self.transcript.settle();
    }

    /// The engine refused the send (another turn was running): say so, check the engine, give
    /// the prompt back (app.ts `refused` + masterRecoveryHooks).
    fn refused_send(&mut self, ctx: &AreaCtx<'_>, now: f64) {
        if !self.not_sent(NOT_SENT_BUSY.to_owned(), ctx, now) {
            return;
        }
        // The user's next send is the retry.
        ctx.recovery_trigger(
            Trigger::SendAlreadyRunning,
            RunOpts {
                waiting: false,
                can_retry: false,
            },
        );
    }

    /// Ends the live turn as not sent, with `why` as its answer; Send pauses until the prompt is back.
    fn not_sent(&mut self, why: String, ctx: &AreaCtx<'_>, now: f64) -> bool {
        let Some(i) = self.transcript.live_index() else {
            return false;
        };
        self.finish_turn(ctx, now);
        if let Some(v) = self.turns.get_mut(&i) {
            v.end_text = Some(why);
            v.hud.set_phase("Not sent", now);
        }
        self.composer.pause();
        self.refused = Some(self.take_unsent());
        self.rechecks = 0;
        self.check_status(ctx);
        true
    }

    fn check_status(&self, ctx: &AreaCtx<'_>) {
        self.call(ctx, EngineCall::get("/api/chat/status"), |r| {
            vec![Incoming::RecoveryChecked(r.is_ok_and(|b| is_idle(&b)))]
        });
    }

    /// Gives a refused prompt back once the engine is idle (or after [`RECHECKS`] tries);
    /// Send stays paused until then.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the status reply's one flag"
    )]
    fn on_recovery_checked(&mut self, idle: bool, now: f64) {
        if !idle && self.rechecks < RECHECKS {
            self.rechecks += 1;
            self.recheck_at = Some(now + 1.0);
            return;
        }
        self.hold_send();
        self.return_refused();
    }

    /// Gives back the refused prompt still held, if any: the thread is about to change.
    fn return_refused(&mut self) {
        if let Some(prompt) = self.refused.take() {
            self.give_back(prompt);
        }
    }

    /// Returns a prompt that was not sent, and says so when it is back in the composer.
    fn give_back(&mut self, prompt: QueueEntry) {
        match self.put_back(prompt) {
            None => self.add_note(BACK_IN_COMPOSER.to_owned()),
            Some(q) if self.last_author == cards::Author::GuestGone => self.from_before.push(q),
            Some(_) => {}
        }
    }

    /// Puts a prompt that did not go out back whole: into the composer, or before the other staged
    /// ones when that holds a newer draft. The staged one, if it went there.
    fn put_back(&mut self, q: QueueEntry) -> Option<QueueEntry> {
        if self.composer.has_draft() {
            self.staged.insert(0, Arc::clone(&q));
            return Some(q);
        }
        self.composer.put_back_images(q.atts.clone());
        self.composer.tray_mut().restore(&q.files);
        self.composer.set_text(q.text.clone());
        None
    }

    /// The stream is gone but the turn may still run: keep it live (Stop, Reconnect).
    fn hold_turn(&mut self, now: f64) {
        if let Some(v) = self.live_view() {
            v.hud.set_phase(CONNECTION_LOST, now);
        }
        self.banner = Some(MAY_STILL_RUN.to_owned());
    }

    /// Adopts the running turn again after its stream was lost. The stream itself re-attaches
    /// after a drop; this is Reconnect, once it gave up.
    fn attach(&mut self, ctx: &AreaCtx<'_>) {
        self.rejoined = true;
        self.lost = false;
        self.stopping = false;
        self.stream = Some(ctx.engine().stream(StreamCall::Attach {
            turn_id: self.turn_id.clone(),
        }));
    }

    fn reconnect(&mut self, ctx: &AreaCtx<'_>) {
        self.banner = None;
        if self.turn_id.is_some() {
            self.call(ctx, EngineCall::get("/api/chat/status"), |r| {
                vec![Incoming::ReconnectStatus(r.map_err(err_text))]
            });
        } else {
            self.attach(ctx);
        }
    }

    fn on_interject(&mut self, r: Result<String, String>, ctx: &AreaCtx<'_>) {
        let reason = match r {
            Ok(body) => {
                let v: Json = serde_json::from_str(&body).unwrap_or_default();
                if v["ok"].as_bool() == Some(true) {
                    let open = self.live_view().is_some_and(|v| v.hud.open_calls() > 0);
                    self.add_note(if open {
                        "Check-in queued - the agent is inside a running tool call and reads it when that call returns.".to_owned()
                    } else {
                        "Check-in sent - the agent will answer at its next tool boundary.".to_owned()
                    });
                    return;
                }
                v["error"]
                    .as_str()
                    .unwrap_or("the engine refused it")
                    .to_owned()
            }
            Err(e) => e,
        };
        let mut chars = reason.chars();
        let cap = chars
            .next()
            .map(|c| c.to_uppercase().chain(chars).collect::<String>())
            .unwrap_or_default();
        ctx.toast(
            ToastOpts::new("Check-in not delivered", format!("{cap}."))
                .tone(ToastTone::Warn)
                .timeout(6000.0),
        );
    }

    /// A step of the shell's recovery run (`RecoveryHooks` in app.ts).
    fn on_recovery(&mut self, e: &RecoveryEvent, ctx: &AreaCtx<'_>) {
        match e {
            RecoveryEvent::Reattach(run) => {
                // A send refused while another turn runs has no view to reattach.
                let live = self.transcript.is_running();
                if live && self.lost {
                    self.reconnect(ctx);
                }
                let outcome = if live {
                    Outcome::Worked
                } else {
                    Outcome::Failed
                };
                ctx.recovery_remedy(*run, outcome);
            }
            // The Rust conversation cannot reload a session's thread yet: say so.
            RecoveryEvent::Resync(run) => ctx.recovery_remedy(*run, Outcome::Failed),
            RecoveryEvent::Retry => self.reconnect(ctx),
            RecoveryEvent::EngineReplaced => {
                if self.transcript.is_running() {
                    self.seq += 1;
                    self.stream = None;
                    self.settle_files(false);
                    self.finish_turn(ctx, ctx.time());
                }
                self.banner = None;
            }
            RecoveryEvent::Started { holds_banner } => self.recovering = *holds_banner,
            RecoveryEvent::Ended => self.recovering = false,
        }
    }

    /// Sends what the composer holds, past the same checks as Send (app.ts `send()`): nothing
    /// goes while it is empty or [`Composer::may_send`] refuses, and the text stays. For a part:
    /// the stream is read on the area's next frame, so every part sees the turn's events.
    pub(super) fn send_composer(&mut self, ctx: &AreaCtx<'_>, now: f64) {
        let text = self.composer.text().trim().to_owned();
        if text.is_empty() || !self.composer.may_send(ctx) {
            return;
        }
        self.composer.set_text("");
        // Sent, not re-staged: an Update's old slot no longer applies.
        self.restage_before = None;
        self.send(text, ctx, now);
    }

    /// The user pressed Send on `text`.
    fn send_typed(&mut self, text: String, ctx: &AreaCtx<'_>, now: f64) {
        // Sent, not re-staged: an Update's old slot no longer applies.
        self.restage_before = None;
        self.drop_held(&text);
        self.send(text, ctx, now);
        self.drain(ctx, now);
    }

    /// Sends `text` with what the composer holds.
    fn send(&mut self, text: String, ctx: &AreaCtx<'_>, now: f64) {
        // "/" commands run here, so a staged or retried prompt gets them too (app.ts send()).
        // A guest's goes as written: the commands are the user's own.
        let prepared = if self.guest_of(&text).is_some() {
            Prepared::Send(text.clone())
        } else {
            self.composer.prepare(&text, ctx)
        };
        let wire = match prepared {
            Prepared::Send(w) => w,
            Prepared::Done => return,
            Prepared::Rest(rest) => {
                self.composer.put_back_text(rest);
                return;
            }
            Prepared::Keep => {
                self.composer.put_back_text(text);
                return;
            }
        };
        // With no network a send would only manufacture an error that blames the model.
        if self.hold_offline(&text, &wire, ctx, now) {
            return;
        }
        // The last turn's files, if it ended before its stream said so.
        self.settle_files(false);
        let out = self.composer.take_outgoing();
        self.send_out(text, wire, out, None, ctx, now);
    }

    /// Shows `text` and sends `wire` with `out`; `from` is the guest who wrote it, if it was not
    /// the user.
    fn send_out(
        &mut self,
        text: String,
        wire: String,
        out: composer::Outgoing,
        from: Option<String>,
        ctx: &AreaCtx<'_>,
        now: f64,
    ) {
        // The badge says what this turn runs in.
        ctx.raise(ShellEvent::of(PromptSent));
        // With no engine the prompt never leaves: the thread is still unused.
        if ctx.engine().is_running() {
            ctx.recovery_moved_on();
        }
        self.recovering = false;
        self.settle_files(false);
        self.stop_waiting_cards(&text);
        self.last_files = if out.images.is_empty() && out.files.is_empty() {
            cards::Files::None
        } else {
            cards::Files::Had
        };
        let key = guest_key(&text, &out.staged);
        let from = from.or_else(|| self.guest_of(&key));
        self.last_author = cards::Author::User;
        if let Some(who) = &from {
            self.last_author = cards::Author::Guest;
            self.note_guest(&key, who.clone());
        }
        let ids: Vec<String> = out.files.iter().map(|a| a.id.clone()).collect();
        let mut prompt = SendPrompt::new(wire)
            .with_images(
                out.images
                    .into_iter()
                    .map(|b| ImageInput::new(b.data, b.mime_type))
                    .collect(),
            )
            .with_attachments(ids);
        prompt.from = from;
        self.seq += 1;
        self.turn_id = None;
        self.banner = None;
        self.saw_snapshot = false;
        self.rejoined = false;
        self.lost = false;
        self.stopping = false;
        self.stop_holds = false;
        self.turn_done = false;
        self.slow_toasted = false;
        self.turn_ended_at = None;
        let seed = usize::try_from(self.seq).unwrap_or_default();
        self.turns.insert(
            self.transcript.entries().len() + 1,
            TurnView::new(Hud::new(&text, seed, now)),
        );
        self.last_prompt.clone_from(&text);
        self.transcript.push_user(text);
        self.sent_files = out.files;
        self.transcript
            .set_sent_images(out.staged.iter().map(|a| a.data_url.clone()));
        self.sent_images = out.staged;
        self.stream = Some(ctx.engine().stream(StreamCall::Send(prompt)));
    }

    /// Who wrote `prompt`, when a guest did.
    fn guest_of(&self, prompt: &str) -> Option<String> {
        let said = prompt.trim();
        let found = self.guests.iter().find(|(p, _)| p == said);
        found.map(|(_, who)| who.clone())
    }

    fn note_guest(&mut self, key: &str, who: String) {
        let said = key.trim();
        if said.is_empty() {
            return;
        }
        self.guests.retain(|(p, _)| p != said);
        self.guests.push_back((said.to_owned(), who));
        if self.guests.len() > 50 {
            self.guests.pop_front();
        }
    }

    /// The composer's Stop, and the browser pill's: holds what waits to be sent and stops the turn.
    fn press_stop(&mut self, ctx: &AreaCtx<'_>) {
        self.stop_holds = true;
        // Stop holds what waited for the engine too.
        self.waits_for_engine.clear();
        if !self.stop_part(ctx) {
            self.stop();
        }
    }

    /// Asks the engine to stop the turn (`cancelChat`); [`Self::on_stopped`] gets its answer.
    fn stop(&mut self) {
        if let Some(s) = &self.stream {
            self.stopping = true;
            s.cancel();
        }
    }

    /// Asks the profile once for the name that signs the user's messages (app.ts `state.username`).
    fn ask_name(&mut self, ctx: &AreaCtx<'_>) {
        if self.asked_name || self.transcript.entries().is_empty() {
            return;
        }
        self.asked_name = true;
        self.call(ctx, EngineCall::get("/api/settings"), |r| {
            let name = r
                .ok()
                .and_then(|b| serde_json::from_str::<Json>(&b).ok())
                .and_then(|v| v["data"]["username"].as_str().map(str::to_owned))
                .filter(|n| !n.is_empty());
            name.map(Incoming::Asker).into_iter().collect()
        });
    }

    /// Fires a due status check; keeps a frame coming until it is.
    fn tick(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, now: f64) {
        self.expire_page(ui, now);
        match self.recheck_at {
            Some(t) if now >= t => {
                self.recheck_at = None;
                self.check_status(ctx);
            }
            Some(t) => ui
                .ctx()
                .request_repaint_after(Duration::from_secs_f64(t - now)),
            None => {}
        }
    }
}

/// Denies an ask the turn left open (nothing waits on the reply) and shows a docked card's toast.
fn respond(ctx: &AreaCtx<'_>, a: Answer) {
    ctx.engine().call(
        EngineCall::post("/api/chat/permission", a.body()),
        Box::new(|_| {}),
    );
    if let Some(t) = a.toast {
        ctx.toast(t);
    }
}

/// The thread while an opened session has nothing to show yet; true when Retry was pressed.
fn session_state_ui(ui: &mut Ui, opened: &session::Opened) -> bool {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.35);
        if opened.failed {
            one_line_label(ui, "Couldn't load this session's transcript.");
            button(ui, "Retry").clicked()
        } else {
            one_line_label(ui, "Loading session...");
            false
        }
    })
    .inner
}

/// The caret after the text that streams in (`.cursor`): it fades slowly, on a line of its own.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "whether text stands above it"
)]
fn cursor(ui: &mut Ui, now: f64, below_text: bool) {
    let l = look(ui.ctx());
    if below_text {
        ui.add_space(12.0);
    }
    let line = PROSE.line_px();
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), line), egui::Sense::hover());
    let share = if reduced_motion(ui.ctx()) {
        1.0
    } else {
        views::common::animate(ui, row, 50);
        // `caret`: full for 42% of the 1.05 s, down to .18 at 70%.
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "a share of the blink, 0 to 1"
        )]
        let t = (now / 1.05).fract() as f32;
        (1.0 - (t - 0.42) / 0.28).clamp(0.0, 1.0) * 0.82 + 0.18
    };
    let at = egui::Rect::from_min_size(
        egui::pos2(row.left() + 1.0, row.center().y - 7.9),
        vec2(7.0, 16.8),
    );
    ui.painter().rect_filled(at, 2.0, alpha(l.accent_2, share));
}

/// `.thread-tail-note`: a small centered line with Reconnect after it; true when pressed.
fn tail_note(ui: &mut Ui, msg: &str) -> bool {
    let l = look(ui.ctx());
    let style = CAPTION.spacing(0.22);
    let button_w = 92.0;
    let all = ui.available_width();
    let text = style.one_line(ui.ctx(), msg, l.txt_4, (all - button_w).max(60.0));
    let left = ((all - button_w - text.size().x) / 2.0).max(0.0);
    ui.add_space(6.0);
    let pressed = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add_space(left);
            ui.allocate_ui(vec2(text.size().x + 1.0, 24.0), |ui| {
                style.line_label(ui, msg, l.txt_4);
            });
            button(ui, "Reconnect").clicked()
        })
        .inner;
    ui.add_space(10.0);
    pressed
}

impl Area for ChatArea {
    fn id(&self) -> AreaId {
        AreaId::Chat
    }

    fn at_risk(&self) -> Vec<AtRisk> {
        let turn = self.busy().then_some(AtRisk::Turn);
        // Also a refused prompt on its way back to the message box.
        let draft = self.composer.has_draft() || self.refused.is_some();
        let draft = draft.then_some(AtRisk::Composer);
        // Also one whose hold-or-push choice is still open, or one the old window handed over.
        let held = !self.staged.is_empty() || self.chooser.is_some() || !self.came_along.is_empty();
        let staged = held.then_some(AtRisk::Staged);
        let cards = self.cards_at_risk();
        turn.into_iter()
            .chain(draft)
            .chain(staged)
            .chain(cards)
            .collect()
    }

    fn on_event(&mut self, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        match event {
            ShellEvent::Recovery(e) => self.on_recovery(e, ctx),
            ShellEvent::WorkspaceOpened(_)
            | ShellEvent::SessionSwitching
            | ShellEvent::SessionOpened { .. }
            | ShellEvent::SessionReset
            | ShellEvent::SessionKept => self.on_session_event(event, ctx),
            // Every other event is a part's or another area's: a new one needs no arm here.
            _ => {}
        }
        self.each_part(|p, chat| p.on_shell_event(chat, event, ctx));
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the thread and what each press in it sets off"
    )]
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let now = ui.input(|i| i.time);
        self.drain(ctx, now);
        self.tick(ui, ctx, now);
        self.ask_name(ctx);
        self.composer.set_drop_zone(ui.max_rect());
        agent_browser::ui(self, ui, ctx);
        // Areas never open links themselves. Take the `OpenUrl` commands the thread emitted this
        // draw and hand each to `links.rs` instead.
        self.poll_runs(ui, ctx);
        let before = ui.ctx().output(|o| o.commands.len());
        let mut picked = None;
        let mut ask = false;
        let mut reconnect = false;
        let mut retry = false;
        let download;
        let mut card_press = None;
        let mut held_press = None;
        if self.transcript.entries().is_empty() && (self.opened.loading || self.opened.failed) {
            download = None;
            retry = session_state_ui(ui, &self.opened);
        } else {
            let (turns, approvals) = (&mut self.turns, &self.approvals);
            let banner = self.banner.as_ref().filter(|_| !self.recovering);
            let staged = self.staged.len();
            for v in turns.values_mut() {
                v.report.land(ctx);
            }
            let serial = self.transcript.serial();
            let holds = self.cards.holds();
            let asker = if holds {
                self.transcript.asker().to_owned()
            } else {
                String::new()
            };
            let transcript = &mut self.transcript;
            // Borrowed by the hook for this draw; nothing it calls reaches the area.
            let parts = &mut self.parts;
            let cards = &mut self.cards;
            let mut hook = |ui: &mut Ui, slot: Slot<'_>| match slot {
                Slot::BeforeAnswer(i, t) => {
                    if let Some(v) = turns.get_mut(&i)
                        && !t.thinking().is_empty()
                    {
                        v.reasoning.ui(ui, t.thinking(), (serial, i));
                        ui.add_space(8.0);
                    }
                }
                Slot::AfterText(i, t) => {
                    if t.is_live() {
                        cursor(ui, now, !t.text().is_empty());
                    }
                    let Some(v) = turns.get_mut(&i) else { return };
                    let l = look(ui.ctx());
                    if let Some(text) = &v.end_text {
                        PROSE.label(ui, text, l.txt);
                    }
                    let restarting = v.hud.restarting();
                    if let Some(card) = &mut v.card
                        && let Some(press) = card.ui(ui, ctx, restarting)
                    {
                        card_press = Some((i, press));
                    }
                }
                Slot::AfterAnswer(i, t) => {
                    if let Some(p) = approvals.inline_ui(ui, i) {
                        picked = Some(p);
                    }
                    let Some(v) = turns.get_mut(&i) else { return };
                    ui.add_space(9.0);
                    let startup = v.card.as_ref().is_some_and(cards::Card::is_startup);
                    v.hud.poll(
                        ctx,
                        now,
                        startup.then_some("Send your message again when you are ready."),
                    );
                    match v.hud.ui(ui, staged) {
                        Some(HudAction::AskStatus) => ask = true,
                        Some(a) => v.hud.run(&a, ctx, now),
                        None => {}
                    }
                    if !t.is_live() && !t.tools().is_empty() {
                        let run = report::Run {
                            id: v.run.clone(),
                            model: &v.model,
                            failures: &v.failures,
                            agents: v.agents,
                            hud: &v.hud,
                        };
                        v.report.ui(ui, t, &run, ctx);
                    }
                }
                Slot::Actions(i, t, row, taken) => {
                    for p in parts.iter_mut() {
                        let mut rest = row;
                        rest.max.x -= taken.get();
                        taken.set(taken.get() + p.reply_action_ui(ui, i, t, rest));
                    }
                }
                Slot::AfterMessage(i) => {
                    let Some(v) = turns.get_mut(&i) else { return };
                    v.notes.retain(|n| {
                        ui.add_space(THREAD_GAP);
                        !turn_end::note_chip_ui(ui, n)
                    });
                }
                Slot::Tail => {
                    held_press = Self::held_ui(cards, &asker, ui, ctx);
                    agent_browser::keep_place(ui);
                    if let Some(msg) = banner {
                        ui.add_space(THREAD_GAP);
                        reconnect = tail_note(ui, msg);
                    }
                }
            };
            transcript.holds = holds;
            if transcript.entries().is_empty() && !holds {
                download = transcript.ui_with(ui, epoch_ms(), &mut hook);
            } else {
                // The thread reaches the column's edges (`.chat` has no side padding); the shell keeps
                // 26 by 8 free around every area.
                let all = ui.available_rect_before_wrap().expand2(vec2(26.0, 8.0));
                download = ui
                    .scope_builder(egui::UiBuilder::new().max_rect(all), |ui| {
                        transcript.ui_with(ui, epoch_ms(), &mut hook)
                    })
                    .inner;
            }
        }
        if let Some((id, oid)) = picked
            && let Some(a) = self.approvals.pick(&id, Some(&oid))
        {
            self.approvals.send(ctx, a);
        }
        if let Some((i, press)) = card_press {
            self.card_press(i, &press, ctx, now);
        }
        if let Some(press) = held_press {
            self.held_press(press, ctx, now);
        }
        if ask {
            let body = serde_json::json!({ "target": "master", "text": STATUS_ASK, "live": true })
                .to_string();
            self.call(ctx, EngineCall::post("/api/interject", body), |r| {
                vec![Incoming::Interject(r.map_err(err_text))]
            });
        }
        if reconnect {
            self.reconnect(ctx);
        }
        if retry && let Some(id) = self.opened.id.clone() {
            self.open_session(&id, ctx);
            self.composer.pause();
        }
        self.timeline.ui(ui.ctx(), ctx);
        self.each_part(|p, chat| p.thread_ui(chat, ui, ctx));
        let urls = ui.ctx().output_mut(|o| {
            let tail = o.commands.split_off(before.min(o.commands.len()));
            let mut urls = Vec::new();
            for c in tail {
                match c {
                    OutputCommand::OpenUrl(u) => urls.push(u.url),
                    other => o.commands.push(other),
                }
            }
            urls
        });
        for url in urls {
            self.each_part(|p, _| p.on_link(&url, ui, ctx));
        }
        match download {
            Some(d) if d.dest == Dest::Preview => {
                ctx.raise(ShellEvent::of(parts::preview::SendToPreview(d.data_url)));
            }
            Some(d) => self.download(&d, ctx),
            None => {}
        }
    }

    /// The turn's stream is read whatever area is open, so a lost connection is seen at once.
    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.drain(ctx, ctx.time());
        ctx.turn_runs(self.busy());
        self.each_part(|p, chat| p.background(chat, ctx));
    }

    fn composer_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        // What must stay in the window under the approvals: the queue, the message box and Stop.
        let bottom = ui.max_rect().bottom();
        // What stays free over a full dock or stack: the thread, and the browser pill's row.
        let thread_left = THREAD_LEFT + agent_browser::row_height(ui.ctx());
        let under_dock = self.under_dock;
        let now = ui.input(|i| i.time);
        self.drain(ctx, now);
        if self.approvals.has_dock() {
            self.approvals.explain(ctx);
            let mut radar = false;
            let room = bottom - ui.cursor().top() - under_dock - thread_left;
            let picked = self.approvals.dock_ui(ui, room, &mut |_| radar = true);
            if radar {
                match ctx.open_external(RADAR_URL) {
                    Ok(()) => ctx.toast(
                        ToastOpts::new(
                            "URL copied \u{b7} Radar opened",
                            "Paste the URL into Cloudflare Radar to vet the site before allowing.",
                        )
                        .timeout(4000.0),
                    ),
                    Err(e) => ctx.toast(ToastOpts::new("Link not opened", format!("{e}."))),
                }
            }
            if let Some((id, oid)) = picked
                && let Some(a) = self.approvals.pick(&id, Some(&oid))
            {
                self.approvals.send(ctx, a);
            }
        }
        let dock_end = ui.cursor().top();
        let now_ms = now * 1000.0;
        if ui.input(|i| i.pointer.any_pressed()) {
            self.pressed_at = Some(now_ms);
        }
        let running = self.busy();
        if running && !self.was_running {
            self.stop_shown_at = now_ms;
        }
        self.send_due(ui, ctx, now);
        let room = bottom - ui.cursor().top() - self.under_queue - thread_left;
        if let Some(act) = self.queue_ui(ui, room) {
            self.queue_act(act, ui, ctx);
        }
        let queue_end = ui.cursor().top();
        self.chooser_ui(ui, ctx, now);
        // Enter while a turn runs asks: hold it or push it (app.ts send() mid-turn).
        let field = self.composer.field_id();
        if running
            && self.composer.has_draft()
            && ui.memory(|m| m.has_focus(field))
            && ui.input_mut(|i| {
                let mods = i.modifiers;
                !mods.shift && i.consume_key(mods, Key::Enter)
            })
        {
            self.open_chooser(ctx);
        }
        self.keep_omp.frame(ctx, self.staged.len(), now_ms);
        self.each_part(|p, chat| p.composer_ui(chat, ui, ctx));
        match self.composer.ui_with(ui, running, ctx) {
            Some(ComposerAction::Send(text)) if !ctx.engine().is_running() => {
                self.wait_for_engine(text, ctx);
            }
            Some(ComposerAction::Send(text)) => {
                self.send_typed(text, ctx, now);
            }
            Some(ComposerAction::Stop) => {
                let intent = stop_click_intent(StopClick {
                    streaming: running,
                    stop_shown_at: self.stop_shown_at,
                    pressed_at: self.pressed_at.take(),
                    now: now_ms,
                });
                match intent {
                    StopIntent::Stop => self.press_stop(ctx),
                    StopIntent::Send => self.open_chooser(ctx),
                }
            }
            None => {}
        }
        self.tools_row(ui, ctx);
        let under_queue = ui.cursor().top() - queue_end;
        if (under_queue - self.under_queue).abs() > 0.5 {
            self.under_queue = under_queue;
            if !self.staged.is_empty() {
                ui.ctx().request_repaint();
            }
        }
        let under_dock = ui.cursor().top() - dock_end;
        if (under_dock - self.under_dock).abs() > 0.5 {
            self.under_dock = under_dock;
            if self.approvals.has_dock() {
                ui.ctx().request_repaint();
            }
        }
    }
}

impl ChatArea {
    /// Whether a turn runs here, or a goal loop whose turn is not in the thread: nothing else is
    /// sent meanwhile, and Stop is offered.
    pub(super) fn busy(&self) -> bool {
        self.transcript.is_running() || self.loop_unshown
    }

    /// Where image Download saves (default: the user's Downloads folder).
    pub fn set_downloads_dir(&mut self, dir: PathBuf) {
        self.downloads = Some(dir);
    }

    /// Pins the Timeline's clock (tests and evidence).
    pub fn set_timeline_clock(&mut self, clock: timeline_model::Clock) {
        self.timeline.set_clock(clock);
    }

    /// Speaks and listens through `audio` instead of this machine's sound card.
    pub fn set_audio(&mut self, audio: &std::rc::Rc<dyn lucid_audio::Audio>) {
        self.each_part(|p, _| p.set_audio(audio));
    }

    /// The staged prompts, in run order.
    pub fn staged(&self) -> &[QueueEntry] {
        &self.staged
    }

    /// Sends what can go in this frame: a staged prompt at the end of its turn, the message that
    /// waited for the engine, a prompt that waited for its skills.
    fn send_due(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, now: f64) {
        // Only a real end of the turn releases a staged prompt (app.ts `if (terminal)`).
        if !self.busy() && self.was_running && self.turn_done {
            self.release_held(ctx, now);
        }
        self.send_waiting(ui, ctx, now);
        self.was_running = self.busy();
        crate::shell::signals::set_turn(ui.ctx(), self.was_running);
        self.send_ready(ctx, now);
    }

    /// app.ts releaseHeldPrompt: at turn end the first "next turn" item runs, unless Stop held the
    /// queue or the composer holds a draft.
    fn release_held(&mut self, ctx: &AreaCtx<'_>, now: f64) {
        // P-QUEUE-IMG.1 (app.ts releaseHeldPrompt): images and files are a draft too, never swept
        // into this send. While Send is paused the session may be about to change: they wait too.
        if self.stop_holds || self.composer.is_paused() || self.composer.has_draft() {
            return;
        }
        self.send_next(ctx, now);
    }

    /// Holds a message above the box, to send it once when the engine is there.
    fn wait_for_engine(&mut self, text: String, ctx: &AreaCtx<'_>) {
        // A command in it needs the saved commands, which the engine may answer only later.
        let desc = if text.contains('/') {
            "Your message waits above the box for the engine. If a /command in it cannot be read then, it comes back into the box."
        } else {
            "Your message waits above the box and goes out as soon as it is."
        };
        if let Some(q) = self.stage(text, ctx) {
            self.waits_for_engine.push(q);
            ctx.toast(ToastOpts::new("The engine is not ready yet", desc));
        }
    }

    /// The prompts that wait for the engine and are still staged.
    fn take_waiting(&mut self) -> Vec<QueueEntry> {
        let mut waiting = std::mem::take(&mut self.waits_for_engine);
        waiting.retain(|w| self.staged.iter().any(|q| Arc::ptr_eq(q, w)));
        waiting
    }

    /// Sends what [`Self::wait_for_engine`] holds, when it can go.
    fn send_waiting(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, now: f64) {
        if !self.waits_for_engine.is_empty()
            && !self.busy()
            && ctx.engine().is_running()
            && self.composer.draft_atts() == 0
            // The previous session may come back first ([`Self::unstage_waiting`]).
            && !crate::shell::signals::restoring(ui.ctx())
            && !self.composer.is_paused()
            // One that still waits for its commands goes first.
            && !self.composer.awaits_engine()
        {
            let mut waiting = self.take_waiting().into_iter();
            if let Some(next) = waiting.next() {
                self.staged.retain(|q| !Arc::ptr_eq(q, &next));
                self.send_item(&next, ctx, now);
            }
            // With a turn under way the others follow at its end; one that came back started none.
            if !self.transcript.is_running() {
                self.waits_for_engine = waiting.collect();
            }
        }
    }

    /// Another conversation opened while messages waited for the engine: they were not written for that
    /// one, so they go back into the box, ahead of a draft typed since.
    fn unstage_waiting(&mut self, ctx: &AreaCtx<'_>) {
        let waiting = self.take_waiting();
        if waiting.is_empty() {
            return;
        }
        // Newest first: each goes in front of what the box holds.
        for q in waiting.iter().rev() {
            self.staged.retain(|s| !Arc::ptr_eq(s, q));
            self.composer.put_back_text(q.text.clone());
            self.composer.put_back_images(q.atts.clone());
            self.composer.tray_mut().restore(&q.files);
        }
        ctx.toast(ToastOpts::new(
            "Your message is back in the box",
            "Another session opened before it could go out. Send it when you are ready.",
        ));
    }

    /// Sends the first "next turn" item.
    fn send_next(&mut self, ctx: &AreaCtx<'_>, now: f64) {
        let before = &self.from_before;
        let here: Vec<QueueEntry> = self
            .staged
            .iter()
            .filter(|q| !before.iter().any(|b| Arc::ptr_eq(b, q)))
            .filter(|q| !self.guests_held || self.guest_of(&guest_key(&q.text, &q.atts)).is_none())
            .cloned()
            .collect();
        if let Some((next, _)) = next_hold(&here) {
            self.staged.retain(|q| !Arc::ptr_eq(q, &next));
            self.send_item(&next, ctx, now);
        }
    }

    /// Sends the prompt that waited for its skills or the saved commands, unless a turn began meanwhile.
    fn send_ready(&mut self, ctx: &AreaCtx<'_>, now: f64) {
        if !self.busy()
            && let Some(text) = self.composer.take_ready(ctx)
        {
            self.restage_before = None;
            self.send(text, ctx, now);
        }
    }

    /// The staged prompts, scrolling where they need more than `room`: the message box and Stop stay in the
    /// window.
    fn queue_ui(&mut self, ui: &mut Ui, room: f32) -> Option<QueueAct> {
        /// A pill and a half: enough to see that there is more.
        const LEAST: f32 = 45.0;
        if self.staged.is_empty() {
            self.queue = egui::Vec2::ZERO;
            return None;
        }
        // The pills stand as near to the message box as to each other.
        ui.spacing_mut().item_spacing.y = 4.0;
        let running = self.busy();
        let (items, stop_holds, before) = (&self.staged, self.stop_holds, &self.from_before);
        let room = room.max(LEAST);
        let top = ui.cursor().top();
        let least = egui::vec2(ui.available_width(), room);
        let fits = |size: egui::Vec2| size.x <= least.x + 0.5 && size.y <= least.y;
        if fits(self.queue) {
            let out = ui.scope(|ui| stack_ui(ui, items, running, stop_holds, before));
            self.queue = egui::vec2(out.response.rect.width(), ui.cursor().top() - top);
            if !fits(self.queue) {
                ui.ctx().request_discard("the queue needs to scroll");
            }
            return out.inner;
        }
        let out = egui::ScrollArea::both()
            .id_salt("lucid-queue")
            .auto_shrink([false, true])
            .max_height(room)
            .min_scrolled_height(room)
            .show(ui, |ui| {
                lucid_ui_kit::clip::report_clip(ui);
                stack_ui(ui, items, running, stop_holds, before)
            });
        self.queue = out.content_size;
        out.inner
    }

    /// Another session is on screen: what is staged now was meant for the one before, so it waits for Send
    /// now.
    fn hold_staged(&mut self) {
        self.moves += 1;
        self.from_before.clone_from(&self.staged);
        // Nor does one that waited for the engine go out by itself.
        self.waits_for_engine.clear();
    }

    fn queue_act(&mut self, act: QueueAct, ui: &Ui, ctx: &AreaCtx<'_>) {
        let item = |i: usize| self.staged.get(i).cloned();
        let without = |s: &[QueueEntry], i: usize| {
            s.iter()
                .enumerate()
                .filter(|&(n, _)| n != i)
                .map(|(_, q)| Arc::clone(q))
                .collect::<Vec<_>>()
        };
        match act {
            QueueAct::Remove(i) => self.staged = without(&self.staged, i),
            QueueAct::Update(i) => match edit_queued(
                &self.staged,
                i,
                self.composer.text(),
                self.composer.draft_atts(),
            ) {
                Ok(e) => {
                    self.staged = e.rest;
                    self.restage_before = e.before;
                    self.composer.set_text(e.item.text.clone());
                    self.composer.put_back_images(e.item.atts.clone());
                    self.composer.tray_mut().restore(&e.item.files);
                    ctx.toast(ToastOpts::new(
                            "Staged prompt back in the composer",
                            "Edit the text or its images. Staged again, it keeps its place in the stack.",
                        ));
                }
                Err(EditRefusal::Draft) => {
                    let mut t = ToastOpts::new(
                        "Composer has a draft",
                        "Update never overwrites what you are writing. Send, stage or clear the composer, then press Update.",
                    );
                    t.tone = ToastTone::Warn;
                    ctx.toast(t);
                }
                Err(_) => {}
            },
            QueueAct::SendNow(i) => {
                // Never clobbers a draft: the item stays staged.
                if let Some(q) =
                    item(i).filter(|_| !self.composer.has_draft() && !self.sending_paused(ctx))
                {
                    self.staged = without(&self.staged, i);
                    self.send_item(&q, ctx, ui.input(|i| i.time));
                }
            }
            QueueAct::CopyPrompt(i) => {
                if let Some(q) = item(i) {
                    ui.ctx().copy_text(q.text.clone());
                    let desc = if q.atts.is_empty() {
                        "The staged prompt is on your clipboard."
                    } else {
                        "The prompt text is on your clipboard. Its images stay with the staged prompt."
                    };
                    ctx.toast(ToastOpts::new("Copied", desc));
                }
            }
            QueueAct::CopyAndRemove(i) => {
                if let Some(q) = item(i) {
                    ui.ctx().copy_text(q.text.clone());
                    self.staged = without(&self.staged, i);
                    let n = q.atts.len();
                    let imgs = match n {
                        0 => String::new(),
                        1 => " Its 1 image was removed with it.".to_owned(),
                        n => format!(" Its {n} images were removed with it."),
                    };
                    ctx.toast(ToastOpts::new(
                        "Copied and removed",
                        format!(
                            "Paste it into the prompt bar to edit it, or keep it for later.{imgs}"
                        ),
                    ));
                }
            }
            QueueAct::Steer(i) => {
                if let Some(q) = item(i).filter(|_| !self.sending_paused(ctx)) {
                    self.staged = without(&self.staged, i);
                    self.steer(q.text.clone(), i, ctx);
                }
            }
        }
    }

    /// pushMidTurn: interject `text` into the running turn (dev.ts `/api/interject`).
    fn steer(&mut self, text: String, at: usize, ctx: &AreaCtx<'_>) {
        let guest = self.guest_of(&text).is_some();
        let body =
            serde_json::json!({ "target": "master", "text": text, "live": true, "guest": guest })
                .to_string();
        let (inbox, seq, moves) = (Arc::clone(&self.inbox), self.seq, self.moves);
        ctx.engine().call(
            EngineCall::post("/api/interject", body),
            Box::new(move |reply| {
                let item = match reply {
                    Ok(body) => steer_reply(text, at, &body, moves),
                    Err(_) => Incoming::SteerRefused(
                        text,
                        at,
                        PushRefusalCode::Unreachable,
                        "LUCID could not reach its engine".to_owned(),
                        moves,
                    ),
                };
                push(&inbox, seq, [item]);
            }),
        );
    }

    /// ADR-0414: a refused Steer never loses the text (pushRecovery).
    fn steer_refused(
        &mut self,
        text: String,
        at: usize,
        code: PushRefusalCode,
        reason: &str,
        ctx: &AreaCtx<'_>,
        now: f64,
    ) {
        // While Send is paused the note is staged, as behind a draft.
        let draft = self.composer.has_draft() || self.composer.is_paused();
        let plan = push_recovery(
            code,
            reason,
            PushCtx {
                draft,
                own_turn_open: self.busy(),
            },
        );
        match plan.keep {
            PushKeep::Stage => restage(&mut self.staged, at, text),
            PushKeep::Send => self.send(text, ctx, now),
            PushKeep::Composer => self.composer.set_text(text),
        }
        let mut t = ToastOpts::new(plan.title, plan.desc);
        t.tone = if plan.keep == PushKeep::Send {
            ToastTone::Info
        } else {
            ToastTone::Warn
        };
        ctx.toast(t);
    }

    fn download(&self, d: &Download, ctx: &AreaCtx<'_>) {
        let Some(dir) = self.downloads.clone().or_else(downloads_dir) else {
            let mut t = ToastOpts::new("Not saved", "No Downloads folder was found.");
            t.tone = ToastTone::Warn;
            ctx.toast(t);
            return;
        };
        let what = if d.text.is_some() { "Reply" } else { "Image" };
        match save(&dir, d) {
            Ok(path) => ctx.toast(ToastOpts::new(
                format!("{what} saved"),
                path.display().to_string(),
            )),
            Err(e) => {
                let mut t = ToastOpts::new(format!("{what} not saved"), format!("{e}."));
                t.tone = ToastTone::Warn;
                ctx.toast(t);
            }
        }
    }

    /// Polls `/api/subagents` every [`RUNS_POLL_MS`] while a delegation card is live: during the
    /// turn, then until its runs finish or go quiet (`delegationSettled`).
    fn poll_runs(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        if !self.transcript.has_delegation() {
            return;
        }
        if !self.transcript.is_running() {
            let ended = *self.turn_ended_at.get_or_insert_with(epoch_ms);
            if delegation_settled(&self.transcript.delegation_runs(), Some(ended), epoch_ms()) {
                return;
            }
        }
        let now = ui.input(|i| i.time) * 1000.0;
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(2_500));
        if now - self.runs_polled_at < RUNS_POLL_MS {
            return;
        }
        self.runs_polled_at = now;
        let (inbox, seq) = (Arc::clone(&self.inbox), self.seq);
        ctx.engine().call(
            EngineCall::get("/api/subagents"),
            Box::new(move |reply| {
                // A failed poll keeps the last rows (app.ts `.catch(() => null)`).
                if let Ok(body) = reply {
                    push(&inbox, seq, [Incoming::Runs(parse_runs(&body))]);
                }
            }),
        );
    }
}

/// The inbox item of an `/api/interject` reply body (`{ok, code?, error?}`).
fn steer_reply(text: String, at: usize, body: &str, moves: u64) -> Incoming {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    if v.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
        return Incoming::Steered(text);
    }
    let code = match v.get("code").and_then(serde_json::Value::as_str) {
        Some("no-target") => PushRefusalCode::NoTarget,
        Some("empty") => PushRefusalCode::Empty,
        Some("too-long") => PushRefusalCode::TooLong,
        Some("cap") => PushRefusalCode::Cap,
        Some("unknown-target") => PushRefusalCode::UnknownTarget,
        Some("idle") => PushRefusalCode::Idle,
        _ => PushRefusalCode::Unreachable,
    };
    let reason = v
        .get("error")
        .and_then(serde_json::Value::as_str)
        .filter(|e| !e.is_empty())
        .unwrap_or("the engine refused the note")
        .to_owned();
    Incoming::SteerRefused(text, at, code, reason, moves)
}

/// A prompt that waits for the next turn, with its own pictures and files.
fn next_turn(text: String, atts: Vec<Attachment>, files: Vec<StagedAttachment>) -> QueueEntry {
    Arc::new(QueuedItem {
        text,
        mode: QueueMode::Hold,
        atts,
        files,
    })
}

/// pushMidTurn(text, at): a refused Steer goes back to its old slot as a Hold (app.ts).
fn restage(staged: &mut Vec<QueueEntry>, at: usize, text: String) {
    let q = next_turn(text, Vec::new(), Vec::new());
    staged.insert(at.min(staged.len()), q);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steer_refused_restages_at_original_slot() {
        let e = |t: &str| {
            Arc::new(QueuedItem {
                text: t.to_owned(),
                mode: QueueMode::Hold,
                atts: Vec::new(),
                files: Vec::new(),
            })
        };
        let mut s: Vec<QueueEntry> = vec![e("a"), e("c")];
        restage(&mut s, 1, "b".to_owned());
        restage(&mut s, 9, "z".to_owned());
        let t: Vec<&str> = s.iter().map(|q| q.text.as_str()).collect();
        assert_eq!(t, ["a", "b", "c", "z"]);
    }

    #[test]
    fn only_the_named_turn_can_be_adopted() {
        assert!(can_adopt(
            r#"{"data":{"turnId":"t1","running":true}}"#,
            "t1"
        ));
        assert!(!can_adopt(r#"{"data":null}"#, "t1"));
    }
}
