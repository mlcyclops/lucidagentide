// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/guest.ts`: the joining side. It says hello, keeps the view of the host's session
//! from the frames it gets, keeps a settled-turn cursor so a reconnect replays only what it missed, and with
//! edit access sends prompts and fleet controls. The host checks every one again.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use base64::Engine as _;
use serde_json::{Value, json};

use crate::frames::{
    AnswerScope, COLLAB_PROTOCOL_VERSION, CollabOptions, Frame, GuestFrame, HostFrame, Participant,
    Posture, PromptAudio, SessionHeader, SttSource, Welcome,
};
use crate::prefer_p2p::PreferP2PTransport;
use crate::relay_client::CollabSocket;
use crate::support::{CloseHandler, FrameHandler, OpenHandler, js_trim};
use crate::turn_journal::{Role, TranscriptTurn};

/// The slice of a transport the guest drives.
pub trait GuestTransport {
    /// Sets the handler for every (re)connect.
    fn set_on_open(&self, sink: OpenHandler);
    /// Sets the handler for inbound frames.
    fn set_on_frame(&self, sink: FrameHandler);
    /// Sets the close handler.
    fn set_on_close(&self, sink: CloseHandler);
    /// Opens the connection.
    fn connect(&self);
    /// Sends to `target_peer`; the host is 0.
    fn send(&self, frame: &Frame, target_peer: u32);
    /// Closes.
    fn close(&self);
}

impl GuestTransport for CollabSocket {
    fn set_on_open(&self, sink: OpenHandler) {
        Self::set_on_open(self, sink);
    }
    fn set_on_frame(&self, sink: FrameHandler) {
        Self::set_on_frame(self, sink);
    }
    fn set_on_close(&self, sink: CloseHandler) {
        Self::set_on_close(self, sink);
    }
    fn connect(&self) {
        Self::connect(self);
    }
    fn send(&self, frame: &Frame, target_peer: u32) {
        Self::send(self, frame, target_peer);
    }
    fn close(&self) {
        Self::close(self);
    }
}

impl GuestTransport for PreferP2PTransport {
    fn set_on_open(&self, sink: OpenHandler) {
        Self::set_on_open(self, sink);
    }
    fn set_on_frame(&self, sink: FrameHandler) {
        Self::set_on_frame(self, sink);
    }
    fn set_on_close(&self, sink: CloseHandler) {
        Self::set_on_close(self, sink);
    }
    fn connect(&self) {
        Self::connect(self);
    }
    fn send(&self, frame: &Frame, target_peer: u32) {
        Self::send(self, frame, target_peer);
    }
    fn close(&self) {
        Self::close(self);
    }
}

/// Where the join stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum GuestPhase {
    /// Waiting for the welcome.
    Connecting,
    /// Following the session.
    Live,
    /// The link dropped and is being retried.
    Reconnecting,
    /// Over.
    Ended,
}

/// What the UI renders. `Debug` prints no text of the session.
#[derive(Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct GuestView {
    /// Where the join stands.
    pub phase: GuestPhase,
    /// The session, once welcomed.
    pub header: Option<SessionHeader>,
    /// Settled turns held.
    pub transcript: Vec<TranscriptTurn>,
    /// The roster.
    pub participants: Vec<Participant>,
    /// Model name.
    pub model: String,
    /// Context fill, percent.
    pub context_pct: Option<f64>,
    /// View access only.
    pub read_only: bool,
    /// Offered models and folders (edit guests).
    pub options: Option<CollabOptions>,
    /// A retry or terminal note.
    pub note: Option<String>,
}

impl std::fmt::Debug for GuestView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuestView")
            .field("phase", &self.phase)
            .field("turns", &self.transcript.len())
            .field("participants", &self.participants.len())
            .field("read_only", &self.read_only)
            .finish_non_exhaustive()
    }
}

/// `GuestCallbacks`. Every method defaults to doing nothing.
pub trait GuestHooks {
    /// The initial sync landed.
    fn welcome(&self, _welcome: &Welcome) {}
    /// A live event of the master session, with its journal turn.
    fn event(&self, _event: &Value, _seq: Option<u64>) {}
    /// A live event of a watched lane.
    fn lane_event(&self, _lane_id: &str, _event: &Value) {}
    /// The replay of a lane just watched.
    fn lane_sync(&self, _lane_id: &str, _transcript: &[TranscriptTurn]) {}
    /// Roster, model or context changed.
    fn state(&self, _participants: &[Participant], _model: &str, _context_pct: Option<f64>) {}
    /// The share ended.
    fn end(&self, _reason: &str) {}
    /// The host refused something.
    fn error(&self, _message: &str) {}
    /// The offered models and folders arrived.
    fn options(&self, _options: &CollabOptions) {}
    /// A prompt was submitted on the host.
    fn user_turn(&self, _text: &str, _from: &str, _seq: Option<u64>) {}
    /// Anything in [`CollabGuest::view`] may have changed.
    fn view_changed(&self) {}
}

/// `GuestStartOpts`.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct GuestStartOpts {
    /// Display name.
    pub name: String,
    /// Present only from a full link.
    pub write_token: Option<Vec<u8>>,
}

impl std::fmt::Debug for GuestStartOpts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuestStartOpts")
            .field("full_link", &self.write_token.is_some())
            .finish_non_exhaustive()
    }
}

struct State {
    view: GuestView,
    posture: Posture,
    /// A retry note is showing; the next live frame clears it.
    retrying: bool,
    watching: String,
    /// Highest settled turn held (0: none).
    since: u64,
}

struct Inner {
    transport: Box<dyn GuestTransport>,
    hooks: Rc<dyn GuestHooks>,
    name: String,
    write_token: Option<String>,
    state: RefCell<State>,
}

/// One join. A handle: clones share it. Hooks run with no internal borrow held.
#[derive(Clone)]
pub struct CollabGuest {
    inner: Rc<Inner>,
}

impl std::fmt::Debug for CollabGuest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CollabGuest")
            .field("view", &self.inner.state.borrow().view)
            .finish_non_exhaustive()
    }
}

impl CollabGuest {
    /// A guest over `transport`, not yet started.
    pub fn new(
        transport: impl GuestTransport + 'static,
        opts: GuestStartOpts,
        hooks: Rc<dyn GuestHooks>,
    ) -> Self {
        let write_token = opts
            .write_token
            .filter(|t| !t.is_empty())
            .map(|t| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(t));
        Self {
            inner: Rc::new(Inner {
                transport: Box::new(transport),
                hooks,
                name: opts.name,
                write_token,
                state: RefCell::new(State {
                    view: GuestView {
                        phase: GuestPhase::Connecting,
                        header: None,
                        transcript: Vec::new(),
                        participants: Vec::new(),
                        model: String::new(),
                        context_pct: None,
                        read_only: true,
                        options: None,
                        note: None,
                    },
                    posture: Posture::STRICT,
                    retrying: false,
                    watching: "master".to_owned(),
                    since: 0,
                }),
            }),
        }
    }

    /// Wires the transport and connects; the hello goes out on open.
    pub fn start(&self) {
        let weak = Rc::downgrade(&self.inner);
        let upgrade = |weak: &Weak<Inner>| weak.upgrade().map(|inner| Self { inner });
        let w = Weak::clone(&weak);
        self.inner.transport.set_on_open(Box::new(move || {
            if let Some(guest) = upgrade(&w) {
                guest.say_hello();
            }
        }));
        let w = Weak::clone(&weak);
        self.inner.transport.set_on_frame(Box::new(move |frame, _| {
            if let Some(guest) = upgrade(&w) {
                guest.on_frame(frame);
            }
        }));
        self.inner
            .transport
            .set_on_close(Box::new(move |reason, again| {
                if let Some(guest) = upgrade(&weak) {
                    guest.on_close(reason, again);
                }
            }));
        self.inner.transport.connect();
    }

    /// Leaves the room. Idempotent.
    pub fn leave(&self, reason: &str) {
        if self.ended() {
            return;
        }
        self.end(reason);
        self.inner.transport.close();
    }

    /// Sends a prompt to run in the host's session (edit access). `images` are data URLs; a clip that fails
    /// the check is left out. False when nothing was sent.
    #[must_use]
    pub fn send_prompt(
        &self,
        text: &str,
        images: &[String],
        audio: Option<PromptAudio>,
        stt_source: Option<SttSource>,
    ) -> bool {
        let images: Vec<String> = images.iter().filter(|s| !s.is_empty()).cloned().collect();
        let audio = audio.filter(PromptAudio::is_valid);
        if js_trim(text).is_empty() && images.is_empty() && audio.is_none() {
            return false;
        }
        self.drive(GuestFrame::Prompt {
            text: text.to_owned(),
            images: (!images.is_empty()).then_some(images),
            audio,
            stt_source,
        })
    }

    /// Declares which conversation is on screen: `"master"` (or empty) or a lane id. Read-only, so a view
    /// guest may. False once the session has ended.
    pub fn watch(&self, target: &str) -> bool {
        if self.ended() {
            return false;
        }
        let target = if target.is_empty() { "master" } else { target }.to_owned();
        self.inner.state.borrow_mut().watching.clone_from(&target);
        self.send(GuestFrame::Watch { target });
        true
    }

    /// The conversation last asked for.
    #[must_use]
    pub fn watching(&self) -> String {
        self.inner.state.borrow().watching.clone()
    }

    /// Stops the host's in-flight turn (edit access).
    pub fn abort(&self) -> bool {
        self.drive(GuestFrame::Abort)
    }

    /// Switches to an offered model (edit access).
    pub fn set_model(&self, value: &str) -> bool {
        let offered = self.offered(|o| o.models.iter().any(|m| m.value == value));
        !value.is_empty()
            && offered
            && self.drive(GuestFrame::SetModel {
                value: value.to_owned(),
            })
    }

    /// Switches to an offered folder by id (edit access).
    pub fn set_workspace(&self, id: &str) -> bool {
        let offered = self.offered(|o| o.workspaces.iter().any(|w| w.id == id));
        !id.is_empty() && offered && self.drive(GuestFrame::SetWorkspace { id: id.to_owned() })
    }

    /// Prompts a fleet lane (edit access).
    pub fn fleet_prompt(&self, lane_id: &str, text: &str) -> bool {
        !lane_id.is_empty()
            && !js_trim(text).is_empty()
            && self.drive(GuestFrame::FleetPrompt {
                lane_id: lane_id.to_owned(),
                text: text.to_owned(),
            })
    }

    /// Stops a fleet lane (edit access).
    pub fn fleet_stop(&self, lane_id: &str) -> bool {
        !lane_id.is_empty()
            && self.drive(GuestFrame::FleetStop {
                lane_id: lane_id.to_owned(),
            })
    }

    /// Answers a lane's approval (edit access).
    #[expect(clippy::fn_params_excessive_bools, reason = "the TS method")]
    pub fn fleet_answer(&self, lane_id: &str, allow: bool, scope: Option<AnswerScope>) -> bool {
        !lane_id.is_empty()
            && self.drive(GuestFrame::FleetAnswer {
                lane_id: lane_id.to_owned(),
                allow,
                scope,
            })
    }

    /// Injects a mid-turn note into `"master"` or a lane (edit access).
    pub fn interject(&self, target: &str, text: &str) -> bool {
        !target.is_empty()
            && !js_trim(text).is_empty()
            && self.drive(GuestFrame::Interject {
                target: target.to_owned(),
                text: text.to_owned(),
            })
    }

    /// View access only.
    #[must_use]
    pub fn read_only(&self) -> bool {
        self.inner.state.borrow().view.read_only
    }

    /// Preloads the cursor from on-device history, before `start`. It only moves up; junk is ignored.
    pub fn seed_since(&self, seq: f64) {
        if !seq.is_finite() || seq <= 0.0 {
            return;
        }
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "positive and floored; a float cast saturates"
        )]
        let seq = seq.floor() as u64;
        let mut s = self.inner.state.borrow_mut();
        s.since = s.since.max(seq);
    }

    /// The highest settled turn held (0: none).
    #[must_use]
    pub fn since(&self) -> u64 {
        self.inner.state.borrow().since
    }

    /// The host's stance, strict until a host frame says otherwise.
    #[must_use]
    pub fn posture(&self) -> Posture {
        self.inner.state.borrow().posture
    }

    /// A copy of what to render.
    #[must_use]
    pub fn view(&self) -> GuestView {
        self.inner.state.borrow().view.clone()
    }

    // --- internals ---

    fn ended(&self) -> bool {
        self.inner.state.borrow().view.phase == GuestPhase::Ended
    }

    fn offered(&self, found: impl Fn(&CollabOptions) -> bool) -> bool {
        self.inner
            .state
            .borrow()
            .view
            .options
            .as_ref()
            .is_some_and(found)
    }

    fn send(&self, frame: GuestFrame) {
        self.inner.transport.send(&Frame::Guest(frame), 0);
    }

    /// Sends a write, unless read-only or ended.
    fn drive(&self, frame: GuestFrame) -> bool {
        if self.ended() || self.read_only() {
            return false;
        }
        self.send(frame);
        true
    }

    /// Says hello again when called, without keeping the guest alive: for a transport the guest owns.
    pub(crate) fn hello_again(&self) -> impl Fn() + 'static {
        let weak = Rc::downgrade(&self.inner);
        move || {
            if let Some(inner) = weak.upgrade() {
                Self { inner }.say_hello();
            }
        }
    }

    fn say_hello(&self) {
        let (since, watching) = {
            let mut s = self.inner.state.borrow_mut();
            if s.view.phase == GuestPhase::Ended {
                return;
            }
            if s.view.phase == GuestPhase::Reconnecting {
                s.view.phase = GuestPhase::Connecting;
            }
            (s.since, s.watching.clone())
        };
        self.send(GuestFrame::Hello {
            protocol: json!(COLLAB_PROTOCOL_VERSION),
            name: self.inner.name.clone(),
            write_token: self.inner.write_token.clone(),
            since: (since > 0).then_some(since),
        });
        // The host keys lane subscriptions by peer id, and a reconnect gets a new one.
        if watching != "master" {
            self.send(GuestFrame::Watch { target: watching });
        }
    }

    fn on_frame(&self, frame: Frame) {
        let Frame::Host(frame) = frame else {
            return;
        };
        if self.ended() {
            return;
        }
        let hooks = &self.inner.hooks;
        match frame {
            HostFrame::Welcome(w) => {
                self.apply_welcome(&w);
                hooks.welcome(&w);
                hooks.view_changed();
            }
            HostFrame::Event { event, lane, seq } => self.on_live_event(&event, lane, seq),
            HostFrame::LaneSync { lane, transcript } => hooks.lane_sync(&lane, &transcript),
            HostFrame::State {
                participants,
                model,
                context_pct,
                posture,
            } => {
                self.clear_retry_note();
                {
                    let mut s = self.inner.state.borrow_mut();
                    s.view.participants.clone_from(&participants);
                    s.view.model.clone_from(&model);
                    s.view.context_pct = context_pct;
                    s.posture = posture.unwrap_or(Posture::STRICT);
                }
                hooks.state(&participants, &model, context_pct);
                hooks.view_changed();
            }
            HostFrame::Options(options) => {
                self.inner.state.borrow_mut().view.options = Some(options.clone());
                hooks.options(&options);
                hooks.view_changed();
            }
            HostFrame::UserTurn { text, from, seq } => {
                if let Some(seq) = seq {
                    let mut s = self.inner.state.borrow_mut();
                    s.since = s.since.max(seq);
                }
                hooks.user_turn(&text, &from, seq);
            }
            HostFrame::Rejoin => self.say_hello(),
            HostFrame::Bye { reason } => {
                if reason.is_empty() {
                    self.end("the host ended the session");
                } else {
                    self.end(&reason);
                }
            }
            HostFrame::Error { message } => {
                self.inner.state.borrow_mut().view.note = Some(message.clone());
                hooks.error(&message);
                hooks.view_changed();
            }
        }
    }

    fn apply_welcome(&self, w: &Welcome) {
        let mut s = self.inner.state.borrow_mut();
        // A welcome that echoes `since` carries only what follows it: keep what is held up to there. Without
        // it the host's window replaces everything, the cursor included.
        let mut top = 0;
        if let Some(since) = w.since {
            s.view.transcript.retain(|t| t.seq.unwrap_or(0) <= since);
            s.view.transcript.extend(w.transcript.iter().cloned());
            top = s.since;
        } else {
            s.view.transcript.clone_from(&w.transcript);
        }
        for turn in w.transcript.iter().filter(|t| !t.live) {
            top = top.max(turn.seq.unwrap_or(0));
        }
        s.since = top;
        s.view.header = Some(w.header.clone());
        s.view.participants.clone_from(&w.participants);
        s.view.model.clone_from(&w.header.model);
        s.view.read_only = w.read_only;
        s.posture = w.posture.unwrap_or(Posture::STRICT);
        s.view.phase = GuestPhase::Live;
        s.retrying = false;
        s.view.note = None;
    }

    fn on_live_event(&self, event: &Value, lane: Option<String>, seq: Option<u64>) {
        let hooks = &self.inner.hooks;
        if self.clear_retry_note() {
            hooks.view_changed();
        }
        // A lane's event is never folded into the master transcript or its context gauge.
        if let Some(lane) = lane {
            hooks.lane_event(&lane, event);
            return;
        }
        hooks.event(event, seq);
        let changed = {
            let mut s = self.inner.state.borrow_mut();
            let kind = event.get("type").and_then(Value::as_str);
            if matches!(kind, Some("done" | "no-response"))
                && let Some(seq) = seq
            {
                s.since = s.since.max(seq);
            }
            let text = event.get("text").and_then(Value::as_str);
            if kind == Some("done")
                && let Some(text) = text.filter(|t| !js_trim(t).is_empty())
            {
                let mut turn = TranscriptTurn::new(Role::Assistant, text);
                turn.seq = seq;
                s.view.transcript.push(turn);
                true
            } else if kind == Some("usage")
                && let Some(size) = event.get("size").and_then(Value::as_f64)
                && size > 0.0
                && let Some(used) = event.get("used").and_then(Value::as_f64)
            {
                s.view.context_pct = Some((used / size * 100.0 + 0.5).floor().min(100.0));
                true
            } else {
                false
            }
        };
        if changed {
            hooks.view_changed();
        }
    }

    #[expect(clippy::fn_params_excessive_bools, reason = "the TS onClose signature")]
    fn on_close(&self, reason: &str, will_reconnect: bool) {
        if self.ended() {
            return;
        }
        if !will_reconnect {
            self.end(if reason.is_empty() {
                "disconnected"
            } else {
                reason
            });
            return;
        }
        {
            let mut s = self.inner.state.borrow_mut();
            s.view.phase = GuestPhase::Reconnecting;
            s.retrying = true;
            s.view.note = Some(format!("connection lost - retrying ({reason})"));
        }
        self.inner.hooks.view_changed();
    }

    /// A live frame means the link recovered. A terminal or refusal note is not touched.
    fn clear_retry_note(&self) -> bool {
        let mut s = self.inner.state.borrow_mut();
        if !s.retrying {
            return false;
        }
        s.retrying = false;
        s.view.phase = GuestPhase::Live;
        s.view.note = None;
        true
    }

    fn end(&self, reason: &str) {
        {
            let mut s = self.inner.state.borrow_mut();
            if s.view.phase == GuestPhase::Ended {
                return;
            }
            s.view.phase = GuestPhase::Ended;
            s.view.note = Some(reason.to_owned());
        }
        self.inner.hooks.end(reason);
        self.inner.hooks.view_changed();
    }
}
