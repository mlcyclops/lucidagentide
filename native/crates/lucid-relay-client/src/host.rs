// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/host.ts`: the sharing side. It answers a guest's `hello` with a `welcome`, mirrors
//! every chat event, keeps the roster and a journal of turns, and lets only an edit guest drive anything,
//! through [`HostHooks`].
//!
//! A guest is untrusted: [`MAX_GUESTS`] in the roster, each frame paid for from a per-guest and a shared rate
//! limit, and every text, id and image list it hands to a hook is bounded.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use base64::Engine as _;
use serde_json::Value;

use crate::fanout_host::{FanoutHostTransport, GuestLink, RelayControlMessage};
use crate::frames::{
    Access, AnswerScope, COLLAB_PROTOCOL_VERSION, CollabOptions, Frame, GuestFrame, HostFrame,
    Participant, PeerRole, Posture, PromptAudio, SessionHeader, SttSource, Welcome,
};
use crate::lane_transcript::LaneToolCode;
use crate::relay_client::CollabSocket;
use crate::support::{
    Bucket, Clock, ControlHandler, FrameHandler, OpenHandler, Take, collapse_ws, js_trim,
    system_clock, utf16_len, utf16_prefix,
};
use crate::turn_journal::{
    DEFAULT_REPLAY_BUDGET_BYTES, JournalEvent, TRANSCRIPT_CLIP, ToolStart, TranscriptTurn,
    TurnJournal, bound_transcript, clip,
};

/// Fresh-join replay window in turns.
pub const DEFAULT_TRANSCRIPT_LIMIT: usize = 40;

/// Most guests in one roster.
pub const MAX_GUESTS: usize = 64;

/// Longest prompt or operator note handed to a hook, in UTF-16 units (the app's own cut).
pub const MAX_GUEST_TEXT_UNITS: usize = 20_000;

/// Most images kept from one prompt.
pub const MAX_GUEST_IMAGES: usize = 6;

const MAX_NAME_UNITS: usize = 48;
const MAX_ID_UNITS: usize = 256;
/// Peers with a rate limit of their own; a frame from one more is dropped.
const MAX_BUCKETS: usize = 2 * MAX_GUESTS;
const PEER_BURST: f64 = 40.0;
const PEER_PER_SECOND: f64 = 5.0;
const SHARED_BURST: f64 = 400.0;
const SHARED_PER_SECOND: f64 = 100.0;
/// What a frame that makes the host send a replay costs; any other costs 1.
const REPLAY_COST: f64 = 5.0;

/// The slice of a transport the host drives.
pub trait HostTransport {
    /// Sets the handler for every (re)connect.
    fn set_on_open(&self, sink: OpenHandler);
    /// Sets the handler for inbound frames.
    fn set_on_frame(&self, sink: FrameHandler);
    /// Sets the handler for relay control messages.
    fn set_on_control(&self, sink: ControlHandler);
    /// Opens the connection.
    fn connect(&self);
    /// Sends to `target_peer`, 0 meaning everyone.
    fn send(&self, frame: &Frame, target_peer: u32);
    /// Closes.
    fn close(&self);
}

impl HostTransport for CollabSocket {
    fn set_on_open(&self, sink: OpenHandler) {
        Self::set_on_open(self, sink);
    }
    fn set_on_frame(&self, sink: FrameHandler) {
        Self::set_on_frame(self, sink);
    }
    fn set_on_control(&self, sink: ControlHandler) {
        Self::set_on_control(self, sink);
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

impl<L: GuestLink<Frame> + 'static> HostTransport for Rc<FanoutHostTransport<Frame, L>> {
    /// The fan-out has no connection of its own: whoever owns the socket calls
    /// [`FanoutHostTransport::reconcile`], which reports each dropped guest as gone.
    fn set_on_open(&self, _: OpenHandler) {}
    fn set_on_frame(&self, sink: FrameHandler) {
        FanoutHostTransport::set_on_frame(self, sink);
    }
    fn set_on_control(&self, sink: ControlHandler) {
        FanoutHostTransport::set_on_control(self, sink);
    }
    fn connect(&self) {}
    fn send(&self, frame: &Frame, target_peer: u32) {
        FanoutHostTransport::send(self, frame, target_peer);
    }
    fn close(&self) {
        FanoutHostTransport::close(self);
    }
}

/// An edit guest's prompt. `Debug` prints sizes only.
#[derive(Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the arguments of the TS callback"
)]
pub struct GuestPrompt {
    /// The text.
    pub text: String,
    /// Image data URLs, as sent: the composer validates them.
    pub images: Vec<String>,
    /// A voice clip that passed the shape, size and type check.
    pub audio: Option<PromptAudio>,
    /// Where the words were transcribed.
    pub stt_source: Option<SttSource>,
}

impl std::fmt::Debug for GuestPrompt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuestPrompt")
            .field("text_bytes", &self.text.len())
            .field("images", &self.images.len())
            .field("audio", &self.audio.is_some())
            .field("stt_source", &self.stt_source)
            .finish()
    }
}

/// A roster change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum ParticipantChange {
    /// A guest said hello.
    Join,
    /// The relay reported a guest gone.
    Leave,
}

/// What the app does for a guest. A guest reaches the session only through these, and there the host's scan
/// gate and approvals still apply. Every method defaults to doing nothing.
pub trait HostHooks {
    /// An edit guest sent a prompt.
    fn guest_prompt(&self, _prompt: GuestPrompt, _guest: &Participant) {}
    /// An edit guest stops the in-flight turn.
    fn guest_abort(&self, _guest: &Participant) {}
    /// An edit guest picked an offered model.
    fn guest_set_model(&self, _value: &str, _guest: &Participant) {}
    /// An edit guest picked an offered folder by id.
    fn guest_set_workspace(&self, _id: &str, _guest: &Participant) {}
    /// An edit guest prompts a fleet lane; an unknown lane is refused by the lane manager.
    fn guest_fleet_prompt(&self, _lane_id: &str, _text: &str, _guest: &Participant) {}
    /// An edit guest stops a lane.
    fn guest_fleet_stop(&self, _lane_id: &str, _guest: &Participant) {}
    /// An edit guest answers a lane's approval.
    #[expect(clippy::fn_params_excessive_bools, reason = "the TS callback")]
    fn guest_fleet_answer(
        &self,
        _lane_id: &str,
        _allow: bool,
        _scope: Option<AnswerScope>,
        _guest: &Participant,
    ) {
    }
    /// An edit guest injects a mid-turn note into `"master"` or a lane.
    fn guest_interject(&self, _target: &str, _text: &str, _guest: &Participant) {}
    /// A guest joined or left.
    fn participant(&self, _change: ParticipantChange, _guest: &Participant) {}
    /// The host's stance, read on every push and prompt. `None` (unknown) is the strictest.
    fn posture(&self) -> Option<Posture> {
        None
    }
    /// A lane's recent turns, sent to a guest that starts watching it.
    fn lane_transcript(&self, _lane_id: &str) -> Vec<TranscriptTurn> {
        Vec::new()
    }
}

struct NoHooks;
impl HostHooks for NoHooks {}

/// `HostStartOpts`.
#[expect(clippy::exhaustive_structs, reason = "built by `new`, then fields set")]
pub struct HostStartOpts {
    /// The session.
    pub header: SessionHeader,
    /// The full link's write token; `None` for a view-only room.
    pub write_token: Option<Vec<u8>>,
    /// Whether a guest with the token may drive the host. Off by default.
    pub allow_guest_write: bool,
    /// Fresh-join replay window; `None` is [`DEFAULT_TRANSCRIPT_LIMIT`], 0 keeps everything retained.
    pub transcript_limit: Option<usize>,
    /// Models and folders offered to edit guests.
    pub options: Option<CollabOptions>,
    /// The app's side.
    pub hooks: Rc<dyn HostHooks>,
    /// Milliseconds for the rate limit.
    pub clock: Option<Clock>,
}

impl std::fmt::Debug for HostStartOpts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostStartOpts")
            .field("allow_guest_write", &self.allow_guest_write)
            .finish_non_exhaustive()
    }
}

impl HostStartOpts {
    /// A view-only share of `header` with no hooks.
    #[must_use]
    pub fn new(header: SessionHeader) -> Self {
        Self {
            header,
            write_token: None,
            allow_guest_write: false,
            transcript_limit: None,
            options: None,
            hooks: Rc::new(NoHooks),
            clock: None,
        }
    }
}

struct State {
    header: SessionHeader,
    model: String,
    context_pct: Option<f64>,
    options: Option<CollabOptions>,
    /// Join order; a repeated hello keeps its place.
    participants: Vec<Participant>,
    /// (peer, lane it watches); the master session is not listed.
    watching: Vec<(u32, String)>,
    journal: TurnJournal,
    buckets: Vec<(u32, Bucket)>,
    shared: Bucket,
    stopped: bool,
}

struct Inner {
    transport: Box<dyn HostTransport>,
    hooks: Rc<dyn HostHooks>,
    write_token: Option<String>,
    allow_guest_write: bool,
    transcript_limit: usize,
    clock: Clock,
    state: RefCell<State>,
}

/// A live share. A handle: clones share it. Hooks run with no internal borrow held.
#[derive(Clone)]
pub struct CollabHost {
    inner: Rc<Inner>,
}

impl std::fmt::Debug for CollabHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = self.inner.state.borrow();
        f.debug_struct("CollabHost")
            .field("guests", &s.participants.len())
            .field("stopped", &s.stopped)
            .finish_non_exhaustive()
    }
}

impl CollabHost {
    /// A share over `transport`, not yet started.
    pub fn new(transport: impl HostTransport + 'static, opts: HostStartOpts) -> Self {
        let clock = opts.clock.unwrap_or_else(system_clock);
        let limit = opts.transcript_limit.unwrap_or(DEFAULT_TRANSCRIPT_LIMIT);
        let now = clock();
        Self {
            inner: Rc::new(Inner {
                transport: Box::new(transport),
                hooks: opts.hooks,
                write_token: opts
                    .write_token
                    .filter(|t| !t.is_empty())
                    .map(|t| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(t)),
                allow_guest_write: opts.allow_guest_write,
                transcript_limit: limit,
                clock,
                state: RefCell::new(State {
                    model: opts.header.model.clone(),
                    header: opts.header,
                    context_pct: None,
                    options: opts.options,
                    participants: Vec::new(),
                    watching: Vec::new(),
                    journal: TurnJournal::with_max_turns(limit.saturating_mul(2)),
                    buckets: Vec::new(),
                    shared: Bucket::new(SHARED_BURST, SHARED_PER_SECOND, now),
                    stopped: false,
                }),
            }),
        }
    }

    /// Wires the transport and connects.
    pub fn start(&self) {
        let weak = Rc::downgrade(&self.inner);
        let upgrade = |weak: &Weak<Inner>| weak.upgrade().map(|inner| Self { inner });
        let w = Weak::clone(&weak);
        self.inner.transport.set_on_open(Box::new(move || {
            if let Some(host) = upgrade(&w) {
                host.drop_roster();
            }
        }));
        let w = Weak::clone(&weak);
        self.inner
            .transport
            .set_on_frame(Box::new(move |frame, from| {
                if let Some(host) = upgrade(&w) {
                    host.on_frame(frame, from);
                }
            }));
        self.inner.transport.set_on_control(Box::new(move |msg| {
            if let Some(host) = upgrade(&weak) {
                host.on_control(msg);
            }
        }));
        self.inner.transport.connect();
    }

    /// The joined guests.
    #[must_use]
    pub fn participants(&self) -> Vec<Participant> {
        self.inner.state.borrow().participants.clone()
    }

    /// How many guests are joined.
    #[must_use]
    pub fn participant_count(&self) -> usize {
        self.inner.state.borrow().participants.len()
    }

    /// Journals a prompt and broadcasts it live; `from` defaults to the host's name.
    pub fn push_user_turn(&self, text: &str, from: Option<&str>) {
        let frame = {
            let mut s = self.inner.state.borrow_mut();
            let seq = s.journal.user(text, from);
            if s.stopped {
                return;
            }
            let from = from
                .filter(|f| !f.is_empty())
                .or_else(|| Some(s.header.host_name.as_str()).filter(|h| !h.is_empty()))
                .unwrap_or("host")
                .to_owned();
            HostFrame::UserTurn {
                text: clip(text, TRANSCRIPT_CLIP).into_owned(),
                from,
                seq: Some(seq),
            }
        };
        self.send(frame, 0);
    }

    /// Replaces the offered models and folders: everyone gets the new state, edit guests the lists.
    pub fn set_options(&self, options: Option<CollabOptions>) {
        let editors: Vec<u32> = {
            let mut s = self.inner.state.borrow_mut();
            if s.stopped {
                return;
            }
            s.options.clone_from(&options);
            if let Some(active) = options.as_ref().map(|o| &o.active_model)
                && !active.is_empty()
            {
                s.model.clone_from(active);
                s.header.model.clone_from(active);
            }
            s.participants
                .iter()
                .filter(|p| p.access == Access::Edit)
                .map(|p| p.peer_id)
                .collect()
        };
        self.broadcast_state();
        if let Some(options) = options {
            for peer in editors {
                self.send(HostFrame::Options(options.clone()), peer);
            }
        }
    }

    /// Mirrors one `ChatEvent`. With a `lane`, only to the guests watching it, outside the journal.
    pub fn push_event(&self, event: &Value, lane: Option<&str>) {
        if self.inner.state.borrow().stopped {
            return;
        }
        if let Some(lane) = lane.filter(|l| !l.is_empty()) {
            let watchers: Vec<u32> = self
                .inner
                .state
                .borrow()
                .watching
                .iter()
                .filter(|(_, target)| target == lane)
                .map(|(peer, _)| *peer)
                .collect();
            for peer in watchers {
                let frame = HostFrame::Event {
                    event: event.clone(),
                    lane: Some(lane.to_owned()),
                    seq: None,
                };
                self.send(frame, peer);
            }
            return;
        }
        let seq = {
            let mut s = self.inner.state.borrow_mut();
            let seq = s.journal.fold(journal_event(event));
            if let Some(pct) = context_pct(event) {
                s.context_pct = Some(pct);
            }
            seq
        };
        let frame = HostFrame::Event {
            event: event.clone(),
            lane: None,
            seq,
        };
        self.send(frame, 0);
    }

    /// Whether any guest watches `lane_id`.
    #[must_use]
    pub fn lane_watched(&self, lane_id: &str) -> bool {
        self.inner
            .state
            .borrow()
            .watching
            .iter()
            .any(|(_, target)| target == lane_id)
    }

    /// Ends the share: `bye`, empty roster, transport closed. Idempotent.
    pub fn stop(&self, reason: &str) {
        {
            let mut s = self.inner.state.borrow_mut();
            if s.stopped {
                return;
            }
            s.stopped = true;
        }
        self.send(
            HostFrame::Bye {
                reason: reason.to_owned(),
            },
            0,
        );
        {
            let mut s = self.inner.state.borrow_mut();
            s.participants.clear();
        }
        self.inner.transport.close();
    }

    // --- internals ---

    fn send(&self, frame: HostFrame, target_peer: u32) {
        self.inner.transport.send(&Frame::Host(frame), target_peer);
    }

    fn refuse(&self, message: impl Into<String>, peer: u32) {
        self.send(
            HostFrame::Error {
                message: message.into(),
            },
            peer,
        );
    }

    /// Charges `cost` to the guest's and the shared limit.
    fn admit(&self, peer: u32, cost: f64) -> bool {
        let now = (self.inner.clock)();
        let take = {
            let mut s = self.inner.state.borrow_mut();
            let index = match s.buckets.iter().position(|(p, _)| *p == peer) {
                Some(index) => index,
                None if s.buckets.len() < MAX_BUCKETS => {
                    let bucket = Bucket::new(PEER_BURST, PEER_PER_SECOND, now);
                    s.buckets.push((peer, bucket));
                    s.buckets.len() - 1
                }
                None => return false,
            };
            match s.buckets[index].1.take(cost, now) {
                Take::Granted => s.shared.take(cost, now),
                refused @ Take::Refused { .. } => refused,
            }
        };
        if take == (Take::Refused { first: true }) {
            self.refuse("too many messages, slow down", peer);
        }
        take == Take::Granted
    }

    fn on_frame(&self, frame: Frame, from: u32) {
        let Frame::Guest(frame) = frame else {
            return;
        };
        if self.inner.state.borrow().stopped {
            return;
        }
        let cost = match frame {
            GuestFrame::Hello { .. } | GuestFrame::Watch { .. } => REPLAY_COST,
            _ => 1.0,
        };
        if !self.admit(from, cost) {
            return;
        }
        match frame {
            GuestFrame::Hello {
                protocol,
                name,
                write_token,
                since,
            } => self.on_hello(&protocol, &name, write_token.as_deref(), since, from),
            // A subscription, not a write: a view guest may look at a lane.
            GuestFrame::Watch { target } => self.on_watch(&target, from),
            write => self.on_guest_write(write, from),
        }
    }

    fn on_guest_write(&self, frame: GuestFrame, from: u32) {
        let guest = self
            .inner
            .state
            .borrow()
            .participants
            .iter()
            .find(|p| p.peer_id == from && p.access == Access::Edit)
            .cloned();
        let Some(guest) = guest else {
            self.refuse(
                "you are watching read-only - the host shared a view link",
                from,
            );
            return;
        };
        let hooks = &self.inner.hooks;
        match frame {
            GuestFrame::Prompt {
                text,
                images,
                audio,
                stt_source,
            } => {
                let posture = self.posture();
                if stt_source == Some(SttSource::DeviceCloud) && posture.cui && posture.lockdown {
                    self.refuse(
                        "this session is CUI with model lockdown on, so a cloud-transcribed voice message is refused: hold the mic button and this desktop will transcribe it offline",
                        from,
                    );
                    return;
                }
                let mut images = images.unwrap_or_default();
                images.truncate(MAX_GUEST_IMAGES);
                let audio = audio.filter(PromptAudio::is_valid);
                if !js_trim(&text).is_empty() || !images.is_empty() || audio.is_some() {
                    let text = utf16_prefix(&text, MAX_GUEST_TEXT_UNITS).into_owned();
                    let prompt = GuestPrompt {
                        text,
                        images,
                        audio,
                        stt_source,
                    };
                    hooks.guest_prompt(prompt, &guest);
                }
            }
            GuestFrame::Abort => hooks.guest_abort(&guest),
            GuestFrame::SetModel { value } => {
                let offered = self.offered(|o| o.models.iter().any(|m| m.value == value));
                if offered {
                    hooks.guest_set_model(&value, &guest);
                } else {
                    self.refuse("that model isn't available in this session", from);
                }
            }
            GuestFrame::SetWorkspace { id } => {
                let offered = self.offered(|o| o.workspaces.iter().any(|w| w.id == id));
                if offered {
                    hooks.guest_set_workspace(&id, &guest);
                } else {
                    self.refuse("that folder isn't available in this session", from);
                }
            }
            GuestFrame::FleetPrompt { lane_id, text } => {
                if is_id(&lane_id) && !js_trim(&text).is_empty() {
                    let text = utf16_prefix(&text, MAX_GUEST_TEXT_UNITS);
                    hooks.guest_fleet_prompt(&lane_id, &text, &guest);
                }
            }
            GuestFrame::FleetStop { lane_id } => {
                if is_id(&lane_id) {
                    hooks.guest_fleet_stop(&lane_id, &guest);
                }
            }
            GuestFrame::FleetAnswer {
                lane_id,
                allow,
                scope,
            } => {
                if is_id(&lane_id) {
                    hooks.guest_fleet_answer(&lane_id, allow, scope, &guest);
                }
            }
            GuestFrame::Interject { target, text } => {
                if is_id(&target) && !js_trim(&text).is_empty() {
                    let text = utf16_prefix(&text, MAX_GUEST_TEXT_UNITS);
                    hooks.guest_interject(&target, &text, &guest);
                }
            }
            GuestFrame::Hello { .. } | GuestFrame::Watch { .. } => {}
        }
    }

    fn offered(&self, found: impl Fn(&CollabOptions) -> bool) -> bool {
        self.inner
            .state
            .borrow()
            .options
            .as_ref()
            .is_some_and(found)
    }

    fn on_hello(
        &self,
        protocol: &Value,
        name: &str,
        write_token: Option<&str>,
        since: Option<u64>,
        from: u32,
    ) {
        let speaks = protocol
            .as_f64()
            .is_some_and(|p| (p - f64::from(COLLAB_PROTOCOL_VERSION)).abs() < f64::EPSILON);
        if !speaks {
            let sent = match protocol {
                Value::String(s) => s.clone(),
                Value::Null => "undefined".to_owned(),
                other => other.to_string(),
            };
            self.refuse(
                format!(
                    "protocol mismatch: host speaks v{COLLAB_PROTOCOL_VERSION}, guest sent v{sent}"
                ),
                from,
            );
            return;
        }
        let can_write = self.inner.allow_guest_write && self.token_matches(write_token);
        let cleaned = clean_name(name);
        let guest = Participant {
            peer_id: from,
            name: if cleaned.is_empty() {
                format!("guest-{from}")
            } else {
                cleaned
            },
            role: PeerRole::Guest,
            access: if can_write {
                Access::Edit
            } else {
                Access::View
            },
        };
        let full = {
            let mut s = self.inner.state.borrow_mut();
            if let Some(known) = s.participants.iter_mut().find(|p| p.peer_id == from) {
                known.clone_from(&guest);
                false
            } else if s.participants.len() < MAX_GUESTS {
                s.participants.push(guest.clone());
                false
            } else {
                true
            }
        };
        if full {
            self.refuse("this share is full", from);
            return;
        }
        self.inner
            .hooks
            .participant(ParticipantChange::Join, &guest);

        let posture = self.posture();
        let welcome = {
            let s = self.inner.state.borrow();
            let (transcript, complete) = replay(&s.journal, since, self.inner.transcript_limit);
            Welcome {
                protocol: f64::from(COLLAB_PROTOCOL_VERSION),
                header: s.header.clone(),
                transcript,
                participants: s.participants.clone(),
                read_only: !can_write,
                posture: Some(posture),
                since,
                complete,
            }
        };
        self.send(HostFrame::Welcome(Box::new(welcome)), from);
        self.broadcast_state();
        let options = self.inner.state.borrow().options.clone();
        if can_write && let Some(options) = options {
            self.send(HostFrame::Options(options), from);
        }
    }

    fn on_watch(&self, target: &str, from: u32) {
        let target = js_trim(target);
        {
            let mut s = self.inner.state.borrow_mut();
            if !s.participants.iter().any(|p| p.peer_id == from) || utf16_len(target) > MAX_ID_UNITS
            {
                return;
            }
            s.watching.retain(|(peer, _)| *peer != from);
            if target.is_empty() || target == "master" {
                return;
            }
            s.watching.push((from, target.to_owned()));
        }
        let turns = self.inner.hooks.lane_transcript(target);
        let transcript = bound_transcript(&turns, DEFAULT_REPLAY_BUDGET_BYTES).turns;
        let frame = HostFrame::LaneSync {
            lane: target.to_owned(),
            transcript,
        };
        self.send(frame, from);
    }

    fn on_control(&self, msg: RelayControlMessage) {
        let RelayControlMessage::PeerLeft { peer } = msg else {
            // A guest registers by its own hello, with its name and token.
            return;
        };
        let gone = {
            let mut s = self.inner.state.borrow_mut();
            if s.stopped {
                return;
            }
            s.watching.retain(|(p, _)| *p != peer);
            s.buckets.retain(|(p, _)| *p != peer);
            let index = s.participants.iter().position(|p| p.peer_id == peer);
            index.map(|i| s.participants.remove(i))
        };
        if let Some(gone) = gone {
            self.inner
                .hooks
                .participant(ParticipantChange::Leave, &gone);
            self.broadcast_state();
        }
    }

    /// Stricter than the original: a (re)opened transport starts with an empty roster, and a guest says hello,
    /// with its token, again.
    fn drop_roster(&self) {
        let gone = {
            let mut s = self.inner.state.borrow_mut();
            s.watching.clear();
            s.buckets.clear();
            std::mem::take(&mut s.participants)
        };
        if gone.is_empty() {
            return;
        }
        for guest in gone {
            self.inner
                .hooks
                .participant(ParticipantChange::Leave, &guest);
        }
        self.broadcast_state();
    }

    fn token_matches(&self, presented: Option<&str>) -> bool {
        match (&self.inner.write_token, presented) {
            (Some(want), Some(got)) if want.len() == got.len() => {
                want.bytes()
                    .zip(got.bytes())
                    .fold(0, |diff, (a, b)| diff | (a ^ b))
                    == 0
            }
            _ => false,
        }
    }

    fn posture(&self) -> Posture {
        self.inner.hooks.posture().unwrap_or(Posture::STRICT)
    }

    fn broadcast_state(&self) {
        let posture = self.posture();
        let frame = {
            let s = self.inner.state.borrow();
            HostFrame::State {
                participants: s.participants.clone(),
                model: s.model.clone(),
                context_pct: s.context_pct,
                posture: Some(posture),
            }
        };
        self.send(frame, 0);
    }
}

fn is_id(s: &str) -> bool {
    !s.is_empty() && utf16_len(s) <= MAX_ID_UNITS
}

/// A guest's display name: control characters out, whitespace collapsed, cut to 48 units.
fn clean_name(name: &str) -> String {
    let spaced: String = name
        .chars()
        .map(|c| if c.is_ascii_control() { ' ' } else { c })
        .collect();
    utf16_prefix(&collapse_ws(&spaced), MAX_NAME_UNITS).into_owned()
}

/// The welcome transcript and whether it covers every turn after `since`.
fn replay(journal: &TurnJournal, since: Option<u64>, limit: usize) -> (Vec<TranscriptTurn>, bool) {
    let mut r = journal.since(since);
    if since.is_none() && limit > 0 {
        let live = r.turns.pop_if(|t| t.live);
        let drop = r.turns.len().saturating_sub(limit);
        r.turns.drain(..drop);
        r.turns.extend(live);
    }
    let bounded = bound_transcript(&r.turns, DEFAULT_REPLAY_BUDGET_BYTES);
    (bounded.turns, r.complete && !bounded.trimmed)
}

/// The context fill a `usage` event reports.
fn context_pct(event: &Value) -> Option<f64> {
    if event.get("type").and_then(Value::as_str) != Some("usage") {
        return None;
    }
    let used = event.get("used").and_then(Value::as_f64)?;
    let size = event
        .get("size")
        .and_then(Value::as_f64)
        .filter(|s| *s > 0.0)?;
    Some((used / size * 100.0 + 0.5).floor().min(100.0))
}

/// The part of a `ChatEvent` the journal folds.
fn journal_event(e: &Value) -> JournalEvent {
    let text = |key: &str| e.get(key).and_then(Value::as_str);
    let string = |key: &str| text(key).unwrap_or_default().to_owned();
    match text("type") {
        Some("token") => JournalEvent::Token(string("text")),
        Some("thinking") => JournalEvent::Thinking(string("text")),
        Some("tool") => JournalEvent::Tool(ToolStart {
            id: text("id").filter(|i| !i.is_empty()).map(str::to_owned),
            name: text("name").unwrap_or("tool").to_owned(),
            detail: string("detail"),
            code: e.get("code").and_then(|c| {
                let part = |key: &str| c.get(key).and_then(Value::as_str).map(str::to_owned);
                Some(LaneToolCode {
                    path: part("path")?,
                    content: part("content"),
                    old_text: part("oldText"),
                    new_text: part("newText"),
                    patch: part("patch"),
                })
            }),
            input: text("input").map(str::to_owned),
            intent: text("intent").map(str::to_owned),
        }),
        Some("tool-meta") => JournalEvent::ToolMeta {
            id: string("id"),
            ok: e.get("ok").and_then(Value::as_bool),
            elapsed_ms: e.get("elapsedMs").and_then(Value::as_f64),
        },
        Some("block") => JournalEvent::Block {
            reason: string("reason"),
            severity: string("severity"),
        },
        Some("done") => JournalEvent::Done {
            text: text("text").map(str::to_owned),
        },
        Some("no-response") => JournalEvent::NoResponse,
        _ => JournalEvent::Other,
    }
}
