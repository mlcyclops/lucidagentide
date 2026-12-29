// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/frames.ts`: the payloads sealed into a collab envelope. The TS has types only; here
//! [`Frame::from_json`] is the boundary where a peer's object is checked, so a field of the wrong type is read as
//! absent and nothing downstream re-checks it.
//!
//! `Debug` of anything that carries a peer's text, a name or a token prints the type only.

use serde_json::{Map, Value};

use crate::lane_transcript::LaneToolCode;
use crate::signaling::{IceCandidate, SdpDescription, SignalMessage};
use crate::support::{js_number, utf16_prefix};
use crate::turn_journal::{GateBlock, Role, ToolRecord, TranscriptTurn};

/// Bumped when the frame shapes change incompatibly; a mismatched `hello` is refused.
pub const COLLAB_PROTOCOL_VERSION: u32 = 1;

/// Hard cap for a voice clip.
pub const MAX_PROMPT_AUDIO_BYTES: usize = 4 * 1024 * 1024;

/// Longest SDP blob a signal may carry, in bytes.
pub const MAX_SDP_BYTES: usize = 64 * 1024;

/// Longest ICE candidate line a signal may carry, in bytes.
pub const MAX_ICE_BYTES: usize = 4 * 1024;

/// Longest id of a write, in bytes. A longer one is read as absent.
pub const MAX_WID_LENGTH: usize = 64;

const MAX_FRAME_VALUES: usize = 200_000;

macro_rules! opaque_debug {
    ($($name:ident),+) => {$(
        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct(stringify!($name)).finish_non_exhaustive()
            }
        }
    )+};
}

opaque_debug!(
    Participant,
    SessionHeader,
    ModelChoice,
    WorkspaceOption,
    CollabOptions,
    PromptAudio,
    Welcome
);

/// What a participant may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum Access {
    /// Watch only.
    View,
    /// Drive the host session.
    Edit,
}

/// Which side of the share a participant is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum PeerRole {
    /// The sharing side.
    Host,
    /// A joined guest.
    Guest,
}

/// `CollabParticipant`.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct Participant {
    /// The relay-assigned peer id.
    pub peer_id: u32,
    /// Display name.
    pub name: String,
    /// Host or guest.
    pub role: PeerRole,
    /// View or edit.
    pub access: Access,
}

/// `CollabSessionHeader`: the shared session's identity, metadata only.
#[derive(Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct SessionHeader {
    /// Session id.
    pub session_id: String,
    /// Title.
    pub title: String,
    /// Model name.
    pub model: String,
    /// The host's display name.
    pub host_name: String,
    /// UNIX milliseconds.
    pub started_at: f64,
}

/// A model the host offers to an edit guest.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct ModelChoice {
    /// The model option value.
    pub value: String,
    /// Display name.
    pub name: String,
}

/// A folder the host offers to an edit guest, by opaque id. A path never crosses the wire.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct WorkspaceOption {
    /// Host-minted token.
    pub id: String,
    /// Folder basename.
    pub name: String,
    /// Whether it is a git checkout.
    pub is_git: bool,
}

/// The allowlists an edit guest may pick from.
#[derive(Clone, PartialEq, Eq, Default)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct CollabOptions {
    /// Offered models.
    pub models: Vec<ModelChoice>,
    /// The model in use.
    pub active_model: String,
    /// Offered folders.
    pub workspaces: Vec<WorkspaceOption>,
    /// The folder in use.
    pub active_workspace_id: Option<String>,
}

/// The host's CUI and model lockdown stance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct Posture {
    /// The session is designated CUI.
    pub cui: bool,
    /// Model lockdown is on.
    pub lockdown: bool,
}

impl Posture {
    /// The strictest stance, used until a host frame says otherwise.
    pub const STRICT: Self = Self {
        cui: true,
        lockdown: true,
    };
}

/// A push-to-talk clip riding a prompt.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct PromptAudio {
    /// Base64 payload.
    pub b64: String,
    /// Media type.
    pub mime: String,
}

impl PromptAudio {
    /// `validPromptAudio`: shape, size and media type, checked on both ends.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        const KINDS: [&str; 9] = [
            "wav", "x-wav", "wave", "webm", "mp4", "m4a", "mpeg", "ogg", "aac",
        ];
        // `length > (MAX * 4) / 3 + 4` in floating point.
        let max = MAX_PROMPT_AUDIO_BYTES * 4 / 3 + 4;
        if self.b64.is_empty() || self.b64.len() > max {
            return false;
        }
        if !self
            .b64
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        {
            return false;
        }
        let Some((top, rest)) = self.mime.split_once('/') else {
            return false;
        };
        let kind = rest.split_once(';').map_or(rest, |(kind, _)| kind);
        top.eq_ignore_ascii_case("audio") && KINDS.iter().any(|k| kind.eq_ignore_ascii_case(k))
    }

    fn from_json(value: &Value) -> Option<Self> {
        let audio = Self {
            b64: value.get("b64")?.as_str()?.to_owned(),
            mime: value.get("mime")?.as_str()?.to_owned(),
        };
        audio.is_valid().then_some(audio)
    }
}

/// Where a prompt's words were transcribed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum SttSource {
    /// On the phone.
    DeviceLocal,
    /// By the browser vendor's servers.
    DeviceCloud,
    /// By the desktop, offline.
    Host,
}

impl SttSource {
    /// The wire literal.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DeviceLocal => "device-local",
            Self::DeviceCloud => "device-cloud",
            Self::Host => "host",
        }
    }

    /// `validSttSource`: only the three known literals.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "device-local" => Some(Self::DeviceLocal),
            "device-cloud" => Some(Self::DeviceCloud),
            "host" => Some(Self::Host),
            _ => None,
        }
    }
}

/// How long a fleet approval answer lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum AnswerScope {
    /// This ask only.
    Once,
    /// The lane's lifetime.
    Session,
}

impl AnswerScope {
    fn as_str(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Session => "session",
        }
    }

    /// Anything but the two known words is none.
    fn read(v: &Value) -> Option<Self> {
        match text(v, "scope")? {
            "once" => Some(Self::Once),
            "session" => Some(Self::Session),
            _ => None,
        }
    }
}

/// The initial sync a joining guest receives.
#[derive(Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct Welcome {
    /// Protocol version.
    pub protocol: f64,
    /// The session.
    pub header: SessionHeader,
    /// Replayed turns.
    pub transcript: Vec<TranscriptTurn>,
    /// The roster.
    pub participants: Vec<Participant>,
    /// Whether this guest joined with a view link.
    pub read_only: bool,
    /// The host's stance; absent means the guest assumes the strictest.
    pub posture: Option<Posture>,
    /// Echo of `hello.since`.
    pub since: Option<u64>,
    /// False when the replay no longer covers every turn after `since`.
    pub complete: bool,
}

/// Frames the host sends.
#[derive(Clone, PartialEq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum HostFrame {
    /// The initial sync.
    Welcome(Box<Welcome>),
    /// One live chat event.
    Event {
        /// The `ChatEvent`, as the renderer speaks it.
        event: Value,
        /// Set for a fleet lane's conversation.
        lane: Option<String>,
        /// The journal turn it folds into.
        seq: Option<u64>,
    },
    /// Roster, model and context fill.
    State {
        /// The roster.
        participants: Vec<Participant>,
        /// Model name.
        model: String,
        /// Context fill, percent.
        context_pct: Option<f64>,
        /// The host's stance.
        posture: Option<Posture>,
    },
    /// The pickable models and folders (edit guests only).
    Options(CollabOptions),
    /// A prompt submitted on the host.
    UserTurn {
        /// The prompt.
        text: String,
        /// Its author.
        from: String,
        /// Journal turn.
        seq: Option<u64>,
    },
    /// The share ended.
    Bye {
        /// Why.
        reason: String,
    },
    /// A refusal.
    Error {
        /// Why.
        message: String,
        /// The refused write, by the id it came with.
        wid: Option<String>,
    },
    /// The replay of a lane the guest started watching.
    LaneSync {
        /// The lane id.
        lane: String,
        /// Its recent turns.
        transcript: Vec<TranscriptTurn>,
    },
    /// The host has a new relay connection and knows nobody on it: every guest says hello again.
    Rejoin,
}

/// Frames a guest sends.
#[derive(Clone, PartialEq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum GuestFrame {
    /// A guest introduces itself.
    Hello {
        /// The guest's protocol version, as sent.
        protocol: Value,
        /// Display name.
        name: String,
        /// Present only from a full link.
        write_token: Option<String>,
        /// Highest settled turn the guest holds.
        since: Option<u64>,
    },
    /// Run a prompt in the host session.
    Prompt {
        /// The text.
        text: String,
        /// Image data URLs.
        images: Option<Vec<String>>,
        /// A voice clip.
        audio: Option<PromptAudio>,
        /// Transcription provenance.
        stt_source: Option<SttSource>,
    },
    /// Stop the in-flight turn.
    Abort,
    /// Switch the model.
    SetModel {
        /// An offered model value.
        value: String,
    },
    /// Switch the folder.
    SetWorkspace {
        /// An offered folder id.
        id: String,
    },
    /// Prompt a fleet lane.
    FleetPrompt {
        /// The lane.
        lane_id: String,
        /// The text.
        text: String,
    },
    /// Stop a fleet lane.
    FleetStop {
        /// The lane.
        lane_id: String,
    },
    /// Answer a lane's approval.
    FleetAnswer {
        /// The lane.
        lane_id: String,
        /// The id of the request the guest showed; an older guest sends none.
        ask_id: Option<String>,
        /// Allow or deny.
        allow: bool,
        /// How long.
        scope: Option<AnswerScope>,
    },
    /// A mid-turn operator note.
    Interject {
        /// `"master"` or a lane id.
        target: String,
        /// The note.
        text: String,
    },
    /// Which conversation the guest is looking at.
    Watch {
        /// `"master"` or a lane id.
        target: String,
    },
}

/// `LucidCollabFrame`.
#[derive(Clone, PartialEq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum Frame {
    /// Host to guest.
    Host(HostFrame),
    /// Guest to host.
    Guest(GuestFrame),
    /// Guest to host: a write with an id of its own, which a refusal names.
    Write {
        /// The id, at most [`MAX_WID_LENGTH`] bytes.
        wid: String,
        /// The write: neither a `hello` nor a `watch`.
        frame: GuestFrame,
    },
    /// WebRTC signaling, either direction.
    Signal(SignalMessage),
}

impl std::fmt::Debug for HostFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HostFrame({})", self.kind())
    }
}

impl std::fmt::Debug for GuestFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "GuestFrame({})", self.kind())
    }
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Frame({})", self.kind())
    }
}

impl HostFrame {
    /// The wire `t`.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Welcome(_) => "welcome",
            Self::Event { .. } => "event",
            Self::State { .. } => "state",
            Self::Options(_) => "options",
            Self::UserTurn { .. } => "user-turn",
            Self::Bye { .. } => "bye",
            Self::Error { .. } => "error",
            Self::LaneSync { .. } => "lane-sync",
            Self::Rejoin => "rejoin",
        }
    }
}

impl GuestFrame {
    /// The wire `t`.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Hello { .. } => "hello",
            Self::Prompt { .. } => "prompt",
            Self::Abort => "abort",
            Self::SetModel { .. } => "set-model",
            Self::SetWorkspace { .. } => "set-workspace",
            Self::FleetPrompt { .. } => "fleet-prompt",
            Self::FleetStop { .. } => "fleet-stop",
            Self::FleetAnswer { .. } => "fleet-answer",
            Self::Interject { .. } => "interject",
            Self::Watch { .. } => "watch",
        }
    }

    /// Whether it drives the session, so only an edit guest may send it.
    pub(crate) fn is_write(&self) -> bool {
        !matches!(self, Self::Hello { .. } | Self::Watch { .. })
    }
}

struct Obj(Map<String, Value>);

impl Obj {
    fn tagged(t: &str) -> Self {
        Self(Map::new()).set("t", t)
    }
    fn set(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.0.insert(key.to_owned(), value.into());
        self
    }
    fn opt(self, key: &str, value: Option<impl Into<Value>>) -> Self {
        match value {
            Some(value) => self.set(key, value),
            None => self,
        }
    }
    fn done(self) -> Value {
        Value::Object(self.0)
    }
}

fn turns_json(turns: &[TranscriptTurn]) -> Value {
    turns.iter().map(TranscriptTurn::to_json).collect()
}

fn participants_json(participants: &[Participant]) -> Value {
    participants
        .iter()
        .map(|p| {
            let role = match p.role {
                PeerRole::Host => "host",
                PeerRole::Guest => "guest",
            };
            let access = match p.access {
                Access::View => "view",
                Access::Edit => "edit",
            };
            Obj(Map::new())
                .set("peerId", p.peer_id)
                .set("name", p.name.as_str())
                .set("role", role)
                .set("access", access)
                .done()
        })
        .collect()
}

fn posture_json(p: Posture) -> Value {
    Obj(Map::new())
        .set("cui", p.cui)
        .set("lockdown", p.lockdown)
        .done()
}

fn header_json(h: &SessionHeader) -> Value {
    Obj(Map::new())
        .set("sessionId", h.session_id.as_str())
        .set("title", h.title.as_str())
        .set("model", h.model.as_str())
        .set("hostName", h.host_name.as_str())
        .set("startedAt", js_number(h.started_at))
        .done()
}

fn options_json(o: &CollabOptions) -> Value {
    let models: Value = o
        .models
        .iter()
        .map(|m| {
            Obj(Map::new())
                .set("value", m.value.as_str())
                .set("name", m.name.as_str())
                .done()
        })
        .collect();
    let workspaces: Value = o
        .workspaces
        .iter()
        .map(|w| {
            Obj(Map::new())
                .set("id", w.id.as_str())
                .set("name", w.name.as_str())
                .set("isGit", w.is_git)
                .done()
        })
        .collect();
    Obj(Map::new())
        .set("models", models)
        .set("activeModel", o.active_model.as_str())
        .set("workspaces", workspaces)
        .set(
            "activeWorkspaceId",
            o.active_workspace_id
                .clone()
                .map_or(Value::Null, Value::from),
        )
        .done()
}

fn signal_json(m: &SignalMessage) -> Value {
    match m {
        SignalMessage::Sdp(d) => Obj::tagged("sdp")
            .set(
                "sdp",
                Obj(Map::new())
                    .set("type", d.kind.as_str())
                    .set("sdp", d.sdp.as_str())
                    .done(),
            )
            .done(),
        SignalMessage::Ice(c) => Obj::tagged("ice")
            .set(
                "candidate",
                Obj(Map::new())
                    .set("candidate", c.candidate.as_str())
                    .opt("sdpMid", c.sdp_mid.as_deref())
                    .opt("sdpMLineIndex", c.sdp_m_line_index)
                    .opt("usernameFragment", c.username_fragment.as_deref())
                    .done(),
            )
            .done(),
        SignalMessage::Bye => Obj::tagged("bye").done(),
    }
}

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn owned(v: &Value, key: &str) -> String {
    text(v, key).unwrap_or_default().to_owned()
}

/// A non-negative integral JSON number (`Number.isInteger(n) && n >= 0`), saturating.
fn index(v: Option<&Value>) -> Option<u64> {
    let v = v?;
    v.as_u64().or_else(|| {
        let f = v.as_f64()?;
        (f >= 0.0 && f.fract() == 0.0).then(|| {
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "f is a non-negative integer; a float cast saturates"
            )]
            let n = f as u64;
            n
        })
    })
}

fn list<T>(v: &Value, key: &str, item: impl Fn(&Value) -> Option<T>) -> Vec<T> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(item).collect())
        .unwrap_or_default()
}

fn participant(v: &Value) -> Option<Participant> {
    Some(Participant {
        peer_id: u32::try_from(index(v.get("peerId"))?).ok()?,
        name: owned(v, "name"),
        role: if text(v, "role") == Some("host") {
            PeerRole::Host
        } else {
            PeerRole::Guest
        },
        access: if text(v, "access") == Some("edit") {
            Access::Edit
        } else {
            Access::View
        },
    })
}

/// `readPosture`: only an explicit `false` relaxes a half. `None` when there is no posture object.
fn posture(v: &Value) -> Option<Posture> {
    let p = v.get("posture").filter(|p| p.is_object() || p.is_array())?;
    Some(Posture {
        cui: p.get("cui") != Some(&Value::Bool(false)),
        lockdown: p.get("lockdown") != Some(&Value::Bool(false)),
    })
}

fn header(v: &Value) -> Option<SessionHeader> {
    let h = v.get("header").filter(|h| h.is_object())?;
    Some(SessionHeader {
        session_id: owned(h, "sessionId"),
        title: owned(h, "title"),
        model: owned(h, "model"),
        host_name: owned(h, "hostName"),
        started_at: h.get("startedAt").and_then(Value::as_f64).unwrap_or(0.0),
    })
}

fn options(v: &Value) -> Option<CollabOptions> {
    let o = v.get("options").filter(|o| o.is_object())?;
    Some(CollabOptions {
        models: list(o, "models", |m| {
            Some(ModelChoice {
                value: text(m, "value")?.to_owned(),
                name: owned(m, "name"),
            })
        }),
        active_model: owned(o, "activeModel"),
        workspaces: list(o, "workspaces", |w| {
            Some(WorkspaceOption {
                id: text(w, "id")?.to_owned(),
                name: owned(w, "name"),
                is_git: w.get("isGit") == Some(&Value::Bool(true)),
            })
        }),
        active_workspace_id: text(o, "activeWorkspaceId").map(str::to_owned),
    })
}

fn code(v: &Value) -> Option<LaneToolCode> {
    let part = |key: &str| text(v, key).map(str::to_owned);
    Some(LaneToolCode {
        path: part("path")?,
        content: part("content"),
        old_text: part("oldText"),
        new_text: part("newText"),
        patch: part("patch"),
    })
}

fn tool(v: &Value) -> Option<ToolRecord> {
    let count = |key: &str| index(v.get(key)).and_then(|n| usize::try_from(n).ok());
    Some(ToolRecord {
        id: text(v, "id").map(str::to_owned),
        name: text(v, "name")?.to_owned(),
        detail: owned(v, "detail"),
        code: v.get("code").and_then(code),
        input: text(v, "input").map(str::to_owned),
        intent: text(v, "intent").map(str::to_owned),
        ok: v.get("ok").and_then(Value::as_bool),
        elapsed_ms: v.get("elapsedMs").and_then(Value::as_f64),
        add: count("add"),
        del: count("del"),
    })
}

fn turn(v: &Value) -> Option<TranscriptTurn> {
    let role = match text(v, "role")? {
        "user" => Role::User,
        "assistant" => Role::Assistant,
        _ => return None,
    };
    let mut turn = TranscriptTurn::new(role, text(v, "text")?);
    turn.seq = index(v.get("seq"));
    turn.from = text(v, "from").map(str::to_owned);
    turn.thinking = text(v, "thinking").map(str::to_owned);
    turn.tools = v.get("tools").is_some().then(|| list(v, "tools", tool));
    turn.blocks = v.get("blocks").is_some().then(|| {
        list(v, "blocks", |b| {
            Some(GateBlock {
                reason: owned(b, "reason"),
                severity: owned(b, "severity"),
            })
        })
    });
    turn.error = text(v, "error").map(str::to_owned);
    turn.live = v.get("live") == Some(&Value::Bool(true));
    Some(turn)
}

/// `None` when a bounded field is over its limit or the shape is not one of the three messages.
fn signal(v: &Value) -> Option<SignalMessage> {
    let m = v.get("signal")?;
    let bounded = |v: &Value, key: &str, max: usize| {
        text(v, key).filter(|s| s.len() <= max).map(str::to_owned)
    };
    match text(m, "t")? {
        "sdp" => {
            let d = m.get("sdp")?;
            Some(SignalMessage::Sdp(SdpDescription {
                kind: bounded(d, "type", 16)?,
                sdp: bounded(d, "sdp", MAX_SDP_BYTES)?,
            }))
        }
        "ice" => {
            let c = m.get("candidate")?;
            Some(SignalMessage::Ice(IceCandidate {
                candidate: bounded(c, "candidate", MAX_ICE_BYTES)?,
                sdp_mid: bounded(c, "sdpMid", 256),
                sdp_m_line_index: c.get("sdpMLineIndex").and_then(Value::as_i64),
                username_fragment: bounded(c, "usernameFragment", 256),
            }))
        }
        "bye" => Some(SignalMessage::Bye),
        _ => None,
    }
}

fn wid(v: &Value) -> Option<String> {
    text(v, "wid")
        .filter(|w| !w.is_empty() && w.len() <= MAX_WID_LENGTH)
        .map(str::to_owned)
}

impl Frame {
    /// The wire `t`.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Host(f) => f.kind(),
            Self::Guest(f) | Self::Write { frame: f, .. } => f.kind(),
            Self::Signal(_) => "signal",
        }
    }

    /// The wire object, keys in the order the TS writes them.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut obj = Obj::tagged(self.kind());
        obj = match self {
            Self::Signal(m) => obj.set("signal", signal_json(m)),
            Self::Host(f) => match f {
                HostFrame::Welcome(w) => obj
                    .set("protocol", js_number(w.protocol))
                    .set("header", header_json(&w.header))
                    .set("transcript", turns_json(&w.transcript))
                    .set("participants", participants_json(&w.participants))
                    .set("readOnly", w.read_only)
                    .opt("posture", w.posture.map(posture_json))
                    .opt("since", w.since)
                    .opt("complete", (!w.complete).then_some(false)),
                HostFrame::Event { event, lane, seq } => obj
                    .set("event", event.clone())
                    .opt("lane", lane.as_deref())
                    .opt("seq", *seq),
                HostFrame::State {
                    participants,
                    model,
                    context_pct,
                    posture,
                } => obj
                    .set("participants", participants_json(participants))
                    .set("model", model.as_str())
                    .set("contextPct", context_pct.map_or(Value::Null, js_number))
                    .opt("posture", posture.map(posture_json)),
                HostFrame::Options(o) => obj.set("options", options_json(o)),
                HostFrame::UserTurn { text, from, seq } => obj
                    .set("text", text.as_str())
                    .set("from", from.as_str())
                    .opt("seq", *seq),
                HostFrame::Bye { reason } => obj.set("reason", reason.as_str()),
                HostFrame::Error { message, wid } => obj
                    .set("message", message.as_str())
                    .opt("wid", wid.as_deref()),
                HostFrame::LaneSync { lane, transcript } => obj
                    .set("lane", lane.as_str())
                    .set("transcript", turns_json(transcript)),
                HostFrame::Rejoin => obj,
            },
            Self::Guest(f) | Self::Write { frame: f, .. } => match f {
                GuestFrame::Hello {
                    protocol,
                    name,
                    write_token,
                    since,
                } => obj
                    .set("protocol", protocol.clone())
                    .set("name", name.as_str())
                    .opt("writeToken", write_token.as_deref())
                    .opt("since", *since),
                GuestFrame::Prompt {
                    text,
                    images,
                    audio,
                    stt_source,
                } => obj
                    .set("text", text.as_str())
                    .opt("images", images.clone())
                    .opt(
                        "audio",
                        audio.as_ref().map(|a| {
                            Obj(Map::new())
                                .set("b64", a.b64.as_str())
                                .set("mime", a.mime.as_str())
                                .done()
                        }),
                    )
                    .opt("sttSource", stt_source.map(SttSource::as_str)),
                GuestFrame::Abort => obj,
                GuestFrame::SetModel { value } => obj.set("value", value.as_str()),
                GuestFrame::SetWorkspace { id } => obj.set("id", id.as_str()),
                GuestFrame::FleetPrompt { lane_id, text } => obj
                    .set("laneId", lane_id.as_str())
                    .set("text", text.as_str()),
                GuestFrame::FleetStop { lane_id } => obj.set("laneId", lane_id.as_str()),
                GuestFrame::FleetAnswer {
                    lane_id,
                    ask_id,
                    allow,
                    scope,
                } => obj
                    .set("laneId", lane_id.as_str())
                    .opt("askId", ask_id.as_deref())
                    .set("allow", *allow)
                    .opt("scope", scope.map(AnswerScope::as_str)),
                GuestFrame::Interject { target, text } => obj
                    .set("target", target.as_str())
                    .set("text", text.as_str()),
                GuestFrame::Watch { target } => obj.set("target", target.as_str()),
            },
        };
        if let Self::Write { wid, .. } = self {
            obj = obj.set("wid", wid.as_str());
        }
        obj.done()
    }

    /// Reads a peer's object. `None` for an unknown `t` or a frame whose required part is missing.
    #[must_use]
    pub fn from_json(v: &Value) -> Option<Self> {
        match (Self::read(v)?, wid(v)) {
            (Self::Guest(frame), Some(wid)) if frame.is_write() => Some(Self::Write { wid, frame }),
            (frame, _) => Some(frame),
        }
    }

    fn read(v: &Value) -> Option<Self> {
        let seq = || index(v.get("seq"));
        let guest = |f| Some(Self::Guest(f));
        let host = |f| Some(Self::Host(f));
        match text(v, "t")? {
            "hello" => {
                let name = match v.get("name") {
                    None | Some(Value::Null) => String::new(),
                    Some(Value::String(s)) => s.clone(),
                    Some(_) => return None,
                };
                guest(GuestFrame::Hello {
                    protocol: match v.get("protocol") {
                        Some(Value::String(s)) => Value::from(utf16_prefix(s, 32).as_ref()),
                        Some(p @ (Value::Number(_) | Value::Bool(_))) => p.clone(),
                        _ => Value::Null,
                    },
                    name,
                    write_token: text(v, "writeToken").map(str::to_owned),
                    since: index(v.get("since")),
                })
            }
            "prompt" => guest(GuestFrame::Prompt {
                text: owned(v, "text"),
                images: v
                    .get("images")
                    .is_some_and(Value::is_array)
                    .then(|| list(v, "images", |s| s.as_str().map(str::to_owned))),
                audio: v.get("audio").and_then(PromptAudio::from_json),
                stt_source: text(v, "sttSource").and_then(SttSource::parse),
            }),
            "abort" => guest(GuestFrame::Abort),
            "set-model" => guest(GuestFrame::SetModel {
                value: owned(v, "value"),
            }),
            "set-workspace" => guest(GuestFrame::SetWorkspace { id: owned(v, "id") }),
            "fleet-prompt" => guest(GuestFrame::FleetPrompt {
                lane_id: owned(v, "laneId"),
                text: owned(v, "text"),
            }),
            "fleet-stop" => guest(GuestFrame::FleetStop {
                lane_id: owned(v, "laneId"),
            }),
            "fleet-answer" => guest(GuestFrame::FleetAnswer {
                lane_id: owned(v, "laneId"),
                ask_id: text(v, "askId").map(str::to_owned),
                allow: v.get("allow") == Some(&Value::Bool(true)),
                scope: AnswerScope::read(v),
            }),
            "interject" => guest(GuestFrame::Interject {
                target: owned(v, "target"),
                text: owned(v, "text"),
            }),
            "watch" => guest(GuestFrame::Watch {
                target: owned(v, "target"),
            }),
            "signal" => signal(v).map(Self::Signal),
            "welcome" => host(HostFrame::Welcome(Box::new(Welcome {
                protocol: v.get("protocol").and_then(Value::as_f64).unwrap_or(0.0),
                header: header(v)?,
                transcript: list(v, "transcript", turn),
                participants: list(v, "participants", participant),
                read_only: v.get("readOnly") != Some(&Value::Bool(false)),
                posture: posture(v),
                since: index(v.get("since")),
                complete: v.get("complete") != Some(&Value::Bool(false)),
            }))),
            "event" => host(HostFrame::Event {
                event: v.get("event").filter(|e| e.is_object())?.clone(),
                lane: text(v, "lane").filter(|l| !l.is_empty()).map(str::to_owned),
                seq: seq(),
            }),
            "state" => host(HostFrame::State {
                participants: list(v, "participants", participant),
                model: owned(v, "model"),
                context_pct: v.get("contextPct").and_then(Value::as_f64),
                posture: posture(v),
            }),
            "options" => options(v).and_then(|o| host(HostFrame::Options(o))),
            "user-turn" => host(HostFrame::UserTurn {
                text: owned(v, "text"),
                from: owned(v, "from"),
                seq: seq(),
            }),
            "bye" => host(HostFrame::Bye {
                reason: owned(v, "reason"),
            }),
            "error" => host(HostFrame::Error {
                message: owned(v, "message"),
                wid: wid(v),
            }),
            "lane-sync" => host(HostFrame::LaneSync {
                lane: owned(v, "lane"),
                transcript: list(v, "transcript", turn),
            }),
            "rejoin" => host(HostFrame::Rejoin),
            _ => None,
        }
    }
}

/// Whether JSON text holds at most [`MAX_FRAME_VALUES`] values, so a peer cannot make one frame into millions
/// of allocations. It does not validate.
fn within_limits(text: &str) -> bool {
    let mut values = 0usize;
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        match byte {
            b'"' => {
                while let Some(b) = bytes.next() {
                    match b {
                        b'\\' => {
                            bytes.next();
                        }
                        b'"' => break,
                        _ => {}
                    }
                }
            }
            b'{' | b'[' | b',' => values += 1,
            _ => {}
        }
    }
    values <= MAX_FRAME_VALUES
}

/// The plaintext of an authenticated envelope is not JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a marker")]
pub struct NotJson;

/// Reads decrypted bytes as `JSON.parse(new TextDecoder().decode(..))` does. `Ok(None)` is a frame this reader
/// does not take: an unknown `t`, a missing required part, over 200000 values, or JSON that a
/// `serde_json::Value` cannot hold.
///
/// # Errors
///
/// [`NotJson`] when the text is not JSON.
pub fn read_frame(plaintext: &[u8]) -> Result<Option<Frame>, NotJson> {
    let text = String::from_utf8_lossy(plaintext);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    if !within_limits(text) {
        return Ok(None);
    }
    match lucid_base::json::parse(text) {
        Ok(value) => Ok(Frame::from_json(&value)),
        Err(lucid_base::json::Error::Invalid(_)) => Err(NotJson),
        // Valid, but past what a value can hold: the sender meant it, so it is not a reason to stop.
        Err(_) => Ok(None),
    }
}
