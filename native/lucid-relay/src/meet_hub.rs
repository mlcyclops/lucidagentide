// Phase C (ADR-0540): the Meet relay's state (meet_relay.Hub): rooms, peers and seats, presence sessions and their
// inboxes, room history with rseq and catch-up, direct messages, reactions, invitations, devices, the certificate
// mailboxes (renewals, enrollments, seed requests) and the admin queue, behind ONE lock as in the Python. Room event and
// inbox polls wait on their own queue's condition variable (Peer::bell, Session::bell), the other waits on the hub's
// shared one, so an event wakes only the polls it is for. The persistent parts are kept as the JSON values state.json
// holds, in the order Python's dicts keep them, so state.json moves between the two implementations.

use crate::meet::{self as m, bad, forbidden, kv, kv_of, log_info, log_warn, Identity, E, R};
use crate::meet_console::LinkStats;
use crate::meet_json::{self as pj, f, obj, with, Obj};
use crate::meet_org_policy as op;
use crate::meet_tls::{SignerClient, SignerErr};
use crate::meet_x509::{pem_blocks, Cert, Csr};
use indexmap::IndexMap;
use parking_lot::{Condvar, Mutex, RwLock};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// AC-2a 4.11 and 9.1 (`Hub::fleet_counts`): the relay's people, devices and calls, as counts for `meet/counts`.
#[derive(Clone, Debug, Default)]
pub struct FleetCounts {
    /// Every principal the relay holds (directory) or sees online.
    pub principals: Vec<String>,
    /// The principals online now.
    pub online: HashSet<String>,
    /// Every (principal, device) known or online.
    pub devices: Vec<(String, String)>,
    pub devices_online: usize,
    pub revoked: usize,
    /// Rooms with 2 or more participants.
    pub calls_active: usize,
    pub participants: usize,
    pub enrollments_waiting: usize,
}

// Scheduled meetings and conversations (channels, group chats, threads, pins, search): child modules, so they share
// the hub's one lock and its private state.
#[path = "meet_meetings.rs"]
mod meetings;
#[path = "meet_channels.rs"]
mod channels;
// Wave 3: each feature slice keeps its state and methods in its own child module (named with the slice's prefix,
// e.g. `files_`, so no slice shadows another); persisted state lives under `ext[<slice>]` (state.json key `ext`).
#[path = "meet_files.rs"]
pub mod files;
#[path = "meet_tools.rs"]
mod tools;
#[path = "meet_breakout.rs"]
mod breakout;
#[path = "meet_control.rs"]
mod control;
#[path = "meet_sfu.rs"]
mod sfu;
// SC-1b: the region pools of media and TURN nodes and their lifecycle (the nodes port)
#[path = "meet_nodes.rs"]
pub mod nodes;
pub use sfu::{E2EE_BODY_MAX, E2EE_ROSTER_BODY_MAX};
// PH-1 (docs/phone/contract.md): phone numbers for people and a conference number, through LiveKit SIP.
#[path = "meet_phone.rs"]
pub mod phone;
// PH-1 revision 2 (docs/phone/contract.md section 10): texts from a person's phone number through the provider's API.
#[path = "meet_sms.rs"]
pub mod sms;
#[path = "meet_guests.rs"]
pub mod guests;
#[path = "meet_bridge.rs"]
pub mod bridge;
#[path = "meet_chat_e2ee.rs"]
pub mod ce;
// MV-2d (docs/mv-2/contract-d.md): a person's sealed message key backup (persisted state: ext["backup"]).
#[path = "meet_backup.rs"]
pub mod backup;
// Parity wave A (contract PA-1): prefs, status `until`, forwarded messages, co-organizers, attendance, custom emoji.
#[path = "meet_parity.rs"]
pub mod parity;
// Parity wave B (contract PB-1 section 5): iPhone alert pushes through APNs.
#[path = "meet_push.rs"]
pub mod push;
// Parity wave C (contract PC-1): org policies, app and archive sessions, legal holds, the SSO service, the enclave.
#[path = "meet_parity_c.rs"]
pub mod pc;
// PC-1 section 2: canvases and lists (/v1/docs/*).
#[path = "meet_pc_docs.rs"]
mod pc_docs;
// AI-1: who may use org AI, the personal-access audit and AI history (`ai:` conversations).
#[path = "meet_ai.rs"]
pub mod ai;
// WA-1 (web access): verified guests and guest rules, guests inside encryption, captions for others, web sessions.
#[path = "meet_web_access.rs"]
pub mod wa;
// API-1 revision 4 5.1: the relay end of `api-compliance-read`.
#[path = "meet_compliance.rs"]
pub mod compliance;
// TB-1 (docs/trust/contract.md sections 3 and 5): the trust bundle, held intermediates and rotation readiness.
#[path = "meet_trust.rs"]
pub mod trust;
// Contact cards: people's titles and departments (identity provider or admin) and each organization's switch.
#[path = "meet_contact.rs"]
pub mod contact;
// Profile photos (contract A): people's pictures, kept in state_dir/photos, named in hello and the `person` event.
#[path = "meet_photos.rs"]
pub mod photos;
// SC-1a (docs/capacity/contract-sc1-scale-out.md section 9): the presence fan-out, the per-person index of live
// peers and sessions, and hello's shared people list.
#[path = "meet_fanout.rs"]
mod fanout;
pub use fanout::{hello_permit, Hello, HelloPermit};
// SC-1a: state.json as a snapshot plus a journal of what changed since (incremental, crash-safe saves).
#[path = "meet_journal.rs"]
pub mod journal;
// SC-1a round 2: the hub lock, timed per route (`lock` log lines).
#[path = "meet_lock.rs"]
pub mod lock;
// SC-1c (docs/capacity/contract-sc1c-wire.md): own-network uploads and call records, own-network calls on the relay
// side, and relay time checkpoints.
#[path = "meet_ownnet_rec.rs"]
pub mod ownnet_rec;
#[path = "meet_ownnet_calls.rs"]
pub mod ownnet_calls;
#[path = "meet_ownnet_time.rs"]
pub mod ownnet_time;
// SC-1c 8.10: what the Admin Console's Own network page reads from those stores.
#[path = "meet_ownnet_console.rs"]
pub mod ownnet_console;

pub const PEER_TIMEOUT: f64 = 40.0;
pub const SESSION_TIMEOUT: f64 = 40.0;
/// PR-1 1.2: a push-registered person whose device was seen within this many days shows away (mobile).
pub const PRESENCE_MOBILE_DAYS: f64 = 7.0;
const ACTIVE_ERROR: &str = "active must be true or false";
/// A presence session the relay does not hold (410).
const NOT_CONNECTED: &str = "not connected (the relay ended this session); say hello again";
const CHAT_KEEP: usize = 200;
const QUEUE_KEEP: usize = 500;
const PEER_MAX_PER_ROOM: usize = 8;
const ROOM_LOG_KEEP: usize = 2000;
const DM_KEEP: usize = 2000;
const DM_LIMIT_MAX: i64 = 500;
const INVITE_TTL: f64 = 2.0 * 3600.0;
const INVITE_MAX_TO: usize = 50;
const EMOJI_MAX: usize = 16;
const REACTIONS_MAX: usize = 32;
/// Characters of the quoted message a reply keeps (send time).
const REPLY_PREVIEW: usize = 140;
const MENTIONS_MAX: usize = 20;
/// Typing notices: one per sender and conversation this often.
const TYPING_EVERY: f64 = 2.0;
const STATUS_STATES: [&str; 4] = ["available", "busy", "dnd", "away"];
const STATUS_TEXT_MAX: usize = 100;
/// A granted request to present keeps the presenter slot this long.
const GRANT_TTL: f64 = 60.0;
/// Live reactions in a call: one per peer this often.
const CALL_REACT_EVERY: f64 = 0.5;
const STAGE_ACTIONS: [&str; 13] = ["present", "stop", "request", "cancel", "grant", "deny", "hand", "make_host", "mute", "remove", "react", "spotlight", "cohost"];
const NOT_HOST: &str = "only the host can do that";
const SAVE_EVERY: f64 = 2.0;
/// A `last_seen` stamp alone (no other change to the directory entry) makes the state dirty at most this often per
/// person and device (seconds); the live stamp stays exact.
const SEEN_SAVE_EVERY: f64 = 60.0;
/// NT-1: the ring timer and the delayed pushes run this often (seconds).
const NT_TICK: f64 = 1.0;
const REAP_EVERY: f64 = 5.0;
/// How often the upkeep hands freed heap back to the system (`release_free_memory`).
const TRIM_EVERY: f64 = 30.0;

/// Hand freed heap back to the system. glibc keeps a burst's high-water mark as resident memory: 2000 apps saying
/// hello at once (as after a relay restart) left the relay at about 3.8 GB resident for the rest of a load test. Other
/// allocators and platforms: nothing to do.
fn release_free_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: malloc_trim only walks the allocator's own free lists; it takes no pointers from us.
    unsafe {
        libc::malloc_trim(0);
    }
}

const PRUNE_EVERY: f64 = 3600.0;
const STATE_FILE: &str = "state.json";
const CONFLICT_WINDOW: f64 = 25.0;
const SEED_KEEP: f64 = 8.0 * 86400.0;
const DENY_KEEP: f64 = 400.0 * 86400.0;
pub const LINK_LEVELS: [&str; 3] = ["full", "audio", "text"];
const CAPTION_LATE_MS: i64 = 8000;
const AGE_MS_MAX: i64 = 3600 * 1000;
const DUR_MS_MAX: i64 = 600 * 1000;
const CSEQ_MAX: i64 = (1 << 31) - 1;
const CSEQ_KEEP: usize = 256;
const CATCHUP_WINDOW: f64 = 15.0 * 60.0;
const CAPTIONS_BATCH_MAX: usize = 50;
const WEAK_LAPSE: f64 = 10.0;
const WEAK_LAPSE_TRIPS: f64 = 5.0;
const MERGE_WINDOW: f64 = 30.0;
pub const OLD_APP: &str = "this device runs an older app: approve it on the issuer's PC, or update the app and let it ask again";
pub const SIGNER_DOWN: &str = "the certificate server cannot be reached; use the issuer's PC";
const RECORDING_NOTICE: &str = "Encrypted recording stays on the recorder's device. Every participant must explicitly consent before recording.";
/// A late joiner still owes its consent to an active recorder: no room content until then.
const ADMISSION_FIRST: &str = "acknowledge recording before joining the call";

// ── call tally and link lines ────────────────────────────────────────────────────────────────────────────────

fn finite(v: Option<&Value>) -> Option<f64> {
    pj::as_num(v)
}

/// Python's round() to an int (half to even).
fn pyround(v: f64) -> i64 {
    v.round_ties_even() as i64
}

fn link_number(stats: &Obj, key: &str) -> String {
    finite(stats.get(key)).map(|v| pyround(v).to_string()).unwrap_or_else(|| "-".into())
}

fn quality_step(q: &Obj, key: &str) -> String {
    match pj::as_int(q.get(key)) {
        Some(v) if (0..=9).contains(&v) => v.to_string(),
        _ => "-".into(),
    }
}

fn codec_name(c: &Obj, key: &str) -> String {
    match c.get(key) {
        Some(Value::String(s)) => {
            let t: String = s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-').take(12).collect();
            if t.is_empty() { "-".into() } else { t }
        }
        _ => "-".into(),
    }
}

fn sub<'a>(data: &'a Obj, key: &str) -> std::borrow::Cow<'a, Obj> {
    match data.get(key) {
        Some(Value::Object(o)) => std::borrow::Cow::Borrowed(o),
        _ => std::borrow::Cow::Owned(Obj::new()),
    }
}

/// link_line: the `link` log line of one `state` signal.
pub fn link_line(room: &str, principal: &str, data: &Obj) -> String {
    let level = pj::s(data, "level");
    let level = if LINK_LEVELS.contains(&level.as_str()) { level } else { "unknown".into() };
    let reason = crate::meet_console::link_reason(data.get("reason"));
    let stats = sub(data, "stats");
    let quality = sub(data, "quality");
    let codecs = sub(data, "codecs");
    let (path, proto) = crate::meet_console::link_path(data);
    format!(
        "link room={room} principal={principal} level={level} reason={reason} rtt_ms={} base_ms={} loss_pct={} out_kbps={} path={} proto={} q={}/{} codec={}/{}",
        link_number(&stats, "rtt_ms"),
        link_number(&stats, "base_ms"),
        link_number(&stats, "loss_pct"),
        link_number(&stats, "out_kbps"),
        if path.is_empty() { "-" } else { &path },
        if proto.is_empty() { "-" } else { &proto },
        quality_step(&quality, "video"),
        quality_step(&quality, "audio"),
        codec_name(&codecs, "audio"),
        codec_name(&codecs, "video")
    )
}

/// How one seat's call went, for its `call_summary` log line.
#[derive(Clone, Debug)]
pub struct CallTally {
    started: f64,
    level: String,
    level_at: f64,
    seconds: [f64; 3],
    reports: i64,
    rtt_max: Option<f64>,
    base_max: Option<f64>,
    loss_max: Option<f64>,
    video_step: i64,
    audio_step: i64,
    codec_audio: Option<String>,
    codec_video: Option<String>,
    weak_n: i64,
    weak_since: Option<f64>,
    weak_s: f64,
    captions: i64,
    late: i64,
    age_max: i64,
}

impl CallTally {
    fn new() -> CallTally {
        CallTally {
            started: pj::mono(),
            level: String::new(),
            level_at: 0.0,
            seconds: [0.0; 3],
            reports: 0,
            rtt_max: None,
            base_max: None,
            loss_max: None,
            video_step: 0,
            audio_step: 0,
            codec_audio: None,
            codec_video: None,
            weak_n: 0,
            weak_since: None,
            weak_s: 0.0,
            captions: 0,
            late: 0,
            age_max: 0,
        }
    }

    fn at_level(&mut self, level: Option<&Value>, now: f64) {
        let Some(level) = level.and_then(Value::as_str).filter(|l| LINK_LEVELS.contains(l)) else { return };
        if let Some(i) = LINK_LEVELS.iter().position(|l| *l == self.level) {
            self.seconds[i] += (now - self.level_at).max(0.0);
        }
        self.level = level.to_string();
        self.level_at = now;
    }

    fn figures(&mut self, stats: Option<&Value>) {
        let Some(Value::Object(s)) = stats else { return };
        self.reports += 1;
        for (key, slot) in [("rtt_ms", &mut self.rtt_max), ("base_ms", &mut self.base_max), ("loss_pct", &mut self.loss_max)] {
            if let Some(v) = finite(s.get(key)) {
                if slot.map(|cur| v > cur).unwrap_or(true) {
                    *slot = Some(v);
                }
            }
        }
    }

    fn state(&mut self, data: &Obj) {
        let quality = sub(data, "quality");
        for (key, slot) in [("video", &mut self.video_step), ("audio", &mut self.audio_step)] {
            if let Ok(step) = quality_step(&quality, key).parse::<i64>() {
                if step > *slot {
                    *slot = step;
                }
            }
        }
        let codecs = sub(data, "codecs");
        for (key, slot) in [("audio", &mut self.codec_audio), ("video", &mut self.codec_video)] {
            let name = codec_name(&codecs, key);
            if name != "-" {
                *slot = Some(name);
            }
        }
    }

    fn weak(&mut self, on: bool, now: f64) {
        if on && self.weak_since.is_none() {
            self.weak_n += 1;
            self.weak_since = Some(now);
        } else if !on {
            if let Some(since) = self.weak_since.take() {
                self.weak_s += now - since;
            }
        }
    }

    fn caption(&mut self, line: &Obj) {
        self.captions += 1;
        if pj::truthy(line.get("late")) {
            self.late += 1;
        }
        if let Some(age) = pj::as_int(line.get("age_ms")) {
            if age > self.age_max {
                self.age_max = age;
            }
        }
    }

    fn summary(&mut self, now: f64) -> String {
        if !self.level.is_empty() {
            let level = Value::from(self.level.clone());
            self.at_level(Some(&level), now);
        }
        self.weak(false, now);
        let num = |v: Option<f64>| v.map(|x| pyround(x).to_string()).unwrap_or_else(|| "-".into());
        let secs = LINK_LEVELS.iter().zip(self.seconds.iter()).map(|(k, v)| format!("{k}_s={}", pyround(*v))).collect::<Vec<_>>().join(" ");
        format!(
            "secs={} {secs} reports={} rtt_ms_max={} base_ms_max={} loss_pct_max={} q_max={}/{} codec={}/{} weak_n={} weak_s={} captions={} late={} age_ms_max={}",
            pyround(now - self.started),
            self.reports,
            num(self.rtt_max),
            num(self.base_max),
            num(self.loss_max),
            self.video_step,
            self.audio_step,
            self.codec_audio.as_deref().unwrap_or("-"),
            self.codec_video.as_deref().unwrap_or("-"),
            self.weak_n,
            pyround(self.weak_s),
            self.captions,
            self.late,
            self.age_max
        )
    }
}

// ── peers and sessions ───────────────────────────────────────────────────────────────────────────────────────

pub struct Peer {
    pub peer_id: String,
    pub room: String,
    pub who: Identity,
    pub last_seen: f64,
    seq: i64,
    events: VecDeque<Queued>,
    /// Join's rseq, advanced only by a subsequent poll acknowledging an offered (seq, rseq).
    /// A lost HTTP answer must not advance the recovery floor.
    acked_rseq: i64,
    offered: Option<(i64, i64)>,
    resync: bool,
    /// Rung (under the hub's lock) when `events` grows or the peer goes: its own `/v1/events` polls wait on it, so an
    /// event wakes only them.
    bell: Arc<Condvar>,
    pub joined: f64,
    pub recording: bool,
    recording_paused: bool,
    /// The recorder's live request snapshot ({} when none): control state only, never room history.
    recording_request: Obj,
    /// peer id -> its answer to this recorder's request (the recorder's own policy acknowledgement included).
    recording_replies: IndexMap<String, bool>,
    /// A late joiner who has not yet accepted every active recorder: no members, media or room content.
    admission_pending: bool,
    pub address: String,
    pub client: Obj,
    captions: IndexMap<i64, Arc<Obj>>,
    reported_weak: bool,
    lapsed: bool,
    weak: bool,
    polls: i64,
    poll_end: f64,
    clock_gap: Option<f64>,
    relay_rtt: Option<f64>,
    tally: CallTally,
    /// Monotonic: its last live reaction (CALL_REACT_EVERY).
    react_at: f64,
    /// The seat's client certificate PEM, the leaf as presented in its mTLS handshake ("" for a web guest). Live only:
    /// never in state.json.
    cert: String,
    /// The certificates the seat presented after its leaf in that handshake, concatenated PEM (Identity::chain_pem; ""
    /// when none or for a web guest). Live only.
    chain: String,
    /// Its join said `e2ee: true` (it can encrypt frames itself).
    e2ee: bool,
    /// Large calls (contract E2EE-1): its ephemeral public key for this stay and the signature over it, base64, opaque
    /// to the relay ("" until it publishes). Live only, never logged.
    epk: String,
    epk_sig: String,
    /// WA-1 section 5.1: the join's `caps` (None: an app that sent none, which captions itself) and how many others
    /// it may caption (`caption_others_max`).
    caps: Option<Vec<String>>,
    cap_max: i64,
    /// CD-1: the presence session id its join proved (`session`), "" when none. Copy detection skips this peer for
    /// a request that proves the same live session. Live only.
    session: String,
}

impl Peer {
    fn missed_events(&self, after: i64) -> bool {
        self.events.front().is_some_and(|q| q.seq > after.max(0).saturating_add(1))
    }

    pub fn public(&self) -> Obj {
        obj([("peer", Value::from(self.peer_id.clone())), ("name", Value::from(self.who.name.clone())), ("principal", Value::from(self.who.principal.clone()))])
    }
}

pub struct Session {
    pub session_id: String,
    pub who: Identity,
    pub since: f64,
    pub address: String,
    pub client: Obj,
    /// PR-1 1.1: the person is using this device (hello `active`, `/v1/activity`).
    pub active: bool,
    /// SC-1a round 2 (meet_fanout.rs): its queue, presence cursor, waiting polls and last-seen time, behind their own
    /// lock, so its inbox polls run without the hub's lock.
    mailbox: Arc<fanout::Mailbox>,
}

/// The NT-1 release of the apps: a session of an older `hub` or `ios` app is not told of an invitation that does
/// not ring (MV-2).
const NT1_APPS: &str = "0.97.0";

/// MV-2: the session's client is a pre-NT-1 app (`hub` or `ios` below NT1_APPS).
fn pre_nt1(client: &Obj) -> bool {
    matches!(pj::s(client, "app").as_str(), "hub" | "ios") && m::version_key(&pj::s(client, "version")) < m::version_key(NT1_APPS)
}

/// MV-2: whether a session with this client hears of the invitation (a silent one skips a pre-NT-1 app).
fn hears_invite(client: &Obj, inv: &Obj) -> bool {
    inv.get("ring") != Some(&Value::Bool(false)) || !pre_nt1(client)
}

/// One event on a peer's or session's queue: the event as built, once for all of its recipients, and this queue's
/// `seq` for it, which only a poll's answer writes into the event (`answer`).
#[derive(Clone)]
struct Queued {
    seq: i64,
    event: Arc<Obj>,
}

impl Queued {
    /// The event as a poll answers it: `seq` set as `Obj::insert` sets it, in the place of a `seq` the event has
    /// (`org_policy`), else last.
    fn answer(&self) -> Obj {
        let mut e = Obj::clone(&self.event);
        e.insert("seq".into(), Value::from(self.seq));
        e
    }

    /// `answer()` as `pj::dumps` writes it, straight from the shared event: SC-1a round 2, a poll copied every event
    /// it answered (about a fifth of the relay's CPU at 3,000 people).
    fn write_answer(&self, out: &mut String) {
        use std::fmt::Write as _;
        out.push('{');
        let mut seq_written = false;
        for (i, (k, v)) in self.event.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            pj::string_text(k, true, out);
            out.push_str(": ");
            if k == "seq" {
                let _ = write!(out, "{}", self.seq);
                seq_written = true;
            } else {
                pj::dumps_into(v, out);
            }
        }
        if !seq_written {
            if !self.event.is_empty() {
                out.push_str(", ");
            }
            let _ = write!(out, "\"seq\": {}", self.seq);
        }
        out.push('}');
    }
}

/// What a poll found: its answer `{"events": [...]}` as a value (`value`) or as the text `pj::dumps` makes of it
/// (`text`, written from the shared events without copying them), then any keys added with `with` (SC-1c 6.2: the
/// inbox's `checkpoint`).
pub struct Polled(Found, Obj);

enum Found {
    Queued(Vec<Queued>),
    /// A room poll of a peer moved to a breakout: the move notice alone, as it was made.
    Moved(Obj),
}

impl Polled {
    /// The answer with `key` after `events`.
    pub fn with(mut self, key: &str, v: Value) -> Polled {
        self.1.insert(key.into(), v);
        self
    }

    pub fn value(&self) -> Obj {
        let mut o = match &self.0 {
            Found::Queued(found) => obj([("events", answers(found))]),
            Found::Moved(event) => obj([("events", Value::Array(vec![Value::Object(event.clone())]))]),
        };
        o.extend(self.1.iter().map(|(k, v)| (k.clone(), v.clone())));
        o
    }

    pub fn text(&self) -> String {
        let Found::Queued(found) = &self.0 else { return pj::dumps(&Value::Object(self.value())) };
        let mut out = String::with_capacity(16 + 256 * found.len());
        out.push_str("{\"events\": [");
        for (i, q) in found.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            q.write_answer(&mut out);
        }
        out.push(']');
        for (k, v) in &self.1 {
            out.push_str(", ");
            pj::string_text(k, true, &mut out);
            out.push_str(": ");
            pj::dumps_into(v, &mut out);
        }
        out.push('}');
        out
    }
}

/// SC-1a round 2 (`Hub::precheck`): the hub's answers to the checks before a route, read at the start of a request.
pub struct Pre {
    pub gov_mismatch: bool,
    pub pausing: bool,
    /// The caller's certificate serial (as `m::serial` writes it; "" without a readable certificate) and whether it
    /// is denied.
    serial: String,
    denied: bool,
    principal: String,
    /// The caller's peers, then its sessions, in the hub's order: (id, is a session, device, client).
    seats: Vec<(String, bool, String, Obj)>,
}

impl Pre {
    /// `Hub::is_denied(serial)` as the request started; None for another certificate's serial.
    pub fn denied(&self, serial: &str) -> Option<bool> {
        let s = m::serial(serial);
        if s.is_empty() {
            Some(false)
        } else {
            (s == self.serial).then_some(self.denied)
        }
    }

    /// `Hub::client_of(who, peer, session)` as the request started; None when `who` is not this request's caller.
    pub fn client_of(&self, who: &Identity, peer: &str, session: &str) -> Option<Option<Obj>> {
        if self.principal.is_empty() || who.principal != self.principal {
            return None;
        }
        if !peer.is_empty() || !session.is_empty() {
            let (id, is_session) = if !peer.is_empty() { (peer, false) } else { (session, true) };
            return Some(self.seats.iter().find(|s| s.1 == is_session && s.0 == id).map(|s| s.3.clone()));
        }
        Some(Some(self.seats.iter().find(|s| s.2 == who.device).map(|s| s.3.clone()).unwrap_or_default()))
    }
}

/// The events of a queue after `after`. A queue's seqs only rise, so they are its tail. The entries are shared: the
/// poll builds its answer from them (`answers`) once it let go of the lock.
fn queued_after(events: &VecDeque<Queued>, after: i64) -> Vec<Queued> {
    events.range(events.partition_point(|q| q.seq <= after)..).cloned().collect()
}

/// A poll's `events`.
fn answers(found: &[Queued]) -> Value {
    Value::Array(found.iter().map(|q| Value::Object(q.answer())).collect())
}

/// The event a fan-out shares among its recipients, made at its first one (a fan-out to nobody copies nothing).
fn shared<'a>(slot: &'a mut Option<Arc<Obj>>, event: &Obj) -> &'a Arc<Obj> {
    slot.get_or_insert_with(|| Arc::new(event.clone()))
}

/// One event onto a peer's or session's queue; `bell` is that queue's own (Peer::bell, Session::bell), rung here with
/// the lock held, so a poll that scanned the queue and then waited cannot miss it.
fn push(seq: &mut i64, events: &mut VecDeque<Queued>, bell: &Condvar, event: &Arc<Obj>) {
    *seq += 1;
    events.push_back(Queued { seq: *seq, event: Arc::clone(event) });
    if events.len() > QUEUE_KEEP {
        events.pop_front();
        lock::MEDIA.queue_evictions.fetch_add(1, Ordering::Relaxed);
    }
    bell.notify_all();
}

fn seq_of(e: &Obj) -> i64 {
    pj::as_int(e.get("seq")).unwrap_or(0)
}

/// Stable across re-seating, but never inferred from a seat-local counter, words or ciphertext.
/// The digest binds the authenticated sender and (for delegated speech) the assigned speaker.
type RetryKey = ([u8; 32], u128);

#[derive(Default)]
struct CaptionReceipts {
    lines: HashMap<RetryKey, Arc<Obj>>,
    order: VecDeque<(f64, RetryKey)>,
}

impl CaptionReceipts {
    fn expire(&mut self, now: f64) {
        while self.order.front().is_some_and(|(until, _)| *until <= now) {
            self.remove_oldest();
        }
    }

    fn remove_oldest(&mut self) {
        if let Some((_, key)) = self.order.pop_front() {
            self.lines.remove(&key);
        }
    }

    /// Only new acknowledgments enter the FIFO. Retries never extend its lifetime.
    fn remember(&mut self, key: RetryKey, line: Arc<Obj>, now: f64) {
        if self.order.len() == ROOM_LOG_KEEP {
            self.remove_oldest();
        }
        self.order.push_back((now + CATCHUP_WINDOW, key));
        self.lines.insert(key, line);
    }
}

/// A stay can outlive a seat. Keep the private catch-up boundary across disconnects too.
struct RoomWindow {
    since: f64,
    // The first join in this stay, independent of later changes to late history.
    joined_rseq: i64,
    origin: Option<[u8; 32]>,
    floor: i64,
    admitted: bool,
}

struct Stay {
    start: f64,
    start_rseq: i64,
    /// In memory only. Neither the identifier nor its binding enters the wire history or the journal.
    receipts: CaptionReceipts,
    seen: IndexMap<String, RoomWindow>,
    late_history: bool,
    /// The stay id of the call's chat (cid `room:<room>:<chat_stay>`; meet_chat_e2ee), "" until a join starts it.
    chat_stay: String,
    /// The newest signed catch-up option of the call's chat (meet_chat_e2ee::ce_catchup).
    chat_catchup: Option<Obj>,
    /// WA-1 section 5.1: seat -> the seat captioning it (null: nobody), the captioner service asked, and removed.
    captioning: Obj,
    caption_requested: bool,
    captioner_removed: bool,
}

impl Stay {
    fn new(start: f64, start_rseq: i64, late_history: bool) -> Stay {
        Stay { start, start_rseq, seen: IndexMap::new(), late_history, receipts: CaptionReceipts::default(), chat_stay: String::new(), chat_catchup: None, captioning: Obj::new(), caption_requested: false, captioner_removed: false }
    }
}

struct Moved {
    principal: String,
    event: Obj,
    at: f64,
}

/// The final queue of a peer or session removed while a poll waited on it.
struct GoneQueue {
    events: VecDeque<Queued>,
    waiters: i64,
}

type Lines = IndexMap<String, Vec<Obj>>;
/// PR-1 1.1: a hello's or `/v1/activity`'s `active`; a missing one is `absent` (hello: true) or refused (None).
pub fn parse_active(v: Option<&Value>, absent: Option<bool>) -> R<bool> {
    match (v, absent) {
        (None, Some(d)) => Ok(d),
        (Some(Value::Bool(b)), _) => Ok(*b),
        _ => bad(ACTIVE_ERROR),
    }
}

/// (online, room, devices, presence, mobile, and API-1 revision 8 1.4's availability, activity and out_of_office).
type PState = (bool, String, Vec<(String, String, String)>, &'static str, bool, PrView);

pub struct State {
    pub peers: IndexMap<String, Peer>,
    pub sessions: IndexMap<String, Session>,
    pub alerts: Vec<Obj>,
    admins: Vec<String>,
    /// SC-1a round 3: `directory`, `read` and `receipts` know which people's entries changed since the last save.
    pub directory: journal::KeptObj,
    /// The conversation sections know which conversations changed since the last save (SC-1a, meet_journal.rs).
    dms: journal::Kept,
    read: journal::KeptObj,
    invites: journal::Kept,
    rooms: journal::Kept,
    left: Obj,
    // Sparse recovery cutoff, never a grant of membership. Bounded by left.
    admission_floors: Obj,
    renewals: Obj,
    renewed: Obj,
    enrollments: Obj,
    consumed_seeds: Obj,
    enrolling: HashSet<String>,
    // Process-local only. Replaying a durable receipt must not flush unrelated traffic.
    delivery_revision: u64,
    delivery_saved: u64,
    delivery_checkpoint: u64,
    // A first hello cannot publish a session until its consumption revision is durable.
    pending_installs: HashMap<String, u64>,
    seed_requests: Obj,
    seeded: Obj,
    pub(crate) denied: Obj,
    moved: HashMap<String, Moved>,
    room_seq: HashMap<String, i64>,
    stays: HashMap<String, Stay>,
    gone: HashMap<String, GoneQueue>,
    pub dirty: bool,
    /// In memory: principal -> (device, "" for the entry itself) -> the directory `last_seen` that last made the state
    /// dirty (`stamp_seen`).
    seen_saved: HashMap<String, HashMap<String, f64>>,
    /// A live `last_seen` stamp is newer than state.json (`close` writes it).
    seen_lag: bool,
    /// Drained on every exit from the hub lock, including timeouts and errors.
    logs: lock::LogLines,
    last_prune: f64,
    /// PR-1 1.4: when (wall seconds) the reaper last looked for an away (mobile) that ran out.
    mobile_checked: f64,
    history_s: f64,
    mail_s: f64,
    /// relay.json `recording_enabled` and `organizations` (principal -> {id, label}), set at start.
    pub recording_enabled: bool,
    pub organizations: Obj,
    /// principal -> {id, label} or null (removed): admins' organization changes (state.json), over relay.json's.
    org_edits: Obj,
    /// FE-1p 2.3: state.json part `orgs`, made once by `Hub::orgs_start` (None before: the relay acts as `migrating`
    /// with no baseline).
    orgs: Option<OrgsPart>,
    /// MR-2a 4.2: state.json part `mesh` (`{"applied": {origin: gen}, "epoch": n}`), the change-log batches this state
    /// holds; written by `snapshot_value`, read at load, never diffed by `journal_delta` (empty outside mesh mode).
    mesh: Obj,
    /// FE-1p 2.1: the verified signer policy terms and each org's newest held policy, which `effective_org` and the 4.4
    /// checks read; rebuilt by `orgs_book_changed` when the signer policy or an org policy changes.
    org_book: op::OrgBook,
    /// Tests: `orgs_test_signed` installed the book (the policy store does not replace it).
    #[cfg(test)]
    org_book_test: bool,
    /// principal -> {state, text}.
    statuses: Obj,
    /// reader -> {other: ts}: the read marks the reader lets the other person see (DM read receipts).
    receipts: journal::KeptObj,
    /// In memory: room -> its stage {host, presenter, grant, requests, hands}, from the first join until the room is
    /// empty.
    stages: HashMap<String, Obj>,
    /// In memory: (principal, conversation) -> monotonic time of the last typing notice.
    typing: HashMap<(String, String), f64>,
    /// meeting id (= its room) -> scheduled meeting (/v1/meetings): kept until it ends, while a recurrence is active,
    /// or mail_days after it was canceled.
    meetings: Obj,
    /// channel id -> {id, kind, name, topic, created_by, members, created, archived, last}.
    channels: Obj,
    /// channel id -> [message].
    channel_msgs: journal::Kept,
    /// reader -> {channel id: ts}.
    channel_read: Obj,
    /// relay.json `channel_days` in seconds: channel and group chat message retention.
    channel_s: f64,
    /// Wave-3 feature slices: slice name -> its persisted state (state.json key `ext`).
    ext: Obj,
    /// In memory: when (now, seconds) TB-1 3.3's readiness report last ran.
    trust_reported: f64,
    /// In memory: unfinished file uploads and where kept files' bytes are.
    files: files::Files,
    /// In memory: room -> its whiteboard, until the room is empty.
    boards: HashMap<String, tools::Board>,
    /// In memory: main room -> its breakout plan.
    breakouts: IndexMap<String, breakout::Plan>,
    /// In memory: room -> its remote-control session, for the whole presentation.
    control: HashMap<String, control::Session>,
    /// The media server (large calls) and each stay's media mode.
    sfu: sfu::Sfu,
    /// SC-1b: the media and TURN nodes of the region pools (persisted: state_dir/nodes.json).
    nodes: nodes::Nodes,
    /// In memory: the lobby, web guests and the guest port's rate limits.
    guests: guests::Guests,
    /// In memory: the bridges' relay.json policies, connector rate limits and the audit without a state folder
    /// (persisted state: ext["bridge"]).
    bridge: bridge::Bridge,
    /// In memory: chat encryption's settings and join and leave rate limit (persisted state: ext["ce"]).
    ce: ce::Ce,
    /// principal -> {rev, notify, sections, channel_default, order, hidden}: notification levels and chat list sections, synced
    /// across the person's devices (/v1/prefs).
    prefs: Obj,
    /// room -> [{id, start, end, meeting_id?, title?, people}]: the attendance of each call session (ms times).
    attendance: Obj,
    /// name -> {name, hash, type, org, by, ts}: custom emoji (the images in state_dir/emoji).
    emoji: Obj,
    /// In memory: parity wave A's settings and the emoji images without a state folder.
    pa: parity::Parity,
    /// principal -> {device: {token, env, ts, serial, seal, sk, seal_prev, sk_prev, voip, callkit}}: the iPhone devices
    /// registered for pushes (NT-1 section 3.2; the seal keys are guarded like push.secret).
    push_tokens: Obj,
    /// In memory: the APNs sender (None: push is off), the thread-id secret, the push rate books, the ring buckets and
    /// the NT-1 timers.
    pu: push::Push,
    /// In memory: parity wave C's settings, the verified org policy store, SSO answers and app icons without a state
    /// folder (persisted state: ext["pc"]).
    pc: pc::Pc,
    /// In memory: the canvases' and cursors' rate counters.
    pc_docs: pc_docs::DocsRate,
    /// In memory: WA-1's settings, web port sessions and challenges, guest conflicts (persisted state: ext["wa"]).
    wa: wa::Wa,
    /// API-1 revision 8 1.2 items 4 to 6, principal -> calendar blocks, application sessions and out of office
    /// (persisted state: ext["presence"], written by `snapshot`).
    presence: IndexMap<String, PrPerson>,
    /// In memory, r8 1.4: the view each person was last announced with in a `presence` event (absent: offline).
    pr_shown: HashMap<String, PrView>,
    /// When (wall seconds) the r8 1.4 check last looked for time-driven changes.
    pr_checked: f64,
    /// In memory, r8 4.7: per person the triple last raised as `presence.changed` and when (wall seconds), and the
    /// people whose change waits for the end of their 5 s window.
    pr_emitted: HashMap<String, (PrTriple, f64)>,
    pr_pending: HashSet<String>,
    /// In memory, r8 7: the API presence writes by kind.
    pr_writes: HashMap<String, u64>,
    /// In memory: PH-1's settings, phone-capable sessions, phone stays and webhook ids (persisted state: the meetings'
    /// `phone_pin` and ext["phone"]).
    ph: phone::Phone,
    /// In memory: PH-1 revision 2's texting settings and outbound rate book (persisted state: ext["sms"]).
    sms: sms::Sms,
    /// In memory: where profile photos live (state_dir/photos), or the photos without a state folder (persisted
    /// state: ext["photos"]).
    photos: photos::Photos,
    /// In memory, SC-1a: the `presence` and `person` events every session that sees people hears (meet_fanout.rs);
    /// round 2: behind its own lock, shared with the hub's polls.
    plog: Arc<fanout::SharedLog>,
    /// In memory, SC-1a round 2: every session's mailbox by id, shared with the hub's polls (meet_fanout.rs).
    mailboxes: Arc<fanout::Mailboxes>,
    /// In memory, SC-1a: principal -> its live peers and sessions, in the hub's order.
    live: HashMap<String, fanout::Live>,
    /// In memory, SC-1a: hello's people and online lists, shared by the hellos of a short while.
    people: fanout::PeopleCache,
    /// In memory: SC-1c 6's checkpoint signer and the checkpoints minted since start.
    ont: ownnet_time::Ont,
    /// In memory: SC-1c 10's kept hosts, bridge filters and link fields (persisted state: ext["ownnet_calls"]).
    onc: ownnet_calls::Onc,
}

/// FE-1p 2.3: state.json part `orgs`, the migration from typed relay labels to signed organizations.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OrgsPart {
    /// `migrating` or `signed`.
    pub stage: String,
    pub since: i64,
    /// Principals known at the upgrade with no typed entry and a signed org (sorted).
    pub baseline: Vec<String>,
    /// principal -> {by, at, was}.
    pub resolved: IndexMap<String, Value>,
    /// typed id -> signed id.
    pub ids: IndexMap<String, String>,
    /// Typed ids dropped with `signed: null` (sorted).
    pub dropped: Vec<String>,
    /// SSO service serial -> (latest hello time, it said `signed_orgs: true`).
    pub sso: IndexMap<String, (i64, bool)>,
    pub retired_at: i64,
}

impl OrgsPart {
    pub(crate) fn migrating(now: i64, baseline: Vec<String>) -> OrgsPart {
        OrgsPart {
            stage: "migrating".into(),
            since: now,
            baseline,
            resolved: IndexMap::new(),
            ids: IndexMap::new(),
            dropped: Vec::new(),
            sso: IndexMap::new(),
            retired_at: 0,
        }
    }

    pub(crate) fn signed(since: i64, retired_at: i64) -> OrgsPart {
        OrgsPart { stage: "signed".into(), retired_at, ..OrgsPart::migrating(since, Vec::new()) }
    }

    /// The state.json form; `with_sso` false leaves out the `sso` record (the preview's `orgs`, 5).
    pub(crate) fn to_value(&self, with_sso: bool) -> Value {
        let mut out = obj([("v", Value::from(1)), ("stage", Value::from(self.stage.clone())), ("since", Value::from(self.since))]);
        if self.stage == "migrating" {
            out.insert("baseline".into(), Value::from(self.baseline.clone()));
            out.insert("resolved".into(), Value::Object(self.resolved.iter().map(|(k, v)| (k.clone(), v.clone())).collect()));
            out.insert("ids".into(), Value::Object(self.ids.iter().map(|(k, v)| (k.clone(), Value::from(v.clone()))).collect()));
            out.insert("dropped".into(), Value::from(self.dropped.clone()));
            if with_sso {
                let sso: Obj = self.sso.iter().map(|(k, (at, s))| (k.clone(), Value::Object(obj([("at", Value::from(*at)), ("signed_orgs", Value::Bool(*s))])))).collect();
                out.insert("sso".into(), Value::Object(sso));
            }
        }
        out.insert("retired_at".into(), Value::from(self.retired_at));
        Value::Object(out)
    }

    /// The part as state.json keeps it (None: unreadable, so the relay makes it again).
    pub(crate) fn from_value(v: &Value) -> Option<OrgsPart> {
        let o = v.as_object()?;
        let stage = o.get("stage").and_then(Value::as_str).filter(|s| matches!(*s, "migrating" | "signed"))?;
        let strings = |k: &str| -> Vec<String> {
            let mut out: Vec<String> = o.get(k).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
            out.sort();
            out.dedup();
            out
        };
        let mut part = OrgsPart::migrating(pj::as_int(o.get("since")).unwrap_or(0), strings("baseline"));
        part.stage = stage.to_string();
        part.retired_at = pj::as_int(o.get("retired_at")).unwrap_or(0);
        if stage == "signed" {
            part.baseline.clear();
            return Some(part);
        }
        part.dropped = strings("dropped");
        for (k, r) in o.get("resolved").and_then(Value::as_object).into_iter().flatten() {
            if r.is_object() {
                part.resolved.insert(k.clone(), r.clone());
            }
        }
        for (k, s) in o.get("ids").and_then(Value::as_object).into_iter().flatten() {
            if let Some(s) = s.as_str() {
                part.ids.insert(k.clone(), s.to_string());
            }
        }
        for (k, r) in o.get("sso").and_then(Value::as_object).into_iter().flatten() {
            part.sso.insert(k.clone(), (pj::as_int(r.get("at")).unwrap_or(0), r.get("signed_orgs") == Some(&Value::Bool(true))));
        }
        Some(part)
    }

    /// 3.7: records only serials of the signer policy's `sso_services` (a record goes when its serial leaves).
    /// True when one went.
    pub(crate) fn sso_prune(&mut self, services: &[(String, Vec<String>, Vec<String>)]) -> bool {
        let before = self.sso.len();
        self.sso.retain(|s, _| services.iter().any(|(x, _, _)| x == s));
        self.sso.len() != before
    }

    /// 3.7: an SSO service's hello while migrating: its time and whether it said `signed_orgs: true`, for a serial
    /// the signer policy lists (no age limit). True when the part changed.
    pub(crate) fn sso_hello(&mut self, services: &[(String, Vec<String>, Vec<String>)], serial: &str, signed_orgs: bool, now: i64) -> bool {
        let mut changed = self.sso_prune(services);
        let serial = serial.to_lowercase();
        if self.stage == "migrating" && services.iter().any(|(s, _, _)| *s == serial) {
            self.sso.insert(serial, (now, signed_orgs));
            changed = true;
        }
        changed
    }
}

/// The effect of a resolve on bridges, presence (people whose effective org changes) and the inventory counts (3.2).
type OrgsEffects = (Vec<Value>, usize, Value);

impl State {
    /// The `orgs` part as the routes read it (a relay not started reads as migrating with nothing recorded).
    fn orgs_view(&self) -> OrgsPart {
        self.orgs.clone().unwrap_or_else(|| OrgsPart::migrating(0, Vec::new()))
    }

    /// Everyone whose effective org a change can move: the directory, typed entries and live seats (sorted).
    fn orgs_people(&self) -> Vec<String> {
        let mut out: Vec<String> = self.directory.keys().cloned().chain(self.typed_principals()).chain(self.live.keys().cloned()).collect();
        out.sort();
        out.dedup();
        out
    }

    fn orgs_now(&self, people: &[String]) -> Vec<Value> {
        people.iter().map(|p| self.effective_org(p)).collect()
    }

    /// After a change: a `presence` event for each person whose effective org changed (hello's people lists are made
    /// again when any did); with `recheck`, one bridge re-check. Answers how many changed.
    fn orgs_announce(&mut self, people: &[String], before: &[Value], recheck: bool) -> usize {
        let changed: Vec<String> = people.iter().zip(before).filter(|(p, b)| self.effective_org(p) != **b).map(|(p, _)| p.clone()).collect();
        for p in &changed {
            self.tell_presence(p);
        }
        if !changed.is_empty() {
            self.people_changed();
        }
        if recheck {
            self.bridge_recheck("relay", None, None);
        }
        changed.len()
    }

    /// 2.1: the signer policy or an org policy changed: the book again, `presence` for each person whose effective org
    /// changed and one bridge re-check; SSO records of serials the signer policy no longer lists go (3.7).
    pub(crate) fn orgs_book_changed(&mut self) {
        #[cfg(test)]
        if self.org_book_test {
            return;
        }
        let book = self.orgs_book_build();
        let pruned = self.orgs.as_mut().is_some_and(|o| o.sso_prune(&book.terms.sso_services));
        if pruned {
            self.dirty = true;
        }
        if book.same_as(&self.org_book) {
            return;
        }
        let people = self.orgs_people();
        let before = self.orgs_now(&people);
        self.org_book = book;
        self.orgs_announce(&people, &before, true);
    }

    /// 2.3 (revision 3, R3-R6): `POST /v1/sso/c/org-member`'s write during migration, today's write (`on: true`
    /// replaces a `null` edit); a resolved principal's entry changes only for the record. `presence` and one bridge
    /// re-check when the effective org changed (true then); 403 after retirement (3.6).
    pub(crate) fn orgs_sso_write(&mut self, principal: &str, org: &str, label: &str, on: bool) -> R<bool> {
        if self.orgs_retired() {
            return forbidden(op::ORG_LABELS_RETIRED);
        }
        let entry = if on { Value::Object(obj([("id", Value::from(org)), ("label", Value::from(label))])) } else { Value::Null };
        let before = self.effective_org(principal);
        self.org_edits.insert(principal.to_string(), entry);
        self.dirty = true;
        // SC-1a: hello's shared people lists are made again
        self.people_changed();
        let changed = self.effective_org(principal) != before;
        if changed {
            self.tell_presence(principal);
            self.bridge_recheck("relay", None, None);
        }
        Ok(changed)
    }

    /// 3.7: the record of an SSO service's hello.
    pub(crate) fn orgs_sso_hello(&mut self, serial: &str, signed_orgs: bool, now: i64) {
        let services = self.org_book.terms.sso_services.clone();
        let changed = self.orgs.as_mut().is_some_and(|o| o.sso_hello(&services, serial, signed_orgs, now));
        if changed {
            self.dirty = true;
        }
    }

    /// 2.3: the `orgs` part a relay makes at its first FE-1p start: `signed` at once without any typed entry, else
    /// `migrating` with every directory principal that has no typed entry and a signed org as `baseline`.
    fn orgs_first(&self, now: i64) -> OrgsPart {
        if self.organizations.is_empty() && self.org_edits.is_empty() {
            return OrgsPart::signed(now, 0);
        }
        let mut baseline: Vec<String> = self.directory.keys().filter(|p| self.typed_raw(p).is_none() && self.org_book.signed_org(p).is_some()).cloned().collect();
        baseline.sort();
        OrgsPart::migrating(now, baseline)
    }

    /// The relay minimums (`min_client` and the release's).
    fn orgs_minimums(&self) -> Obj {
        self.pc.minimums.as_ref().map(|f| f()).unwrap_or_default()
    }

    /// 3.1: one inventory row (None: the principal has nothing to resolve). `connectors`: bridge connector principals.
    fn orgs_row(&self, o: &OrgsPart, p: &str, connectors: &HashSet<String>) -> Option<Obj> {
        let typed = self.typed_entry(p);
        let in_base = o.baseline.binary_search_by(|b| b.as_str().cmp(p)).is_ok();
        let resolved = o.resolved.get(p);
        let signed = self.org_book.signed_org(p);
        let state = if resolved.is_some() {
            "resolved"
        } else {
            match (&typed, &signed) {
                (Some(Some(_)), None) => "no_org",
                (Some(Some((id, label))), Some(s)) => {
                    let mapped = o.ids.get(id).unwrap_or(id);
                    match (s.id == *mapped, s.label == *label) {
                        (true, true) => "match",
                        (true, false) => "label_differs",
                        _ => "other_org",
                    }
                }
                (Some(None), Some(_)) => "held_out",
                (None, Some(_)) if in_base => "unassigned",
                _ => return None,
            }
        };
        let from = match typed {
            Some(_) if self.org_edits.contains_key(p) => "edit",
            Some(_) => "relay.json",
            None if in_base => "baseline",
            None => "edit",
        };
        let domain = op::principal_domain(p);
        let kind = if domain.starts_with("apps.") {
            "service"
        } else if connectors.contains(p) {
            "connector"
        } else {
            "person"
        };
        let name = self.directory.get(p).and_then(Value::as_object).map(|e| pj::s(e, "name")).unwrap_or_default();
        let typed_v = match typed {
            Some(Some((id, label))) => Value::Object(obj([("id", Value::from(id)), ("label", Value::from(label))])),
            _ => Value::Null,
        };
        let signed_v = match signed {
            Some(s) => Value::Object(obj([("id", Value::from(s.id)), ("label", Value::from(s.label)), ("seq", Value::from(s.seq))])),
            None => Value::Null,
        };
        Some(obj([
            ("principal", Value::from(p)),
            ("name", Value::from(name)),
            ("domain", Value::from(domain)),
            ("kind", Value::from(kind)),
            ("from", Value::from(from)),
            ("typed", typed_v),
            ("signed", signed_v),
            ("state", Value::from(state)),
            ("resolved", resolved.cloned().unwrap_or(Value::Null)),
        ]))
    }

    /// The bridge connectors' principals (3.1 `kind`).
    fn orgs_connectors(&self) -> HashSet<String> {
        self.bridge_inventory().0.iter().filter_map(|c| c.get("principal").and_then(Value::as_str)).map(str::to_string).collect()
    }

    /// 3.1: every inventory row, sorted by principal.
    fn orgs_rows(&self) -> Vec<Obj> {
        let o = self.orgs_view();
        let connectors = self.orgs_connectors();
        let mut people: Vec<String> = self.typed_principals().into_iter().chain(o.baseline.iter().cloned()).chain(o.resolved.keys().cloned()).collect();
        people.sort();
        people.dedup();
        people.iter().filter_map(|p| self.orgs_row(&o, p, &connectors)).collect()
    }

    /// 3.1 `ids`: every typed id of a live typed entry or a bridge or contact card reference, other than `*`, `_none`,
    /// signed org ids and dropped ids, sorted by UTF-8 bytes. `label`: the first typed entry's (by principal), else a
    /// stored link's, else the id; `people`: unresolved typed entries of people; `connectors`: connectors whose typed
    /// entry has it.
    fn orgs_ids(&self, connectors: &HashSet<String>) -> Vec<Value> {
        let o = self.orgs_view();
        let links = self.bridge_preview_inputs().get("links").and_then(Value::as_object).cloned().unwrap_or_default();
        let live: Vec<(String, String, String)> = self
            .typed_principals()
            .into_iter()
            .filter_map(|p| match self.typed_entry(&p) {
                Some(Some((id, label))) => Some((p, id, label)),
                _ => None,
            })
            .collect();
        let mut ids: Vec<String> = live.iter().map(|(_, id, _)| id.clone()).chain(self.bridge_typed_ids()).collect();
        ids.retain(|id| !id.is_empty() && id != "*" && id != "_none" && !self.is_signed_org(id) && !self.org_dropped(id));
        ids.sort();
        ids.dedup();
        ids.into_iter()
            .map(|typed| {
                let link_label = || {
                    links.values().filter_map(|l| l.get("org")).find(|org| org.get("id").and_then(Value::as_str) == Some(typed.as_str())).and_then(|org| org.get("label")).and_then(Value::as_str).map(str::to_string)
                };
                let label = live.iter().find(|(_, id, _)| *id == typed).map(|(_, _, l)| l.clone()).or_else(link_label).unwrap_or_else(|| typed.clone());
                let people = live.iter().filter(|(p, id, _)| *id == typed && !o.resolved.contains_key(p) && !connectors.contains(p)).count();
                let connectors = live.iter().filter(|(p, id, _)| *id == typed && connectors.contains(p)).count();
                let (_, bridge_policy, partner_of, contact_card) = self.bridge_id_refs(&typed);
                Value::Object(obj([
                    ("mapped", o.ids.get(&typed).cloned().map(Value::from).unwrap_or(Value::Null)),
                    ("typed", Value::from(typed)),
                    ("label", Value::from(label)),
                    ("people", Value::from(people)),
                    ("connectors", Value::from(connectors)),
                    ("bridge_policy", Value::Bool(bridge_policy)),
                    ("partner_of", Value::from(partner_of)),
                    ("contact_card", Value::Bool(contact_card)),
                ]))
            })
            .collect()
    }

    /// 3.6: the retirement blockers in order (exact words); `rows`: every inventory row.
    fn orgs_blockers(&self, rows: &[Obj], minimums: &Obj) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let open = rows.iter().filter(|r| r.get("state").and_then(Value::as_str) != Some("resolved")).count();
        if open > 0 {
            out.push(format!("{open} people still have an organization label to resolve."));
        }
        let [b2, b4, b5, b6] = self.bridge_retire_blockers();
        out.extend(b2);
        if !self.organizations.is_empty() {
            out.push("relay.json still lists organizations; remove the key and restart the relay.".into());
        }
        out.extend(b4);
        out.extend(b5);
        out.extend(b6);
        let ready = op::ORG_SIGNED_CLIENTS.iter().all(|(app, least)| minimums.get(*app).map(|v| m::version_key(&pj::py_str(v)) >= m::version_key(least)).unwrap_or(false));
        if !ready {
            out.push(format!("Every Meeting Hub, iPhone and Android app must run {} or later. Raise the relay's minimum app versions first.", op::ORG_SIGNED_CLIENTS[0].1));
        }
        let mut held: Vec<(&String, &op::HeldOrg)> = self.org_book.held.iter().collect();
        held.sort_by(|a, b| a.0.cmp(b.0));
        for (_, h) in held {
            let ignore = h.sharing.as_ref().and_then(|s| s.get("relay_labels")).and_then(Value::as_str) == Some("ignore");
            if !ignore {
                out.push(format!("{}'s policy does not set sharing.relay_labels to ignore yet; sign it again with that setting.", h.label));
            }
        }
        // 9: every SSO service of the signer policy serving an org on this relay, unless its latest hello said
        // signed_orgs: true (no age limit)
        let mut here: HashSet<String> = self.org_book.held.keys().cloned().collect();
        for p in self.directory.keys() {
            if let Some(s) = self.org_book.signed_org(p) {
                here.insert(s.id);
            }
        }
        let o = self.orgs_view();
        let mut services: Vec<&(String, Vec<String>, Vec<String>)> = self.org_book.terms.sso_services.iter().collect();
        services.sort_by(|a, b| a.0.cmp(&b.0));
        for (serial, orgs, _) in services {
            if orgs.iter().any(|x| here.contains(x)) && !o.sso.get(serial).is_some_and(|(_, s)| *s) {
                out.push(format!("The SSO service {serial} has not reported support for signed organizations; update it and let it connect, then retire."));
            }
        }
        out
    }

    /// 5: the preview digest's `inputs` for `route` (`resolve`: `typed` holds only `principals`).
    fn orgs_preview_inputs(&self, route: &str, principals: Option<&[String]>) -> Value {
        let o = self.orgs_view();
        let typed: Obj = match principals {
            Some(named) => named.iter().filter_map(|p| self.typed_raw(p).map(|e| (p.clone(), typed_value(e)))).collect(),
            None => self.typed_principals().into_iter().filter_map(|p| self.typed_raw(&p).map(|e| (p.clone(), typed_value(e)))).collect(),
        };
        let mut inputs = obj([("orgs", o.to_value(false)), ("typed", Value::Object(typed))]);
        if route == "resolve" && !self.org_book.signer_policy_sha256.is_empty() {
            inputs.insert("signer_policy_sha256".into(), Value::from(self.org_book.signer_policy_sha256.clone()));
        } else {
            inputs.insert("signer_policy_sha256".into(), Value::Object(Obj::new()));
        }
        let policies: Obj = if route == "resolve" { self.org_book.held.iter().map(|(k, h)| (k.clone(), Value::from(h.hash.clone()))).collect() } else { Obj::new() };
        inputs.insert("policies".into(), Value::Object(policies));
        let bridge = self.bridge_preview_inputs();
        for key in ["links", "bridge_policies", "bridge_base", "declared", "contact"] {
            inputs.insert(key.into(), bridge.get(key).filter(|v| !v.is_null()).cloned().unwrap_or_else(|| Value::Object(Obj::new())));
        }
        Value::Object(inputs)
    }

    /// 5: the preview digest of a request (the body without `session`, `dry_run` and `preview`) on the state now.
    fn orgs_preview(&self, route: &str, body: &Obj, principals: Option<&[String]>) -> R<String> {
        let request: Obj = body.iter().filter(|(k, _)| !matches!(k.as_str(), "session" | "dry_run" | "preview")).map(|(k, v)| (k.clone(), v.clone())).collect();
        op::preview_digest(route, &Value::Object(request), &self.orgs_preview_inputs(route, principals)).map_err(E::Bad)
    }

    /// 3.2 and 3.3: `dry_run` and `preview` of an apply. Ok(true): a dry run. Bad without a valid `preview`; 409 when the
    /// state changed since the dry run that gave it.
    fn orgs_check_preview(&self, route: &str, body: &Obj, principals: Option<&[String]>) -> R<bool> {
        if m::flag(body.get("dry_run"), "dry_run")? {
            return Ok(true);
        }
        let sent = match body.get("preview") {
            None | Some(Value::Null) => return bad(op::ORG_PREVIEW_REQUIRED),
            Some(Value::String(s)) if s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) => s.clone(),
            Some(_) => return bad("preview must be 64 lower-case hex digits"),
        };
        if self.orgs_preview(route, body, principals)? != sent {
            return Err(orgs_conflict(op::ORG_PREVIEW_CHANGED, Vec::new()));
        }
        Ok(false)
    }

    /// Applies `change` to the `orgs` part and measures it: the bridges whose state changes and how many people's
    /// effective org changed. With `keep` false the part is restored (a dry run's effects).
    fn orgs_try(&mut self, keep: bool, change: impl FnOnce(&mut OrgsPart)) -> OrgsEffects {
        let saved = self.orgs.clone();
        let people = self.orgs_people();
        let before = self.orgs_now(&people);
        let links_before = self.bridge_states();
        let mut part = self.orgs_view();
        change(&mut part);
        self.orgs = Some(part);
        let links_after = self.bridge_states();
        let bridges = self.bridge_effects(&links_before, &links_after);
        let counts = Self::orgs_counts(&self.orgs_rows());
        if keep {
            let n = self.orgs_announce(&people, &before, true);
            self.dirty = true;
            return (bridges, n, counts);
        }
        let n = people.iter().zip(&before).filter(|(p, b)| self.effective_org(p) != **b).count();
        self.orgs = saved;
        (bridges, n, counts)
    }

    /// 3.1 `counts`: open and resolved rows.
    fn orgs_counts(rows: &[Obj]) -> Value {
        let resolved = rows.iter().filter(|r| r.get("state").and_then(Value::as_str) == Some("resolved")).count();
        Value::Object(obj([("open", Value::from(rows.len() - resolved)), ("resolved", Value::from(resolved))]))
    }

    /// 3.1 (the caller checked the admin): the inventory page after `after` (by UTF-8 bytes) of `limit` rows ("" for
    /// 500; 1 to 1000), the counts over every row, and the unpaged ids, connectors, settings, clients and blockers.
    fn orgs_inventory(&self, after: &str, limit: &str, minimums: &Obj) -> R<Obj> {
        if self.orgs_retired() {
            return Err(orgs_conflict(op::ORG_ALREADY_RETIRED, Vec::new()));
        }
        let limit = if limit.is_empty() {
            500
        } else {
            limit.parse::<usize>().ok().filter(|n| (1..=1000).contains(n)).ok_or_else(|| E::Bad("limit must be 1 to 1000".into()))?
        };
        let rows = self.orgs_rows();
        let blockers = self.orgs_blockers(&rows, minimums);
        let connectors_set = self.orgs_connectors();
        let (connectors, base_keys) = self.bridge_inventory();
        let o = self.orgs_view();
        let page: Vec<Value> = rows.iter().filter(|r| pj::text_of(r, "principal").as_bytes() > after.as_bytes()).take(limit).cloned().map(Value::Object).collect();
        let mut clients: Obj = ["hub", "ios", "android"].iter().map(|app| (app.to_string(), Value::from(minimums.get(*app).map(pj::py_str).unwrap_or_default()))).collect();
        clients.insert("needed".into(), Value::from(op::ORG_SIGNED_CLIENTS[0].1));
        Ok(obj([
            ("stage", Value::from(o.stage.clone())),
            ("since", Value::from(o.since)),
            ("rows", Value::Array(page)),
            ("counts", Self::orgs_counts(&rows)),
            ("ids", Value::Array(self.orgs_ids(&connectors_set))),
            ("connectors", Value::Array(connectors)),
            ("settings", Value::Object(obj([("organizations", Value::Bool(!self.organizations.is_empty())), ("bridge_policies", Value::from(base_keys))]))),
            ("clients", Value::Object(clients)),
            ("blockers", Value::from(blockers)),
        ]))
    }

    /// 3.3, 3.6 and P11: an admin's typed label (`id`, None for taking a person out): 403 after retirement, 400 for a
    /// dropped id; otherwise the person's row reopens (out of `resolved`).
    fn orgs_admin_edit(&mut self, principal: &str, id: Option<&str>) -> R<()> {
        if self.orgs_retired() {
            return forbidden(op::ORG_LABELS_RETIRED);
        }
        if let Some(id) = id.filter(|id| self.org_dropped(id)) {
            return bad(format!("{id} was dropped; use another organization id."));
        }
        if self.orgs.as_mut().is_some_and(|o| o.resolved.shift_remove(principal).is_some()) {
            self.dirty = true;
        }
        Ok(())
    }

    /// 3.2 (the caller checked the admin): the answer and, for an apply, how many principals changed. `use_signed`
    /// resolves each open named principal (others ignored), refused while an open principal's typed id (neither mapped
    /// nor a signed org id) keys bridge or contact card settings or a `partners` entry; `reopen` takes named
    /// principals out of `resolved`, refused when a kept entry's id was dropped.
    fn orgs_resolve(&mut self, body: &Obj, by: &str, now: i64) -> R<(Obj, Option<usize>)> {
        if self.orgs_retired() {
            return Err(orgs_conflict(op::ORG_ALREADY_RETIRED, Vec::new()));
        }
        let action = match body.get("action").and_then(Value::as_str) {
            Some(a @ ("use_signed" | "reopen")) => a.to_string(),
            _ => return bad("action must be use_signed or reopen"),
        };
        let principals: Vec<String> = match body.get("principals").and_then(Value::as_array) {
            Some(a) if (1..=1000).contains(&a.len()) && a.iter().all(Value::is_string) => {
                let mut out: Vec<String> = Vec::new();
                for p in a.iter().filter_map(Value::as_str) {
                    if !out.iter().any(|x| x == p) {
                        out.push(p.to_string());
                    }
                }
                out
            }
            _ => return bad("principals must list 1 to 1000 people"),
        };
        let dry = self.orgs_check_preview("resolve", body, Some(&principals))?;
        let preview = self.orgs_preview("resolve", body, Some(&principals))?;
        let o = self.orgs_view();
        let connectors = self.orgs_connectors();
        let mut targets: Vec<(String, Value)> = Vec::new();
        for p in &principals {
            if action == "reopen" {
                let Some(rec) = o.resolved.get(p) else { continue };
                let was = rec.get("was").and_then(|w| w.get("id")).and_then(Value::as_str).unwrap_or_default();
                if !was.is_empty() && self.org_dropped(was) {
                    return Err(orgs_conflict(&format!("{was} was dropped, so {p} cannot be reopened."), Vec::new()));
                }
                targets.push((p.clone(), Value::Null));
                continue;
            }
            let Some(row) = self.orgs_row(&o, p, &connectors).filter(|r| r.get("state").and_then(Value::as_str) != Some("resolved")) else { continue };
            if let Some(id) = row.get("typed").and_then(|t| t.get("id")).and_then(Value::as_str) {
                if !o.ids.contains_key(id) && !self.is_signed_org(id) && self.bridge_org_refs(id) {
                    return Err(orgs_conflict(&format!("Map {id}'s bridge settings to a signed organization first."), Vec::new()));
                }
            }
            targets.push((p.clone(), row.get("typed").cloned().unwrap_or(Value::Null)));
        }
        let n = targets.len();
        let use_signed = action == "use_signed";
        let by = by.to_string();
        let (bridges, presence, counts) = self.orgs_try(!dry, move |part| {
            for (p, was) in targets {
                if use_signed {
                    part.resolved.insert(p, Value::Object(obj([("by", Value::from(by.clone())), ("at", Value::from(now)), ("was", was)])));
                } else {
                    part.resolved.shift_remove(&p);
                }
            }
        });
        let effects = obj([("bridges", Value::Array(bridges)), ("presence", Value::from(presence))]);
        let out = obj([("ok", Value::Bool(true)), ("resolved", Value::from(n)), ("counts", counts), ("effects", Value::Object(effects)), ("preview", Value::from(preview))]);
        Ok((out, (!dry).then_some(n)))
    }

    /// 3.3 (the caller checked the admin): the answer and, for an apply, `(typed, signed or "-")` for the log line.
    fn orgs_map(&mut self, body: &Obj, by: &str) -> R<(Obj, Option<(String, String)>)> {
        if self.orgs_retired() {
            return Err(orgs_conflict(op::ORG_ALREADY_RETIRED, Vec::new()));
        }
        let typed = match body.get("typed").and_then(Value::as_str) {
            Some(t) if !t.is_empty() => t.to_string(),
            _ => return bad("typed must name an organization id"),
        };
        // only an explicit null drops an id (cannot be undone); a missing or malformed `signed` changes nothing
        match body.get("signed") {
            None => return bad("say the signed organization (signed), or null to drop the id"),
            Some(Value::Null | Value::String(_)) => {}
            Some(_) => return bad("signed must be an organization id or null"),
        }
        if self.org_dropped(&typed) {
            return Err(orgs_conflict(&format!("{typed} was dropped."), Vec::new()));
        }
        if let Some(to) = self.org_mapped(&typed) {
            let label = self.org_book.held.get(&to).map(|h| h.label.clone()).unwrap_or(to);
            return Err(orgs_conflict(&format!("{typed} is already mapped to {label}."), Vec::new()));
        }
        let typed_here = self.typed_principals().iter().any(|p| matches!(self.typed_raw(p), Some(Some((id, _))) if id == typed));
        if !typed_here && !self.bridge_typed_ids().contains(&typed) {
            return bad(format!("{typed} is not an organization id on this relay."));
        }
        let signed = match body.get("signed") {
            Some(Value::Null) => None,
            Some(Value::String(s)) if self.is_signed_org(s) => {
                let label = self.org_book.held.get(s).map(|h| h.label.clone()).unwrap_or_else(|| s.clone());
                Some((s.clone(), label))
            }
            v => return bad(format!("{} is not an organization of the signer policy.", v.map(pj::py_str).unwrap_or_default())),
        };
        if signed.is_none() && self.is_signed_org(&typed) {
            return Err(orgs_conflict(&format!("{typed} is a signed organization; it cannot be dropped."), Vec::new()));
        }
        let dry = self.orgs_check_preview("map", body, None)?;
        let preview = self.orgs_preview("map", body, None)?;
        let to = signed.as_ref().map(|(s, l)| (s.as_str(), l.as_str()));
        let effects = self.bridge_map_plan(&typed, to).map_err(|(status, b)| {
            let error = pj::s(&b, "error");
            if status == 409 {
                let blockers = b.get("blockers").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
                orgs_conflict(&error, blockers)
            } else {
                E::Bad(error)
            }
        })?;
        let out = obj([("ok", Value::Bool(true)), ("effects", Value::Object(effects)), ("preview", Value::from(preview))]);
        if dry {
            return Ok((out, None));
        }
        // ids and dropped first: the re-check at the end of the bridge move reads the new effective orgs
        let people = self.orgs_people();
        let before = self.orgs_now(&people);
        let mut part = self.orgs_view();
        match &signed {
            Some((s, _)) => {
                part.ids.insert(typed.clone(), s.clone());
            }
            None => {
                part.dropped.push(typed.clone());
                part.dropped.sort();
                part.dropped.dedup();
            }
        }
        self.orgs = Some(part);
        self.dirty = true;
        self.bridge_map_apply(&typed, to, by);
        self.orgs_announce(&people, &before, false);
        Ok((out, Some((typed, signed.map(|(s, _)| s).unwrap_or_else(|| "-".into())))))
    }

    /// 3.6 (the caller checked the admin): 409 `{error, blockers}` while any blocker holds; else stage `signed` for
    /// good, `org_edits` and the migration data deleted, presence where an effective org changed, one bridge re-check.
    fn orgs_retire(&mut self, minimums: &Obj, now: i64) -> R<Obj> {
        if self.orgs_retired() {
            return Err(orgs_conflict(op::ORG_ALREADY_RETIRED, Vec::new()));
        }
        let rows = self.orgs_rows();
        let blockers = self.orgs_blockers(&rows, minimums);
        if let Some(first) = blockers.first() {
            return Err(orgs_conflict(&first.clone(), blockers));
        }
        let people = self.orgs_people();
        let before = self.orgs_now(&people);
        let since = self.orgs.as_ref().map(|o| o.since).unwrap_or(now);
        self.orgs = Some(OrgsPart::signed(since, now));
        self.org_edits.clear();
        self.dirty = true;
        self.orgs_announce(&people, &before, true);
        Ok(obj([("ok", Value::Bool(true)), ("stage", Value::from("signed")), ("retired_at", Value::from(now))]))
    }
}

/// A 409 of the migration routes (3.2 to 3.6): `{error, blockers}` when there are blockers, `{error}` for a single
/// refusal (as the Python relay answers).
fn orgs_conflict(words: &str, blockers: Vec<String>) -> E {
    if blockers.is_empty() {
        return E::Conflict(words.to_string());
    }
    E::ConflictInfo(words.to_string(), obj([("blockers", Value::from(blockers))]))
}

/// A typed entry as the preview's `typed` holds it: `{id, label}` or null.
fn typed_value(e: Option<(String, String)>) -> Value {
    match e {
        Some((id, label)) => Value::Object(obj([("id", Value::from(id)), ("label", Value::from(label))])),
        None => Value::Null,
    }
}

/// _empty_stage. `spotlight`: the peer everyone sees large ("" for none); `cohosts`: the co-organizers' principals.
fn empty_stage() -> Obj {
    obj([
        ("host", Value::Null),
        ("presenter", Value::Null),
        ("grant", Value::Null),
        ("requests", Value::Array(Vec::new())),
        ("hands", Value::Array(Vec::new())),
        ("spotlight", Value::from("")),
        ("cohosts", Value::Array(Vec::new())),
        // SC-1c 10.9: the peer acting for a host cut off the relay (null when none)
        ("acting_host", Value::Null),
    ])
}

/// _expire_grant: a grant whose time ran out goes.
fn expire_grant(stage: &mut Obj, now: f64) -> bool {
    if let Some(Value::Object(g)) = stage.get("grant") {
        if pj::num(g, "until") <= now {
            stage.insert("grant".into(), Value::Null);
            return true;
        }
    }
    false
}

fn entry_peer(v: &Value) -> &str {
    v.get("peer").and_then(Value::as_str).unwrap_or_default()
}

fn list_mut<'a>(stage: &'a mut Obj, key: &str) -> &'a mut Vec<Value> {
    let slot = stage.entry(key.to_string()).or_insert_with(|| Value::Array(Vec::new()));
    if !slot.is_array() {
        *slot = Value::Array(Vec::new());
    }
    slot.as_array_mut().expect("a list")
}

/// _message_id: an optional message id (reply_to); None when absent.
fn message_id(v: Option<&Value>, what: &str) -> R<Option<String>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.is_empty() => Ok(None),
        Some(Value::String(s)) if s.chars().count() <= 64 => Ok(Some(s.clone())),
        _ => bad(format!("{what} must be a message id")),
    }
}

/// _mentions: the principals a chat line mentions (absent: none), lower case, each once.
fn mentions(v: Option<&Value>) -> R<Vec<String>> {
    let list = match v {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) if a.iter().all(Value::is_string) => a,
        _ => return bad("mentions must be a list of people"),
    };
    let mut out: Vec<String> = Vec::new();
    for p in list {
        let p = p.as_str().unwrap_or_default().trim().to_lowercase();
        if !p.is_empty() && !out.contains(&p) {
            out.push(p);
        }
    }
    if out.len() > MENTIONS_MAX {
        return bad(format!("a message can mention at most {MENTIONS_MAX} people"));
    }
    Ok(out)
}

/// _receipt: `receipt` of a read mark; absent or null is true.
fn receipt(v: Option<&Value>) -> R<bool> {
    match v {
        None | Some(Value::Null) => Ok(true),
        Some(Value::Bool(b)) => Ok(*b),
        _ => bad("receipt must be true or false"),
    }
}

/// _status: a presence status {state, text}; None for automatic (state absent, "" or auto).
fn status(state: Option<&Value>, text: Option<&Value>) -> R<Option<Obj>> {
    let state = match state {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) if s.is_empty() || s == "auto" => return Ok(None),
        Some(Value::String(s)) if STATUS_STATES.contains(&s.as_str()) => s.clone(),
        _ => return bad("state must be available, busy, dnd, away or auto"),
    };
    let text = match text {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => pj::squash(s),
        Some(_) => return bad("text must be a short text"),
    };
    if pj::char_len(&text) > STATUS_TEXT_MAX || !pj::printable(&text) {
        return bad(format!("a status is at most {STATUS_TEXT_MAX} printable characters"));
    }
    Ok(Some(obj([("state", Value::from(state)), ("text", Value::from(text))])))
}

/// _org_field: an organization id or label as an admin sends it.
fn org_field(v: Option<&Value>, what: &str) -> R<String> {
    match v {
        Some(Value::String(s)) => Ok(pj::squash(s)),
        _ => bad(format!("{what} must be a short text")),
    }
}

/// _preview: what a reply keeps of the message it answers: id, author and the start of it.
fn preview(target: &Obj, name: Option<&Value>) -> R<Obj> {
    if pj::truthy(target.get("deleted")) {
        return bad("that message was deleted");
    }
    Ok(obj([("id", Value::from(str_value(target.get("id")))), ("name", Value::from(pj::str_or(name))), ("text", Value::from(pj::clip(&pj::s(target, "text"), REPLY_PREVIEW)))]))
}

const SCOPE_ERROR: &str = "scope must be dm, room or channel";

/// A checked conversation (_conversation): the caller's room seat, the other person of a direct conversation, or a
/// channel (or group chat) the caller is a member of.
enum Conv {
    Room { peer: String, room: String },
    Dm(String),
    Channel(String),
}

fn obj_mut<'a>(map: &'a mut Obj, key: &str) -> &'a mut Obj {
    let slot = map.entry(key.to_string()).or_insert_with(|| Value::Object(Obj::new()));
    if !slot.is_object() {
        *slot = Value::Object(Obj::new());
    }
    slot.as_object_mut().expect("an object")
}

fn as_obj(v: Option<&Value>) -> Option<&Obj> {
    v.and_then(Value::as_object)
}

fn conv(a: &str, b: &str) -> String {
    let mut pair = [a, b];
    pair.sort();
    pair.join(" ")
}

/// _by_device: rows from before device ids were keyed by the principal alone and become device "".
fn by_device(rows: &Obj) -> Obj {
    let mut out = Obj::new();
    for (k, row) in rows {
        let Some(r) = row.as_object() else { continue };
        if r.contains_key("device") {
            out.insert(k.clone(), row.clone());
        } else {
            let mut r = r.clone();
            r.insert("device".into(), Value::from(""));
            r.insert("device_label".into(), Value::from(""));
            out.insert(m::key(k, ""), Value::Object(r));
        }
    }
    out
}

/// Whether two directory entries (or two of their device rows) hold the same apart from their `last_seen` stamps.
fn same_but_seen(a: &Obj, b: &Obj) -> bool {
    let rest = |o: &Obj| o.keys().filter(|k| k.as_str() != "last_seen").count();
    rest(a) == rest(b)
        && a.iter().filter(|(k, _)| k.as_str() != "last_seen").all(|(k, x)| match (k.as_str(), x, b.get(k)) {
            ("devices", Value::Object(x), Some(Value::Object(y))) => {
                x.len() == y.len()
                    && x.iter().all(|(d, r)| match (r, y.get(d)) {
                        (Value::Object(r), Some(Value::Object(s))) => same_but_seen(r, s),
                        (r, s) => s == Some(r),
                    })
            }
            (_, x, y) => y == Some(x),
        })
}

fn lines_of(v: Option<&Value>) -> Lines {
    let mut out = Lines::new();
    if let Some(Value::Object(o)) = v {
        for (k, list) in o {
            if let Value::Array(a) = list {
                out.insert(k.clone(), a.iter().filter_map(|i| i.as_object().cloned()).collect());
            }
        }
    }
    out
}

fn lines_value(l: &Lines) -> Value {
    Value::Object(l.iter().map(|(k, v)| (k.clone(), Value::Array(v.iter().cloned().map(Value::Object).collect()))).collect())
}

fn only_objects(v: Option<&Value>) -> Obj {
    as_obj(v).map(|o| o.iter().filter(|(_, v)| v.is_object()).map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default()
}

/// Each principal's peers and sessions, in the hub's order, gathered in one pass for an answer that describes many
/// people (a hello's `online` and `people`): per person lookups then cost their own rows, not a scan of everyone's.
struct PeopleIndex<'a> {
    peers: HashMap<&'a str, Vec<&'a Peer>>,
    sessions: HashMap<&'a str, Vec<&'a Session>>,
}

impl<'a> PeopleIndex<'a> {
    fn new(st: &'a State) -> PeopleIndex<'a> {
        let mut peers: HashMap<&'a str, Vec<&'a Peer>> = HashMap::new();
        for p in st.peers.values() {
            peers.entry(p.who.principal.as_str()).or_default().push(p);
        }
        let mut sessions: HashMap<&'a str, Vec<&'a Session>> = HashMap::new();
        for s in st.sessions.values() {
            sessions.entry(s.who.principal.as_str()).or_default().push(s);
        }
        PeopleIndex { peers, sessions }
    }

    fn peers(&self, principal: &str) -> std::iter::Copied<std::slice::Iter<'_, &'a Peer>> {
        self.peers.get(principal).map(Vec::as_slice).unwrap_or_default().iter().copied()
    }

    fn sessions(&self, principal: &str) -> std::iter::Copied<std::slice::Iter<'_, &'a Session>> {
        self.sessions.get(principal).map(Vec::as_slice).unwrap_or_default().iter().copied()
    }
}

impl State {
    /// One event to one seat: an `Obj` the caller built for it, or an `Arc` it shares among several seats.
    fn push_peer(&mut self, id: &str, event: impl Into<Arc<Obj>>) {
        if let Some(p) = self.peers.get_mut(id) {
            push(&mut p.seq, &mut p.events, &p.bell, &event.into());
        }
    }

    fn broadcast(&mut self, room: &str, event: &Obj, skip: Option<&str>) {
        self.broadcast_with(room, event, skip, None);
    }

    /// A caption's receipt is already shared, so the queues need no separate deep copy.
    fn broadcast_with(&mut self, room: &str, event: &Obj, skip: Option<&str>, mut one: Option<Arc<Obj>>) {
        let control = matches!(event.get("type").and_then(Value::as_str), Some("recording" | "recording_request" | "recording_consent" | "moved"));
        for p in self.peers.values_mut() {
            if p.room == room && Some(p.peer_id.as_str()) != skip {
                if p.admission_pending && !control {
                    continue;
                }
                push(&mut p.seq, &mut p.events, &p.bell, shared(&mut one, event));
            }
        }
    }

    /// One event to every session of these people (each session once), found through the per-person index.
    fn tell(&mut self, principals: &[String], event: &Obj, skip: Option<&str>) {
        let ids = self.session_ids_of_all(principals);
        let mut one = None;
        for id in ids {
            if Some(id.as_str()) == skip {
                continue;
            }
            if let Some(s) = self.sessions.get_mut(&id) {
                s.put(&self.plog, shared(&mut one, event));
            }
        }
    }

    fn tell_admins(&mut self, event: &Obj) {
        let admins = self.admins.clone();
        self.tell(&admins, event, None);
    }

    fn tell_device(&mut self, principal: &str, device: &str, event: &Obj) {
        let mut one = None;
        for id in self.session_ids_of(principal) {
            if let Some(s) = self.sessions.get_mut(&id).filter(|s| s.who.device == device) {
                s.put(&self.plog, shared(&mut one, event));
            }
        }
    }

    /// _members: the people in `room` as a join answer names them ({peer, name, principal, org, cert?, ..., weak}).
    fn members(&self, room: &str) -> Vec<Value> {
        self.peers.values().filter(|p| p.room == room && !p.admission_pending).map(|p| Value::Object(with(&self.member(p), obj([("weak", Value::Bool(p.weak))])))).collect()
    }

    /// _member: a room seat as join answers (`you`, `members`) and `join` events name it: `person` plus `cert`, its
    /// client certificate PEM as presented in its mTLS handshake (absent for a seat without one: a web guest), and
    /// `chain`, the certificates it presented after that leaf (absent when none or over the bound). Clients
    /// check it against their own CA before trusting a signed DTLS fingerprint (mesh) or ephemeral key (large call). A
    /// large call's rows add `epk` and `sig` (null until published).
    fn member(&self, p: &Peer) -> Obj {
        let mut out = self.person(p);
        if !p.cert.is_empty() {
            out.insert("cert".into(), Value::from(p.cert.clone()));
            if !p.chain.is_empty() {
                out.insert("chain".into(), Value::from(p.chain.clone()));
            }
        }
        self.sfu_member(p, &mut out);
        self.wa_member(p, &mut out); // WA-1: a guest's key, bundle, verification, admission, rules
        out
    }

    fn member_of(&self, id: &str) -> Obj {
        self.peers.get(id).map(|p| self.member(p)).unwrap_or_default()
    }

    // ── FE-1p: the effective org (docs/fe/contract-fe1p.md 2.3, 2.4) ──

    /// The typed entry of a principal (an admin's change over relay.json): None absent, Some(None) a `null` edit,
    /// Some(Some((id, label))) a typed label. A label whose id is in `dropped` counts as absent (3.3).
    fn typed_entry(&self, principal: &str) -> Option<Option<(String, String)>> {
        let entry = self.typed_raw(principal)?;
        match entry {
            Some((id, _)) if self.org_dropped(&id) => None,
            e => Some(e),
        }
    }

    /// `typed_entry` with dropped ids kept (the record of `resolved.was` and the preview's `typed`).
    fn typed_raw(&self, principal: &str) -> Option<Option<(String, String)>> {
        let entry = match self.org_edits.get(principal) {
            Some(e) => e,
            None => self.organizations.get(principal)?,
        };
        Some(entry.as_object().map(|o| (pj::text_of(o, "id"), pj::text_of(o, "label"))))
    }

    /// The stage of the `orgs` part (`migrating` before it is made).
    fn orgs_stage(&self) -> &str {
        self.orgs.as_ref().map(|o| o.stage.as_str()).unwrap_or("migrating")
    }

    fn orgs_retired(&self) -> bool {
        self.orgs_stage() == "signed"
    }

    /// `effective_org` (2.3) as `(id, label, signed)`.
    fn effective(&self, principal: &str) -> Option<(String, String, bool)> {
        let signed = || self.org_book.signed_org(principal).map(|s| (s.id, s.label, true));
        let Some(o) = self.orgs.as_ref() else {
            return match self.typed_entry(principal) {
                Some(Some((id, label))) => Some((id, label, false)),
                Some(None) => None,
                None => signed(),
            };
        };
        if o.stage == "signed" || o.resolved.contains_key(principal) {
            return signed();
        }
        match self.typed_entry(principal) {
            Some(Some((id, label))) => Some((o.ids.get(&id).cloned().unwrap_or(id), label, false)),
            Some(None) => None,
            None if o.baseline.binary_search_by(|b| b.as_str().cmp(principal)).is_ok() => None,
            None => signed(),
        }
    }

    /// effective_org: this person's organization as people-facing answers carry it, `{id, label, signed}` (2.4), null
    /// when none.
    pub(crate) fn effective_org(&self, principal: &str) -> Value {
        match self.effective(principal) {
            Some((id, label, signed)) => Value::Object(obj([("id", Value::from(id)), ("label", Value::from(label)), ("signed", Value::Bool(signed))])),
            None => Value::Null,
        }
    }

    /// The effective org's id ("" when none).
    pub(crate) fn effective_org_id(&self, principal: &str) -> String {
        self.effective(principal).map(|e| e.0).unwrap_or_default()
    }

    /// The effective org as connector-facing objects carry it, `{id, label}` exactly (2.4), null when none.
    pub(crate) fn effective_org_plain(&self, principal: &str) -> Value {
        match self.effective(principal) {
            Some((id, label, _)) => Value::Object(obj([("id", Value::from(id)), ("label", Value::from(label))])),
            None => Value::Null,
        }
    }

    /// The signed id a typed id is mapped to while migrating (3.3 step 6), else the id itself.
    pub(crate) fn org_alias(&self, typed: &str) -> String {
        match self.orgs.as_ref() {
            Some(o) if o.stage == "migrating" => o.ids.get(typed).cloned().unwrap_or_else(|| typed.to_string()),
            _ => typed.to_string(),
        }
    }

    /// The signed id a typed id is mapped to (3.3), while migrating.
    pub(crate) fn org_mapped(&self, typed: &str) -> Option<String> {
        self.orgs.as_ref().filter(|o| o.stage == "migrating").and_then(|o| o.ids.get(typed).cloned())
    }

    /// The typed ids mapped to the signed id `signed`, sorted by UTF-8 bytes (the merge refusal's `<other>`, 3.3).
    pub(crate) fn org_ids_to(&self, signed: &str) -> Vec<String> {
        let mut out: Vec<String> = self.orgs.iter().flat_map(|o| o.ids.iter()).filter(|(_, s)| *s == signed).map(|(t, _)| t.clone()).collect();
        out.sort();
        out
    }

    /// The id was dropped with `signed: null` (3.3).
    pub(crate) fn org_dropped(&self, id: &str) -> bool {
        self.orgs.as_ref().is_some_and(|o| o.dropped.iter().any(|d| d == id))
    }

    /// People whose typed entry (not resolved, not dropped) has the id `typed` (3.3 blocker 1).
    pub(crate) fn typed_open_count(&self, typed: &str) -> usize {
        self.typed_principals()
            .into_iter()
            .filter(|p| !self.orgs.as_ref().is_some_and(|o| o.resolved.contains_key(p)))
            .filter(|p| matches!(self.typed_entry(p), Some(Some((id, _))) if id == typed))
            .count()
    }

    /// Every principal with a typed entry (relay.json or an edit), sorted.
    fn typed_principals(&self) -> Vec<String> {
        let mut out: Vec<String> = self.organizations.keys().chain(self.org_edits.keys()).cloned().collect();
        out.sort();
        out.dedup();
        out
    }

    /// The signed org of a principal (2.1): `(id, label, seq)`.
    pub(crate) fn signed_org_of(&self, principal: &str) -> Option<(String, String, i64)> {
        self.org_book.signed_org(principal).map(|s| (s.id, s.label, s.seq))
    }

    /// The id is an org of the current signer policy.
    pub(crate) fn is_signed_org(&self, id: &str) -> bool {
        self.org_book.terms.org_domains.contains_key(id)
    }

    /// 4.4 read-only: `EXTERNAL_READ_ONLY` words while a conversation of `kind` (`channel_private`, `channel_public`,
    /// `group`, `dm`) with these members holds a pair a policy forbids; None: writable.
    pub(crate) fn read_only_words(&self, kind: &str, members: &[String]) -> Option<String> {
        self.org_book.read_only(Some(kind), members)
    }

    /// 4.4 join points: the 403 words when `joiner` may not join a conversation of `kind` with `members`.
    pub(crate) fn sharing_join_refusal(&self, kind: &str, members: &[String], joiner: &str) -> Option<String> {
        self.org_book.conversation_refusal(Some(kind), members, joiner)
    }

    /// 4.4 meetings: the 403 words when either the host's (organizer's or stage host's) org or the joiner's own org
    /// refuses the other side.
    pub(crate) fn meeting_refusal(&self, host: &str, joiner: &str) -> Option<String> {
        self.org_book.meeting_refusal(host, joiner)
    }

    /// Tests: the relay is migrating with no baseline (typed entries keep rule 3).
    #[cfg(test)]
    pub(crate) fn orgs_test_migrating(&mut self) {
        self.orgs = Some(OrgsPart::migrating(1_796_100_000, Vec::new()));
    }

    /// Tests: a signer policy assigning `domains` (domain, org) and held policies (org, label, `sharing` or null; seq
    /// 1) in place of the policy store's.
    #[cfg(test)]
    pub(crate) fn orgs_test_signed(&mut self, domains: &[(&str, &str)], policies: &[(&str, &str, Value)]) {
        let mut book = op::OrgBook::default();
        for (domain, org) in domains {
            book.terms.org_domains.entry(org.to_string()).or_default().push(domain.to_string());
        }
        for (org, label, sharing) in policies {
            let mut p = obj([("org", Value::from(*org)), ("label", Value::from(*label)), ("seq", Value::from(1))]);
            if !sharing.is_null() {
                p.insert("sharing".into(), sharing.clone());
            }
            book.hold(&p);
        }
        self.org_book = book;
        self.org_book_test = true;
    }

    /// _status_of: the person's status, null when automatic or once its `until` passed.
    fn status_of(&self, principal: &str) -> Value {
        let now = (pj::now() * 1000.0) as i64;
        self.statuses.get(principal).filter(|s| s.is_object() && parity::status_live(s, now)).cloned().unwrap_or(Value::Null)
    }

    /// _person: a room peer as join answers, join events and the stage name it ({peer, name, principal, org}, plus
    /// `guest: true`, `email` and `email_verified` for a web guest).
    fn person(&self, p: &Peer) -> Obj {
        let mut out = with(&p.public(), obj([("org", self.effective_org(&p.who.principal))]));
        if p.who.guest {
            let rec = self.guests.rec.get(&guests::guest_id(&p.who.principal));
            out.insert("guest".into(), Value::Bool(true));
            out.insert("email".into(), Value::from(rec.map(|r| r.email.clone()).unwrap_or_default()));
            out.insert("email_verified".into(), Value::Bool(rec.is_some_and(|r| r.email_verified)));
        }
        out
    }

    fn person_of(&self, id: &str) -> Obj {
        self.peers.get(id).map(|p| self.person(p)).unwrap_or_default()
    }

    /// _presence_event.
    fn presence_event(&self, principal: &str, name: &str, state: &PState) -> Obj {
        obj([
            ("type", Value::from("presence")),
            ("principal", Value::from(principal)),
            ("name", Value::from(name)),
            ("online", Value::Bool(state.0)),
            ("room", Value::from(state.1.clone())),
            ("devices", Self::devices_value(&state.2)),
            ("org", self.effective_org(principal)),
            ("status", self.status_of(principal)),
            ("presence", Value::from(state.3)),
            ("mobile", Value::Bool(state.4)),
            // API-1 revision 8 1.4
            ("availability", Value::from(state.5.availability)),
            ("activity", Value::from(state.5.activity)),
            ("out_of_office", state.5.ooo_device()),
        ])
    }

    /// _tell_presence: a `presence` event about this person to every session that sees people (their status or
    /// organization changed), through the presence log (meet_fanout.rs).
    fn tell_presence(&mut self, principal: &str) {
        self.tell_presence_at(principal, wall_ms());
    }

    /// `tell_presence` with the person's state at `now` (ms; API-1 revision 8 1.4's check runs with its own clock).
    fn tell_presence_at(&mut self, principal: &str, now: i64) {
        let name = match self.directory.get(principal).and_then(Value::as_object) {
            Some(e) => {
                let n = pj::s(e, "name");
                if n.is_empty() { principal.to_string() } else { n }
            }
            None => principal.to_string(),
        };
        let state = self.pstate_at(principal, now);
        let event = Arc::new(self.presence_event(principal, &name, &state));
        self.plog.publish(event);
        self.pr_note(principal, &state.5, now as f64 / 1000.0);
    }

    // ── the stage: host, presenter, requests to present, raised hands ──

    /// _stage: the room's stage, made when it has none.
    fn stage_mut(&mut self, room: &str) -> &mut Obj {
        self.stages.entry(room.to_string()).or_insert_with(empty_stage)
    }

    fn stage_host(&self, room: &str) -> Option<String> {
        self.stages.get(room).and_then(|s| s.get("host")).and_then(Value::as_str).map(str::to_string)
    }

    /// _stage_view: a copy of the room's stage as clients see it (an empty one when it has none).
    fn stage_view(&self, room: &str) -> Value {
        let mut view = self.stages.get(room).cloned().unwrap_or_else(empty_stage);
        // SC-1c 10.2: the host's principal, also while the host is cut off and kept
        view.insert("host_principal".into(), Value::from(self.onc_host_principal(room, &view)));
        Value::Object(view)
    }

    /// _stage_view_ext: `stage_view` plus the wave-3 parts, each added by its slice only while it is active in this
    /// room.
    fn stage_view_ext(&mut self, room: &str) -> Value {
        let mut view = self.stage_view(room);
        if let Value::Object(v) = &mut view {
            self.breakout_stage_view(room, v);
            self.control_stage_view(room, v);
            self.guests_stage_view(room, v);
            self.sfu_stage_view(room, v);
            self.wa_stage_view(room, v);
        }
        view
    }

    /// FE-1p 4.4: whose org the meeting's side of the check reads: the organizer of the scheduled meeting held in the
    /// room, else the stage host ("" for an empty room with no organizer).
    fn meeting_host(&self, room: &str) -> String {
        let organizer = as_obj(self.meetings.get(room))
            .filter(|m| !pj::truthy(m.get("canceled")))
            .and_then(|m| m.get("organizer"))
            .and_then(|o| o.get("principal"))
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty());
        match organizer {
            Some(p) => p.to_string(),
            None => self.stage_host(room).and_then(|h| self.peers.get(&h)).filter(|p| !p.who.guest).map(|p| p.who.principal.clone()).unwrap_or_default(),
        }
    }

    /// FE-1p 4.4: in a room with no organizer the stage host may pass to someone of another org: every seat either side
    /// refuses leaves the room, told `removed` with the `EXTERNAL_MEETING_REFUSED` words as `why` (guests, connectors and
    /// the host itself are not checked).
    fn meeting_recheck(&mut self, room: &str) {
        if !self.org_book.held.values().any(|h| h.sharing.is_some()) {
            return;
        }
        let organized = as_obj(self.meetings.get(room)).is_some_and(|m| !pj::truthy(m.get("canceled")) && m.get("organizer").and_then(|o| o.get("principal")).and_then(Value::as_str).is_some_and(|p| !p.is_empty()));
        let host = self.meeting_host(room);
        if organized || host.is_empty() {
            return;
        }
        let refused: Vec<(String, String)> = self
            .peers
            .values()
            .filter(|p| p.room == room && !p.who.guest && !p.who.connector && p.who.principal != host)
            .filter_map(|p| self.meeting_refusal(&host, &p.who.principal).map(|w| (p.peer_id.clone(), w)))
            .collect();
        for (id, words) in refused {
            if !self.peers.contains_key(&id) {
                continue;
            }
            // the guests removal shape (WA-1): `why` holds the reason
            self.push_peer(&id, obj([("type", Value::from("removed")), ("by", Value::from("")), ("name", Value::from("")), ("why", Value::from(words))]));
            let t = &self.peers[id.as_str()];
            let moved = Moved { principal: t.who.principal.clone(), event: t.events.back().map(Queued::answer).unwrap_or_default(), at: pj::mono() };
            self.moved.insert(id.clone(), moved);
            self.drop_peer(&id, "removed", true, true, &host);
        }
    }

    /// _stage_event.
    fn stage_event(&mut self, room: &str, why: &str, by: &str, skip: Option<&str>) {
        self.meeting_recheck(room);
        self.pa_attend_roles(room);
        self.onc_note_host(room);
        let event = obj([("type", Value::from("stage")), ("room", Value::from(room)), ("stage", self.stage_view_ext(room)), ("why", Value::from(why)), ("by", Value::from(by))]);
        self.broadcast(room, &event, skip);
        // API-1 revision 8 1.2 item 3: the presenter changed (joins and leaves are announced by their own route)
        if matches!(why, "present" | "stop" | "grant") {
            let people: Vec<String> = self.peers.values().filter(|p| p.room == room && pr_person_like(&p.who)).map(|p| p.who.principal.clone()).collect();
            let now = wall_ms();
            for p in people {
                self.pr_recheck(&p, now);
            }
        }
    }

    /// _stage_entry.
    fn stage_entry(&self, id: &str, key: &str, at: f64) -> Value {
        Value::Object(with(&self.person_of(id), obj([(key, f(at))])))
    }

    /// _next_host: the longest-present admitted peer of `room`.
    fn next_host(&self, room: &str) -> Value {
        let mut best: Option<&Peer> = None;
        for p in self.peers.values().filter(|p| p.room == room && !p.admission_pending) {
            if best.map(|b| p.joined < b.joined).unwrap_or(true) {
                best = Some(p);
            }
        }
        best.map(|p| Value::from(p.peer_id.clone())).unwrap_or(Value::Null)
    }

    /// _stage_drop: a peer left: its presenter slot, grant, request and hand go; a leaving host's role passes to the
    /// longest-present peer. A seat taken over by a join (`takeover`) leaves the host empty for the join to fill.
    fn stage_drop(&mut self, peer: &Peer, why: &str, takeover: bool, by: &str) {
        let me = peer.peer_id.as_str();
        let next = self.next_host(&peer.room);
        // SC-1c 10.2, 10.9: a host cut off (no leave) is kept by principal and an acting host stands in
        let was_host = self.stage_host(&peer.room).as_deref() == Some(me);
        let keep = was_host && !takeover && ownnet_calls::cut_why(why) && self.stages.contains_key(&peer.room);
        let acting_was = self.stages.get(&peer.room).and_then(|s| s.get("acting_host")).cloned().unwrap_or(Value::Null);
        let acting = if keep || !acting_was.is_null() { self.onc_acting(&peer.room) } else { Value::Null };
        if keep {
            self.onc.kept.insert(peer.room.clone(), peer.who.principal.clone());
        }
        let Some(stage) = self.stages.get_mut(&peer.room) else { return };
        let mut changed = false;
        let acting_moved = (keep || !acting_was.is_null()) && acting_was != acting;
        if acting_moved {
            stage.insert("acting_host".into(), acting);
            changed = true;
        }
        for key in ["presenter", "grant"] {
            if stage.get(key).map(|v| v.is_object() && entry_peer(v) == me).unwrap_or(false) {
                stage.insert(key.into(), Value::Null);
                changed = true;
            }
        }
        for key in ["requests", "hands"] {
            let list = list_mut(stage, key);
            let before = list.len();
            list.retain(|e| entry_peer(e) != me);
            if list.len() != before {
                changed = true;
            }
        }
        if stage.get("host").and_then(Value::as_str) == Some(me) {
            stage.insert("host".into(), if takeover || keep { Value::Null } else { next });
            changed = true;
        }
        if stage.get("spotlight").and_then(Value::as_str) == Some(me) {
            stage.insert("spotlight".into(), Value::from(""));
            changed = true;
        }
        if changed && !takeover {
            let by = if by.is_empty() { peer.who.principal.as_str() } else { by };
            self.stage_event(&peer.room, if why == "removed" { "remove" } else { "leave" }, by, None);
        }
        // SC-1c 10.9: a new acting host while the host stays kept is told again (the host's own cut tells it in onc_left)
        if acting_moved && !keep {
            self.onc_host_cut(&peer.room);
        }
    }

    fn set_weak(&mut self, id: &str, why: &str) {
        let Some(p) = self.peers.get_mut(id) else { return };
        let weak = p.reported_weak || p.lapsed;
        if weak == p.weak {
            return;
        }
        p.weak = weak;
        p.tally.weak(weak, pj::mono());
        let (room, principal) = (p.room.clone(), p.who.principal.clone());
        let event = obj([
            ("type", Value::from("weak")),
            ("peer", Value::from(id)),
            ("name", Value::from(p.who.name.clone())),
            ("principal", Value::from(principal.clone())),
            ("weak", Value::Bool(weak)),
            ("ts", f(pj::now())),
        ]);
        self.broadcast(&room, &event, None);
        self.info(format!("weak room={room} principal={principal} {} why={why}", if weak { "on" } else { "off" }));
    }

    fn report_weak(&mut self, id: &str, weak: Option<bool>) {
        let Some(w) = weak else { return };
        if let Some(p) = self.peers.get_mut(id) {
            p.reported_weak = w;
        }
        self.set_weak(id, "reported");
    }

    fn rseq(&self, room: &str) -> i64 {
        if let Some(r) = self.room_seq.get(room) {
            return *r;
        }
        self.rooms.get(room).map(|lines| lines.iter().filter_map(|l| pj::as_int(l.get("rseq"))).max().unwrap_or(0)).unwrap_or(0).max(0)
    }

    /// _log: keep one line of the room's history (chat and caption lines get the room's next rseq).
    fn room_log(&mut self, room: &str, line: &mut Obj) {
        if matches!(line.get("kind").and_then(Value::as_str), Some("chat" | "caption")) {
            let next = match self.room_seq.get_mut(room) {
                Some(seq) => {
                    *seq += 1;
                    *seq
                }
                None => {
                    let seq = self.rseq(room) + 1;
                    self.room_seq.insert(room.to_string(), seq);
                    seq
                }
            };
            line.insert("rseq".into(), Value::from(next));
        }
        self.rooms.append(room, line.clone(), ROOM_LOG_KEEP);
        self.dirty = true;
    }

    fn seen(&mut self, who: &Identity) {
        // the console server, web guests, bridge connectors and services (apps, archives, SSO) are not people
        if who.is_console() || who.guest || who.connector || who.is_service() {
            return;
        }
        let now = pj::now();
        let mut devices = as_obj(self.directory.get(&who.principal)).and_then(|e| as_obj(e.get("devices"))).cloned().unwrap_or_default();
        if !who.device.is_empty() {
            let mut d = obj([("label", Value::from(who.device_label.clone())), ("last_seen", f(now))]);
            // AC-1 2.4 seats: when the record began, and the certificate it was last seen with
            let old = devices.get(&who.device).and_then(Value::as_object).cloned().unwrap_or_default();
            d.insert("added".into(), old.get("added").cloned().unwrap_or_else(|| f(now)));
            if !who.serial.is_empty() {
                d.insert("serial".into(), Value::from(m::serial(&who.serial)));
                d.insert("not_before".into(), Value::from(who.not_before));
                d.insert("not_after".into(), Value::from(who.not_after));
            } else {
                for k in ["serial", "not_before", "not_after"] {
                    if let Some(v) = old.get(k) {
                        d.insert(k.into(), v.clone());
                    }
                }
            }
            if who.kind == "web" {
                d.insert("web".into(), Value::Bool(true)); // WA-1 4.5: never a history share's target
            }
            devices.insert(who.device.clone(), Value::Object(d));
        }
        let mut entry = obj([("name", Value::from(who.name.clone())), ("last_seen", f(now))]);
        if !devices.is_empty() {
            entry.insert("devices".into(), Value::Object(devices));
        }
        let old = self.directory.get(&who.principal).and_then(Value::as_object);
        let changed = old.is_none_or(|old| !same_but_seen(old, &entry));
        // SC-1a: a new person reaches hello's shared people lists through their presence event; a rename does not
        if old.is_some_and(|old| old.get("name") != entry.get("name")) {
            self.people_changed();
        }
        self.directory.insert(who.principal.clone(), Value::Object(entry));
        self.stamp_seen(&who.principal, &["", who.device.as_str()], now, changed);
    }

    fn touch_device(&mut self, who: &Identity) {
        if who.device.is_empty() {
            return;
        }
        let slot = self.directory.get_mut(&who.principal).and_then(Value::as_object_mut).and_then(|e| e.get_mut("devices")).and_then(Value::as_object_mut).and_then(|d| d.get_mut(&who.device)).and_then(Value::as_object_mut);
        if let Some(d) = slot {
            let now = pj::now();
            d.insert("last_seen".into(), f(now));
            self.stamp_seen(&who.principal, &[who.device.as_str()], now, false);
        }
    }

    /// New directory `last_seen` stamps (`devices`: "" for the entry's own, else device ids) at `now`: the state is
    /// dirty when the entry `changed` otherwise too, or when a stamp that last made it dirty is SEEN_SAVE_EVERY old.
    /// Else only the live value moved (every hello and join would rewrite state.json for it); state.json catches up
    /// with the next save, `close` at the latest.
    fn stamp_seen(&mut self, principal: &str, devices: &[&str], now: f64, changed: bool) {
        let saved = self.seen_saved.get(principal);
        let due = changed || devices.iter().any(|d| saved.and_then(|s| s.get(*d)).is_none_or(|at| now - *at >= SEEN_SAVE_EVERY));
        if !due {
            self.seen_lag = true;
            return;
        }
        let saved = self.seen_saved.entry(principal.to_string()).or_default();
        for d in devices {
            saved.insert(d.to_string(), now);
        }
        self.dirty = true;
    }

    /// _devices: one entry per live device of this person, sorted by label then id.
    fn devices(&self, principal: &str) -> Vec<(String, String, String)> {
        Self::devices_from(self.peers_of(principal), self.sessions_of(principal))
    }

    /// `devices` from the person's own peers and sessions, in the hub's order (a scan, or a PeopleIndex).
    fn devices_from<'p>(peers: impl Iterator<Item = &'p Peer>, sessions: impl Iterator<Item = &'p Session>) -> Vec<(String, String, String)> {
        let mut found: IndexMap<String, (String, String, String)> = IndexMap::new();
        for p in peers {
            if !p.who.device.is_empty() {
                found.entry(p.who.device.clone()).or_insert((p.who.device.clone(), p.who.device_label.clone(), p.room.clone()));
            }
        }
        for s in sessions {
            if !s.who.device.is_empty() {
                found.entry(s.who.device.clone()).or_insert((s.who.device.clone(), s.who.device_label.clone(), String::new()));
            }
        }
        let mut out: Vec<_> = found.into_values().collect();
        out.sort_by(|a, b| (a.1.to_lowercase(), &a.0).cmp(&(b.1.to_lowercase(), &b.0)));
        out
    }

    fn devices_value(d: &[(String, String, String)]) -> Value {
        Value::Array(d.iter().map(|(dev, label, room)| Value::Object(obj([("device", Value::from(dev.clone())), ("label", Value::from(label.clone())), ("room", Value::from(room.clone()))]))).collect())
    }

    fn pstate(&self, principal: &str) -> PState {
        self.pstate_at(principal, wall_ms())
    }

    /// `pstate` at `now` (ms).
    fn pstate_at(&self, principal: &str, now: i64) -> PState {
        let devices = self.devices(principal);
        let (presence, mobile) = self.presence_of_at(principal, now as f64 / 1000.0);
        let view = self.presence_view(principal, now);
        if let Some(p) = self.peers_of(principal).next() {
            return (true, p.room.clone(), devices, presence, mobile, view);
        }
        if self.sessions_of(principal).next().is_some() {
            return (true, String::new(), devices, presence, mobile, view);
        }
        (false, String::new(), devices, presence, mobile, view)
    }

    /// PR-1 1.2: a person's automatic `(presence, mobile)`.
    fn presence_of(&self, principal: &str) -> (&'static str, bool) {
        self.presence_of_at(principal, pj::now())
    }

    /// `presence_of` at `now` (wall seconds).
    fn presence_of_at(&self, principal: &str, now: f64) -> (&'static str, bool) {
        self.presence_from(principal, now, self.peers_of(principal), self.sessions_of(principal))
    }

    /// `presence_of_at` from the person's own peers and sessions (a scan, or a PeopleIndex).
    fn presence_from<'p>(&self, principal: &str, now: f64, mut peers: impl Iterator<Item = &'p Peer>, sessions: impl Iterator<Item = &'p Session>) -> (&'static str, bool) {
        if peers.next().is_some() {
            return ("available", false);
        }
        let mut live = sessions.peekable();
        if live.peek().is_some() {
            return if live.any(|s| s.active) { ("available", false) } else { ("away", false) };
        }
        if self.pu_on() && self.mobile_seen(principal) >= now - PRESENCE_MOBILE_DAYS * 86400.0 {
            return ("away", true);
        }
        ("offline", false)
    }

    /// The newest directory `last_seen` of this person's push-registered devices (-inf without one).
    fn mobile_seen(&self, principal: &str) -> f64 {
        let Some(registered) = self.push_tokens.get(principal).and_then(Value::as_object) else { return f64::NEG_INFINITY };
        let seen = self.directory.get(principal).and_then(|e| e.get("devices")).and_then(Value::as_object);
        registered
            .keys()
            .filter_map(|d| seen.and_then(|s| s.get(d)).and_then(Value::as_object).map(|i| pj::num(i, "last_seen")))
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// A `presence` event about this person to every session when their state changed since `before` (a push
    /// registration added or removed, an away (mobile) that ran out).
    pub(crate) fn presence_changed(&mut self, principal: &str, before: &PState) {
        if self.pstate(principal) != *before {
            self.tell_presence(principal);
        }
    }

    /// PR-1 1.4: at most once an hour, the people whose away (mobile) ran out since the last check (their newest
    /// registered device passed PRESENCE_MOBILE_DAYS) are announced.
    fn mobile_expire(&mut self) {
        let now = pj::now();
        if now - self.mobile_checked < PRUNE_EVERY {
            return;
        }
        let (from, to) = (self.mobile_checked - PRESENCE_MOBILE_DAYS * 86400.0, now - PRESENCE_MOBILE_DAYS * 86400.0);
        self.mobile_checked = now;
        if !self.pu_on() {
            return;
        }
        let ran_out: Vec<String> = self
            .push_tokens
            .keys()
            .filter(|p| !self.live.contains_key(p.as_str()))
            .filter(|p| {
                let seen = self.mobile_seen(p);
                seen >= from && seen < to
            })
            .cloned()
            .collect();
        for p in ran_out {
            self.tell_presence(&p);
        }
    }

    fn announce(&mut self, who: &Identity, before: &PState) {
        if who.is_console() || who.guest || who.connector || who.is_service() {
            return;
        }
        let after = self.pstate(&who.principal);
        if after == *before {
            return;
        }
        if !after.0 {
            if let Some(e) = self.directory.get_mut(&who.principal).and_then(Value::as_object_mut) {
                e.insert("last_seen".into(), f(pj::now()));
                self.dirty = true;
            }
        }
        let event = Arc::new(self.presence_event(&who.principal, &who.name, &after));
        self.plog.publish(event);
        self.pr_note(&who.principal, &after.5, pj::now());
    }

    /// CD-1: `proof` if it names a live presence session of this principal and device, else "".
    fn proven_session(&self, who: &Identity, proof: &str) -> String {
        match self.sessions.get(proof) {
            Some(s) if !proof.is_empty() && !who.device.is_empty() && s.who.principal == who.principal && s.who.device == who.device => proof.to_string(),
            _ => String::new(),
        }
    }

    /// _check_copy: a device certificate active right now from another address is refused (409). CD-1: `proof` (a
    /// join's `session`, a hello's `resume`) naming a live session of this principal and device exempts that session
    /// and the peers joined with it; any other value is ignored.
    fn check_copy(&mut self, who: &Identity, address: &str, proof: &str) -> R<()> {
        if who.device.is_empty() || address.is_empty() {
            return Ok(());
        }
        let proof = self.proven_session(who, proof);
        let now = pj::mono();
        // only this person's own sessions, then peers (the per-person index), in the hub's order
        let others: Vec<(String, f64, String, String)> = self
            .sessions_of(&who.principal)
            .map(|s| (s.who.device.clone(), s.seen(), if !proof.is_empty() && s.session_id == proof { String::new() } else { s.address.clone() }, s.who.device_label.clone()))
            .chain(self.peers_of(&who.principal).map(|p| (p.who.device.clone(), p.last_seen, if !proof.is_empty() && p.session == proof { String::new() } else { p.address.clone() }, p.who.device_label.clone())))
            .collect();
        for (d, last, addr, seen_label) in others.iter() {
            if *d != who.device || addr.is_empty() || addr == address || now - last > CONFLICT_WINDOW {
                continue;
            }
            let label = if who.device_label.is_empty() { seen_label.clone() } else { who.device_label.clone() };
            let event = obj([
                ("type", Value::from("device_conflict")),
                ("principal", Value::from(who.principal.clone())),
                ("device", Value::from(who.device.clone())),
                ("device_label", Value::from(label)),
                ("addresses", Value::from(vec![addr.clone(), address.to_string()])),
                ("ts", f(pj::now())),
            ]);
            let mut people = self.admins.clone();
            if !people.contains(&who.principal) {
                people.push(who.principal.clone());
            }
            self.tell(&people, &event, None);
            self.warn(format!("device certificate in use from two places: principal={} device={} addresses={addr},{address}", who.principal, who.device));
            return Err(E::Conflict("this device's certificate is already signed in from another computer".into()));
        }
        Ok(())
    }

    /// _online: people online by principal; the console server, web guests and bridge connectors are not people.
    pub fn online(&self) -> IndexMap<String, Obj> {
        self.online_in(&PeopleIndex::new(self))
    }

    /// `online` with each person's peers and sessions from `ix` (one pass over them, not one per person).
    fn online_in(&self, ix: &PeopleIndex<'_>) -> IndexMap<String, Obj> {
        let mut out: IndexMap<String, Obj> = IndexMap::new();
        let mut add = |who: &Identity, since: f64, room: &str| {
            if who.is_console() || who.guest || who.connector || who.is_service() {
                return;
            }
            match out.get_mut(&who.principal) {
                None => {
                    out.insert(who.principal.clone(), obj([("principal", Value::from(who.principal.clone())), ("name", Value::from(who.name.clone())), ("since", f(since)), ("room", Value::from(room))]));
                }
                Some(e) => {
                    let cur = pj::num(e, "since");
                    e.insert("since".into(), f(cur.min(since)));
                }
            }
        };
        for p in self.peers.values() {
            add(&p.who, p.joined, &p.room);
        }
        for s in self.sessions.values() {
            add(&s.who, s.since, "");
        }
        let now = wall_ms();
        let busy = self.pr_meeting_people(now);
        for (principal, e) in out.iter_mut() {
            e.insert("devices".into(), Self::devices_value(&Self::devices_from(ix.peers(principal), ix.sessions(principal))));
            e.insert("org".into(), self.effective_org(principal));
            e.insert("status".into(), self.status_of(principal));
            let (presence, mobile) = self.presence_from(principal, pj::now(), ix.peers(principal), ix.sessions(principal));
            e.insert("presence".into(), Value::from(presence));
            e.insert("mobile".into(), Value::Bool(mobile));
            self.pr_view_from(principal, now, busy.contains(principal), ix.peers(principal), ix.sessions(principal)).insert_into(e);
        }
        out
    }

    /// _set_recording: announce a recorder's state; stopping ends its request and may admit late joiners.
    /// Consent and owner snapshots are live control state only, never relay history.
    fn set_recording(&mut self, id: &str, on: bool, paused: bool) {
        let Some(p) = self.peers.get_mut(id) else { return };
        p.recording = on;
        p.recording_paused = on && paused;
        let event = with(
            &p.recording_request,
            obj([
                ("type", Value::from("recording")),
                ("peer", Value::from(id)),
                ("name", Value::from(p.who.name.clone())),
                ("principal", Value::from(p.who.principal.clone())),
                ("on", Value::Bool(on)),
                ("paused", Value::Bool(p.recording_paused)),
            ]),
        );
        let room = p.room.clone();
        if !on {
            p.recording_request.clear();
            p.recording_replies.clear();
        }
        self.broadcast(&room, &event, None);
        if !on {
            self.admit_waiting(&room);
        }
    }

    // A prior departure can authorize catch-up even after the stay ends.
    // Never create such a departure for a waiting seat.
    fn hold_recovery(&mut self, principal: &str, room: &str, floor: i64) {
        if as_obj(self.left.get(principal)).is_some_and(|row| row.contains_key(room)) {
            obj_mut(&mut self.admission_floors, principal).insert(room.into(), Value::from(floor));
            self.dirty = true;
        }
    }

    /// Only admitted seats start a visit. A pending seat still has a recovery
    /// boundary, but is not a past member if it disconnects before admission.
    fn log_admission(&mut self, room: &str, id: &str) {
        let who = &self.peers[id].who;
        let mut line = obj([
            ("kind", Value::from("join")),
            ("id", Value::from(pj::token_hex(6))),
            ("peer", Value::from(id)),
            ("name", Value::from(who.name.clone())),
            ("principal", Value::from(who.principal.clone())),
            ("ts", f(pj::now())),
        ]);
        self.room_log(room, &mut line);
    }

    /// _admit_waiting: a late joiner who has accepted every active recorder joins the call.
    fn admit_waiting(&mut self, room: &str) {
        let waiting: Vec<String> = self.peers.values().filter(|p| p.room == room && p.admission_pending).map(|p| p.peer_id.clone()).collect();
        for id in waiting {
            let accepted = self.peers.values().filter(|r| r.room == room && r.recording).all(|r| r.recording_replies.get(&id) == Some(&true));
            if !accepted {
                continue;
            }
            let floor = self.rseq(room);
            let Some(p) = self.peers.get_mut(&id) else { continue };
            p.admission_pending = false;
            p.acked_rseq = floor;
            // Accepting now cannot authorize the content of the consent wait.
            if let Some(window) = self.stays.get_mut(room).and_then(|s| s.seen.get_mut(&p.who.principal)) {
                if !window.admitted {
                    window.since = pj::now();
                    window.joined_rseq = floor;
                    window.admitted = true;
                }
                window.floor = floor;
            }
            let principal = p.who.principal.clone();
            self.hold_recovery(&principal, room, floor);
            self.log_admission(room, &id);
            self.onc_admitted(&id);
            let host_here = self.stage_host(room).map(|h| self.peers.contains_key(&h)).unwrap_or(false);
            // SC-1c 10.2: a kept host's role waits for its principal
            if self.onc.kept.contains_key(room) {
                self.onc_rejoined(room, &id);
            } else if !host_here {
                // only waiting joiners were left
                self.stage_mut(room).insert("host".into(), Value::from(id.clone()));
            }
            let organizer = self.organizer_host(room, &id);
            let cohost = self.pa_meeting_cohost(room, &id);
            self.pa_attend_in(&id);
            let person = self.member_of(&id);
            let members: Vec<Value> = self.members(room).into_iter().filter(|m| m.get("peer").and_then(Value::as_str) != Some(id.as_str())).collect();
            let stage = self.stage_view_ext(room);
            self.push_peer(&id, obj([("type", Value::from("recording_admitted")), ("members", Value::Array(members)), ("stage", stage)]));
            self.broadcast(room, &with(&obj([("type", Value::from("join"))]), person.clone()), Some(&id));
            if organizer || cohost {
                let by = pj::text_of(&person, "principal");
                self.stage_event(room, if organizer { "organizer" } else { "cohost" }, &by, Some(&id));
            }
            self.wa_recaption(room);
        }
    }

    /// _recording_owner: the organization the issuer names for this principal, else the person.
    fn recording_owner(&self, who: &Identity) -> Obj {
        if let Some((id, label, _)) = self.effective(&who.principal) {
            return obj([("kind", Value::from("organization")), ("id", Value::from(id)), ("label", Value::from(label))]);
        }
        obj([("kind", Value::from("individual")), ("id", Value::from(who.principal.clone())), ("label", Value::from(who.name.clone()))])
    }

    /// _recording_peer: the caller's own peer, from the very certificate (device and serial) that joined.
    fn recording_peer(&self, id: &str, who: &Identity) -> R<()> {
        self.owned(id, who)?;
        let p = &self.peers[id];
        if p.who.device != who.device || p.who.serial != who.serial {
            return forbidden("recording controls belong to the joined certificate");
        }
        Ok(())
    }

    /// recording_policy (the caller's peer already checked): permission, ownership and the room's recorders and requests.
    fn recording_policy(&self, id: &str, who: &Identity) -> Obj {
        let p = &self.peers[id];
        let recorders: Vec<Value> = self
            .peers
            .values()
            .filter(|r| r.room == p.room && r.recording)
            .map(|r| Value::Object(with(&r.recording_request, obj([("on", Value::Bool(true)), ("paused", Value::Bool(r.recording_paused))]))))
            .collect();
        let requests: Vec<Value> = self.peers.values().filter(|r| r.room == p.room && !r.recording_request.is_empty() && !r.recording).map(|r| Value::Object(r.recording_request.clone())).collect();
        obj([
            ("allowed", Value::Bool(self.recording_enabled && !p.admission_pending)),
            ("owner", Value::Object(self.recording_owner(who))),
            ("notice", Value::from(RECORDING_NOTICE)),
            ("participant_consent_required", Value::Bool(true)),
            ("policy_acknowledgement_required", Value::Bool(true)),
            ("recorders", Value::Array(recorders)),
            ("requests", Value::Array(requests)),
            ("admission_pending", Value::Bool(p.admission_pending)),
        ])
    }

    /// _drop: remove a room peer. `by`: who removed them (the stage event names them; "" for the peer itself).
    fn drop_peer(&mut self, id: &str, why: &str, announce: bool, end_stay: bool, by: &str) {
        let Some(p) = self.peers.get(id) else { return };
        let before = self.pstate(&p.who.principal.clone());
        if p.recording || !p.recording_request.is_empty() {
            self.set_recording(id, false, false);
        }
        let Some(mut peer) = self.peers.shift_remove(id) else { return };
        self.unindex(&peer.who.principal, id, false);
        if peer.polls > 0 {
            self.gone.insert(id.to_string(), GoneQueue { events: std::mem::take(&mut peer.events), waiters: peer.polls });
        }
        // its polls answer from `gone` now
        peer.bell.notify_all();
        let now = pj::now();
        if peer.admission_pending {
            let floor = self.rseq(&peer.room);
            self.hold_recovery(&peer.who.principal, &peer.room, floor);
            if let Some(window) = self.stays.get_mut(&peer.room).and_then(|s| s.seen.get_mut(&peer.who.principal)) {
                window.floor = floor;
            }
        } else {
            self.broadcast(&peer.room, &obj([("type", Value::from("leave")), ("peer", Value::from(id)), ("why", Value::from(why))]), None);
            let mut line = obj([
                ("kind", Value::from("leave")),
                ("id", Value::from(pj::token_hex(6))),
                ("peer", Value::from(id)),
                ("name", Value::from(peer.who.name.clone())),
                ("principal", Value::from(peer.who.principal.clone())),
                ("why", Value::from(why)),
                ("ts", f(now)),
            ]);
            self.room_log(&peer.room, &mut line);
            obj_mut(&mut self.left, &peer.who.principal).insert(peer.room.clone(), f(now));
            if let Some(row) = self.admission_floors.get_mut(&peer.who.principal).and_then(Value::as_object_mut) {
                row.shift_remove(&peer.room);
                if row.is_empty() {
                    self.admission_floors.shift_remove(&peer.who.principal);
                }
            }
        }
        self.pa_attend_out(&peer);
        self.stage_drop(&peer, why, !end_stay, by);
        self.wave3_left(&peer, why);
        self.touch_device(&peer.who);
        if announce {
            self.announce(&peer.who, &before);
        }
        self.info(format!("leave room={} principal={} peer={id} why={why}", peer.room, peer.who.principal));
        let c = |k: &str| {
            let v = pj::s(&peer.client, k);
            if v.is_empty() { "-".to_string() } else { v }
        };
        let (app, version, platform) = (c("app"), c("version"), c("platform"));
        self.info(format!(
            "call_summary room={} principal={} peer={id} app={app} version={version} platform={platform} why={why} {}",
            peer.room,
            peer.who.principal,
            peer.tally.summary(pj::mono())
        ));
        if end_stay && !self.peers.values().any(|p| p.room == peer.room) {
            // NT-1 section 3.5: the inviter left and nobody is in the room: their open invitations to it are cancelled
            self.nt_left(&peer.who.principal, &peer.room);
            self.stages.remove(&peer.room);
            self.pa_attend_end(&peer.room);
            self.wave3_room_empty(&peer.room);
            if let Some(stay) = self.stays.remove(&peer.room) {
                if stay.late_history {
                    self.info(format!("options room={} late_history=off why=empty", peer.room));
                }
            }
        }
    }

    fn end_session(&mut self, id: &str, why: &str, announce: bool) {
        let Some(s) = self.sessions.get(id) else { return };
        let before = self.pstate(&s.who.principal.clone());
        let Some(s) = self.sessions.shift_remove(id) else { return };
        self.unindex(&s.who.principal, id, true);
        // its waiting polls answer its final queue: its own events and the presence it took or had still to take
        self.close_mailbox(&s);
        self.touch_device(&s.who);
        if announce {
            self.announce(&s.who, &before);
        }
        self.info(format!("bye principal={} session={id} why={why}", s.who.principal));
    }

    fn info(&mut self, line: String) {
        self.logs.push((log_info, line));
    }

    fn warn(&mut self, line: String) {
        self.logs.push((log_warn, line));
    }

    /// _session: the caller's live presence session.
    fn session(&self, id: &str, who: &Identity) -> R<()> {
        // AC-1 (I8): the Admin Console's in-process identity (Hub::check_console_admin; never from a certificate) has
        // no presence session; the per-principal rules that follow still apply to its principal
        if who.is_console() {
            return Ok(());
        }
        match self.sessions.get(id) {
            None => Err(E::Gone(NOT_CONNECTED.into())),
            Some(s) if s.who.principal != who.principal => forbidden("that session belongs to someone else"),
            Some(_) => Ok(()),
        }
    }

    /// owned: the caller's own peer.
    fn owned(&self, id: &str, who: &Identity) -> R<()> {
        match self.peers.get(id) {
            None => Err(E::Gone("not in a room (the relay dropped this session); join again".into())),
            Some(p) if p.who.principal != who.principal => forbidden("that session belongs to someone else"),
            Some(_) => Ok(()),
        }
    }

    /// Seat IDs are visible to other participants. The account alone is insufficient to fetch
    /// another device's live media queue, caption receipts or catch-up window.
    fn media_peer(&self, id: &str, who: &Identity) -> R<()> {
        self.owned(id, who)?;
        let joined = &self.peers[id].who;
        if joined.device == who.device && who.own_device() && !who.guest && !who.seed && !who.is_service() && !who.connector
            && !joined.cert_pem.is_empty() && !who.cert_pem.is_empty() && joined.cert_pem != who.cert_pem
            && !joined.serial.is_empty() && !who.serial.is_empty() && joined.serial != who.serial {
            // The authenticated device is the same but this is not the joined leaf. A 410 would
            // make existing clients take over the seat automatically. Require an explicit join.
            return Err(E::Coded(403, "media-rejoin-required", "your device certificate changed; leave and rejoin the call".into()));
        }
        if joined.device != who.device || joined.serial != who.serial || joined.cert_pem != who.cert_pem {
            return forbidden("media belongs to the joined certificate");
        }
        Ok(())
    }

    fn check_admin(&self, session: &str, who: &Identity) -> R<()> {
        self.session(session, who)?;
        // AC-1 4.9: a console user manager's in-process reader identity (check_console_reader); console_meet.rs
        // passes it to read functions only
        if who.kind == m::CONSOLE_READER_KIND {
            return Ok(());
        }
        if !self.admins.contains(&who.principal) {
            return forbidden("only the person who issues certificates can do that");
        }
        Ok(())
    }

    fn unread(&self, principal: &str) -> Obj {
        let marks = as_obj(self.read.get(principal)).cloned().unwrap_or_default();
        let mut out = Obj::new();
        // only this person's own conversations (`conv`: the two principals, sorted, a space between)
        let mine = |key: &str| key.split_once(' ').is_some_and(|(a, b)| a == principal || b == principal);
        for msgs in self.dms.iter().filter(|(k, _)| mine(k)).map(|(_, v)| v) {
            for msg in msgs {
                let (to, from) = (pj::text_of(msg, "to"), pj::text_of(msg, "from"));
                if to == principal && from != principal && !pj::truthy(msg.get("deleted")) && pj::num(msg, "ts") > pj::as_num(marks.get(&from)).unwrap_or(0.0) {
                    let n = pj::as_int(out.get(&from)).unwrap_or(0) + 1;
                    out.insert(from, Value::from(n));
                }
            }
        }
        out
    }

    fn prune(&mut self, now: f64) {
        self.wave3_prune(now);
        let (hist_cut, mail_cut, invite_cut) = (now - self.history_s, now - self.mail_s, now - INVITE_TTL);
        let keep = |lines: &mut journal::Kept, cut: f64| {
            for v in lines.values_mut() {
                v.retain(|l| pj::num(l, "ts") >= cut);
            }
            lines.retain(|_, v| !v.is_empty());
        };
        keep(&mut self.rooms, hist_cut);
        // An idle stay may outlive every retained line. Its next rseq must still advance.
        self.room_seq.retain(|room, _| self.stays.contains_key(room) || self.rooms.contains_key(room));
        // PC-1: the longest of the members' signed retentions, capped by mail_days and channel_days; a held
        // conversation's pruned rows go to the hold store
        for key in self.dms.keys().cloned().collect::<Vec<_>>() {
            let rows = self.dms.get_mut(&key).map(std::mem::take).unwrap_or_default();
            let kept = self.pc_prune_rows(rows, now, Some(&key), None);
            if kept.is_empty() {
                self.dms.shift_remove(&key);
            } else if let Some(slot) = self.dms.get_mut(&key) {
                *slot = kept;
            }
        }
        let channel_cut = now - self.channel_s;
        for cid in self.channel_msgs.keys().cloned().collect::<Vec<_>>() {
            let rows = self.channel_msgs.get_mut(&cid).map(std::mem::take).unwrap_or_default();
            let kept = self.pc_prune_rows(rows, now, None, Some(&cid));
            if kept.is_empty() {
                self.channel_msgs.shift_remove(&cid);
            } else if let Some(slot) = self.channel_msgs.get_mut(&cid) {
                *slot = kept;
            }
        }
        // archived longer than the retention, nothing kept
        let msgs = &self.channel_msgs;
        self.channels.retain(|cid, ch| {
            let archived = ch.get("archived").and_then(|v| pj::as_num(Some(v))).unwrap_or(0.0);
            !(archived != 0.0 && archived < channel_cut && !msgs.contains_key(cid))
        });
        let channels = &self.channels;
        for v in self.channel_read.values_mut() {
            if let Some(o) = v.as_object_mut() {
                o.retain(|c, _| channels.contains_key(c));
            }
        }
        self.channel_read.retain(|_, v| v.as_object().map(|o| !o.is_empty()).unwrap_or(false));
        keep(&mut self.invites, invite_cut);
        for v in self.left.values_mut() {
            if let Some(o) = v.as_object_mut() {
                o.retain(|_, t| pj::as_num(Some(t)).unwrap_or(0.0) >= hist_cut);
            }
        }
        self.left.retain(|_, v| v.as_object().map(|o| !o.is_empty()).unwrap_or(false));
        self.admission_floors.retain(|principal, value| {
            let Some(left) = as_obj(self.left.get(principal)) else { return false };
            let Some(row) = value.as_object_mut() else { return false };
            row.retain(|room, _| left.contains_key(room));
            !row.is_empty()
        });
        let by_ts = |rows: &mut Obj, key: &str, cut: f64| rows.retain(|_, v| as_obj(Some(v)).map(|r| pj::num(r, key)).unwrap_or(0.0) >= cut);
        by_ts(&mut self.renewals, "ts", mail_cut);
        by_ts(&mut self.renewed, "ts", mail_cut);
        let seed_cut = now - self.mail_s.max(SEED_KEEP);
        // Do not reopen an issued invite while it can still be presented.
        by_ts(&mut self.enrollments, "ts", seed_cut);
        self.consumed_seeds.retain(|_, t| pj::as_num(Some(t)).unwrap_or(0.0) >= seed_cut);
        by_ts(&mut self.seed_requests, "ts", mail_cut);
        by_ts(&mut self.seeded, "ts", mail_cut);
        by_ts(&mut self.denied, "until", now);
        // scheduled meetings: until they end; a recurring one while its recurrence is active; a canceled one
        // mail_days after the cancel (so attendees still see it)
        self.meetings.retain(|_, m| {
            let Some(m) = m.as_object() else { return false };
            if pj::truthy(m.get("canceled")) {
                return pj::num(m, "canceled") >= mail_cut;
            }
            pj::text_of(m, "recurrence") != "none" || pj::num(m, "end") >= now
        });
        for entry in self.directory.values_mut() {
            let Some(e) = entry.as_object_mut() else { continue };
            if let Some(Value::Object(devices)) = e.get_mut("devices") {
                devices.retain(|_, i| i.as_object().map(|i| pj::num(i, "last_seen") >= mail_cut).unwrap_or(false));
            }
        }
        self.dirty = true;
    }

    /// state.json's text.
    #[cfg(test)]
    fn snapshot(&self) -> String {
        pj::dumps(&self.snapshot_value())
    }

    /// state.json as a value: the part of a save that needs the lock (`Hub::save_synced` makes the text after
    /// releasing it).
    fn snapshot_value(&self) -> Value {
        let mut out = obj([
            ("v", Value::from(2)),
            ("directory", Value::Object(self.directory.clone())),
            ("dms", lines_value(&self.dms)),
            ("read", Value::Object(self.read.clone())),
            ("invites", lines_value(&self.invites)),
            ("rooms", lines_value(&self.rooms)),
            ("left", Value::Object(self.left.clone())),
            ("renewals", Value::Object(self.renewals.clone())),
            ("renewed", Value::Object(self.renewed.clone())),
            ("enrollments", Value::Object(self.enrollments.clone())),
            ("consumed_seeds", Value::Object(self.consumed_seeds.clone())),
            ("seed_requests", Value::Object(self.seed_requests.clone())),
            ("seeded", Value::Object(self.seeded.clone())),
            ("denied", Value::Object(self.denied.clone())),
            ("organizations", Value::Object(self.org_edits.clone())),
            ("status", Value::Object(self.statuses.clone())),
            ("receipts", Value::Object(self.receipts.clone())),
            ("meetings", Value::Object(self.meetings.clone())),
            ("channels", Value::Object(self.channels.clone())),
            ("channel_messages", lines_value(&self.channel_msgs)),
            ("channel_read", Value::Object(self.channel_read.clone())),
            ("prefs", Value::Object(self.prefs.clone())),
            ("emoji", Value::Object(self.emoji.clone())),
            ("attendance", Value::Object(self.attendance.clone())),
            ("push_tokens", Value::Object(self.push_tokens.clone())),
            ("ext", Value::Object(self.pr_ext())),
        ]);
        if !self.admission_floors.is_empty() {
            out.insert("admission_floors".into(), Value::Object(self.admission_floors.clone()));
        }
        if let Some(o) = &self.orgs {
            out.insert("orgs".into(), o.to_value(true));
        }
        if !self.mesh.is_empty() {
            out.insert(journal::MESH_KEY.into(), Value::Object(self.mesh.clone()));
        }
        Value::Object(out)
    }

    fn drop_matching(&mut self, wanted: &HashSet<String>) -> i64 {
        let mut count = 0;
        let peers: Vec<String> = self.peers.values().filter(|p| !p.who.serial.is_empty() && wanted.contains(&m::serial(&p.who.serial))).map(|p| p.peer_id.clone()).collect();
        for id in peers {
            self.drop_peer(&id, "revoked", true, true, "");
            count += 1;
        }
        let sessions: Vec<String> = self.sessions.values().filter(|s| !s.who.serial.is_empty() && wanted.contains(&m::serial(&s.who.serial))).map(|s| s.session_id.clone()).collect();
        for id in sessions {
            self.end_session(&id, "revoked", true);
            count += 1;
        }
        count
    }
}

// ── wave 3: the hooks every feature slice answers (callers hold the lock) ───────────────────────────────────

impl State {
    /// _wave3_left: a peer left its room (any reason).
    fn wave3_left(&mut self, peer: &Peer, why: &str) {
        self.files_left(peer);
        self.control_left(peer, why);
        self.sfu_left(peer, why);
        self.guests_left(peer, why);
        self.wa_left(peer, why);
        self.onc_left(peer, why);
    }

    /// _wave3_room_empty: the last one left a room.
    fn wave3_room_empty(&mut self, room: &str) {
        self.tools_room_empty(room);
        self.breakout_room_empty(room);
        self.control_room_empty(room);
        self.sfu_room_empty(room);
        self.phone_room_empty(room);
        self.guests_room_empty(room);
        self.wa_room_empty(room);
        self.onc_room_empty(room);
    }

    /// _wave3_prune: the periodic prune (and the one at load), before the relay's own retention.
    fn wave3_prune(&mut self, now: f64) {
        self.files_prune(now);
        self.tools_prune();
        self.breakout_prune(now);
        self.control_prune();
        self.sfu_prune();
        self.phone_prune(now);
        self.sms_prune(now);
        self.guests_sweep();
        self.bridge_prune(now);
        self.ce_prune(now);
        self.backup_prune(now);
        self.pa_prune(now);
        self.pc_prune(now);
        self.ai_prune(now);
        self.trust_prune(now);
        self.photos_prune(now);
        self.onr_prune(now);
        self.onc_prune(now);
    }

    /// _wave3_each("may_join"): a slice may refuse a join (before any seat changes). `ext`: the join's body.
    fn wave3_may_join(&mut self, room: &str, who: &Identity, ext: &Obj) -> R<()> {
        self.breakout_may_join(room, who)?;
        self.sfu_may_join(room, who, ext)?;
        self.guests_may_join(room, who)?;
        self.bridge_may_join(who)?;
        self.wa_may_join(room, who, ext)
    }

    /// _wave3_each("stay_created"): the first join into an empty room started a stay.
    fn wave3_stay_created(&mut self, room: &str, who: &Identity, ext: &Obj) {
        self.sfu_stay_created(room, who, ext);
        self.ce_stay_created(room);
        self.onc_stay_created(room, ext);
    }

    /// _wave3_cap: the room's people cap.
    fn wave3_cap(&self, room: &str) -> usize {
        self.sfu_cap(room)
    }

    /// _wave3_join_extra: what the slices add to (or replace in) a join answer.
    fn wave3_join_extra(&mut self, room: &str, peer_id: &str) -> Obj {
        let mut out = self.breakout_join_extra(room, peer_id);
        for part in [self.sfu_join_extra(room, peer_id), self.guests_join_extra(room, peer_id), self.ce_join_extra(room), self.wa_join_extra(room)] {
            for (k, v) in part {
                out.insert(k, v);
            }
        }
        out
    }
}

impl Hub {
    /// _wave3_configure: the slices' relay.json settings, once at start (Err: the setting the relay cannot use).
    pub fn wave3_configure(&self, s: &m::Settings) -> Result<(), String> {
        let mut st = self.st.lock();
        st.files.configure(s.file_max_mb, s.files_quota_gb);
        st.sfu_configure(s)?;
        st.phone_configure(s)?;
        st.guests_configure(s)?;
        st.bridge_configure(s)?;
        st.pa_configure(s);
        st.ce_configure(s)?;
        st.onr_configure(s)?;
        st.ont_configure(s)?;
        st.wa_configure(s)
    }

    /// _wave3_each("tick"), every reap: the media server's check against seats (on its own thread) and the guests'
    /// expiry and liveness sweep.
    pub fn wave3_tick(self: &Arc<Self>) {
        let mut st = self.st.lock();
        if let Some(sync) = st.sfu_tick(pj::now()) {
            let hub = self.clone();
            sfu::spawn("sfu-sync", move || hub.sfu_sync(sync));
        }
        if st.guests_on() {
            st.guests_sweep();
        }
        st.wa_tick(pj::now());
        // SC-1c 10.2: the media server's health, on its own thread
        if let Some(cfg) = st.sfu_health_due(pj::now()) {
            let hub = self.clone();
            sfu::spawn("sfu-health", move || hub.sfu_health_run(cfg));
        }
        let now_ms = wall_ms();
        st.onr_tick(now_ms);
        st.ont_tick(now_ms);
        drop(st);
        self.wake();
    }

    /// stage_ext: `POST /v1/stage` actions of the wave-3 slices (`breakout_*`, `control_*`, `lobby_*`), each answered
    /// by its slice.
    pub fn stage_ext(&self, peer_id: &str, who: &Identity, action: &str, body: &Obj) -> R<Obj> {
        if action.starts_with("breakout_") {
            return self.breakout_stage(peer_id, who, action, body);
        }
        if action.starts_with("control_") {
            return self.control_stage(peer_id, who, action, body);
        }
        if action.starts_with("lobby_") {
            return self.guests_stage(peer_id, who, action, body);
        }
        bad(format!("action must be one of {}", STAGE_ACTIONS.join(", ")))
    }
}

// ── certificate request helpers (meet_relay _load_csr and friends) ───────────────────────────────────────────

fn csr_blocks(text: &str) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = pem_blocks(text.as_bytes(), "CERTIFICATE REQUEST").into_iter().map(|b| b.1).collect();
    out.extend(pem_blocks(text.as_bytes(), "NEW CERTIFICATE REQUEST").into_iter().map(|b| b.1));
    out
}

/// _load_csr: a certificate request whose own signature verifies.
fn load_csr(pem: Option<&Value>) -> R<Csr> {
    let text = pj::str_or(pem);
    let csr = csr_blocks(&text).first().and_then(|der| Csr::from_der(der)).ok_or_else(|| E::Bad("that is not a certificate request".into()))?;
    if !csr.signature_valid() {
        return bad("the certificate request's signature does not verify");
    }
    Ok(csr)
}

/// _csr_identity: (CN, email) a request asks for: email SAN first, else emailAddress.
fn csr_identity(csr: &Csr) -> (String, String) {
    let name = csr.names.cns().first().cloned().unwrap_or_default();
    let mut emails = csr.names.emails.clone();
    if emails.is_empty() {
        emails = csr.names.subject_emails();
    }
    (name, emails.first().map(|e| e.trim().to_lowercase()).unwrap_or_default())
}

fn check_csr_person(csr: &Csr, who: &Identity) -> R<()> {
    let (name, email) = csr_identity(csr);
    if pj::clip(name.trim(), 80) != who.name || email != who.principal {
        return bad("the certificate request must carry your own name and email");
    }
    Ok(())
}

fn csr_device(csr: &Csr) -> (String, String) {
    let device = m::uri_value(&csr.names.uris, m::DEVICE_URI_PREFIX);
    if device.is_empty() {
        return (String::new(), String::new());
    }
    let label = csr.names.ous().first().map(|o| pj::clip(o.trim(), m::LABEL_MAX)).unwrap_or_default();
    (device, label)
}

fn cert_emails(cert: &Cert) -> Vec<String> {
    cert.names.emails.iter().map(|e| e.trim().to_lowercase()).collect()
}

/// _load_issued: (certificate, CA) the issuer posted: both parse and the CA names the issuer.
fn load_issued(cert_pem: Option<&Value>, ca_pem: Option<&Value>) -> R<(Cert, Cert)> {
    let parse = |v: Option<&Value>| Cert::from_pem(&pj::str_or(v));
    let (Some(cert), Some(ca)) = (parse(cert_pem), parse(ca_pem)) else { return bad("that is not a certificate") };
    if cert.issuer != ca.subject {
        return bad("the certificate was not issued by that CA");
    }
    Ok((cert, ca))
}

/// _csr_hash: SHA-256 (hex) of a request's DER, from its PEM ("" when none).
pub fn csr_hash(pem: &str) -> String {
    let first = pem_blocks(pem.as_bytes(), "CERTIFICATE REQUEST").into_iter()
        .chain(pem_blocks(pem.as_bytes(), "NEW CERTIFICATE REQUEST")).next();
    let Some((block, _)) = first else { return String::new() };
    let text = String::from_utf8_lossy(&block);
    let body: String = text.lines().filter(|l| !l.starts_with("-----")).collect::<String>().split_whitespace().collect();
    match pj::b64_strict(&body) {
        Some(der) => crate::codec::sha256_hex(&der),
        None => String::new(),
    }
}

/// meet_pki.check_code of a request's key: `"123 456"`.
fn check_code(pem: &str) -> String {
    let Some(csr) = csr_blocks(pem).first().and_then(|d| Csr::from_der(d)) else { return String::new() };
    let h = crate::codec::sha256(&csr.spki);
    let n = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) % 1_000_000;
    let d = format!("{n:06}");
    format!("{} {}", &d[..3], &d[3..])
}

fn proof_ts(v: Option<&Value>) -> Value {
    pj::as_num(v).map(|x| Value::from(x.trunc() as i64)).unwrap_or(Value::Null)
}

fn proved(who: &Identity, chain: Option<&Value>, proof: Option<&Value>) -> bool {
    pj::truthy(chain) && pj::truthy(proof) && !who.cert_pem.is_empty()
}

fn proof_fields(who: &Identity, chain: Option<&Value>, proof: Option<&Value>, ts: Option<&Value>) -> Obj {
    if !proved(who, chain, proof) {
        return obj([("chain", Value::Bool(false))]);
    }
    obj([("chain", Value::Bool(true)), ("proof", Value::from(pj::py_str(proof.unwrap_or(&Value::Null)))), ("proof_ts", proof_ts(ts)), ("requester_pem", Value::from(who.cert_pem.clone()))])
}

fn same_leaf(a: &str, b: &str) -> bool {
    if a.trim() == b.trim() { return !a.trim().is_empty(); }
    // Issuers can wrap PEM differently or include the chain.
    let leaf = |s: &str| pem_blocks(s.as_bytes(), "CERTIFICATE").into_iter().next().map(|b| b.1);
    leaf(a).is_some_and(|der| Some(der) == leaf(b))
}

fn issued(answer: &Obj) -> Obj {
    obj([("cert_pem", Value::from(pj::s(answer, "cert_pem"))), ("chain_pem", Value::from(pj::s(answer, "chain_pem"))), ("ca_pem", Value::from(pj::s(answer, "ca_pem")))])
}

fn cseq(v: Option<&Value>) -> R<Option<i64>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        _ => match pj::as_int(v) {
            Some(n) if (1..=CSEQ_MAX).contains(&n) => Ok(Some(n)),
            _ => bad("cseq must be a whole number from 1"),
        },
    }
}

fn ms(v: Option<&Value>, what: &str, most: i64) -> R<Option<i64>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        _ => match pj::as_num(v) {
            Some(x) => Ok(Some(x.max(0.0).min(most as f64).trunc() as i64)),
            None => bad(format!("{what} must be a number of milliseconds")),
        },
    }
}

fn update(row: &mut Obj, extra: Obj) {
    for (k, v) in extra {
        row.insert(k, v);
    }
}

fn str_value(v: Option<&Value>) -> String {
    pj::py_str(v.unwrap_or(&Value::Null))
}

/// _tombstone: delete the message at `i` of its conversation in place (callers hold the lock): no text, no reactions,
/// no quoted text, no pin, no link preview, no forward origin; replies quoting it and its edits lose the words too, and
/// a deleted thread reply leaves its root's counters. Shared by chat_change and a connector's delete.
fn tombstone(list: &mut [Obj], i: usize, now: f64) {
    let id = pj::text_of(&list[i], "id");
    let target = &mut list[i];
    target.insert("text".into(), Value::from(""));
    target.insert("deleted".into(), f(now));
    target.insert("reactions".into(), Value::Object(Obj::new()));
    target.shift_remove("pinned");
    target.shift_remove("preview");
    target.shift_remove("fwd");
    if let Some(Value::Object(q)) = target.get_mut("reply_to") {
        q.insert("text".into(), Value::from(""));
    }
    let root = pj::truthy(target.get("thread")).then(|| str_value(target.get("thread")));
    for msg in list.iter_mut() {
        if let Some(Value::Object(q)) = msg.get_mut("reply_to") {
            if q.get("id").and_then(Value::as_str) == Some(id.as_str()) {
                q.insert("text".into(), Value::from(""));
            }
        }
        if pj::text_of(msg, "kind") == "chat_update" && pj::text_of(msg, "target") == id {
            msg.insert("text".into(), Value::from(""));
        }
    }
    if let Some(root) = root {
        channels::recount(list, &root);
    }
}

// ── the hub ──────────────────────────────────────────────────────────────────────────────────────────────────

pub struct Hub {
    pub st: lock::TimedLock<State>,
    cond: Condvar,
    pub signer: Option<Arc<SignerClient>>,
    pub links: Arc<LinkStats>,
    state_dir: Option<PathBuf>,
    /// One save at a time; SC-1a: what state.json and its journal hold, so a save writes only what changed.
    save_lock: Mutex<journal::Journal>,
    /// MR-2a 4.3: the mesh coordinator's change log, handed every save's operations (none outside mesh mode).
    sink: Mutex<Option<Arc<dyn journal::ChangeSink>>>,
    pub(crate) call_events: Mutex<Option<crate::api_event_outbox::Pump>>,
    stop: AtomicBool,
    /// AC-1: the Admin Console's hooks (anchor latching, request observation) and its device blocks.
    console_hooks: Mutex<Option<Arc<dyn ConsoleHooks>>>,
    denied_until: Mutex<HashMap<String, f64>>,
    /// AC-1 2.4 (R4-1, R4-2): the Meeting Hub service gate and seats, installed at start before the ports listen.
    gate: Mutex<Option<Arc<crate::meet_license::MeetGate>>>,
    /// MR-1 2.4: this relay's node of a cluster (set once at start; none for a single relay).
    cluster: std::sync::OnceLock<Arc<crate::meet_cluster::Cluster>>,
    /// SC-1a round 2: the state's presence log and sessions' mailboxes, for inbox polls that never take `st`.
    plog: Arc<fanout::SharedLog>,
    mailboxes: Arc<fanout::Mailboxes>,
    /// NT-1 3.5 addendum 2026-12-12: each device's last hello `{app, current, minimum, outdated, at}` per principal,
    /// in memory only (never in state.json), at most CLIENTS_MAX devices per principal.
    clients: Mutex<HashMap<String, HashMap<String, Obj>>>,
}

/// NT-1 3.5 addendum 2026-12-12: the most devices remembered per principal (the oldest `at` goes).
pub const CLIENTS_MAX: usize = 16;

/// What the Admin Console wants to hear from the hub (contract 3.2 latching, 3.8 observation).
pub trait ConsoleHooks: Send + Sync {
    /// Certificate serials the relay now holds revoked.
    fn revoked(&self, serials: &[String]);
    /// An outcome a `meet.*` request waits for: `kind` "meet.approve", "meet.revoke" or "meet.invite".
    fn observed(&self, kind: &str, target: &Obj, by: &str, link: Option<&str>);
    /// AC-1 4.9 `check_console_reader`: an active console user manager or admin (R4-8).
    fn reader(&self, _email: &str) -> bool {
        false
    }
    /// AC-1 2.4: an active console admin (protected from losing a seat, R3-M6).
    fn console_admin(&self, _principal: &str) -> bool {
        false
    }
    /// The active console admins' emails (seat and license notices, I12).
    fn admin_emails(&self) -> Vec<String> {
        Vec::new()
    }
    /// An audit entry from the relay itself (actor `relay`, I13).
    fn audit(&self, _action: &str, _target: &str, _detail: Value) {}
    /// An audit entry for something the host's operator did offline (actor `operator`): `license.time-reset`.
    fn audit_operator(&self, _action: &str, _target: &str, _detail: Value) {}
    /// A mail through the console's mailer (I12).
    fn mail(&self, _kind: &str, _to: &str, _args: &[(&str, String)]) {}
}

type Body<'a> = Option<&'a Value>;

/// A protected enrollment's serial held in `State::enrolling` while a certificate server call for it runs, released
/// on every exit (an error, a panic unwinding, a normal return). `take` refuses when another call holds it.
struct EnrollingHold<'a> {
    hub: &'a Hub,
    serial: String,
}

impl<'a> EnrollingHold<'a> {
    fn take(hub: &'a Hub, serial: &str) -> R<EnrollingHold<'a>> {
        if !hub.st.lock().enrolling.insert(serial.to_string()) {
            return Err(E::Status(503, "enrollment is in progress; retry shortly".into(), false));
        }
        Ok(EnrollingHold { hub, serial: serial.to_string() })
    }
}

impl Drop for EnrollingHold<'_> {
    fn drop(&mut self) {
        self.hub.st.lock().enrolling.remove(&self.serial);
        self.hub.wake();
    }
}

/// Parsed before taking the hub lock. The original request still passes the whole-batch encryption check.
struct CaptionLine {
    text: String,
    cseq: Option<i64>,
    age: Option<i64>,
    dur: Option<i64>,
    retry_id: Option<u128>,
}

impl CaptionLine {
    fn parse(item: &Value) -> R<Self> {
        let Some(o) = item.as_object() else { return bad("each line must be an object") };
        let text = pj::s(o, "text");
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return bad("empty caption");
        }
        if pj::char_len(trimmed) > m::TEXT_MAX {
            return bad(format!("captions are limited to {} characters", m::TEXT_MAX));
        }
        let text = if trimmed.len() == text.len() { text } else { trimmed.to_string() };
        let cseq = cseq(o.get("cseq"))?;
        let age = ms(o.get("age_ms"), "age_ms", AGE_MS_MAX)?;
        let dur = ms(o.get("dur_ms"), "dur_ms", DUR_MS_MAX)?;
        let retry_id = match o.get("retry_id") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if s.len() == 32 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) => Some(u128::from_str_radix(s, 16).expect("32 hex digits")),
            _ => return bad("retry_id must be 32 lowercase hex digits"),
        };
        Ok(Self { text, cseq, age, dur, retry_id })
    }
}

/// Hash only once per id-bearing batch, before taking the lock. An invite, guest or shared legacy
/// identity cannot prove a device origin. Their cseq is still scoped to the current seat.
fn caption_origin(who: &Identity, target: Body) -> Option<[u8; 32]> {
    if !who.own_device() || who.cert_pem.is_empty() || who.seed || who.guest {
        return None;
    }
    let mut ctx = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
    for field in [who.cert_pem.as_str(), &who.principal, &who.device, &who.serial, target.and_then(Value::as_str).unwrap_or_default()] {
        ctx.update(&(field.len() as u64).to_be_bytes());
        ctx.update(field.as_bytes());
    }
    Some(ctx.finish().as_ref().try_into().expect("SHA-256"))
}

impl Hub {
    pub fn new(state_dir: Option<PathBuf>, admins: &[String], history_hours: f64, mail_days: f64, channel_days: f64, signer: Option<Arc<SignerClient>>, links: Arc<LinkStats>) -> Hub {
        let mut list: Vec<String> = Vec::new();
        for a in admins {
            let p = a.trim().to_lowercase();
            if !p.is_empty() && !list.contains(&p) {
                list.push(p);
            }
        }
        // SC-1a round 2: the presence log and the sessions' mailboxes, shared by the state and the hub's polls
        let pu = push::Push::new(state_dir.as_deref());
        let plog: Arc<fanout::SharedLog> = Arc::default();
        let mailboxes = Arc::new(fanout::Mailboxes::new(pu.skew_cell()));
        let st = State {
            peers: IndexMap::new(),
            sessions: IndexMap::new(),
            alerts: Vec::new(),
            admins: list,
            directory: journal::KeptObj::default(),
            dms: journal::Kept::default(),
            read: journal::KeptObj::default(),
            invites: journal::Kept::default(),
            rooms: journal::Kept::default(),
            left: Obj::new(),
            admission_floors: Obj::new(),
            renewals: Obj::new(),
            renewed: Obj::new(),
            enrollments: Obj::new(),
            consumed_seeds: Obj::new(),
            enrolling: HashSet::new(),
            delivery_revision: 0,
            delivery_saved: 0,
            delivery_checkpoint: 0,
            pending_installs: HashMap::new(),
            seed_requests: Obj::new(),
            seeded: Obj::new(),
            denied: Obj::new(),
            moved: HashMap::new(),
            room_seq: HashMap::new(),
            stays: HashMap::new(),
            gone: HashMap::new(),
            dirty: false,
            seen_saved: HashMap::new(),
            seen_lag: false,
            logs: Vec::new(),
            last_prune: pj::mono(),
            mobile_checked: pj::now(),
            history_s: history_hours * 3600.0,
            mail_s: mail_days * 86400.0,
            recording_enabled: true,
            organizations: Obj::new(),
            org_edits: Obj::new(),
            orgs: None,
            mesh: Obj::new(),
            org_book: op::OrgBook::default(),
            #[cfg(test)]
            org_book_test: false,
            statuses: Obj::new(),
            receipts: journal::KeptObj::default(),
            stages: HashMap::new(),
            typing: HashMap::new(),
            meetings: Obj::new(),
            channels: Obj::new(),
            channel_msgs: journal::Kept::default(),
            channel_read: Obj::new(),
            channel_s: channel_days * 86400.0,
            ext: Obj::new(),
            trust_reported: f64::NEG_INFINITY,
            files: files::Files::new(state_dir.as_ref().map(|d| d.join("files"))),
            boards: HashMap::new(),
            breakouts: IndexMap::new(),
            control: HashMap::new(),
            sfu: sfu::Sfu::default(),
            nodes: nodes::Nodes::new(state_dir.as_deref()),
            guests: guests::Guests::new(state_dir.clone()),
            bridge: bridge::Bridge::new(state_dir.clone()),
            ce: ce::Ce::default(),
            prefs: Obj::new(),
            attendance: Obj::new(),
            emoji: Obj::new(),
            pa: parity::Parity::new(state_dir.as_deref()),
            push_tokens: Obj::new(),
            pu,
            pc: pc::Pc::new(state_dir.as_deref()),
            pc_docs: pc_docs::DocsRate::default(),
            wa: wa::Wa::new(),
            presence: IndexMap::new(),
            pr_shown: HashMap::new(),
            pr_checked: pj::now(),
            pr_emitted: HashMap::new(),
            pr_pending: HashSet::new(),
            pr_writes: HashMap::new(),
            ph: phone::Phone::default(),
            sms: sms::Sms::default(),
            photos: photos::Photos::new(state_dir.as_deref()),
            plog: Arc::clone(&plog),
            mailboxes: Arc::clone(&mailboxes),
            live: HashMap::new(),
            people: fanout::PeopleCache::default(),
            ont: Default::default(),
            onc: Default::default(),
        };
        let hub = Hub { st: lock::TimedLock::new(st).with_logs(|st| std::mem::take(&mut st.logs)), cond: Condvar::new(), signer, links, state_dir, save_lock: Mutex::new(journal::Journal::default()), sink: Mutex::new(None), call_events: Mutex::new(None), stop: AtomicBool::new(false), console_hooks: Mutex::new(None), denied_until: Mutex::new(HashMap::new()), gate: Mutex::new(None), cluster: std::sync::OnceLock::new(), plog, mailboxes, clients: Mutex::new(HashMap::new()) };
        if hub.state_dir.is_some() {
            hub.load();
        }
        hub
    }

    /// The waits on the shared condition (the lobby, the guest port, the bridge outbox) look again. Room event and
    /// inbox polls wait on their own queue's bell instead (`push`, `drop_peer`, `end_session`), so a change wakes only
    /// the polls it concerns, not every poll in the relay.
    fn wake(&self) {
        self.cond.notify_all();
    }

    fn path(&self) -> Option<PathBuf> {
        self.state_dir.as_ref().map(|d| d.join(STATE_FILE))
    }

    fn load(&self) {
        let Some(path) = self.path() else { return };
        let text = match std::fs::read(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                self.unreadable(&path, &e.to_string());
                return;
            }
        };
        let mut raw = match serde_json::from_slice::<Value>(&text) {
            Ok(Value::Object(o)) => o,
            Ok(_) => return self.unreadable(&path, "not a JSON object"),
            Err(e) => return self.unreadable(&path, &e.to_string()),
        };
        // SC-1a: what the saves since state.json was written whole changed (the first save writes it whole again)
        let replayed = self.state_dir.as_deref().map(|d| journal::replay(d, &text, &mut raw, true)).unwrap_or_default();
        if let Some((name, why)) = &replayed.stopped {
            log_warn(&format!("state journal: {name} not applied ({why}); the state is as the save before it left it"));
        }
        let section = |k: &str| as_obj(raw.get(k)).cloned().unwrap_or_default();
        let mut st = self.st.lock();
        st.directory = journal::KeptObj::new(section("directory"));
        st.dms = journal::Kept::new(lines_of(raw.get("dms")));
        st.read = journal::KeptObj::new(section("read"));
        st.invites = journal::Kept::new(lines_of(raw.get("invites")));
        st.rooms = journal::Kept::new(lines_of(raw.get("rooms")));
        st.left = section("left");
        // Live seats disappear on restart. An unfinished hold protects all
        // retained lines up to the restored tail, not future messages.
        let mut floors = section("admission_floors");
        for row in floors.values_mut().filter_map(Value::as_object_mut) {
            for (room, value) in row {
                let tail = st.rseq(room);
                let n = value.as_i64().filter(|n| *n >= 0).unwrap_or(tail);
                *value = Value::from(n.min(tail));
            }
        }
        st.admission_floors = floors;
        st.renewals = by_device(&section("renewals"));
        st.renewed = by_device(&section("renewed"));
        st.enrollments = only_objects(raw.get("enrollments"));
        st.consumed_seeds = section("consumed_seeds").into_iter().filter_map(|(k, v)| match v {
            Value::Number(n) => n.as_f64().map(|x| (k, f(x))),
            _ => None,
        }).collect();
        st.seed_requests = only_objects(raw.get("seed_requests"));
        st.seeded = only_objects(raw.get("seeded"));
        st.denied = only_objects(raw.get("denied"));
        for (principal, owner) in section("organizations") {
            if owner.is_null() {
                st.org_edits.insert(principal, Value::Null);
                continue;
            }
            match m::org_entry(&principal, &owner) {
                Ok(entry) => {
                    st.org_edits.insert(principal, Value::Object(entry));
                }
                Err(_) => st.warn(format!("state file: organization of {principal} unreadable; ignored")),
            }
        }
        // FE-1p 2.3: the migration part (made by orgs_start when absent)
        st.orgs = raw.get("orgs").and_then(OrgsPart::from_value);
        // MR-2a 4.2: which change-log batches this state holds
        st.mesh = section(journal::MESH_KEY);
        for (principal, row) in section("status") {
            let Some(row) = row.as_object() else { continue };
            if let Ok(Some(mut found)) = status(row.get("state"), row.get("text")) {
                if let Some(until) = pj::as_int(row.get("until")) {
                    found.insert("until".into(), Value::from(until));
                }
                // one whose `until` passed while the relay was down is automatic again
                let found = Value::Object(found);
                if parity::status_live(&found, (pj::now() * 1000.0) as i64) {
                    st.statuses.insert(principal, found);
                }
            }
        }
        st.receipts = journal::KeptObj::new(
            section("receipts")
                .into_iter()
                .filter_map(|(k, v)| {
                    let marks: Obj = v.as_object()?.iter().filter_map(|(o, t)| match t {
                        Value::Number(n) => n.as_f64().map(|x| (o.clone(), f(x))),
                        _ => None,
                    }).collect();
                    Some((k, Value::Object(marks)))
                })
                .collect(),
        );
        for (mid, meeting) in section("meetings") {
            if meetings::stored_meeting(&mid, &meeting) {
                st.meetings.insert(mid, meeting);
            } else {
                st.warn(format!("state file: meeting {} unreadable; ignored", kv(&mid)));
            }
        }
        st.channels = section("channels")
            .into_iter()
            .filter(|(_, v)| v.as_object().map(|c| channels::CHANNEL_KINDS.contains(&pj::text_of(c, "kind").as_str()) && c.get("members").map(Value::is_array).unwrap_or(false)).unwrap_or(false))
            .collect();
        let known = st.channels.clone();
        st.channel_msgs = journal::Kept::new(
            section("channel_messages")
                .into_iter()
                .filter_map(|(k, v)| {
                    let list = v.as_array().filter(|_| known.contains_key(&k))?;
                    Some((k, list.iter().filter_map(|m| m.as_object().cloned()).collect()))
                })
                .collect(),
        );
        st.channel_read = section("channel_read")
            .into_iter()
            .filter_map(|(k, v)| {
                let marks: Obj = v.as_object()?.iter().filter_map(|(c, t)| match t {
                    Value::Number(n) => n.as_f64().map(|x| (c.clone(), f(x))),
                    _ => None,
                }).collect();
                Some((k, Value::Object(marks)))
            })
            .collect();
        // each wave-3 slice validates its own part when it first reads it
        st.ext = only_objects(raw.get("ext"));
        // SC-1a round 2: hello's people versions of the relay that saved this state
        st.people_load();
        st.pr_load(wall_ms());
        st.pa_load(&raw);
        st.pu_load(&raw);
        st.prune(pj::now());
        // a replayed journal is folded into state.json by the first save
        if replayed.segments > 0 {
            st.dirty = true;
        }
        let (people, convs, rooms) = (st.directory.len(), st.dms.len(), st.rooms.len());
        drop(st);
        log_info(&format!("state loaded: {people} people, {convs} conversations, {rooms} rooms, {} journal segments", replayed.segments));
    }

    fn unreadable(&self, path: &std::path::Path, why: &str) {
        log_warn(&format!("state file {} unreadable ({why}); starting empty", path.display()));
        let mut bad = path.as_os_str().to_owned();
        bad.push(".bad");
        let _ = std::fs::rename(path, PathBuf::from(bad));
    }

    /// Write state.json now (tmp file, then rename); a failed write is logged and left to the upkeep's next save.
    pub fn save(&self) {
        if let Err(e) = self.save_synced() {
            log_warn(&e);
        }
    }

    /// Save now and synced: what changed since the last save as one journal segment, or state.json whole when it is
    /// small, after a start or once the journal grew (meet_journal.rs). Err when it is not on disk: the state stays
    /// dirty, so the upkeep saves again (whole). Without a state folder there is nothing to write (Ok).
    pub fn save_synced(&self) -> Result<(), String> {
        self.save_as(false, false)
    }

    // A mesh has no all-replica installation barrier. Never downgrade a private
    // receipt to the one-read protocol when its storage contract cannot be met.
    fn delivery_storage(&self) -> R<()> {
        if self.state_dir.is_none() {
            return Err(E::Unavailable("protected enrollment requires persistent storage".into()));
        }
        if self.cluster().is_some_and(|c| c.is_mesh() || !c.serving()) {
            return Err(E::Status(503, "protected enrollment requires the active pair or a standalone relay".into(), false));
        }
        Ok(())
    }

    // Never hold the hub lock over the journal write. A failed write leaves the
    // same in-memory answer pending: a retry must flush it, not sign again.
    fn sync_delivery(&self) -> R<()> {
        self.delivery_storage()?;
        let (revision, checkpoint) = {
            let st = self.st.lock();
            if st.delivery_revision == st.delivery_saved { return Ok(()); }
            (st.delivery_revision, st.delivery_checkpoint)
        };
        // A pair copies a whole checkpoint. The standby call happens outside
        // both the hub lock and the journal lock, before signing or replying.
        if revision > checkpoint {
            self.save_as(self.cluster().is_some(), true).map_err(|e| {
                log_warn(&format!("cannot persist enrollment: {e}"));
                E::Unavailable("could not save enrollment; retry shortly".into())
            })?;
            if self.cluster().is_some() {
                let mut st = self.st.lock();
                st.delivery_checkpoint = st.delivery_checkpoint.max(revision);
            }
        }
        if let Some(c) = self.cluster() {
            c.confirm_delivery(revision, Duration::from_secs(4))
                .map_err(|e| E::Status(503, e, false))?;
            self.delivery_storage()?;
        }
        let mut st = self.st.lock();
        st.delivery_saved = st.delivery_saved.max(revision);
        if self.cluster().is_some() {
            let mut removed = false;
            let state = &mut *st;
            state.enrollments.retain(|_, row| {
                let retire = row.get("installed_serial").and_then(Value::as_str)
                    .is_some_and(|s| state.pending_installs.get(s).is_some_and(|pending| *pending <= revision));
                removed |= retire;
                !retire
            });
            state.dirty |= removed;
        }
        st.pending_installs.retain(|_, pending| *pending > revision);
        Ok(())
    }

    fn save_as(&self, whole: bool, delivery: bool) -> Result<(), String> {
        let (Some(path), Some(dir)) = (self.path(), self.state_dir.clone()) else {
            return if delivery { Err("no state folder".into()) } else { Ok(()) };
        };
        let mut j = self.save_lock.lock();
        let _route = lock::route_scope(lock::SAVE);
        // MR-1 2.3: a standby's state.json is the active's copy; its own Hub never writes over it
        if self.cluster().is_some_and(|c| !c.saves_allowed()) {
            return if delivery { Err("not the active relay".into()) } else { Ok(()) };
        }
        let fold = !whole && j.fold_due();
        let sink = self.sink.lock().clone();
        // MR-2a 4.3: the mesh coordinator makes the delta at every save (also before a whole write) and commits it to
        // the change log before anything is written here; the batch's mark rides in the same segment or whole write
        let mut committed = None;
        let mut batch_state = None;
        if let Some(sink) = &sink {
            let (mut ops, was_dirty) = {
                let mut st = self.st.lock();
                let was_dirty = st.dirty;
                st.dirty = false;
                st.seen_lag = false;
                let mut ops = j.take_pending();
                ops.extend(st.journal_delta(&mut j));
                // A whole write must hold exactly what the batch holds: a request between this lock and a later
                // snapshot would be in state.json and in the marks but in no batch, so it would never reach a replica.
                if whole || (j.whole() && !fold) {
                    batch_state = Some(st.snapshot_value());
                }
                (ops, was_dirty)
            };
            match sink.commit(&ops) {
                Ok(Some(mark)) => {
                    journal::note_mark(&mut self.st.lock().mesh, &mark);
                    if let Some(Value::Object(state)) = batch_state.as_mut() {
                        for op in journal::mesh_ops(&mark) {
                            journal::apply_op(state, &op);
                        }
                    }
                    ops.extend(journal::mesh_ops(&mark));
                }
                Ok(None) => {}
                Err(e) => {
                    j.keep_pending(ops);
                    self.st.lock().dirty = true;
                    return Err(format!("cannot commit the state changes to the change log: {e}"));
                }
            }
            if !whole && !fold && !was_dirty && ops.is_empty() {
                return Ok(());
            }
            committed = Some(ops);
        }
        if !whole && (!j.whole() || fold) {
            // SC-1a: only what changed, hashed under the lock, written after it
            let ops = match committed {
                Some(ops) => ops,
                None => {
                    let mut st = self.st.lock();
                    st.dirty = false;
                    st.seen_lag = false;
                    st.journal_delta(&mut j)
                }
            };
            if ops.is_empty() && !fold {
                return Ok(());
            }
            if !ops.is_empty() {
                let seq = j.next_seq();
                match journal::write_segment(&dir, j.base(), seq, ops) {
                    Ok(n) => j.appended(n),
                    Err(e) => {
                        j.broken();
                        self.st.lock().dirty = true;
                        return Err(format!("cannot write the state journal in {}: {e}", dir.display()));
                    }
                }
            }
            // SC-1a round 2: the journal grew to its share of state.json: state.json is made whole again from the
            // files (state.json and the segments, which now hold everything), without the hub's lock. Copying the
            // state under the lock held every request for 100 ms and more at 3,000 people. When that fails the
            // next save writes state.json whole from memory, as after a failed write.
            if fold {
                if let Err(e) = self.fold_journal(&dir, &mut j) {
                    j.broken();
                    self.st.lock().dirty = true;
                    log_warn(&format!("state journal not folded into {} ({e}); the next save writes it whole", path.display()));
                }
            }
            if let Some(c) = self.cluster() {
                c.note_saved();
            }
            return Ok(());
        }
        // with a batch, what changed after its snapshot stays touched and dirty for the next save
        let value = match batch_state {
            Some(value) => value,
            None => {
                let mut st = self.st.lock();
                st.dirty = false;
                st.seen_lag = false;
                st.journal_forget();
                st.snapshot_value()
            }
        };
        // the text is made after the lock is released: requests wait for the copy only, not for the formatting
        let data = pj::dumps(&value);
        Self::write_whole(&path, &data).map_err(|e| {
            j.broken();
            self.st.lock().dirty = true;
            format!("cannot write {}: {e}", path.display())
        })?;
        // SC-1a: state.json holds everything now; the segments before it go and the next saves follow it
        journal::clear_segments(&dir);
        j.rebase(&data, &value);
        // MR-1 2.3: a new replica generation for the standby
        if let Some(c) = self.cluster() {
            c.note_saved();
        }
        Ok(())
    }

    /// state.json whole as `data`: a temporary file, synced, renamed over it, its folder synced.
    fn write_whole(path: &std::path::Path, data: &str) -> std::io::Result<()> {
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut fh = opts.open(&tmp)?;
        fh.write_all(data.as_bytes())?;
        fh.flush()?;
        fh.sync_all()?;
        drop(fh);
        std::fs::rename(&tmp, path)?;
        #[cfg(unix)]
        if let Some(d) = path.parent() {
            if let Ok(d) = std::fs::File::open(d) {
                let _ = d.sync_all();
            }
        }
        Ok(())
    }

    /// SC-1a round 2: state.json with every segment since it applied, written whole as the new state.json, the
    /// segments cleared and the marks following it; the hub's lock is not taken (the caller holds the save lock, so
    /// no segment is written meanwhile).
    fn fold_journal(&self, dir: &std::path::Path, j: &mut journal::Journal) -> Result<(), String> {
        let (data, value) = journal::fold(dir, Some(j.segments()))?;
        j.rebase(&data, &value);
        Ok(())
    }

    /// MR-2a 4.3: the mesh coordinator's change log; every save from now on commits its operations there first. The
    /// marks are primed from the state on disk (after recovery), so the first delta is relative to what the log holds.
    pub fn set_change_sink(&self, sink: Arc<dyn journal::ChangeSink>) {
        let mut j = self.save_lock.lock();
        // no state on disk: the log holds nothing yet, so everything in memory is a change
        let on_disk = self.state_dir.as_deref().and_then(journal::read_state).unwrap_or_default();
        j.prime(&Value::Object(on_disk));
        let mut st = self.st.lock();
        // whatever the load changed against the disk is in the first delta
        st.journal_touch_all();
        drop(st);
        *self.sink.lock() = Some(sink);
    }

    /// MR-2a 4.2: per origin, the last change-log gen this state holds.
    pub fn mesh_applied(&self) -> std::collections::BTreeMap<String, u64> {
        journal::applied_in(&self.st.lock().mesh)
    }

    /// Tests (MR-2a drill, meet_mesh_drill.rs): one chat message appended as the DM and channel routes append it, under
    /// the lock with the state dirty. `channel` false: `key` is a conversation (conv of two principals); true: `key` is a
    /// channel id, made first (kind public, members [], created/last = the message ts) when not held.
    #[cfg(test)]
    pub(crate) fn test_post(&self, key: &str, channel: bool, msg: Obj) {
        let ts = msg.get("ts").and_then(Value::as_f64).unwrap_or_else(pj::now);
        let mut st = self.st.lock();
        if channel {
            if !st.channels.contains_key(key) {
                let entry = serde_json::json!({"id": key, "kind": "public", "name": key, "topic": "", "created_by": "", "members": [], "created": f(ts), "archived": null, "last": f(ts), "e2ee": false, "bridgeable": true, "e2ee_since": null});
                st.channels.insert(key.to_string(), entry);
            } else if let Some(Value::Object(c)) = st.channels.get_mut(key) {
                c.insert("last".into(), f(ts));
            }
            st.channel_msgs.entry(key.to_string()).or_default().push(msg);
        } else {
            st.dms.entry(key.to_string()).or_default().push(msg);
        }
        st.dirty = true;
    }

    /// Tests: state.json as this hub would write it now.
    #[cfg(test)]
    pub(crate) fn test_snapshot_value(&self) -> Value {
        self.st.lock().snapshot_value()
    }

    /// Tests: state.json is written whole only below `small` bytes (SC-1a's journal above), and again once the
    /// segments pass `compact` bytes (None: half of state.json).
    #[cfg(test)]
    pub fn journal_limits(&self, small: usize, compact: Option<usize>) {
        let mut j = self.save_lock.lock();
        j.small = Some(small);
        j.compact = compact;
    }

    /// MR-1 2.4: wait for a save in progress (a node turning standby stops saving first).
    pub fn save_barrier(&self) {
        drop(self.save_lock.lock());
    }

    pub fn set_cluster(&self, c: Arc<crate::meet_cluster::Cluster>) {
        if !c.is_mesh() {
            // A crash can leave a local save without the peer's confirmation.
            // Repeat the barrier before replaying it or opening the new session.
            let mut st = self.st.lock();
            let state = &mut *st;
            for row in state.enrollments.values() {
                if let Some(serial) = row.get("installed_serial").and_then(Value::as_str) {
                    state.pending_installs.insert(serial.to_owned(), 1);
                    state.delivery_revision = 1;
                } else if row.get("delivery_hash").is_some() {
                    state.delivery_revision = 1;
                }
            }
        }
        let _ = self.cluster.set(c);
    }

    pub fn cluster(&self) -> Option<&Arc<crate::meet_cluster::Cluster>> {
        self.cluster.get()
    }

    /// MR-1 2.4: whether this relay serves people now (always without a cluster; else the active node, not handing
    /// over). The loops that change state run only then.
    pub fn serving(&self) -> bool {
        self.cluster().is_none_or(|c| c.serving())
    }

    /// MR-1 2.4: the one check before a change that does not come through a client route (the console, the fleet
    /// link, an upkeep): Err the refusal's code and words while this node does not serve people, so a standby or
    /// fenced node never takes state it would diverge on.
    pub fn cluster_writes(&self) -> Result<(), (&'static str, &'static str)> {
        match self.cluster() {
            Some(c) if !c.serving() => Err(c.not_serving()),
            _ => Ok(()),
        }
    }

    /// MR-1 2.4: `/healthz`, with the node's role, epoch and id when it is in a cluster; DOD-1 8, 10: `government`,
    /// `revocation` (`fresh`, `stale`, `none`) and `fips` (runtime).
    pub fn health(&self) -> Obj {
        let mut out = match self.cluster() {
            Some(c) => c.health(),
            None => obj([("ok", Value::Bool(true))]),
        };
        for (k, v) in self.pc_health_fields() {
            out.insert(k.into(), v);
        }
        // SC-1c 10.2
        out.insert("sfu".into(), Value::from(self.st.lock().sfu_health()));
        out
    }

    /// Background upkeep: the NT-1 ring timer and delayed pushes every NT_TICK s (at most 1 s late), reap every
    /// REAP_EVERY s, save at most every SAVE_EVERY s when something changed. MR-1 2.4: on a node that does not serve
    /// people only the save runs (a fenced node keeps what it has; a standby saves nothing); the active lists its
    /// replica set at the same pace, so writers other than the save are seen too.
    pub fn start(self: &Arc<Self>) {
        // SC-1a: the presence ticker rings the polls whose presence answer is due (meet_fanout.rs)
        let ticker = self.clone();
        std::thread::Builder::new().name("relay-presence".into()).spawn(move || {
            let _route = lock::route_scope(lock::PRESENCE);
            loop {
                std::thread::sleep(Duration::from_secs_f64(fanout::PRESENCE_TICK));
                let Some(_active) = m::begin_request() else { return };
                if ticker.stopping() {
                    return;
                }
                ticker.st.lock().presence_ring(pj::mono());
            }
        }).expect("cannot start Meet maintenance worker");
        let hub = self.clone();
        std::thread::Builder::new().name("relay-upkeep".into()).spawn(move || {
            let _route = lock::route_scope(lock::UPKEEP);
            let mut last_reap = pj::mono();
            let mut last_save = pj::mono();
            let mut last_trim = pj::mono();
            let mut last_report = pj::mono();
            let mut last_names = pj::mono();
            loop {
                std::thread::sleep(Duration::from_secs_f64(NT_TICK));
                let Some(_active) = m::begin_request() else { return };
                if hub.stopping() {
                    return;
                }
                // ADR-0353 Phase 4: which relay names clients still dial
                if pj::mono() - last_names >= lock::NAMES_REPORT_EVERY {
                    last_names = pj::mono();
                    if let Some(line) = lock::names_report() {
                        log_info(&line);
                    }
                }
                if pj::mono() - last_trim >= TRIM_EVERY {
                    last_trim = pj::mono();
                    release_free_memory();
                }
                // SC-1a round 2: how long each route held the hub lock and waited for it since the last report
                if pj::mono() - last_report >= lock::LOCK_REPORT_EVERY {
                    last_report = pj::mono();
                    for line in hub.st.report().into_iter().chain(lock::answered_report()).chain(lock::MEDIA.report()) {
                        log_info(&line);
                    }
                }
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let serving = hub.serving();
                    if serving {
                        hub.push_tick();
                    }
                    if serving && pj::mono() - last_reap >= REAP_EVERY {
                        last_reap = pj::mono();
                        hub.reap();
                        hub.wave3_tick();
                    }
                    if pj::mono() - last_save >= SAVE_EVERY {
                        last_save = pj::mono();
                        // MR-2a 4.2: the mesh coordinator commits every tick, so file-only changes are batched too
                        if hub.st.lock().dirty || hub.sink.lock().is_some() {
                            hub.save();
                        }
                        if let Some(c) = hub.cluster() {
                            c.note_saved();
                        }
                    }
                }));
                if r.is_err() {
                    crate::meet::log_error("upkeep failed");
                }
            }
        }).expect("cannot start Meet maintenance worker");
    }

    pub(crate) fn stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    // Wake each waiter under the lock protecting its predicate. This also covers
    // requests which were admitted before shutdown but have not parked yet.
    pub(crate) fn quiesce(&self) {
        self.stop.store(true, Ordering::Release);
        let st = self.st.lock();
        self.wake();
        for p in st.peers.values() { p.bell.notify_all(); }
        for s in st.sessions.values() { s.mailbox.interrupt(); }
    }

    /// The caller has closed admission, woken polls and drained all writers (or stopped waiting for a slow one;
    /// what it changes after this save is lost, the rest is not).
    /// A clean stop leaves a whole state.json, including deferred seen stamps.
    pub fn close(&self) -> Result<(), String> {
        let unsaved = {
            let st = self.st.lock();
            st.dirty || st.seen_lag
        };
        if unsaved || self.save_lock.lock().has_segments() {
            self.save_as(true, false)?;
        }
        Ok(())
    }

    pub fn reap(&self) {
        let now = pj::mono();
        let mut st = self.st.lock();
        let dead: Vec<String> = st.peers.values().filter(|p| now - p.last_seen > PEER_TIMEOUT).map(|p| p.peer_id.clone()).collect();
        for id in dead {
            st.drop_peer(&id, "timeout", true, true, "");
        }
        let ids: Vec<String> = st.peers.keys().cloned().collect();
        for id in ids {
            let Some(p) = st.peers.get_mut(&id) else { continue };
            let lapse = WEAK_LAPSE.max(WEAK_LAPSE_TRIPS * p.relay_rtt.unwrap_or(0.0)).min(PEER_TIMEOUT - 5.0);
            if !p.lapsed && p.polls == 0 && now - p.last_seen.max(p.poll_end) > lapse {
                p.lapsed = true;
                st.set_weak(&id, "polls");
            }
        }
        let quiet: Vec<String> = st.sessions.values().filter(|s| now - s.seen() > SESSION_TIMEOUT).map(|s| s.session_id.clone()).collect();
        for id in quiet {
            st.end_session(&id, "timeout", true);
        }
        st.moved.retain(|_, v| now - v.at <= PEER_TIMEOUT);
        for stay in st.stays.values_mut() {
            stay.receipts.expire(now);
        }
        // a status whose `until` came goes back to automatic
        st.pa_status_sweep();
        st.mobile_expire();
        let wall = pj::now();
        // API-1 revision 8 1.4 and 4.7: time-driven presence changes (every 15 s), then the presence.changed events due
        st.pr_check(wall);
        st.pr_flush(wall);
        // ID-1 2.11: a stale status or a suspension closes sessions itself
        st.pc_id_sweep(wall);
        let rooms: Vec<String> = st.stages.keys().cloned().collect();
        for room in rooms {
            // the granted person never presented
            if st.stages.get_mut(&room).map(|s| expire_grant(s, wall)).unwrap_or(false) {
                st.stage_event(&room, "expire", "", None);
            }
        }
        if now - st.last_prune >= PRUNE_EVERY {
            st.last_prune = now;
            st.prune(pj::now());
        }
        drop(st);
        self.wake();
    }

    // ── rooms ────────────────────────────────────────────────────────────────────────────────────────────────

    /// join: `ext` is the join request's body (its `client`, and whatever a wave-3 slice reads from it).
    pub fn join(&self, room: &str, who: &Identity, address: &str, late_history: bool, ext: Option<&Obj>) -> R<Obj> {
        if who.seed {
            return forbidden(m::FINISH_SETUP);
        }
        let empty = Obj::new();
        let mut st = self.st.lock();
        let r = self.join_held(&mut st, room, who, address, late_history, ext.unwrap_or(&empty));
        drop(st);
        self.wake();
        r
    }

    /// join with the lock held (an admitted web guest joins from inside its wait): the seat, then what the wave-3
    /// slices add to the answer.
    fn join_held(&self, st: &mut State, room: &str, who: &Identity, address: &str, late_history: bool, ext: &Obj) -> R<Obj> {
        let client = m::client(ext.get("client"));
        // SC-1c 10.2, 10.8: `call_id` and `merge` are checked, and a large call refused while the media server is down
        let merge = self.onc_may_join(st, room, ext)?;
        let (mut out, peer_id) = self.join_locked(st, room, who, address, late_history, &client, ext)?;
        self.onc_joined(st, room, &peer_id, merge.as_ref(), &mut out);
        st.info(format!(
            "join room={room} principal={} peer={peer_id} device={} device_label={} app={} version={} platform={}",
            who.principal,
            kv(&who.device),
            kv(&who.device_label),
            kv_of(client.get("app")),
            kv_of(client.get("version")),
            kv_of(client.get("platform"))
        ));
        for (k, v) in st.wave3_join_extra(room, &peer_id) {
            out.insert(k, v);
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn join_locked(&self, st: &mut State, room: &str, who: &Identity, address: &str, late_history: bool, client: &Obj, ext: &Obj) -> R<(Obj, String)> {
        let (caps, cap_max) = wa::caps(ext)?;
        let proof = ext.get("session").and_then(Value::as_str).unwrap_or("");
        st.check_copy(who, address, proof)?;
        let joined_session = st.proven_session(who, proof);
        // FE-1p 4.4: the organizer's (or stage host's) org and the joiner's own org, before the lobby; guests follow WA-1
        if !who.guest {
            if let Some(words) = st.meeting_refusal(&st.meeting_host(room), &who.principal) {
                return forbidden(words);
            }
        }
        st.wave3_may_join(room, who, ext)?;
        let mine: Vec<String> = st.peers.values().filter(|p| p.who.principal == who.principal && p.room == room).map(|p| p.peer_id.clone()).collect();
        let cap = st.wave3_cap(room);
        if st.peers.values().filter(|p| p.room == room && p.who.principal != who.principal).count() >= cap {
            return forbidden(format!("room {room} is full ({cap} people)"));
        }
        let before = st.pstate(&who.principal);
        // a seat taken over (rejoin, another device) keeps the host role it held
        let old_host = st.stage_host(room);
        let was_host = old_host.map(|h| mine.contains(&h)).unwrap_or(false);
        let took_over = !mine.is_empty();
        let stage_before = st.stages.contains_key(room).then(|| st.stage_view(room));
        // An overflow forces the normal 410 rejoin. Recover only this device's prior admitted
        // window, never a handoff to another seat owner. A fresh join keeps the usual history policy.
        let same_leaf = mine.iter().map(|id| &st.peers[id]).find(|p| {
            who.own_device() && who.device == p.who.device && who.serial == p.who.serial && !p.cert.is_empty() && p.cert == who.cert_pem
        });
        let recovery = same_leaf.filter(|p| p.resync && !p.admission_pending).map(|p| (p.joined, p.acked_rseq));
        let origin = caption_origin(who, None);
        let handoff = (took_over && same_leaf.is_none()) || st.stays.get(room).and_then(|s| s.seen.get(&who.principal)).is_some_and(|w| w.origin != origin);
        for old in mine {
            let device = st.peers[&old].who.device.clone();
            if device != who.device {
                st.push_peer(&old, obj([("type", Value::from("moved")), ("room", Value::from(room)), ("to_device", Value::from(who.device.clone())), ("to_label", Value::from(who.device_label.clone()))]));
                let event = st.peers[&old].events.back().map(Queued::answer).unwrap_or_default();
                st.moved.insert(old.clone(), Moved { principal: who.principal.clone(), event, at: pj::mono() });
                st.drop_peer(&old, "moved", false, false, "");
            } else {
                st.drop_peer(&old, "rejoined", false, false, "");
            }
        }
        if who.own_device() {
            let same: Vec<String> = st.peers.values().filter(|p| p.who.principal == who.principal && p.who.device == who.device).map(|p| p.peer_id.clone()).collect();
            for old in same {
                st.drop_peer(&old, "replaced", false, true, "");
            }
        }
        let join_rseq = st.rseq(room);
        let mut peer = Peer {
            peer_id: pj::token_urlsafe(12),
            room: room.to_string(),
            who: who.clone(),
            last_seen: pj::mono(),
            seq: 0,
            events: VecDeque::new(),
            acked_rseq: join_rseq,
            offered: None,
            resync: false,
            bell: Default::default(),
            joined: pj::now(),
            recording: false,
            recording_paused: false,
            recording_request: Obj::new(),
            recording_replies: IndexMap::new(),
            admission_pending: false,
            address: address.to_string(),
            client: client.clone(),
            captions: IndexMap::new(),
            reported_weak: false,
            lapsed: false,
            weak: false,
            polls: 0,
            poll_end: 0.0,
            clock_gap: None,
            relay_rtt: None,
            tally: CallTally::new(),
            react_at: 0.0,
            cert: if who.guest { String::new() } else { who.cert_pem.clone() },
            chain: if who.guest || who.cert_pem.is_empty() { String::new() } else { who.chain_pem.clone() },
            e2ee: ext.get("e2ee") == Some(&Value::Bool(true)),
            epk: String::new(),
            epk_sig: String::new(),
            caps,
            cap_max,
            session: joined_session,
        };
        let mut members = st.members(room);
        let recording: Vec<Value> = st.peers.values().filter(|p| p.room == room && p.recording).map(|p| Value::from(p.peer_id.clone())).collect();
        peer.admission_pending = !recording.is_empty();
        let pending = peer.admission_pending;
        let notices: Vec<Value> = st
            .peers
            .values()
            .filter(|p| p.room == room && !p.recording_request.is_empty())
            .map(|p| Value::Object(with(&p.recording_request, obj([("on", Value::Bool(p.recording)), ("paused", Value::Bool(p.recording_paused))]))))
            .collect();
        if pending {
            members.clear();
        }
        let now = pj::now();
        let creates = !st.stays.contains_key(room);
        if creates {
            st.stays.insert(room.to_string(), Stay::new(now, join_rseq, late_history));
            st.wave3_stay_created(room, who, ext);
            if late_history {
                st.info(format!("options room={room} principal={} late_history=on why=created", who.principal));
            }
        }
        if pending {
            st.hold_recovery(&who.principal, room, -1);
        }
        let saved_floor = as_obj(st.admission_floors.get(&who.principal)).and_then(|row| pj::as_int(row.get(room))).unwrap_or(0);
        let stay = st.stays.get_mut(room).expect("the stay");
        let window = stay.seen.entry(who.principal.clone()).or_insert(RoomWindow { since: now, joined_rseq: join_rseq, origin, floor: 0, admitted: false });
        let late_join = !creates && !handoff && stay.late_history && !window.admitted;
        if !pending && !window.admitted {
            window.admitted = true;
            window.since = now;
            window.joined_rseq = join_rseq;
        }
        if handoff {
            *window = RoomWindow { since: now, joined_rseq: join_rseq, origin, floor: join_rseq, admitted: window.admitted };
        }
        let prior_floor = window.floor.max(saved_floor).max(if late_join { stay.start_rseq } else { 0 });
        let (stay_start, stay_late) = (stay.start, stay.late_history);
        let peer_id = peer.peer_id.clone();
        st.add_peer(peer);
        st.seen(who);
        st.stage_mut(room);
        let host_here = st.stage_host(room).map(|h| st.peers.contains_key(&h)).unwrap_or(false);
        // SC-1c 10.2, 10.9: while a cut host is kept only its principal takes the role back (the acting host clears);
        // anyone else may change who acts
        let mut acting_moved = false;
        if !pending {
            if st.onc.kept.contains_key(room) {
                acting_moved = st.onc_rejoined(room, &peer_id);
            } else if was_host || !host_here {
                st.stage_mut(room).insert("host".into(), Value::from(peer_id.clone()));
            }
            st.onc_admitted(&peer_id);
        } else if was_host && !st.onc.kept.contains_key(room) {
            let successor = st.next_host(room);
            st.stage_mut(room).insert("host".into(), successor);
        }
        // the organizer of the scheduled meeting in this room takes the host role
        let organizer = st.organizer_host(room, &peer_id);
        // a co-organizer the scheduled meeting names becomes one of the call
        let cohost = st.pa_meeting_cohost(room, &peer_id);
        st.pa_attend_in(&peer_id);
        let you = st.member_of(&peer_id);
        if !pending {
            st.broadcast(room, &with(&obj([("type", Value::from("join"))]), you.clone()), Some(&peer_id));
            // a taken-over seat that held a role (host, presenter, grant, request, hand): the others hear where it
            // went; otherwise nothing changed
            if organizer {
                st.stage_event(room, "organizer", &who.principal, Some(&peer_id));
            } else if cohost {
                st.stage_event(room, "cohost", &who.principal, Some(&peer_id));
            } else if acting_moved || (took_over && stage_before.as_ref().map(|b| *b != st.stage_view(room)).unwrap_or(false)) {
                st.stage_event(room, "join", &who.principal, Some(&peer_id));
            }
        } else if took_over && stage_before.as_ref().is_some_and(|s| *s != st.stage_view(room)) {
            st.stage_event(room, "leave", &who.principal, Some(&peer_id));
        }
        st.wa_joined(room, &peer_id);
        let stage_view = st.stage_view_ext(room);
        // The join lock admits no concurrent messages. A guest has no eligible history yet,
        // including when a prior line shares the join timestamp or the wall clock moved back.
        let log = if pending || who.guest { &[][..] } else { st.rooms.get(room).map(Vec::as_slice).unwrap_or_default() };
        let mut history: Vec<Value> = log.iter().rev().filter(|l| l.get("kind").and_then(Value::as_str) == Some("chat"))
            .take(CHAT_KEEP).map(|l| Value::Object(l.clone())).collect();
        history.reverse();
        let mut since: Option<Value> = if handoff { None } else { as_obj(st.left.get(&who.principal)).and_then(|o| o.get(room)).cloned() };
        if late_join {
            since = Some(f(stay_start.max(now - CATCHUP_WINDOW)));
        }
        if let Some((joined, _)) = recovery {
            since = Some(f(joined.max(stay_start).max(now - CATCHUP_WINDOW)));
        }
        let missed_after = recovery.map(|(_, floor)| floor).or_else(|| (prior_floor > 0).then_some(prior_floor));
        let missed: Vec<Value> = match since.as_ref().and_then(|v| pj::as_num(Some(v))) {
            None if since.is_none() => Vec::new(),
            s => {
                let s = s.unwrap_or(0.0);
                // Ordinary rejoin starts after the last departure even if a line on
                // either side shares its timestamp. Recovery instead uses the last ACK.
                let first = if late_join || recovery.is_some() {
                    0
                } else {
                    log.iter().rposition(|row| row.get("kind").and_then(Value::as_str) == Some("leave")
                        && row.get("principal").and_then(Value::as_str) == Some(who.principal.as_str()))
                        .map_or(0, |i| i + 1)
                };
                log[first..].iter().filter(|l| {
                    matches!(l.get("kind").and_then(Value::as_str), Some("chat" | "caption"))
                        && (first > 0 || pj::num(l, "ts") >= s)
                        && missed_after.is_none_or(|floor| pj::as_int(l.get("rseq")).is_some_and(|r| r > floor))
                }).map(|l| Value::Object(l.clone())).collect()
            }
        };
        let rseq = st.peers[&peer_id].acked_rseq;
        if !pending {
            st.log_admission(room, &peer_id);
        }
        // NT-1 section 3.5: the person's invitations to this room are answered (they stay, settled, joinable)
        st.nt_joined(who, room);
        st.announce(who, &before);
        let mut out_missed = obj([("since", since.unwrap_or(Value::Null)), ("lines", Value::Array(missed))]);
        if late_join {
            out_missed.insert("late_join".into(), Value::Bool(true));
        }
        let mut options = obj([("late_history", Value::Bool(stay_late)), ("attendance", Value::Bool(st.pa_attendance_on()))]);
        st.ce_options(room, &mut options);
        let out = obj([
            ("peer", Value::from(peer_id.clone())),
            ("you", Value::Object(you)),
            ("members", Value::Array(members)),
            ("chat", Value::Array(history)),
            ("missed", Value::Object(if pending { Obj::new() } else { out_missed })),
            ("recording", Value::Array(recording)),
            ("recording_notices", Value::Array(notices)),
            ("admission_pending", Value::Bool(pending)),
            ("rseq", Value::from(rseq)),
            ("options", Value::Object(options)),
            // waiting joiners hear the stage with recording_admitted
            ("stage", if pending { Value::Null } else { stage_view }),
        ]);
        Ok((out, peer_id))
    }

    pub fn owned(&self, peer_id: &str, who: &Identity) -> R<()> {
        self.st.lock().owned(peer_id, who)
    }

    pub fn events(&self, peer_id: &str, who: &Identity, after: i64) -> R<Obj> {
        self.events_poll(peer_id, who, after).map(|p| p.value())
    }

    /// `events` as the route answers it (`Polled::text`).
    pub fn events_poll(&self, peer_id: &str, who: &Identity, after: i64) -> R<Polled> {
        let deadline = pj::mono() + m::POLL_WAIT;
        let mut st = self.st.lock();
        if !st.peers.contains_key(peer_id) {
            if let Some(g) = st.moved.get(peer_id) {
                if g.principal == who.principal && seq_of(&g.event) > after {
                    return Ok(Polled(Found::Moved(g.event.clone()), Obj::new()));
                }
            }
        }
        st.media_peer(peer_id, who)?;
        let (lapsed, bell) = {
            let p = st.peers.get_mut(peer_id).expect("owned");
            p.last_seen = pj::mono();
            p.polls += 1;
            (std::mem::replace(&mut p.lapsed, false), p.bell.clone())
        };
        if lapsed {
            st.set_weak(peer_id, "polls");
            self.wake();
        }
        let out = loop {
            let Some(p) = st.peers.get(peer_id) else {
                // A removed seat may still have a final moved/removed notice for its waiting poll.
                break Some(st.gone.get(peer_id).map(|g| queued_after(&g.events, after)).unwrap_or_default());
            };
            if p.missed_events(after) {
                break None;
            }
            let found = queued_after(&p.events, after);
            if !found.is_empty() {
                break Some(found);
            }
            let left = deadline - pj::mono();
            if left <= 0.0 || self.stopping() {
                break Some(Vec::new());
            }
            // the peer's own bell: rung with the lock held, so nothing lands between the look above and this wait
            st.wait_for(&bell, Duration::from_secs_f64(left));
        };
        if let Some(p) = st.peers.get_mut(peer_id) {
            p.polls -= 1;
            p.poll_end = pj::mono();
            if let Some((_, rseq)) = p.offered.filter(|(seq, _)| *seq <= after) {
                p.acked_rseq = p.acked_rseq.max(rseq);
                p.offered = None;
            }
            let Some(found) = &out else {
                p.resync = true;
                lock::MEDIA.room_resyncs.fetch_add(1, Ordering::Relaxed);
                return Err(E::Gone("room events expired; join again".into()));
            };
            if let Some(mark) = found.iter().rev().filter(|q| matches!(q.event.get("kind").and_then(Value::as_str), Some("chat" | "caption")))
                .find_map(|q| pj::as_int(q.event.get("rseq")).map(|r| (q.seq, r))) {
                p.offered = Some(mark);
            }
        } else if let Some(g) = st.gone.get_mut(peer_id) {
            g.waiters -= 1;
            if g.waiters <= 0 {
                st.gone.remove(peer_id);
            }
        }
        drop(st);
        Ok(Polled(Found::Queued(out.expect("a live queue or final notice")), Obj::new()))
    }

    pub fn signal(&self, peer_id: &str, who: &Identity, to: &str, data: Value) -> R<()> {
        let mut st = self.st.lock();
        st.owned(peer_id, who)?;
        let room = st.peers[peer_id].room.clone();
        if st.peers.get(to).map(|t| t.room != room).unwrap_or(true) {
            return Err(E::Gone("that participant has left".into()));
        }
        if st.peers[peer_id].admission_pending || st.peers[to].admission_pending {
            return forbidden("recording consent is required before joining media");
        }
        let state = data.as_object().filter(|d| d.get("kind").and_then(Value::as_str) == Some("state")).cloned();
        st.push_peer(to, obj([("type", Value::from("signal")), ("from", Value::from(peer_id)), ("data", data)]));
        if let Some(d) = &state {
            let p = st.peers.get_mut(peer_id).expect("owned");
            let now = pj::mono();
            p.tally.at_level(d.get("level"), now);
            p.tally.figures(d.get("stats"));
            p.tally.state(d);
        }
        drop(st);
        self.wake();
        if let Some(d) = state {
            log_info(&link_line(&room, &who.principal, &d));
            self.links.record(&room, &who.principal, &d);
        }
        Ok(())
    }

    pub fn link(&self, peer_id: &str, who: &Identity, data: &Obj, weak: Option<bool>) -> R<()> {
        let rtt = data.get("relay_rtt_ms");
        // SC-1c 10.11: the own-network fields
        ownnet_calls::link_fields(data)?;
        let mut st = self.st.lock();
        st.owned(peer_id, who)?;
        let room = st.peers[peer_id].room.clone();
        st.onc_link(&room, &who.principal, data);
        st.report_weak(peer_id, weak);
        {
            let p = st.peers.get_mut(peer_id).expect("owned");
            p.tally.at_level(data.get("level"), pj::mono());
            p.tally.figures(data.get("stats"));
            if let Some(r) = pj::as_num(rtt) {
                if r > 0.0 && r < 60000.0 {
                    let secs = r / 1000.0;
                    p.relay_rtt = Some(p.relay_rtt.map(|cur| cur.min(secs)).unwrap_or(secs));
                }
            }
        }
        drop(st);
        self.wake();
        if m::link_reports_on() {
            let relay_rtt = finite(rtt);
            let peers = finite(data.get("peers"));
            m::link_report(&format!(
                "{} relay_rtt_ms={} peers={} weak={}",
                link_line(&room, &who.principal, data).replacen("link ", "report ", 1),
                relay_rtt.map(|v| pyround(v).to_string()).unwrap_or_else(|| "-".into()),
                peers.map(|v| (v.trunc() as i64).to_string()).unwrap_or_else(|| "-".into()),
                match weak {
                    None => "-",
                    Some(true) => "on",
                    Some(false) => "off",
                }
            ));
        }
        self.links.record(&room, &who.principal, data);
        Ok(())
    }

    /// say: a plain room chat line to everyone in the call, only while a web guest is in it (otherwise the call's chat
    /// is end-to-end encrypted: ce_post). `reply_to` (a chat line of this room) stores a short preview of
    /// it; `mentions` (principals) keeps only the people in the call, and each of them also hears a `mention` on their
    /// presence sessions. `fwd` (a forwarded message's origin) is kept with the line.
    pub fn say(&self, peer_id: &str, who: &Identity, text: &str, reply_to: Body, mentioned: Body, fwd: Body) -> R<Obj> {
        let reply_to = message_id(reply_to, "reply_to")?;
        let mentioned = mentions(mentioned)?;
        let fwd = parity::fwd(fwd)?;
        let mut st = self.st.lock();
        st.owned(peer_id, who)?;
        if st.peers[peer_id].admission_pending {
            return forbidden(ADMISSION_FIRST);
        }
        let room = st.peers[peer_id].room.clone();
        // otherwise the call's chat is end-to-end encrypted (ce_post)
        st.ce_plain(Some(&room), None)?;
        // FE-1p 4.4: no new line while the call holds a pair a sharing policy forbids (meet_channels.rs)
        st.room_read_only(&room)?;
        let now = pj::now();
        let mut line = obj([
            ("type", Value::from("chat")),
            ("kind", Value::from("chat")),
            ("id", Value::from(pj::token_hex(6))),
            ("from", Value::from(peer_id)),
            ("name", Value::from(who.name.clone())),
            ("principal", Value::from(who.principal.clone())),
            ("org", st.effective_org(&who.principal)),
            ("text", Value::from(text)),
            ("ts", f(now)),
            ("rts", Value::from((now * 1000.0) as i64)),
            ("reactions", Value::Object(Obj::new())),
        ]);
        if let Some(id) = &reply_to {
            let target = Self::room_line(&mut st, &room, id)?;
            let quoted = preview(target, target.get("name"))?;
            line.insert("reply_to".into(), Value::Object(quoted));
        }
        let here: Vec<String> = st.peers.values().filter(|p| p.room == room && !p.admission_pending).map(|p| p.who.principal.clone()).collect();
        let mentioned: Vec<String> = mentioned.into_iter().filter(|p| here.contains(p) && *p != who.principal).collect();
        if !mentioned.is_empty() {
            line.insert("mentions".into(), Value::Array(mentioned.iter().cloned().map(Value::from).collect()));
        }
        if let Some(origin) = fwd {
            line.insert("fwd".into(), Value::Object(origin));
        }
        st.room_log(&room, &mut line);
        st.broadcast(&room, &line, None);
        // AC-2a 9.2: one chat message relayed.
        crate::fleet_probe::counters().message(1);
        if !mentioned.is_empty() {
            let event = obj([
                ("type", Value::from("mention")),
                ("room", Value::from(room.clone())),
                ("id", line["id"].clone()),
                ("from", Value::from(who.principal.clone())),
                ("name", Value::from(who.name.clone())),
                ("text", Value::from(text)),
            ]);
            st.tell(&mentioned, &event, None);
        }
        drop(st);
        self.wake();
        log_info(&format!("chat room={room} principal={} chars={}", who.principal, pj::char_len(text)));
        Ok(line)
    }

    // ── chat changes: edits, deletions, typing (callers hold the lock) ──

    /// _room_line: a chat line of the room by id.
    fn room_line<'a>(st: &'a mut State, room: &str, id: &str) -> R<&'a mut Obj> {
        st.rooms.get_mut(room).and_then(|l| l.iter_mut().find(|l| pj::text_of(l, "id") == id && pj::text_of(l, "kind") == "chat")).ok_or_else(|| E::NotFound("that message is no longer kept".into()))
    }

    /// _conversation: the caller's room seat (scope room), the other person (scope dm) or the channel the caller is a
    /// member of (scope channel), checked. `writing` refuses an archived channel.
    #[allow(clippy::too_many_arguments)]
    fn conversation(st: &State, who: &Identity, scope: &str, peer: Option<&str>, session: Option<&str>, with_: Option<&str>, channel: Option<&str>, writing: bool) -> R<Conv> {
        if scope == "room" {
            let Some(peer) = peer else { return bad("a room message needs your room session (peer)") };
            st.owned(peer, who)?;
            if st.peers[peer].admission_pending {
                return forbidden(ADMISSION_FIRST);
            }
            return Ok(Conv::Room { peer: peer.to_string(), room: st.peers[peer].room.clone() });
        }
        if scope == "dm" {
            if let Some(s) = session {
                st.session(s, who)?;
            } else if let Some(p) = peer {
                st.owned(p, who)?;
            } else {
                return bad("a direct message needs your session");
            }
            let other = with_.unwrap_or("").trim().to_lowercase();
            if other.is_empty() {
                return bad("say whose conversation the message is in (with)");
            }
            return Ok(Conv::Dm(other));
        }
        if scope == "channel" {
            let Some(s) = session else { return bad("a channel message needs your session") };
            st.session(s, who)?;
            let Some(c) = channel else { return bad("say which channel the message is in (channel)") };
            return Ok(Conv::Channel(st.member_channel(c, &who.principal, writing)?));
        }
        bad(SCOPE_ERROR)
    }

    /// The kept messages of a checked conversation (a room: its log).
    fn conv_list<'a>(st: &'a State, who: &Identity, c: &Conv) -> Option<&'a Vec<Obj>> {
        match c {
            Conv::Room { room, .. } => st.rooms.get(room),
            Conv::Channel(cid) => st.channel_msgs.get(cid),
            Conv::Dm(other) => st.dms.get(&conv(&who.principal, other)),
        }
    }

    fn conv_list_mut<'a>(st: &'a mut State, who: &Identity, c: &Conv) -> Option<&'a mut Vec<Obj>> {
        match c {
            Conv::Room { room, .. } => st.rooms.get_mut(room),
            Conv::Channel(cid) => st.channel_msgs.get_mut(cid),
            Conv::Dm(other) => st.dms.get_mut(&conv(&who.principal, other)),
        }
    }

    /// _scoped_message: where the message `id` is in a checked conversation (a room: one of its chat lines).
    fn scoped_index(st: &State, who: &Identity, c: &Conv, id: &str) -> R<usize> {
        let room = matches!(c, Conv::Room { .. });
        Self::conv_list(st, who, c)
            .and_then(|l| l.iter().position(|m| pj::text_of(m, "id") == id && (!room || pj::text_of(m, "kind") == "chat")))
            .ok_or_else(|| E::NotFound("that message is no longer kept".into()))
    }

    /// _tell_conversation: one event to everyone in a conversation: the room (`room`), every member's sessions
    /// (`channel`) or both people's sessions (`with` = the other person from each receiver's point of view).
    fn tell_conversation(st: &mut State, who: &Identity, c: &Conv, event: &Obj) {
        match c {
            Conv::Room { room, .. } => st.broadcast(room, &with(event, obj([("room", Value::from(room.clone()))])), None),
            Conv::Channel(cid) => {
                let members = channels::members_of(as_obj(st.channels.get(cid)));
                st.tell(&members, &with(event, obj([("channel", Value::from(cid.clone()))])), None);
            }
            Conv::Dm(other) => {
                // one copy for each side: `with` names the other person
                let (mut mine, mut theirs): (Option<Arc<Obj>>, Option<Arc<Obj>>) = (None, None);
                for id in st.session_ids_of_all(&[who.principal.clone(), other.clone()]) {
                    let Some(s) = st.sessions.get_mut(&id) else { continue };
                    if s.who.principal == who.principal {
                        s.put(&st.plog, mine.get_or_insert_with(|| Arc::new(with(event, obj([("with", Value::from(other.clone()))])))));
                    } else {
                        s.put(&st.plog, theirs.get_or_insert_with(|| Arc::new(with(event, obj([("with", Value::from(who.principal.clone()))])))));
                    }
                }
                st.pc_tell_archives(&who.principal, other, event);
            }
        }
    }

    /// chat_change: edit (`text`) or delete (`delete`) a room chat line or a direct message. Only the author edits;
    /// the author or a relay admin deletes. A deletion keeps the line as a tombstone (`deleted`, no text, no
    /// reactions, no quoted text). Everyone in the conversation hears one `chat_update`; a room also keeps it as a
    /// history line. Answers the changed message.
    #[allow(clippy::too_many_arguments)]
    pub fn chat_change(&self, who: &Identity, scope: &str, id: &str, text: Body, delete: bool, peer: Option<String>, session: Option<String>, with_: Option<String>, channel: Option<String>) -> R<Obj> {
        let text = if delete { String::new() } else { m::text(text, "messages")? };
        let mut st = self.st.lock();
        let r = (|| -> R<(Obj, bool)> {
            let c = Self::conversation(&st, who, scope, peer.as_deref(), session.as_deref(), with_.as_deref(), channel.as_deref(), !delete)?;
            st.ce_plain_in(&c)?;
            // FE-1p 4.4: a read-only conversation refuses edits (deleting stays allowed)
            if !delete {
                st.conv_read_only(who, &c)?;
            }
            let i = Self::scoped_index(&st, who, &c, id)?;
            let is_admin = st.admins.contains(&who.principal);
            let list = Self::conv_list_mut(&mut st, who, &c).expect("the message's conversation");
            let target = &mut list[i];
            let author = pj::s(target, if matches!(c, Conv::Room { .. }) { "principal" } else { "from" });
            if pj::truthy(target.get("deleted")) {
                if delete {
                    // already gone: nothing more to tell
                    return Ok((target.clone(), false));
                }
                return bad("that message was deleted");
            }
            if author != who.principal && !(delete && is_admin) {
                return forbidden(format!("only the person who wrote a message can {} it", if delete { "delete" } else { "edit" }));
            }
            let now = pj::now();
            let mut event = obj([("type", Value::from("chat_update")), ("scope", Value::from(scope)), ("id", Value::from(id))]);
            // PC-1: a held conversation keeps the message as it was before the delete
            let held = if delete { Some(list[i].clone()) } else { None };
            if delete {
                tombstone(list, i, now);
                event.insert("text".into(), Value::from(""));
                event.insert("deleted".into(), f(now));
            } else {
                let target = &mut list[i];
                target.insert("text".into(), Value::from(text.clone()));
                target.insert("edited".into(), f(now));
                event.insert("text".into(), Value::from(text.clone()));
                event.insert("edited".into(), f(now));
            }
            let out = list[i].clone();
            if let Some(target) = held {
                match &c {
                    Conv::Channel(cid) => st.pc_hold_deleted(&who.principal, "", Some(cid), &target),
                    Conv::Dm(other) => st.pc_hold_deleted(&who.principal, other, None, &target),
                    Conv::Room { .. } => {}
                }
            }
            event.insert("by".into(), Value::from(who.principal.clone()));
            st.dirty = true;
            if let Conv::Channel(cid) = &c {
                st.bridge_chan_changed(cid, id, delete);
            }
            if let Conv::Room { room, .. } = &c {
                let mut line: Obj = event.iter().filter(|(k, _)| k.as_str() != "type").map(|(k, v)| (k.clone(), v.clone())).collect();
                line.insert("room".into(), Value::from(room.clone()));
                line.insert("kind".into(), Value::from("chat_update"));
                line.insert("id".into(), Value::from(pj::token_hex(6)));
                line.insert("target".into(), Value::from(id));
                line.insert("name".into(), Value::from(who.name.clone()));
                line.insert("ts".into(), f(now));
                st.room_log(room, &mut line);
            }
            Self::tell_conversation(&mut st, who, &c, &event);
            Ok((out, true))
        })();
        drop(st);
        self.wake();
        let (out, changed) = r?;
        if changed {
            log_info(&format!("chat_{} scope={scope} principal={}", if delete { "delete" } else { "edit" }, who.principal));
        }
        Ok(out)
    }

    /// typing: `Name is typing`, never stored; one notice per sender and conversation every TYPING_EVERY seconds at
    /// most (`sent` false when this one was dropped).
    pub fn typing(&self, who: &Identity, scope: &str, peer: Option<String>, session: Option<String>, with_: Option<String>, channel: Option<String>) -> R<Obj> {
        let mut st = self.st.lock();
        let r = (|| -> R<Obj> {
            let c = Self::conversation(&st, who, scope, peer.as_deref(), session.as_deref(), with_.as_deref(), channel.as_deref(), true)?;
            st.conv_read_only(who, &c)?; // FE-1p 4.4
            let key = (who.principal.clone(), match &c {
                Conv::Room { room, .. } => format!("room {room}"),
                Conv::Channel(cid) => format!("channel {cid}"),
                Conv::Dm(other) => format!("dm {other}"),
            });
            let now = pj::mono();
            if let Some(last) = st.typing.get(&key) {
                if now - last < TYPING_EVERY {
                    return Ok(obj([("ok", Value::Bool(true)), ("sent", Value::Bool(false))]));
                }
            }
            if st.typing.len() > 4096 {
                st.typing.retain(|_, t| now - *t < TYPING_EVERY);
            }
            st.typing.insert(key, now);
            let event = obj([("type", Value::from("typing")), ("scope", Value::from(scope)), ("principal", Value::from(who.principal.clone())), ("name", Value::from(who.name.clone())), ("ts", f(pj::now()))]);
            match &c {
                Conv::Room { room, peer } => st.broadcast(room, &with(&event, obj([("room", Value::from(room.clone()))])), Some(peer.as_str())),
                Conv::Channel(cid) => {
                    let others: Vec<String> = channels::members_of(as_obj(st.channels.get(cid))).into_iter().filter(|p| *p != who.principal).collect();
                    st.tell(&others, &with(&event, obj([("channel", Value::from(cid.clone()))])), None);
                }
                Conv::Dm(other) if *other != who.principal => st.tell(std::slice::from_ref(other), &with(&event, obj([("with", Value::from(who.principal.clone()))])), None),
                Conv::Dm(_) => {}
            }
            Ok(obj([("ok", Value::Bool(true)), ("sent", Value::Bool(true))]))
        })();
        drop(st);
        self.wake();
        r
    }

    /// stage (`POST /v1/stage`): who presents, asks to present, has a hand up, is host, plus the host's mute and
    /// remove and live reactions. Every change is one `stage` event to the room with the whole state. Relay admins
    /// count as host in every room. Answers `{ok, stage}` (`sent` too for `react`).
    pub fn stage(&self, peer_id: &str, who: &Identity, action: Body, target: Body, up: Body, emoji: Body) -> R<Obj> {
        let action = match action {
            // SC-1c 10.13: the own-network host routes
            Some(Value::String(a)) if ownnet_calls::OWN_ACTIONS.contains(&a.as_str()) => return bad(ownnet_calls::OWN_ONLY),
            Some(Value::String(a)) if STAGE_ACTIONS.contains(&a.as_str()) => a.clone(),
            _ => return bad(format!("action must be one of {}", STAGE_ACTIONS.join(", "))),
        };
        let mut emoji_text = String::new();
        if action == "react" {
            emoji_text = pj::str_or(emoji).trim().to_string();
            if !self.pa_custom_reaction(&emoji_text)? && (emoji_text.is_empty() || pj::char_len(&emoji_text) > EMOJI_MAX) {
                return bad(format!("a reaction is one emoji (at most {EMOJI_MAX} characters)"));
            }
        }
        let up = match up {
            Some(Value::Bool(b)) => Some(*b),
            _ if action == "hand" || action == "cohost" => return bad("up must be true or false"),
            _ => None,
        };
        let mut st = self.st.lock();
        let r = (|| -> R<(Obj, String, String)> {
            st.owned(peer_id, who)?;
            if st.peers[peer_id].admission_pending {
                return forbidden(ADMISSION_FIRST);
            }
            let room = st.peers[peer_id].room.clone();
            let me = peer_id.to_string();
            let now = pj::now();
            if expire_grant(st.stage_mut(&room), now) {
                st.stage_event(&room, "expire", "", None);
            }
            // the host (and relay admins) alone name hosts and co-organizers; co-organizers have every other power
            let chief = st.stage_host(&room).as_deref() == Some(me.as_str()) || st.admins.contains(&who.principal);
            // SC-1c 10.9: the acting host has every host power but `make_host` and `cohost`
            let acting = st.stages.get(&room).and_then(|s| s.get("acting_host")).and_then(Value::as_str) == Some(me.as_str());
            let host = chief || acting || st.pa_hosts(&room, &me);
            let mut other: Option<String> = None;
            if let Some(t) = target.filter(|t| !t.is_null() && t.as_str() != Some("")) {
                let id = pj::py_str(t);
                match st.peers.get(&id) {
                    Some(o) if o.room == room && !o.admission_pending => other = Some(id),
                    _ => return Err(E::NotFound("that person is not in this call".into())),
                }
            }
            if matches!(action.as_str(), "grant" | "deny" | "make_host" | "mute" | "remove" | "cohost") && other.is_none() {
                return bad(format!("say whom to {} (target)", action.replace('_', " ")));
            }
            let other_principal = other.as_ref().map(|o| st.peers[o.as_str()].who.principal.clone()).unwrap_or_default();
            let stage = st.stage_mut(&room).clone();
            let presenter = stage.get("presenter").filter(|v| v.is_object()).cloned();
            let presenting = presenter.as_ref().map(|p| entry_peer(p) == me).unwrap_or(false);
            let in_list = |key: &str, id: &str| stage.get(key).and_then(Value::as_array).map(|l| l.iter().any(|e| entry_peer(e) == id)).unwrap_or(false);
            let mut changed = true;
            let mut out = obj([("ok", Value::Bool(true))]);
            match action.as_str() {
                "present" => {
                    let grant = stage.get("grant").filter(|v| v.is_object()).cloned();
                    if presenting {
                        changed = false;
                    } else if !host && !grant.as_ref().map(|g| entry_peer(g) == me).unwrap_or(false) {
                        if let Some(p) = &presenter {
                            return Err(E::Conflict(format!("{} is presenting. Ask to present.", pj::s(p.as_object().expect("an entry"), "name"))));
                        }
                        if let Some(g) = &grant {
                            let name = st.peers.get(entry_peer(g)).map(|p| p.who.name.clone()).unwrap_or_else(|| "Someone".into());
                            return Err(E::Conflict(format!("{name} was asked to present. Ask to present.")));
                        }
                    }
                    if changed {
                        let entry = st.stage_entry(&me, "since", now);
                        let s = st.stage_mut(&room);
                        s.insert("presenter".into(), entry);
                        s.insert("grant".into(), Value::Null);
                        list_mut(s, "requests").retain(|r| entry_peer(r) != me);
                    }
                }
                "stop" => {
                    let subject = other.clone().unwrap_or_else(|| me.clone());
                    if subject != me && !host {
                        return forbidden("only the presenter or the host can stop a presentation");
                    }
                    if presenter.as_ref().map(|p| entry_peer(p) == subject).unwrap_or(false) {
                        st.stage_mut(&room).insert("presenter".into(), Value::Null);
                    } else {
                        changed = false;
                    }
                }
                "request" => {
                    if presenting {
                        return bad("you are presenting already");
                    }
                    if in_list("requests", &me) {
                        changed = false;
                    } else {
                        let entry = st.stage_entry(&me, "ts", now);
                        list_mut(st.stage_mut(&room), "requests").push(entry);
                    }
                }
                "cancel" => {
                    let list = list_mut(st.stage_mut(&room), "requests");
                    let before = list.len();
                    list.retain(|r| entry_peer(r) != me);
                    changed = list.len() != before;
                }
                "grant" | "deny" => {
                    if !(host || presenting) {
                        return forbidden("only the presenter or the host can do that");
                    }
                    let target = other.clone().expect("a target");
                    let s = st.stage_mut(&room);
                    let list = list_mut(s, "requests");
                    let before = list.len();
                    list.retain(|r| entry_peer(r) != target);
                    if list.len() == before {
                        return Err(E::NotFound("that person has not asked to present".into()));
                    }
                    if action == "grant" {
                        s.insert("presenter".into(), Value::Null);
                        s.insert("grant".into(), Value::Object(obj([("peer", Value::from(target)), ("until", f(now + GRANT_TTL))])));
                    }
                }
                "hand" => {
                    let up = up.unwrap_or(false);
                    let subject = other.clone().unwrap_or_else(|| me.clone());
                    if subject != me {
                        if !host {
                            return forbidden("only the host can lower someone else's hand");
                        }
                        if up {
                            return bad("only the person can raise their own hand");
                        }
                    }
                    let raised = in_list("hands", &subject);
                    if up && !raised {
                        let entry = st.stage_entry(&subject, "ts", now);
                        list_mut(st.stage_mut(&room), "hands").push(entry);
                    } else if !up && raised {
                        list_mut(st.stage_mut(&room), "hands").retain(|h| entry_peer(h) != subject);
                    } else {
                        changed = false;
                    }
                }
                "make_host" => {
                    if !chief {
                        return forbidden(NOT_HOST);
                    }
                    let target = other.clone().expect("a target");
                    if st.peers[target.as_str()].who.guest {
                        return forbidden("a guest cannot be a host");
                    }
                    changed = st.stage_host(&room).as_deref() != Some(target.as_str());
                    st.stage_mut(&room).insert("host".into(), Value::from(target));
                }
                "mute" | "remove" => {
                    if !host {
                        return forbidden(NOT_HOST);
                    }
                    let target = other.clone().expect("a target");
                    if target == me {
                        return bad("choose someone else");
                    }
                    changed = false;
                    let kind = if action == "mute" { "host_mute" } else { "removed" };
                    st.push_peer(&target, obj([("type", Value::from(kind)), ("by", Value::from(who.principal.clone())), ("name", Value::from(who.name.clone()))]));
                    if action == "remove" {
                        // its next poll still hears `removed` after the seat is gone
                        let t = &st.peers[target.as_str()];
                        let moved = Moved { principal: t.who.principal.clone(), event: t.events.back().map(Queued::answer).unwrap_or_default(), at: pj::mono() };
                        st.moved.insert(target.clone(), moved);
                        st.drop_peer(&target, "removed", true, true, &who.principal);
                    }
                }
                "spotlight" => {
                    // everyone sees this person large ("" or no target: nobody)
                    if !host {
                        return forbidden(NOT_HOST);
                    }
                    let next = other.clone().unwrap_or_default();
                    changed = stage.get("spotlight").and_then(Value::as_str).unwrap_or_default() != next;
                    st.stage_mut(&room).insert("spotlight".into(), Value::from(next));
                }
                "cohost" => {
                    if !chief {
                        return forbidden(NOT_HOST);
                    }
                    let target = other.clone().expect("a target");
                    let t = &st.peers[target.as_str()].who;
                    if t.guest {
                        return forbidden(parity::NOT_COHOST_GUEST);
                    }
                    let principal = Value::from(t.principal.clone());
                    let list = list_mut(st.stage_mut(&room), "cohosts");
                    let named = list.contains(&principal);
                    if up == Some(true) && !named {
                        if list.len() >= parity::COHOSTS_MAX {
                            return bad(parity::COHOSTS_FULL);
                        }
                        list.push(principal);
                    } else if up == Some(false) && named {
                        list.retain(|c| *c != principal);
                    } else {
                        changed = false;
                    }
                }
                _ => {
                    // react: no state, a live reaction over the sender's tile
                    changed = false;
                    let mono = pj::mono();
                    let p = st.peers.get_mut(peer_id).expect("owned");
                    let sent = mono - p.react_at >= CALL_REACT_EVERY;
                    out.insert("sent".into(), Value::Bool(sent));
                    if sent {
                        p.react_at = mono;
                        let event = obj([
                            ("type", Value::from("call_react")),
                            ("peer", Value::from(me.clone())),
                            ("name", Value::from(who.name.clone())),
                            ("principal", Value::from(who.principal.clone())),
                            ("emoji", Value::from(emoji_text.clone())),
                            ("ts", f(now)),
                        ]);
                        st.broadcast(&room, &event, None);
                    }
                }
            }
            if changed {
                st.stage_event(&room, &action, &who.principal, None);
            }
            out.insert("stage".into(), st.stage_view_ext(&room));
            Ok((out, room, other_principal))
        })();
        drop(st);
        self.wake();
        let (out, room, target) = r?;
        if action != "react" {
            log_info(&format!("stage room={room} principal={} action={action} target={}", who.principal, kv(&target)));
        }
        Ok(out)
    }

    pub fn caption(&self, peer_id: &str, who: &Identity, text: &str, cseq_v: Body, age_v: Body, dur_v: Body) -> R<Obj> {
        let input = CaptionLine {
            cseq: cseq(cseq_v)?,
            age: ms(age_v, "age_ms", AGE_MS_MAX)?,
            dur: ms(dur_v, "dur_ms", DUR_MS_MAX)?,
            text: text.to_string(),
            retry_id: None,
        };
        let mut st = self.st.lock();
        st.media_peer(peer_id, who)?;
        st.sfu_caption_check(peer_id, std::iter::once(text))?;
        let room = st.peers[peer_id].room.clone();
        let late = input.age.is_some_and(|age| age > CAPTION_LATE_MS);
        let (line, repeat) = Self::caption_line(&mut st, peer_id, who, &room, input, None, None)?;
        drop(st);
        self.wake();
        Self::caption_logged(&room, who, &line, repeat, late);
        Ok(Arc::unwrap_or_clone(line))
    }

    /// `for_`: the seat whose speech the caller captions (WA-1 section 5.2), only from its assigned captioner.
    pub fn captions(&self, peer_id: &str, who: &Identity, lines: Body, weak: Option<bool>, sent_ms: Body, for_: Body) -> R<Obj> {
        let Some(Value::Array(lines)) = lines else { return bad("lines must be a list") };
        if lines.is_empty() || lines.len() > CAPTIONS_BATCH_MAX {
            return bad(format!("send 1 to {CAPTIONS_BATCH_MAX} lines at a time"));
        }
        let sent = pj::as_num(sent_ms);
        let checked: Vec<_> = lines.iter().map(|item| {
            CaptionLine::parse(item).map_err(|e| {
                let c = pj::as_int(item.get("cseq")).map(Value::from).unwrap_or(Value::Null);
                Value::Object(obj([("cseq", c), ("refused", Value::from(e.message()))]))
            })
        }).collect();
        let origin = if checked.iter().flatten().any(|l| l.retry_id.is_some()) { caption_origin(who, for_) } else { None };
        let mut replies = Vec::with_capacity(lines.len());
        let mut st = self.st.lock();
        st.media_peer(peer_id, who)?;
        let target = match for_ {
            Some(t) => Some(st.wa_caption_for(peer_id, t)?),
            None => None,
        };
        // Even a line with invalid metadata must pass the ciphertext check before storing any of its batch.
        st.sfu_caption_check(peer_id, lines.iter().filter_map(Value::as_object).map(|o| match o.get("text") {
            Some(Value::String(t)) => std::borrow::Cow::Borrowed(t.as_str()),
            v => std::borrow::Cow::Owned(pj::str_or(v)),
        }).filter(|t| !t.trim().is_empty()))?;
        let room = st.peers[peer_id].room.clone();
        if origin.is_some() {
            st.stays.get_mut(&room).expect("the stay").receipts.expire(pj::mono());
        }
        st.report_weak(peer_id, weak);
        let mut transit = 0i64;
        if let Some(sent) = sent {
            let p = st.peers.get_mut(peer_id).expect("owned");
            let gap = pj::now() * 1000.0 - sent;
            if p.clock_gap.map(|g| gap < g).unwrap_or(true) {
                p.clock_gap = Some(gap);
            }
            transit = (gap - p.clock_gap.unwrap_or(gap)).clamp(0.0, AGE_MS_MAX as f64) as i64;
        }
        for input in checked {
            let mut input = match input {
                Err(refused) => {
                    replies.push(Err(refused));
                    continue;
                }
                Ok(input) => input,
            };
            input.age = input.age.map(|age| age.saturating_add(transit).min(AGE_MS_MAX));
            let late = input.age.is_some_and(|age| age > CAPTION_LATE_MS);
            match Self::caption_line(&mut st, peer_id, who, &room, input, origin, target.as_deref()) {
                Ok((line, repeat)) => replies.push(Ok((line, repeat, late))),
                Err(e) => {
                    // A late joiner's refusal ends the batch, after any weak report it carried.
                    drop(st);
                    self.wake();
                    return Err(e);
                }
            }
        }
        drop(st);
        self.wake();
        let out = replies.into_iter().map(|answer| match answer {
            Ok((line, repeat, late)) => {
                Self::caption_logged(&room, who, &line, repeat, late);
                Value::Object(Arc::unwrap_or_clone(line))
            }
            Err(refused) => refused,
        }).collect();
        Ok(obj([("lines", Value::Array(out))]))
    }

    /// `target`: the seat whose speech the captioner `peer_id` captions (WA-1 5.2): the line is that seat's, with
    /// `peer` (the target) and `by` (the captioner).
    fn caption_line(st: &mut State, peer_id: &str, who: &Identity, room: &str, input: CaptionLine, origin: Option<[u8; 32]>, target: Option<&str>) -> R<(Arc<Obj>, bool)> {
        if st.peers[peer_id].admission_pending {
            return forbidden(ADMISSION_FIRST);
        }
        let CaptionLine { text, cseq, age, dur, retry_id } = input;
        let retry = origin.zip(retry_id);
        let stored = match retry {
            Some(key) => st.stays[room].receipts.lines.get(&key),
            None => cseq.and_then(|c| st.peers[peer_id].captions.get(&c)),
        };
        if let Some(stored) = stored {
            return Ok((Arc::clone(stored), true));
        }
        let speaker = target.and_then(|t| st.peers.get(t)).map(|p| (p.peer_id.clone(), p.who.name.clone(), p.who.principal.clone()));
        let (from, name, principal) = speaker.unwrap_or_else(|| (peer_id.to_string(), who.name.clone(), who.principal.clone()));
        let mut line = obj([
            ("type", Value::from("caption")),
            ("kind", Value::from("caption")),
            ("id", Value::from(pj::token_hex(6))),
            ("from", Value::from(from.clone())),
            ("name", Value::from(name)),
            ("principal", Value::from(principal)),
            ("text", Value::from(text)),
            ("ts", f(pj::now())),
        ]);
        if target.is_some() {
            line.insert("peer".into(), Value::from(from));
            line.insert("by".into(), Value::from(peer_id));
            line.insert("by_name".into(), Value::from(who.name.clone()));
        }
        if let Some(c) = cseq {
            line.insert("cseq".into(), Value::from(c));
        }
        if let Some(a) = age {
            line.insert("age_ms".into(), Value::from(a));
            if a > CAPTION_LATE_MS {
                line.insert("late".into(), Value::Bool(true));
            }
        }
        if let Some(d) = dur {
            line.insert("dur_ms".into(), Value::from(d));
        }
        st.room_log(room, &mut line);
        let line = Arc::new(line);
        st.broadcast_with(room, &line, Some(peer_id), Some(Arc::clone(&line)));
        let p = st.peers.get_mut(peer_id).expect("owned");
        p.tally.caption(&line);
        if let Some(key) = retry {
            st.stays.get_mut(room).expect("the stay").receipts.remember(key, Arc::clone(&line), pj::mono());
        } else if let Some(c) = cseq {
            p.captions.insert(c, Arc::clone(&line));
            while p.captions.len() > CSEQ_KEEP {
                p.captions.shift_remove_index(0);
            }
        }
        Ok((line, false))
    }

    fn caption_logged(room: &str, who: &Identity, line: &Obj, repeat: bool, late: bool) {
        // A retry may now be late even if the original line was on time. Its receipt stays unchanged.
        lock::MEDIA.caption(repeat, late || pj::truthy(line.get("late")));
        if repeat {
            log_info(&format!("caption room={room} principal={} cseq={} repeat", who.principal, pj::as_int(line.get("cseq")).unwrap_or(0)));
            return;
        }
        log_info(&format!(
            "caption room={room} principal={} chars={} cseq={} age_ms={}{}",
            who.principal,
            pj::char_len(line["text"].as_str().expect("caption text")),
            kv_of(line.get("cseq")),
            kv_of(line.get("age_ms")),
            if pj::truthy(line.get("late")) { " late" } else { "" }
        ));
    }

    pub fn leave(&self, peer_id: &str, who: &Identity) -> R<()> {
        let mut st = self.st.lock();
        st.owned(peer_id, who)?;
        st.drop_peer(peer_id, "left", true, true, "");
        drop(st);
        self.wake();
        Ok(())
    }

    /// `POST /v1/recording/policy`: permission, ownership and the room's recorders and open requests.
    pub fn recording_policy(&self, peer_id: &str, who: &Identity) -> R<Obj> {
        let st = self.st.lock();
        st.recording_peer(peer_id, who)?;
        Ok(st.recording_policy(peer_id, who))
    }

    /// `POST /v1/recording`: capture is authorized only after the recorder acknowledged the policy and every
    /// participant actually consented; until then the answer is a pending request, never permission.
    /// `acknowledged` and `paused` default to false when absent.
    pub fn recording(&self, peer_id: &str, who: &Identity, on: Body, acknowledged: Body, paused: Body) -> R<Obj> {
        let flag = |v: Option<&Value>| match v {
            None => Some(false),
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => None,
        };
        let (Some(Value::Bool(on)), Some(acknowledged), Some(paused)) = (on, flag(acknowledged), flag(paused)) else {
            return bad("on, acknowledged and paused must be true or false");
        };
        let on = *on;
        let mut st = self.st.lock();
        st.recording_peer(peer_id, who)?;
        let out = Self::recording_locked(&mut st, peer_id, who, on, acknowledged, paused);
        drop(st);
        self.wake();
        out
    }

    fn recording_locked(st: &mut State, peer_id: &str, who: &Identity, on: bool, acknowledged: bool, paused: bool) -> R<Obj> {
        let p = &st.peers[peer_id];
        if !on {
            let request = p.recording_request.get("request").cloned().unwrap_or(Value::Null);
            if p.recording || !p.recording_request.is_empty() {
                st.set_recording(peer_id, false, false);
            }
            return Ok(obj([("ok", Value::Bool(true)), ("on", Value::Bool(false)), ("paused", Value::Bool(false)), ("request", request)]));
        }
        let policy = st.recording_policy(peer_id, who);
        if policy.get("allowed") != Some(&Value::Bool(true)) {
            return forbidden("recording is not permitted");
        }
        let room = st.peers[peer_id].room.clone();
        if st.peers[peer_id].recording_request.is_empty() {
            if st.wa_any_rule(&room, "record", "refuse") {
                return Err(E::Conflict(wa::RECORD_REFUSED.into())); // WA-1 section 3.3
            }
            if !acknowledged {
                return forbidden("acknowledge the recording policy before requesting consent");
            }
            if paused {
                return bad("start recording before pausing");
            }
            let request = obj([
                ("request", Value::from(pj::token_urlsafe(18))),
                ("peer", Value::from(peer_id)),
                ("name", Value::from(who.name.clone())),
                ("principal", Value::from(who.principal.clone())),
                ("owner", policy.get("owner").cloned().unwrap_or(Value::Null)),
                ("notice", policy.get("notice").cloned().unwrap_or(Value::Null)),
                ("policy_acknowledged", Value::Bool(true)),
            ]);
            let p = st.peers.get_mut(peer_id).expect("recording peer");
            p.recording_request = request.clone();
            p.recording_replies.clear();
            p.recording_replies.insert(peer_id.to_string(), true);
            st.broadcast(&room, &with(&request, obj([("type", Value::from("recording_request"))])), None);
        }
        let p = &st.peers[peer_id];
        let participants: Vec<&Peer> = st.peers.values().filter(|r| r.room == room && !r.admission_pending).collect();
        let waiting: Vec<Value> = participants.iter().filter(|r| !p.recording_replies.contains_key(&r.peer_id)).map(|r| Value::Object(r.public())).collect();
        let denied: Vec<Value> = participants.iter().filter(|r| p.recording_replies.get(&r.peer_id) == Some(&false)).map(|r| Value::Object(r.public())).collect();
        if !waiting.is_empty() || !denied.is_empty() {
            return Ok(with(
                &p.recording_request,
                obj([("ok", Value::Bool(false)), ("pending", Value::Bool(true)), ("waiting", Value::Array(waiting)), ("denied", Value::Array(denied)), ("on", Value::Bool(false))]),
            ));
        }
        if !p.recording || p.recording_paused != paused {
            st.set_recording(peer_id, true, paused);
        }
        Ok(with(
            &st.peers[peer_id].recording_request,
            obj([("ok", Value::Bool(true)), ("on", Value::Bool(true)), ("paused", Value::Bool(paused)), ("participant_consent_complete", Value::Bool(true))]),
        ))
    }

    /// `POST /v1/recording/consent`: a participant's own answer to one recorder's request. A refusal stops an active
    /// recording (unless the one refusing is still waiting to be admitted); an acceptance may admit a late joiner.
    pub fn recording_consent(&self, peer_id: &str, who: &Identity, request: &str, accepted: Body) -> R<Obj> {
        let Some(Value::Bool(accepted)) = accepted else { return bad("accepted must be true or false") };
        let accepted = *accepted;
        let mut st = self.st.lock();
        st.recording_peer(peer_id, who)?;
        let room = st.peers[peer_id].room.clone();
        let Some(recorder) = st.peers.values().find(|r| r.room == room && r.recording_request.get("request").and_then(Value::as_str) == Some(request)).map(|r| r.peer_id.clone()) else {
            return Err(E::Gone("that recording request has ended".into()));
        };
        if recorder == peer_id {
            return bad("recorder policy acknowledgement is not participant consent");
        }
        st.peers.get_mut(&recorder).expect("recorder").recording_replies.insert(peer_id.to_string(), accepted);
        st.broadcast(&room, &obj([("type", Value::from("recording_consent")), ("request", Value::from(request)), ("peer", Value::from(peer_id)), ("accepted", Value::Bool(accepted))]), None);
        if !accepted && st.peers[&recorder].recording && !st.peers[peer_id].admission_pending {
            st.set_recording(&recorder, false, false);
        }
        st.admit_waiting(&room);
        let pending = st.peers[peer_id].admission_pending;
        let members: Vec<Value> = if pending { Vec::new() } else { st.members(&room).into_iter().filter(|m| m.get("peer").and_then(Value::as_str) != Some(peer_id)).collect() };
        drop(st);
        self.wake();
        Ok(obj([("ok", Value::Bool(true)), ("accepted", Value::Bool(accepted)), ("admission_pending", Value::Bool(pending)), ("members", Value::Array(members))]))
    }

    pub fn room_options(&self, peer_id: &str, who: &Identity, late: Body) -> R<Obj> {
        let Some(Value::Bool(late)) = late else { return bad("late_history must be true or false") };
        let late = *late;
        let mut st = self.st.lock();
        st.owned(peer_id, who)?;
        let room = st.peers[peer_id].room.clone();
        if st.peers[peer_id].admission_pending {
            return forbidden(ADMISSION_FIRST);
        }
        let changed = st.stays[&room].late_history != late;
        let attendance = Value::Bool(st.pa_attendance_on());
        if changed {
            if let Some(stay) = st.stays.get_mut(&room) {
                stay.late_history = late;
            }
            st.broadcast(
                &room,
                &obj([
                    ("type", Value::from("room_options")),
                    ("late_history", Value::Bool(late)),
                    ("attendance", attendance.clone()),
                    ("by", Value::from(who.name.clone())),
                    ("principal", Value::from(who.principal.clone())),
                    ("peer", Value::from(peer_id)),
                ]),
                None,
            );
        }
        drop(st);
        self.wake();
        if changed {
            log_info(&format!("options room={room} principal={} late_history={}", who.principal, if late { "on" } else { "off" }));
        }
        Ok(obj([("ok", Value::Bool(true)), ("options", Value::Object(obj([("late_history", Value::Bool(late)), ("attendance", attendance)])))]))
    }

    pub fn room_captions(&self, peer_id: &str, who: &Identity, after: &str, limit: &str) -> R<Obj> {
        let whole = |s: &str| m::py_int(s).map_err(|_| E::Bad("after and limit must be whole numbers".into()));
        let after = whole(after)?;
        let limit = whole(limit)?.clamp(1, m::CAPTIONS_LIMIT_MAX) as usize;
        let st = self.st.lock();
        st.media_peer(peer_id, who)?;
        let p = &st.peers[peer_id];
        if p.admission_pending {
            return forbidden(ADMISSION_FIRST);
        }
        let stay = &st.stays[&p.room];
        let window = &stay.seen[&who.principal];
        // The wall clock limits age but cannot order two events in the same tick.
        // Late history never overrides an admission or device handoff boundary.
        let (start, floor) = if stay.late_history { (stay.start, stay.start_rseq) } else { (window.since, window.joined_rseq) };
        let after = after.max(window.floor).max(floor);
        let start = start.max(pj::now() - CATCHUP_WINDOW);
        let current = st.rseq(&p.room);
        let history = st.rooms.get(&p.room).map(Vec::as_slice).unwrap_or_default();
        // Only chat and captions advance rseq. Start at the expected offset and
        // walk back over intervening membership records. A pruned first sequence
        // cannot justify skipping anything, so keep the original scan in that case.
        let unread = current.saturating_sub(after);
        let candidates = if unread <= 0 {
            &history[..0]
        } else if unread < history.len() as i64 {
            let offset = history.len() - unread as usize;
            let first = history[..=offset].iter().rposition(|line| pj::as_int(line.get("rseq")) == Some(after + 1));
            &history[first.unwrap_or(0)..]
        } else {
            history
        };
        let lines: Vec<Value> = candidates
            .iter()
            .filter(|l| matches!(l.get("kind").and_then(Value::as_str), Some("chat" | "caption")) && pj::as_int(l.get("rseq")).map(|r| r > after).unwrap_or(false) && pj::num(l, "ts") >= start)
            .take(limit)
            .map(|l| Value::Object(l.clone()))
            .collect();
        Ok(obj([("lines", Value::Array(lines)), ("rseq", Value::from(current))]))
    }

    fn windows(st: &State, room: &str, principal: &str) -> Vec<(f64, f64)> {
        let left = as_obj(st.left.get(principal)).and_then(|o| pj::as_num(o.get(room)));
        let mut opened: IndexMap<String, f64> = IndexMap::new();
        let mut out = Vec::new();
        for line in st.rooms.get(room).map(|l| l.as_slice()).unwrap_or_default() {
            if pj::text_of(line, "principal") != principal {
                continue;
            }
            let peer = pj::dumps(line.get("peer").unwrap_or(&Value::Null));
            match pj::text_of(line, "kind").as_str() {
                "join" => {
                    opened.insert(peer, pj::num(line, "ts"));
                }
                "leave" => out.push((opened.shift_remove(&peer).unwrap_or(f64::NEG_INFINITY), pj::num(line, "ts"))),
                _ => {}
            }
        }
        if let Some(l) = left {
            out.extend(opened.values().filter(|s| l >= **s).map(|s| (*s, l)));
        }
        out
    }

    pub fn room_history(&self, room: &Value, who: &Identity, since: &Value, limit: i64) -> R<Obj> {
        let room = m::room_name(Some(room))?;
        let since = m::number(Some(since), "since")?;
        let limit = limit.clamp(1, ROOM_LOG_KEEP as i64) as usize;
        let st = self.st.lock();
        if st.peers.values().any(|p| p.room == room && p.who.principal == who.principal && p.admission_pending) {
            return forbidden(ADMISSION_FIRST);
        }
        let current = st.peers.values().any(|p| p.room == room && p.who.principal == who.principal);
        if !current && !as_obj(st.left.get(&who.principal)).is_some_and(|o| o.contains_key(&room)) {
            return forbidden("you are not in that room");
        }
        // Scan backward from each departure, including both endpoints. A trimmed join
        // covers the retained prefix; an unmatched join alone grants nothing.
        let mut visits = HashSet::new();
        let mut lines = Vec::new();
        for row in st.rooms.get(&room).into_iter().flatten().rev() {
            let mut visible = current || !visits.is_empty();
            if !current && row.get("principal").and_then(Value::as_str) == Some(who.principal.as_str()) {
                if let Some(peer) = row.get("peer").and_then(Value::as_str).filter(|p| !p.is_empty()) {
                    match row.get("kind").and_then(Value::as_str) {
                        Some("leave") => { visits.insert(peer); visible = true; }
                        Some("join") => { visits.remove(peer); }
                        _ => {}
                    }
                }
            }
            if visible && pj::num(row, "ts") > since {
                lines.push(Value::Object(row.clone()));
                if lines.len() == limit { break; }
            }
        }
        lines.reverse();
        Ok(obj([("lines", Value::Array(lines))]))
    }

    // ── presence ─────────────────────────────────────────────────────────────────────────────────────────────

    #[cfg(test)]
    pub fn hello(&self, who: &Identity, address: &str, client: &Obj) -> R<Obj> {
        self.hello_active(who, address, client, true)
    }

    /// hello with PR-1 1.1's `active` (false: the app opens its session while not on screen).
    #[cfg(test)]
    pub fn hello_active(&self, who: &Identity, address: &str, client: &Obj, active: bool) -> R<Obj> {
        self.hello_resume(who, address, client, active, "")
    }

    /// `hello_open` as a value.
    #[cfg(test)]
    pub fn hello_resume(&self, who: &Identity, address: &str, client: &Obj, active: bool, resume: &str) -> R<Obj> {
        self.hello_open(who, address, client, active, resume, "").map(|h| h.value())
    }

    /// hello with CD-1's `resume`: the session id this device held before; a live one of this principal and device is
    /// exempt from copy detection, is replaced, and its peers move to the new session. SC-1a: the answer's `people`
    /// and `online` come from the shared snapshot (meet_fanout.rs) and are written as text when it is sent;
    /// `people_since` (a `people_version` this device holds, "" for none) answers only the people and online rows
    /// that changed since, with `people_delta: true`; a version of another relay process or organization, or one
    /// ahead of this relay, gets the whole lists. Every answer carries `people_version`.
    pub fn hello_open(&self, who: &Identity, address: &str, client: &Obj, active: bool, resume: &str, people_since: &str) -> R<Hello> {
        if who.seed {
            return forbidden(m::FINISH_SETUP);
        }
        if who.connector {
            return forbidden(bridge::ROUTES_ONLY);
        }
        if who.is_service() && who.kind != "captioner" {
            // WA-1 5.3: the captioner's session is its inbox (caption_request)
            return forbidden(pc::routes_only(&who.kind));
        }
        let client = m::client(Some(&Value::Object(client.clone())));
        let mut st = self.st.lock();
        // First use of the issued leaf over mTLS retires its receipt. Flush before replacing
        // sessions or announcing presence, including on a retry of a failed retirement.
        if who.own_device() && !who.cert_pem.is_empty() {
            let ack = st.enrollments.iter().find_map(|(serial, value)| {
                let row = value.as_object()?;
                (row.contains_key("delivery_hash")
                    && row.get("state").and_then(Value::as_str) == Some("signed")
                    && row.get("device").and_then(Value::as_str) == Some(who.device.as_str())
                    && row.get("principal").and_then(Value::as_str) == Some(who.principal.as_str())
                    && row.get("cert_pem").and_then(Value::as_str).is_some_and(|pem| same_leaf(pem, &who.cert_pem)))
                    .then(|| serial.clone())
            });
            if let Some(serial) = ack {
                self.delivery_storage()?;
                st.check_copy(who, address, resume)?;
                let now = pj::now();
                if self.cluster().is_some() {
                    // No key, certificate or receipt survives retirement. Only a
                    // crash-recovery marker waits for the companion checkpoint.
                    st.enrollments.insert(serial.clone(), serde_json::json!({"state":"installed", "installed_serial":who.serial, "ts":now}));
                } else {
                    st.enrollments.shift_remove(&serial);
                }
                st.consumed_seeds.insert(serial, f(now));
                st.delivery_revision += 1;
                let revision = st.delivery_revision;
                st.pending_installs.insert(who.serial.clone(), revision);
                st.dirty = true;
            }
            if st.pending_installs.contains_key(&who.serial) {
                drop(st);
                self.sync_delivery()?;
                st = self.st.lock();
            }
        }
        let r = (|| -> R<(Hello, String)> {
            st.check_copy(who, address, resume)?;
            let resumed = st.proven_session(who, resume);
            let before = st.pstate(&who.principal);
            if who.own_device() {
                let old: Vec<String> = st.sessions_of(&who.principal).filter(|s| s.who.device == who.device).map(|s| s.session_id.clone()).collect();
                for id in old {
                    st.end_session(&id, "replaced", false);
                }
            }
            st.seen(who);
            let session = Session::open(who, address, client.clone(), active, fanout::NEVER);
            let sid = session.session_id.clone();
            st.add_session(session);
            if !resumed.is_empty() {
                for p in st.peers.values_mut().filter(|p| p.session == resumed) {
                    p.session = sid.clone();
                }
            }
            let mark = st.plog.end();
            st.announce(who, &before);
            // the people lists as of the snapshot (made now, or shared from the last PEOPLE_FRESH seconds); the session
            // hears every presence change after it, its own announcement included
            let snap = (!who.is_service()).then(|| st.people_snapshot());
            if let (Some(s), Some(open)) = (&snap, st.sessions.get(&sid)) {
                open.mailbox.set_presence_at(mark.min(s.log_at()));
            }
            let now = pj::now();
            let invites: Vec<Value> = st.invites.get(&who.principal).map(|l| l.iter().filter(|i| pj::num(i, "ts") > now - INVITE_TTL && hears_invite(&client, i)).map(|i| Value::Object(i.clone())).collect()).unwrap_or_default();
            let renewed = st.renewed.get(&m::key(&who.principal, &who.device)).cloned().unwrap_or(Value::Null);
            let admin = st.admins.contains(&who.principal);
            let mut you = obj([
                ("principal", Value::from(who.principal.clone())),
                ("name", Value::from(who.name.clone())),
                ("device", Value::from(who.device.clone())),
                ("device_label", Value::from(who.device_label.clone())),
                ("seed", Value::Bool(who.seed)),
            ]);
            if let Some(card) = st.contact_card(&who.principal, &who.principal) {
                you.insert("card".into(), card);
            }
            if let Some(sha) = st.photo_of(&who.principal) {
                you.insert("photo".into(), Value::from(sha));
            }
            let mut reply = obj([
                ("session", Value::from(sid.clone())),
                ("you", Value::Object(you)),
                ("admin", Value::Bool(admin)),
                ("alerts", Value::Array(if admin { st.alerts.iter().cloned().map(Value::Object).collect() } else { Vec::new() })),
                // written from the snapshot when the answer is sent (Hello::text)
                ("online", Value::Null),
                ("people", Value::Null),
                ("invites", Value::Array(invites)),
                ("renewed", renewed),
                ("unread", Value::Object(st.unread(&who.principal))),
                ("attendance", Value::Bool(st.pa_attendance_on())),
                ("push", Value::Bool(st.pu_on())),
            ]);
            // NT-1: push_voip, notify_previews and the invitations settled in the last 2 hours
            reply.extend(st.nt_hello(&who.principal));
            reply.extend(st.ce_hello());
            reply.extend(st.pc_hello());
            if who.kind == "captioner" {
                reply = obj([("session", reply["session"].clone()), ("you", reply["you"].clone())]);
            }
            // meet_contact.rs: the viewer's organization decides whose cards it sees
            let org = st.effective_org_id(&who.principal);
            let lists = snap.filter(|_| reply.contains_key("people")).map(|s| {
                let since = st.people.since(&s, &org, people_since);
                reply.insert("people_version".into(), Value::from(st.people.version_for(&s, &org)));
                if since.is_some() {
                    reply.insert("people_delta".into(), Value::Bool(true));
                }
                (s, who.principal.clone(), org, now, since)
            });
            Ok((Hello::new(reply, lists), sid))
        })();
        drop(st);
        self.wake();
        let (reply, sid) = r?;
        log_info(&format!(
            "hello principal={} session={sid} device={} device_label={} app={} version={} platform={}",
            who.principal,
            kv(&who.device),
            kv(&who.device_label),
            kv_of(client.get("app")),
            kv_of(client.get("version")),
            kv_of(client.get("platform"))
        ));
        Ok(reply)
    }

    pub fn inbox(&self, session: &str, who: &Identity, after: i64, wait: f64) -> R<Obj> {
        self.inbox_poll(session, who, after, wait).map(|p| p.value())
    }

    /// `inbox` as the route answers it (`Polled::text`).
    /// SC-1a round 2: the session is found in the mailboxes' index and its poll waits and answers on its own mailbox
    /// (meet_fanout.rs `Mailbox::poll`), never taking the hub's lock: a message or the presence ticker rings it, and
    /// it answers without waiting behind every other request.
    pub fn inbox_poll(&self, session: &str, who: &Identity, after: i64, wait: f64) -> R<Polled> {
        let gone = || E::Gone(NOT_CONNECTED.into());
        let mailbox = self.mailboxes.get(session).ok_or_else(gone)?;
        if !who.is_console() && mailbox.principal != who.principal {
            return forbidden("that session belongs to someone else");
        }
        let every = self.mailboxes.presence_every();
        let out = mailbox.poll(&self.plog, after, wait, every, self.mailboxes.clock(), &self.stop).ok_or_else(gone)?;
        // Test the merged sequence, not the inbox alone: presence ranges interleave with direct events.
        // Apps and archives remove messages explicitly by ack and can legitimately ask from zero again.
        if !matches!(who.kind.as_str(), "app" | "archive") && out.last().is_some_and(|q| q.seq - after.max(0) > out.len() as i64) {
            lock::MEDIA.inbox_resyncs.fetch_add(1, Ordering::Relaxed);
            return Err(gone());
        }
        Ok(Polled(Found::Queued(out), Obj::new()))
    }

    pub fn bye(&self, session: &str, who: &Identity) -> R<Obj> {
        let mut st = self.st.lock();
        st.session(session, who)?;
        st.end_session(session, "bye", true);
        drop(st);
        self.wake();
        Ok(obj([("ok", Value::Bool(true))]))
    }

    /// PR-1 1.1 `POST /v1/activity {session, active}`: whether the person is using this device. `{ok, presence,
    /// mobile}` (the caller's own); every session hears a `presence` event when that changed the person's state.
    pub fn activity(&self, session: &str, who: &Identity, active: Body) -> R<Obj> {
        let mut st = self.st.lock();
        st.session(session, who)?;
        let active = parse_active(active, None)?;
        let before = st.pstate(&who.principal);
        let changed = match st.sessions.get_mut(session) {
            Some(s) if s.active != active => {
                s.active = active;
                true
            }
            _ => false,
        };
        st.announce(who, &before);
        let (presence, mobile) = st.presence_of(&who.principal);
        let view = st.presence_view(&who.principal, wall_ms());
        drop(st);
        self.wake();
        if changed {
            log_info(&format!("activity principal={} session={session} active={}", who.principal, if active { "yes" } else { "no" }));
        }
        let mut out = obj([("ok", Value::Bool(true)), ("presence", Value::from(presence)), ("mobile", Value::Bool(mobile))]);
        // API-1 revision 8 1.4
        view.insert_into(&mut out);
        Ok(out)
    }

    // ── direct messages and reactions ────────────────────────────────────────────────────────────────────────

    /// dm: a plain direct message (`text`, `reply_to`, `thread`, `preview`): always refused (409), every direct
    /// message is end-to-end encrypted (ce_post).
    pub fn dm(&self, session: &str, who: &Identity) -> R<Obj> {
        self.st.lock().session(session, who)?;
        Err(E::Conflict(ce::PLAIN.into()))
    }

    /// dm_history: the conversation with `with_` after `after`, oldest first (thread replies included, for apps that
    /// know no threads). With `thread` (a root id): that root first, then its replies after `after`.
    pub fn dm_history(&self, session: &str, who: &Identity, with_: &str, after: &Value, limit: i64, thread: Body) -> R<Obj> {
        let with_ = with_.trim().to_lowercase();
        let after = m::number(Some(after), "after")?;
        let limit = limit.clamp(1, DM_LIMIT_MAX) as usize;
        let thread = message_id(thread, "thread")?;
        let mut st = self.st.lock();
        st.session(session, who)?;
        let view = st.ce_dm_view();
        let empty = Vec::new();
        let list = st.dms.get(&conv(&who.principal, &with_)).unwrap_or(&empty);
        let msgs: Vec<Obj> = match &thread {
            Some(root) => channels::thread_view(list, root, after, limit)?,
            None => {
                let kept: Vec<&Obj> = list.iter().filter(|m| pj::num(m, "ts") > after).collect();
                kept[kept.len().saturating_sub(limit)..].iter().map(|m| (*m).clone()).collect()
            }
        };
        // how far the other person has read, if they send read receipts
        let read_by_them = as_obj(st.receipts.get(&with_)).and_then(|o| o.get(&who.principal)).cloned().unwrap_or(Value::from(0));
        let mut out = obj([("messages", Value::Array(msgs.into_iter().map(Value::Object).collect())), ("read_by_them", read_by_them)]);
        out.extend(view);
        Ok(out)
    }

    /// dm_read: mark the conversation with `with_` read up to `ts`. With `receipt` (the default) the other person sees
    /// it: their sessions hear `dm_read` when the mark moves forward. `receipt: false` withdraws a mark they could see
    /// (`dm_read` with ts 0) and keeps this one to the reader.
    pub fn dm_read(&self, session: &str, who: &Identity, with_: &str, ts: Body, receipt_v: Body) -> R<Obj> {
        let with_ = with_.trim().to_lowercase();
        let ts = m::number(ts, "ts")?;
        let receipt = receipt(receipt_v)?;
        let mut st = self.st.lock();
        st.session(session, who)?;
        let marks = st.read.obj_mut(&who.principal);
        if ts > pj::as_num(marks.get(&with_)).unwrap_or(0.0) {
            marks.insert(with_.clone(), f(ts));
            st.dirty = true;
            // NT-1: the reader's other sessions clear that conversation's notifications
            st.tell(std::slice::from_ref(&who.principal), &obj([("type", Value::from("read")), ("conv", Value::from(format!("dm:{with_}")))]), Some(session));
        }
        let seen = st.receipts.obj_mut(&who.principal);
        let mut told: Option<Value> = None;
        if receipt && ts > pj::as_num(seen.get(&with_)).unwrap_or(0.0) {
            seen.insert(with_.clone(), f(ts));
            told = Some(f(ts));
        } else if !receipt && seen.shift_remove(&with_).is_some() {
            told = Some(Value::from(0));
        }
        if seen.is_empty() {
            st.receipts.shift_remove(&who.principal);
        }
        if let Some(ts) = told {
            if with_ != who.principal {
                st.dirty = true;
                st.tell(std::slice::from_ref(&with_), &obj([("type", Value::from("dm_read")), ("by", Value::from(who.principal.clone())), ("ts", ts)]), None);
            }
        }
        drop(st);
        self.wake();
        Ok(obj([("ok", Value::Bool(true))]))
    }

    /// _toggle: the caller's reaction on or off.
    fn toggle(item: &mut Obj, emoji: &str, principal: &str) -> R<bool> {
        if pj::truthy(item.get("deleted")) {
            return bad("that message was deleted");
        }
        let reactions = obj_mut(item, "reactions");
        if let Some(Value::Array(people)) = reactions.get_mut(emoji) {
            if let Some(i) = people.iter().position(|p| p.as_str() == Some(principal)) {
                people.remove(i);
                if people.is_empty() {
                    reactions.shift_remove(emoji);
                }
                return Ok(false);
            }
        }
        if !reactions.contains_key(emoji) {
            if reactions.len() >= REACTIONS_MAX {
                return bad("this message has too many different reactions");
            }
            reactions.insert(emoji.to_string(), Value::Array(Vec::new()));
        }
        if let Some(Value::Array(people)) = reactions.get_mut(emoji) {
            people.push(Value::from(principal));
        }
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn react(&self, who: &Identity, scope: &str, id: &str, emoji: &str, session: Option<String>, peer: Option<String>, with_: Option<String>, channel: Option<String>) -> R<Obj> {
        let emoji = emoji.trim().to_string();
        if !self.pa_custom_reaction(&emoji)? && (emoji.is_empty() || pj::char_len(&emoji) > EMOJI_MAX) {
            return bad(format!("a reaction is one emoji (at most {EMOJI_MAX} characters)"));
        }
        let mut st = self.st.lock();
        let r = (|| -> R<Obj> {
            let (on, reactions) = if scope == "room" {
                let Some(peer) = &peer else { return bad("a reaction in a room needs your room session (peer)") };
                st.owned(peer, who)?;
                let room = st.peers[peer.as_str()].room.clone();
                st.ce_plain(Some(&room), None)?;
                let lines = st.rooms.get_mut(&room);
                let target = lines.and_then(|l| l.iter_mut().find(|l| pj::text_of(l, "id") == id && pj::text_of(l, "kind") == "chat"));
                let Some(target) = target else { return Err(E::NotFound("that message is no longer kept".into())) };
                let on = Self::toggle(target, emoji.as_str(), &who.principal)?;
                let reactions = target.get("reactions").cloned().unwrap_or(Value::Object(Obj::new()));
                let mut line = obj([
                    ("kind", Value::from("react")),
                    ("id", Value::from(pj::token_hex(6))),
                    ("target", Value::from(id)),
                    ("emoji", Value::from(emoji.clone())),
                    ("principal", Value::from(who.principal.clone())),
                    ("name", Value::from(who.name.clone())),
                    ("on", Value::Bool(on)),
                    ("ts", f(pj::now())),
                ]);
                st.room_log(&room, &mut line);
                st.broadcast(
                    &room,
                    &obj([
                        ("type", Value::from("react")),
                        ("scope", Value::from("room")),
                        ("id", Value::from(id)),
                        ("emoji", Value::from(emoji.clone())),
                        ("principal", Value::from(who.principal.clone())),
                        ("name", Value::from(who.name.clone())),
                        ("on", Value::Bool(on)),
                        ("room", Value::from(room.clone())),
                    ]),
                    None,
                );
                (on, reactions)
            } else if scope == "dm" {
                // every direct message is encrypted: a signed `react` event (/v1/chat/event)
                Self::conversation(&st, who, scope, peer.as_deref(), session.as_deref(), with_.as_deref(), None, true)?;
                return Err(E::Conflict(ce::PLAIN.into()));
            } else if scope == "channel" {
                let c = Self::conversation(&st, who, scope, peer.as_deref(), session.as_deref(), with_.as_deref(), channel.as_deref(), true)?;
                let Conv::Channel(cid) = &c else { return bad(SCOPE_ERROR) };
                st.ce_plain(None, Some(cid))?;
                st.conv_read_only(who, &c)?; // FE-1p 4.4
                let i = Self::scoped_index(&st, who, &c, id)?;
                let target = &mut st.channel_msgs.get_mut(cid).expect("the message's channel")[i];
                let on = Self::toggle(target, emoji.as_str(), &who.principal)?;
                let reactions = target.get("reactions").cloned().unwrap_or(Value::Object(Obj::new()));
                let members = channels::members_of(as_obj(st.channels.get(cid)));
                let event = obj([
                    ("type", Value::from("react")),
                    ("scope", Value::from("channel")),
                    ("id", Value::from(id)),
                    ("emoji", Value::from(emoji.clone())),
                    ("principal", Value::from(who.principal.clone())),
                    ("name", Value::from(who.name.clone())),
                    ("on", Value::Bool(on)),
                    ("channel", Value::from(cid.clone())),
                ]);
                st.tell(&members, &event, None);
                st.dirty = true;
                st.bridge_chan_reacted(cid, id, &emoji, who, on);
                (on, reactions)
            } else {
                return bad(SCOPE_ERROR);
            };
            Ok(obj([("id", Value::from(id)), ("emoji", Value::from(emoji.clone())), ("on", Value::Bool(on)), ("reactions", reactions)]))
        })();
        drop(st);
        self.wake();
        r
    }

    // ── presence status and organizations ────────────────────────────────────────────────────────────────────

    /// set_status (`POST /v1/status`): the status this person sets (available, busy, dnd, away and an optional text);
    /// `state` absent or "auto" goes back to automatic (null). Every session hears a `presence` event about them when
    /// it changes. `until` (ms, from a minute to 7 days ahead) clears it then (ignored for automatic).
    pub fn set_status(&self, session: &str, who: &Identity, state: Body, text: Body, until: Body) -> R<Obj> {
        let mut status = status(state, text)?;
        if let Some(s) = status.as_mut() {
            if let Some(at) = parity::status_until(until)? {
                s.insert("until".into(), Value::from(at));
            }
        }
        let mut st = self.st.lock();
        st.session(session, who)?;
        let value = status.clone().map(Value::Object);
        if st.statuses.get(&who.principal) != value.as_ref() {
            match &value {
                None => {
                    st.statuses.shift_remove(&who.principal);
                }
                Some(v) => {
                    st.statuses.insert(who.principal.clone(), v.clone());
                }
            }
            st.dirty = true;
            st.tell_presence(&who.principal);
        }
        drop(st);
        self.wake();
        log_info(&format!("status principal={} state={}", who.principal, status.as_ref().map(|s| pj::text_of(s, "state")).unwrap_or_else(|| "auto".into())));
        Ok(obj([("ok", Value::Bool(true)), ("status", value.unwrap_or(Value::Null))]))
    }

    /// _org_list: `{members: [{id, label, principal, name}], organizations: [{id, label, contact_card}]}` (the reference
    /// relay has no `contact_card`). FE-1p: each member's effective org; after retirement (3.6) the directory's
    /// principals with a signed org and the signer policy's orgs with their labels.
    fn org_list(st: &State) -> Obj {
        let retired = st.orgs_retired();
        let principals: Vec<String> = if retired {
            let mut all: Vec<String> = st.directory.keys().cloned().collect();
            all.sort();
            all
        } else {
            st.typed_principals()
        };
        let mut members: Vec<Value> = Vec::new();
        let mut known: Vec<(String, String)> = Vec::new();
        if retired {
            for id in st.org_book.terms.org_domains.keys() {
                let label = st.org_book.held.get(id).map(|h| h.label.clone()).unwrap_or_else(|| id.clone());
                known.push((id.clone(), label));
            }
        }
        for principal in principals {
            let Value::Object(org) = st.effective_org_plain(&principal) else { continue };
            let name = st.directory.get(&principal).and_then(Value::as_object).map(|e| pj::s(e, "name")).unwrap_or_default();
            let pair = (pj::text_of(&org, "id"), pj::text_of(&org, "label"));
            if !known.contains(&pair) {
                known.push(pair);
            }
            let name = if name.is_empty() { principal.clone() } else { name };
            members.push(Value::Object(with(&org, obj([("principal", Value::from(principal)), ("name", Value::from(name))]))));
        }
        known.sort();
        let organizations: Vec<Value> = known
            .into_iter()
            .map(|(id, label)| {
                let card = st.contact_card_on(&id);
                Value::Object(obj([("id", Value::from(id)), ("label", Value::from(label)), ("contact_card", Value::Bool(card))]))
            })
            .collect();
        obj([("members", Value::Array(members)), ("organizations", Value::Array(organizations))])
    }

    /// admin_organizations: `{members: [{id, label, principal, name}], organizations: [{id, label, contact_card}]}`
    /// (`contact_card`: the organization's contact cards are on, meet_contact.rs).
    pub fn admin_organizations(&self, session: &str, who: &Identity) -> R<Obj> {
        let st = self.st.lock();
        st.check_admin(session, who)?;
        Ok(Self::org_list(&st))
    }

    /// admin_set_organization: an admin puts a person in an organization (`id`, `label`) or takes them out
    /// (`remove: true`). Kept in state.json over relay.json's `organizations`; every session hears a `presence` event
    /// about the person when it changes.
    pub fn admin_set_organization(&self, session: &str, who: &Identity, principal: Body, id: Body, label: Body, remove: Body) -> R<Obj> {
        let mut st = self.st.lock();
        let r = (|| -> R<(Obj, String, Option<Obj>)> {
            st.check_admin(session, who)?;
            // FE-1p 3.6: no typed label after retirement
            if st.orgs_retired() {
                return forbidden(op::ORG_LABELS_RETIRED);
            }
            let principal = m::principal(principal);
            if principal.is_empty() {
                return bad("name the person (principal)");
            }
            let remove = m::flag(remove, "remove")?;
            let entry = if remove {
                None
            } else {
                let owner = Value::Object(obj([("id", Value::from(org_field(id, "id")?)), ("label", Value::from(org_field(label, "label")?))]));
                Some(m::org_entry(&principal, &owner)?)
            };
            let before = st.effective_org(&principal);
            // FE-1p 3.3 and P11: a dropped id stays dropped; a new typed label reopens the person's row
            st.orgs_admin_edit(&principal, entry.as_ref().map(|e| e.get("id").and_then(Value::as_str).unwrap_or_default()))?;
            let base = st.organizations.get(&principal).and_then(Value::as_object).cloned();
            if entry == base {
                st.org_edits.shift_remove(&principal);
            } else {
                st.org_edits.insert(principal.clone(), entry.clone().map(Value::Object).unwrap_or(Value::Null));
            }
            st.dirty = true;
            // SC-1a: the organization decides contact cards in hello's shared people lists
            st.people_changed();
            if st.effective_org(&principal) != before {
                st.tell_presence(&principal);
                st.bridge_recheck("relay", None, None);
            }
            Ok((with(&Self::org_list(&st), obj([("ok", Value::Bool(true))])), principal, entry))
        })();
        drop(st);
        self.wake();
        let (out, principal, entry) = r?;
        let org = entry.map(|e| pj::text_of(&e, "id")).unwrap_or_else(|| "-".into());
        log_info(&format!("organization principal={principal} by={} org={}", who.principal, kv(&org)));
        Ok(out)
    }

    // ── FE-1p: the six stages (docs/fe/contract-fe1p.md 2.3, 3) ──

    /// FE-1p 2.3: at start, after relay.json `organizations` and the policy store's settings: the org book, the `orgs`
    /// part made once (`baseline`; stage `signed` at once for a relay with no typed entry), and the start refusal of a
    /// retired relay whose relay.json still lists `organizations` (3.6).
    pub fn orgs_start(&self) -> Result<(), String> {
        let mut guard = self.st.lock();
        let st = &mut *guard;
        st.org_book = st.orgs_book_build();
        match st.orgs.as_ref().map(|o| o.stage.as_str()) {
            Some("signed") if !st.organizations.is_empty() => return Err(op::ORGANIZATIONS_RETIRED_SETTING.into()),
            Some(_) => {}
            None => {
                let part = st.orgs_first(pj::now() as i64);
                log_info(&format!("orgs stage={} baseline={}", part.stage, part.baseline.len()));
                st.orgs = Some(part);
                st.dirty = true;
            }
        }
        let services = st.org_book.terms.sso_services.clone();
        if st.orgs.as_mut().is_some_and(|o| o.sso_prune(&services)) {
            st.dirty = true;
        }
        Ok(())
    }

    /// `GET /v1/admin/organizations/inventory?session=&after=&limit=` (3.1): rows sorted by principal after `after`,
    /// at most `limit` (1 to 1000, default 500), with the counts, ids, connectors, settings, clients and blockers.
    pub fn admin_org_inventory(&self, session: &str, who: &Identity, after: &str, limit: &str) -> R<Obj> {
        let st = self.st.lock();
        st.check_admin(session, who)?;
        let minimums = st.orgs_minimums();
        st.orgs_inventory(after, limit, &minimums)
    }

    /// `POST /v1/admin/organizations/resolve {session, principals, action, dry_run, preview}` (3.2): `use_signed` puts
    /// each open principal in `resolved`, `reopen` takes principals out of it. A dry run answers the effects and the
    /// `preview` digest; an apply needs that digest (409 when anything it covers changed).
    pub fn admin_org_resolve(&self, who: &Identity, body: &Obj) -> R<Obj> {
        let mut st = self.st.lock();
        let r = st.check_admin(&pj::s(body, "session"), who).and_then(|_| st.orgs_resolve(body, &who.principal, pj::now() as i64));
        drop(st);
        self.wake();
        let (out, applied) = r?;
        if let Some(n) = applied {
            log_info(&format!("orgs_resolve n={n} action={} by={}", pj::s(body, "action"), who.principal));
        }
        Ok(out)
    }

    /// `POST /v1/admin/organizations/map {session, typed, signed, dry_run, preview}` (3.3): a typed id's bridge and
    /// contact card settings move to a signed org (`ids[typed] = signed`), or with `signed: null` are deleted and the
    /// id is dropped. Dry run and preview as in resolve.
    pub fn admin_org_map(&self, who: &Identity, body: &Obj) -> R<Obj> {
        let mut st = self.st.lock();
        let r = st.check_admin(&pj::s(body, "session"), who).and_then(|_| st.orgs_map(body, &who.principal));
        drop(st);
        self.wake();
        let (out, applied) = r?;
        if let Some((typed, signed)) = applied {
            log_info(&format!("orgs_map typed={} signed={} by={}", kv(&typed), kv(&signed), who.principal));
        }
        Ok(out)
    }

    /// `POST /v1/admin/organizations/retire {session}` (3.6): 409 `{error, blockers}` while any blocker holds; else
    /// stage `signed` for good, the typed data deleted, presence where an effective org changed, one bridge re-check.
    pub fn admin_org_retire(&self, session: &str, who: &Identity) -> R<Obj> {
        let mut st = self.st.lock();
        let r = st.check_admin(session, who).and_then(|_| {
            let minimums = st.orgs_minimums();
            st.orgs_retire(&minimums, pj::now() as i64)
        });
        drop(st);
        self.wake();
        let out = r?;
        log_info(&format!("orgs_retire by={}", who.principal));
        Ok(out)
    }

    // ── invitations ──────────────────────────────────────────────────────────────────────────────────────────

    fn crossed_call(st: &State, caller: &str, targets: &[String], room: &str, now: f64) -> Option<Obj> {
        if targets.len() != 1 {
            return None;
        }
        let other = &targets[0];
        let left = as_obj(st.left.get(other)).cloned().unwrap_or_default();
        for inv in st.invites.get(caller).map(|l| l.as_slice()).unwrap_or_default().iter().rev() {
            let ts = pj::num(inv, "ts");
            let r = pj::text_of(inv, "room");
            if pj::text_of(inv, "from") == *other && pj::truthy(inv.get("room")) && pj::py_str(inv.get("room").unwrap_or(&Value::Null)) != room && now - ts <= MERGE_WINDOW && pj::as_num(left.get(&r)).unwrap_or(0.0) < ts {
                return Some(inv.clone());
            }
        }
        None
    }

    pub fn invite(&self, session: &str, who: &Identity, to: Body, room: Body, host: Body, video: Body) -> R<Obj> {
        // NT-1 addendum 2026-11-28: `video` is true only for JSON true
        let video = video == Some(&Value::Bool(true));
        let list: Vec<Value> = match to {
            Some(Value::String(s)) => vec![Value::from(s.clone())],
            Some(Value::Array(a)) if !a.is_empty() => a.clone(),
            _ => return bad("name at least one person to invite"),
        };
        if list.len() > INVITE_MAX_TO {
            return bad(format!("invite at most {INVITE_MAX_TO} people at once"));
        }
        let mut targets: Vec<String> = Vec::new();
        for t in &list {
            let t = m::principal(Some(t));
            if !t.is_empty() && !targets.contains(&t) {
                targets.push(t);
            }
        }
        if targets.is_empty() {
            return bad("name at least one person to invite");
        }
        let room = m::room_name(room)?;
        let host = m::host(host)?;
        let mut st = self.st.lock();
        st.session(session, who)?;
        let missing: Vec<&String> = targets.iter().filter(|t| !st.directory.contains_key(t.as_str())).collect();
        if !missing.is_empty() {
            return Err(E::NotFound(format!("not known on this relay: {}", missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "))));
        }
        let now = st.nt_now();
        if let Some(crossed) = Self::crossed_call(&st, &who.principal, &targets, &room, now) {
            let into = crossed.get("room").cloned().unwrap_or(Value::Null);
            let merged = obj([
                ("merged", into.clone()),
                ("host", crossed.get("host").filter(|h| pj::truthy(Some(*h))).cloned().unwrap_or(Value::Null)),
                ("from", crossed.get("from").cloned().unwrap_or(Value::Null)),
                ("invites", Value::Array(Vec::new())),
            ]);
            drop(st);
            log_info(&format!("invite merged from={} to={} room={room} into={}", who.principal, targets[0], pj::py_str(&into)));
            return Ok(merged);
        }
        // NT-1 section 3.5: each invite's kind (call or live), whether it rings (the ring bucket of section 3.7) and the
        // ring left (`ring_ms_left`, the full 45 s now) for the invitee's event and the inviter's answer
        let mut out = Vec::new();
        for t in &targets {
            let id = pj::token_hex(8);
            let (kind, others) = st.nt_kind(&who.principal, t, &room, now);
            let ring = st.nt_ring(&who.principal, t, &room, &id);
            let inv = obj([
                ("id", Value::from(id)),
                ("from", Value::from(who.principal.clone())),
                ("from_name", Value::from(who.name.clone())),
                ("to", Value::from(t.clone())),
                ("room", Value::from(room.clone())),
                ("ts", f(now)),
                ("host", host.clone().map(Value::Object).unwrap_or(Value::Null)),
                ("kind", Value::from(kind)),
                ("ring", Value::Bool(ring)),
                ("video", Value::Bool(video)),
            ]);
            let mut pending: Vec<Obj> = st.invites.get(t).cloned().unwrap_or_default().into_iter().filter(|i| !(pj::text_of(i, "room") == room && pj::text_of(i, "from") == who.principal)).collect();
            pending.push(inv.clone());
            st.invites.insert(t.clone(), pending);
            let shown = with(&inv, obj([("ring_ms_left", Value::from((push::RING_SECONDS * 1000.0) as i64))]));
            let event = Arc::new(with(&shown, obj([("type", Value::from("invite"))])));
            for id in st.session_ids_of(t) {
                let State { sessions, plog, .. } = &mut *st;
                if let Some(s) = sessions.get_mut(&id).filter(|s| hears_invite(&s.client, &inv)) {
                    s.put(plog, &event);
                }
            }
            if ring {
                st.nt_call(&inv, others);
            }
            out.push(Value::Object(shown));
        }
        st.dirty = true;
        drop(st);
        self.wake();
        log_info(&format!("invite from={} room={room} people={}", who.principal, out.len()));
        // NT-1 3.5 addendum 2026-12-12: the inviter's answer only (these entries are copies of the stored invites)
        for (t, entry) in targets.iter().zip(out.iter_mut()) {
            if let (Some(info), Some(e)) = (self.update_required(t), entry.as_object_mut()) {
                log_info(&format!("invite update_required from={} to={t} app={} current={}", who.principal, pj::s(&info, "app"), kv_of(info.get("current"))));
                e.insert("update_required".into(), Value::Object(info));
            }
        }
        Ok(obj([("invites", Value::Array(out))]))
    }

    /// NT-1 3.5 addendum 2026-12-12: remember a device's hello (`minimum` empty when not outdated); a hello without a
    /// device id records nothing; past CLIENTS_MAX devices the oldest `at` goes.
    pub fn note_client(&self, principal: &str, device: &str, app: &str, current: &str, minimum: &str, outdated: bool, at: f64) {
        if device.is_empty() {
            return;
        }
        let mut clients = self.clients.lock();
        let devices = clients.entry(principal.to_string()).or_default();
        let record = obj([
            ("app", Value::from(app)),
            ("current", Value::from(current)),
            ("minimum", Value::from(if outdated { minimum } else { "" })),
            ("outdated", Value::Bool(outdated)),
            ("at", f(at)),
        ]);
        devices.insert(device.to_string(), record);
        while devices.len() > CLIENTS_MAX {
            let oldest = devices.iter().min_by(|a, b| pj::as_num(a.1.get("at")).unwrap_or(0.0).total_cmp(&pj::as_num(b.1.get("at")).unwrap_or(0.0))).map(|(k, _)| k.clone());
            match oldest {
                Some(k) => devices.remove(&k),
                None => break,
            };
        }
    }

    /// NT-1 3.5 addendum 2026-12-12: `{app, current, minimum}` of the target's most recent record when it has at least
    /// one and every one is outdated; None otherwise.
    pub fn update_required(&self, principal: &str) -> Option<Obj> {
        let clients = self.clients.lock();
        let devices = clients.get(principal).filter(|d| !d.is_empty())?;
        if !devices.values().all(|r| r.get("outdated") == Some(&Value::Bool(true))) {
            return None;
        }
        let latest = devices.values().max_by(|a, b| pj::as_num(a.get("at")).unwrap_or(0.0).total_cmp(&pj::as_num(b.get("at")).unwrap_or(0.0)))?;
        Some(latest.iter().filter(|(k, _)| matches!(k.as_str(), "app" | "current" | "minimum")).map(|(k, v)| (k.clone(), v.clone())).collect())
    }

    // ── sessions, admins, the version gate ───────────────────────────────────────────────────────────────────

    pub fn check_admin(&self, session: &str, who: &Identity) -> R<()> {
        self.st.lock().check_admin(session, who)
    }

    pub fn check_session(&self, session: &str, who: &Identity) -> R<()> {
        self.st.lock().session(session, who)
    }

    /// SC-1a round 2: the hub's part of the checks before a route (DOD-1 government mismatch, ID-1 pausing, the
    /// certificate's revocation, and the clients of the caller's peers and sessions for the version gate), read in one
    /// take of the lock at the start of a request instead of one take each. Each check reads the same state it read
    /// when it took the lock itself, a moment earlier.
    pub fn precheck(&self, der: Option<&[u8]>) -> Pre {
        let who = m::identity_from_cert(der).ok();
        let mut st = self.st.lock();
        let gov_mismatch = st.pc_government_mismatch();
        let pausing = st.pc_pausing();
        let Some(who) = who else { return Pre { gov_mismatch, pausing, serial: String::new(), denied: false, principal: String::new(), seats: Vec::new() } };
        let serial = m::serial(&who.serial);
        let denied = !serial.is_empty() && st.denied.contains_key(&serial);
        let seats = st.peers_of(&who.principal).map(|p| (p.peer_id.clone(), false, p.who.device.clone(), p.client.clone())).chain(st.sessions_of(&who.principal).map(|s| (s.session_id.clone(), true, s.who.device.clone(), s.client.clone()))).collect();
        Pre { gov_mismatch, pausing, serial, denied, principal: who.principal, seats }
    }

    /// client_of: the `client` the caller's peer (or session) said; None when the named one is not the caller's.
    pub fn client_of(&self, who: &Identity, peer: &str, session: &str) -> Option<Obj> {
        let st = self.st.lock();
        if !peer.is_empty() || !session.is_empty() {
            let item = if !peer.is_empty() { st.peers.get(peer).map(|p| (&p.who, &p.client)) } else { st.sessions.get(session).map(|s| (&s.who, &s.client)) };
            return match item {
                Some((w, c)) if w.principal == who.principal => Some(c.clone()),
                _ => None,
            };
        }
        for (w, c) in st.peers.values().map(|p| (&p.who, &p.client)).chain(st.sessions.values().map(|s| (&s.who, &s.client))) {
            if w.principal == who.principal && w.device == who.device {
                return Some(c.clone());
            }
        }
        Some(Obj::new())
    }

    pub fn alerts(&self) -> Vec<Obj> {
        self.st.lock().alerts.clone()
    }

    pub fn set_alerts(&self, alerts: Vec<Obj>) {
        let mut st = self.st.lock();
        st.alerts = alerts;
        for a in st.alerts.clone() {
            st.tell_admins(&a);
        }
        drop(st);
        self.wake();
    }

    /// deny: refuse these serials from now on (`[{serial, not_after}]` from the signer).
    pub fn deny(&self, rows: &[Obj], principal: &str, device: &str) -> Vec<String> {
        let now = pj::now();
        let mut out = Vec::new();
        let mut st = self.st.lock();
        for row in rows {
            let serial = m::serial_of(row.get("serial"));
            if serial.is_empty() {
                continue;
            }
            let until = row.get("not_after").and_then(|v| pj::from_iso(&pj::py_str(v))).unwrap_or(now + DENY_KEEP);
            st.denied.insert(serial.clone(), Value::Object(obj([("principal", Value::from(principal)), ("device", Value::from(device)), ("until", f(until)), ("ts", f(now))])));
            out.push(serial);
        }
        st.dirty = true;
        drop(st);
        // AC-1 3.2: the console latches every passkey anchored to a denied serial before it answers anything else
        self.console_revoked(&out);
        out
    }

    pub fn is_denied(&self, serial: &str) -> bool {
        let s = m::serial(serial);
        !s.is_empty() && self.st.lock().denied.contains_key(&s)
    }

    /// AC-2a 4.11 `meet/counts` and 9.1: what this relay holds, as counts and the principals and devices to count with
    /// the console's blocks and seats. People are the directory's principals and everyone online (never the console,
    /// guests, connectors or services); devices those of admin_devices.
    pub fn fleet_counts(&self) -> FleetCounts {
        let st = self.st.lock();
        let person = |w: &Identity| !(w.is_console() || w.guest || w.connector || w.is_service());
        let mut devices: HashSet<(String, String)> = HashSet::new();
        let mut online_devices: HashSet<(String, String)> = HashSet::new();
        for w in st.sessions.values().map(|s| &s.who).chain(st.peers.values().map(|p| &p.who)) {
            if !w.device.is_empty() && person(w) {
                online_devices.insert((w.principal.clone(), w.device.clone()));
            }
        }
        let mut revoked = 0;
        for (principal, entry) in &st.directory {
            let Some(list) = entry.as_object().and_then(|e| e.get("devices")).and_then(Value::as_object) else { continue };
            for (device, info) in list {
                let Some(info) = info.as_object() else { continue };
                devices.insert((principal.clone(), device.clone()));
                let serial = m::serial_of(info.get("serial"));
                revoked += usize::from(!serial.is_empty() && st.denied.contains_key(&serial));
            }
        }
        devices.extend(online_devices.iter().cloned());
        let online: HashSet<String> = st.online().into_keys().collect();
        let mut principals: HashSet<String> = st.directory.keys().cloned().collect();
        principals.extend(online.iter().cloned());
        let mut rooms: HashMap<&str, usize> = HashMap::new();
        for p in st.peers.values().filter(|p| !p.who.is_console()) {
            *rooms.entry(p.room.as_str()).or_default() += 1;
        }
        let waiting = st.enrollments.values().filter_map(Value::as_object).filter(|r| pj::text_of(r, "state") == "waiting").count()
            + st.seed_requests.len()
            + st.renewals.values().filter_map(Value::as_object).filter(|r| pj::truthy(r.get("needs_admin"))).count();
        FleetCounts {
            principals: principals.into_iter().collect(),
            online,
            devices: devices.into_iter().collect(),
            devices_online: online_devices.len(),
            revoked,
            calls_active: rooms.values().filter(|n| **n >= 2).count(),
            participants: rooms.values().sum(),
            enrollments_waiting: waiting,
        }
    }

    // ── AC-1: the Admin Console's hooks (contract 3.2, 3.8, 4.9) ─────────────────────────────────────────────

    /// check_console_admin (I8): the same rule as check_admin (the principal is in relay.json `admins`) without a
    /// presence session or client certificate; Ok is the `console` Identity the Hub functions are called with.
    pub fn check_console_admin(&self, principal: &str) -> R<Identity> {
        let who = Identity::console_admin(principal);
        if who.principal.is_empty() || !self.st.lock().admins.contains(&who.principal) {
            return forbidden("only the person who issues certificates can do that");
        }
        Ok(who)
    }

    /// check_console_reader (4.9, I14): an active console user manager or admin may read through the same functions
    /// with the `console` Identity; reads only (every write still goes through check_console_admin).
    pub fn check_console_reader(&self, email: &str) -> R<Identity> {
        let who = Identity::console_reader(email);
        if who.principal.is_empty() || !self.console_hooks().is_some_and(|h| h.reader(&who.principal)) {
            return forbidden("only an admin or user manager of this console can read this");
        }
        Ok(who)
    }

    pub fn console_hooks_installed(&self) -> Option<Arc<dyn ConsoleHooks>> {
        self.console_hooks()
    }

    /// Whether `principal` is in relay.json `admins` now.
    pub fn is_admin(&self, principal: &str) -> bool {
        self.st.lock().admins.contains(&principal.trim().to_lowercase())
    }

    /// The certificate serials the relay knows for one principal's devices (directory and live sessions): the
    /// anchors a Meet admin's passkey may have (3.2, decision 14).
    pub fn device_serials(&self, principal: &str) -> HashSet<String> {
        let principal = principal.trim().to_lowercase();
        let st = self.st.lock();
        let mut out: HashSet<String> = HashSet::new();
        if let Some(devices) = st.directory.get(&principal).and_then(|e| e.get("devices")).and_then(Value::as_object) {
            for d in devices.values() {
                let s = m::serial_of(d.get("serial"));
                if !s.is_empty() {
                    out.insert(s);
                }
            }
        }
        for who in st.sessions.values().map(|s| &s.who).chain(st.peers.values().map(|p| &p.who)) {
            if who.principal == principal && !who.serial.is_empty() {
                out.insert(m::serial(&who.serial));
            }
        }
        out
    }

    /// Every serial in the denied set (anchor latching reads it at start and on each change).
    pub fn denied_serials(&self) -> HashSet<String> {
        self.st.lock().denied.keys().cloned().collect()
    }

    /// AC-1 2.4: install the service gate (once, at start, before the ports listen).
    pub fn set_gate(&self, gate: Arc<crate::meet_license::MeetGate>) {
        *self.gate.lock() = Some(gate);
    }

    pub fn gate(&self) -> Option<Arc<crate::meet_license::MeetGate>> {
        self.gate.lock().clone()
    }

    /// AC-1 2.4 seats: the principals with at least one device certificate the relay knows that is neither revoked
    /// nor expired at `now` (seconds). The device store is the directory: each device record keeps `serial`,
    /// `not_before` and `not_after` of the certificate it was last seen with (records from before AC-1 have none and
    /// count while no denied entry names that principal and device).
    pub fn seat_live(&self, now: i64) -> Vec<String> {
        let st = self.st.lock();
        let denied_devices: HashSet<(String, String)> = st.denied.values().filter_map(Value::as_object).map(|d| (pj::s(d, "principal"), pj::s(d, "device"))).collect();
        let mut out: Vec<String> = st
            .directory
            .iter()
            .filter(|(principal, e)| {
                e.get("devices").and_then(Value::as_object).is_some_and(|d| {
                    d.iter().any(|(device, dev)| {
                        let serial = m::serial_of(dev.get("serial"));
                        if serial.is_empty() {
                            return !denied_devices.contains(&((*principal).clone(), device.clone()));
                        }
                        let alive = dev.get("not_after").and_then(Value::as_i64).map(|na| na == 0 || na > now).unwrap_or(true);
                        !st.denied.contains_key(&serial) && alive
                    })
                })
            })
            .map(|(p, _)| p.clone())
            .collect();
        out.sort();
        out
    }

    /// AC-1 2.4 "`firstSeen` at the upgrade" (R3-M5): every principal with devices and the earliest persisted
    /// timestamp the relay holds for it, in milliseconds: the device record's `added` (seconds, AC-1 records), the
    /// certificate's `not_before` (seconds) and the `ts` (seconds) of the principal's enrollments. `last_seen` is
    /// not a creation time and is never used. None when there is no such record.
    pub fn seat_records(&self) -> Vec<(String, Option<i64>)> {
        let st = self.st.lock();
        let mut out = Vec::new();
        for (principal, e) in &st.directory {
            let Some(devices) = e.get("devices").and_then(Value::as_object).filter(|d| !d.is_empty()) else { continue };
            let mut first: Option<f64> = None;
            let mut take = |v: Option<f64>| {
                if let Some(v) = v.filter(|v| *v > 0.0) {
                    first = Some(first.map_or(v, |f| f.min(v)));
                }
            };
            for d in devices.values() {
                take(d.get("added").and_then(Value::as_f64));
                take(d.get("not_before").and_then(Value::as_f64));
            }
            for r in st.enrollments.values().filter_map(Value::as_object) {
                if pj::s(r, "principal") == *principal {
                    take(r.get("ts").and_then(Value::as_f64));
                }
            }
            out.push((principal.clone(), first.map(|s| (s * 1000.0) as i64)));
        }
        out
    }

    /// AC-1 2.4: an unseated principal's sessions close (their certificates stay).
    pub fn drop_principal(&self, principal: &str) -> i64 {
        let wanted: HashSet<String> = {
            let st = self.st.lock();
            st.sessions.values().map(|s| &s.who).chain(st.peers.values().map(|p| &p.who)).filter(|w| w.principal == principal && !w.serial.is_empty()).map(|w| m::serial(&w.serial)).collect()
        };
        if wanted.is_empty() {
            return 0;
        }
        let n = self.st.lock().drop_matching(&wanted);
        self.wake();
        n
    }

    /// Install the Admin Console's hooks (once, at start).
    pub fn set_console_hooks(&self, hooks: Arc<dyn ConsoleHooks>) {
        *self.console_hooks.lock() = Some(hooks);
    }

    fn console_hooks(&self) -> Option<Arc<dyn ConsoleHooks>> {
        self.console_hooks.lock().clone()
    }

    /// Serials newly revoked (the denied set, a CRL the relay holds, /v1/admin/revoke): the console latches every
    /// passkey anchored to one (3.2). A Meet block is never one.
    pub fn console_revoked(&self, serials: &[String]) {
        if serials.is_empty() {
            return;
        }
        if let Some(h) = self.console_hooks() {
            h.revoked(serials);
        }
    }

    /// An outcome the console observes for its `meet.*` requests (3.8): `kind` is the request kind, `target` what was
    /// done, `by` the Meet admin principal, `link` the optional `console_request` the app sent.
    pub fn console_observed(&self, kind: &str, target: &Obj, by: &str, link: Option<&str>) {
        if let Some(h) = self.console_hooks() {
            h.observed(kind, target, by, link);
        }
    }

    /// AC-1 Meet blocks (4.9): the `denied_until` mirror the console's block store keeps; never the denied set.
    pub fn set_blocks(&self, blocks: HashMap<String, f64>) {
        *self.denied_until.lock() = blocks;
    }

    /// Whether this device is blocked now (`principal|device` until a time in seconds).
    pub fn is_blocked(&self, who: &Identity) -> bool {
        if who.device.is_empty() || who.is_console() {
            return false;
        }
        let now = pj::now();
        self.denied_until.lock().get(&m::key(&who.principal, &who.device)).map(|until| *until > now).unwrap_or(false)
    }

    /// End every live session and peer of one device (a block closes them; it revokes nothing).
    pub fn drop_device(&self, principal: &str, device: &str) -> i64 {
        let mut st = self.st.lock();
        // WA-1: the device's web port sessions go at once too
        let web = st.wa_drop_where(|w| w.principal == principal && w.device == device) as i64;
        let wanted: HashSet<String> = st.sessions.values().map(|s| &s.who).chain(st.peers.values().map(|p| &p.who)).filter(|w| w.principal == principal && w.device == device && !w.serial.is_empty()).map(|w| m::serial(&w.serial)).collect();
        let n = if wanted.is_empty() { 0 } else { st.drop_matching(&wanted) };
        drop(st);
        if n + web > 0 {
            self.wake();
        }
        n + web
    }

    /// drop_serials: end every peer and session whose certificate serial is listed (their push registrations go too).
    pub fn drop_serials(&self, serials: &[String]) -> i64 {
        let wanted: HashSet<String> = serials.iter().map(|s| m::serial(s)).filter(|s| !s.is_empty()).collect();
        if wanted.is_empty() {
            return 0;
        }
        let mut st = self.st.lock();
        let n = st.drop_matching(&wanted);
        st.pu_drop_serials(&wanted);
        st.wa_drop_serials(&wanted); // WA-1: web port sessions go at once
        drop(st);
        self.wake();
        n
    }

    // ── the signer ───────────────────────────────────────────────────────────────────────────────────────────

    /// _ask_signer: the signer's answer to a proved request, or None (no signer, down, or an older app).
    fn ask_signer(&self, op: &str, who: &Identity, chain: Body, proof: Body, ts: Body, extra: Obj) -> R<Option<Obj>> {
        let Some(signer) = &self.signer else { return Ok(None) };
        if !proved(who, chain, proof) || !signer.ready() {
            return Ok(None);
        }
        let body = with(&extra, obj([("cert_pem", Value::from(who.cert_pem.clone())), ("proof", Value::from(str_value(proof))), ("ts", proof_ts(ts))]));
        match signer.call(op, &body) {
            Ok(a) => Ok(Some(a)),
            Err(SignerErr::Down(_)) => Ok(None),
            Err(SignerErr::Refused(e)) => Err(e),
        }
    }

    fn signer_call(&self, op: &str, body: &Obj) -> R<Obj> {
        let Some(signer) = &self.signer else { return Err(E::Unavailable(SIGNER_DOWN.into())) };
        match signer.call(op, body) {
            Ok(a) => Ok(a),
            Err(SignerErr::Down(_)) => Err(E::Unavailable(SIGNER_DOWN.into())),
            Err(SignerErr::Refused(e)) => Err(e),
        }
    }

    fn signer_ready(&self) -> bool {
        self.signer.as_ref().map(|s| s.ready()).unwrap_or(false)
    }

    // ── certificate renewal ──────────────────────────────────────────────────────────────────────────────────

    pub fn renew(&self, session: &str, who: &Identity, csr_pem: Body, chain: Body, proof: Body, ts: Body) -> R<Obj> {
        self.check_session(session, who)?;
        let csr = load_csr(csr_pem)?;
        check_csr_person(&csr, who)?;
        let pem = str_value(csr_pem);
        let answer = self.ask_signer("sign_renewal", who, chain, proof, ts, obj([("csr_pem", Value::from(pem.clone()))]))?;
        let now = pj::now();
        let key = m::key(&who.principal, &who.device);
        let mut st = self.st.lock();
        st.session(session, who)?;
        if let Some(a) = answer.as_ref().filter(|a| pj::text_of(a, "state") == "signed") {
            let renewed = with(&issued(a), obj([("device", Value::from(who.device.clone())), ("ts", f(now))]));
            st.renewals.shift_remove(&key);
            st.renewed.insert(key, Value::Object(renewed.clone()));
            st.dirty = true;
            st.tell_device(&who.principal, &who.device, &with(&renewed, obj([("type", Value::from("renewed"))])));
            drop(st);
            self.wake();
            log_info(&format!("renewed principal={} device={} by=signer", who.principal, who.device));
            return Ok(with(&issued(a), obj([("ok", Value::Bool(true)), ("state", Value::from("signed"))])));
        }
        let mut row = obj([
            ("id", Value::from(pj::token_hex(8))),
            ("principal", Value::from(who.principal.clone())),
            ("name", Value::from(who.name.clone())),
            ("csr_pem", Value::from(pem)),
            ("device", Value::from(who.device.clone())),
            ("device_label", Value::from(who.device_label.clone())),
            ("ts", f(now)),
        ]);
        update(&mut row, proof_fields(who, chain, proof, ts));
        if let Some(a) = &answer {
            update(&mut row, obj([("needs_admin", Value::Bool(true)), ("reason", Value::from(m::reason(a.get("reason"))))]));
        }
        st.renewals.insert(key, Value::Object(row));
        st.dirty = true;
        st.tell_admins(&obj([
            ("type", Value::from("renew_request")),
            ("principal", Value::from(who.principal.clone())),
            ("name", Value::from(who.name.clone())),
            ("device", Value::from(who.device.clone())),
            ("device_label", Value::from(who.device_label.clone())),
            ("ts", f(now)),
        ]));
        drop(st);
        self.wake();
        log_info(&format!("renewal requested principal={} device={} waits_for={}", who.principal, who.device, if answer.is_some() { "admin" } else { "issuer" }));
        Ok(obj([("ok", Value::Bool(true)), ("state", Value::from("waiting"))]))
    }

    pub fn renew_ack(&self, session: &str, who: &Identity) -> R<Obj> {
        let mut st = self.st.lock();
        st.session(session, who)?;
        if st.renewed.shift_remove(&m::key(&who.principal, &who.device)).is_some() {
            st.dirty = true;
        }
        Ok(obj([("ok", Value::Bool(true))]))
    }

    fn rows_by_ts(rows: &Obj, keep: impl Fn(&Obj) -> bool) -> Vec<Obj> {
        let mut out: Vec<Obj> = rows.values().filter_map(Value::as_object).filter(|r| keep(r)).cloned().collect();
        out.sort_by(|a, b| pj::num(a, "ts").partial_cmp(&pj::num(b, "ts")).unwrap_or(std::cmp::Ordering::Equal));
        out
    }

    pub fn admin_renewals(&self, session: &str, who: &Identity) -> R<Obj> {
        let st = self.st.lock();
        st.check_admin(session, who)?;
        let rows = Self::rows_by_ts(&st.renewals, |r| !pj::truthy(r.get("needs_admin")));
        Ok(obj([("requests", Value::Array(rows.into_iter().map(Value::Object).collect()))]))
    }

    pub fn admin_renewed(&self, session: &str, who: &Identity, principal: &str, cert_pem: Body, ca_pem: Body, device: Option<String>) -> R<Obj> {
        let principal = principal.trim().to_lowercase();
        self.check_admin(session, who)?;
        let (cert, _) = load_issued(cert_pem, ca_pem)?;
        if !cert_emails(&cert).contains(&principal) {
            return bad("the certificate is for a different email");
        }
        let now = pj::now();
        let mut st = self.st.lock();
        let device = match device {
            Some(d) => d,
            None => {
                let pending: Vec<&Obj> = st.renewals.values().filter_map(Value::as_object).filter(|r| pj::text_of(r, "principal") == principal).collect();
                if pending.len() == 1 { pj::s(pending[0], "device") } else { String::new() }
            }
        };
        let renewed = obj([("cert_pem", Value::from(str_value(cert_pem))), ("ca_pem", Value::from(str_value(ca_pem))), ("device", Value::from(device.clone())), ("ts", f(now))]);
        let key = m::key(&principal, &device);
        st.renewals.shift_remove(&key);
        st.renewed.insert(key, Value::Object(renewed.clone()));
        st.dirty = true;
        st.tell_device(&principal, &device, &with(&renewed, obj([("type", Value::from("renewed"))])));
        drop(st);
        self.wake();
        log_info(&format!("renewed principal={principal} device={device} by={}", who.principal));
        Ok(obj([("ok", Value::Bool(true))]))
    }

    // ── enrollment ────────────────────────────────────────────────────────────────────────────────────────────

    pub fn seed_used(&self, serial: &str) -> bool {
        self.st.lock().consumed_seeds.contains_key(&m::serial(serial))
    }

    // A CSR is public, not a receipt. Only a seed plus its original private delivery
    // token may resume an opted-in request. Never put the token in state or signer jobs.
    fn previous_enrollment(st: &State, who: &Identity, serial: &str, pem: &str, digest: Option<&str>) -> R<Option<Obj>> {
        let conflict = || E::Conflict("this invite was already used on another device".into());
        if st.consumed_seeds.contains_key(serial) { return Err(conflict()); }
        let Some(row) = as_obj(st.enrollments.get(serial)) else { return Ok(None) };
        if !row.contains_key("delivery_hash") {
            // A request without a receipt is replaced by a newer one from the same invite, as before receipts
            // (the paired legacy client retries with a new key); a signed one never is, and a client with a
            // receipt never takes over a legacy row.
            if digest.is_some() || pj::text_of(row, "state") == "signed" { return Err(conflict()); }
            return Ok(None);
        }
        if row.get("csr_pem").and_then(Value::as_str) != Some(pem) { return Err(conflict()); }
        // Earlier protected rows without a proof kept the seed token but not its PEM.
        if digest.is_none() || row.get("delivery_hash").and_then(Value::as_str) != digest
            || row.get("principal").and_then(Value::as_str) != Some(who.principal.as_str())
            || row.get("token").and_then(Value::as_str) != Some(who.seed_token.as_str())
            || row.get("requester_pem").is_some_and(|v| !v.as_str().is_some_and(|s| same_leaf(s, &who.cert_pem))) {
            return Err(conflict());
        }
        Self::bound_answer(row).map(Some)
    }

    fn reconcile_enrollment() -> E {
        E::Status(503, "the certificate server's decision needs reconciliation by an admin".into(), false)
    }

    /// How long a `signing` claim may still have its certificate server call in flight (seconds).
    const SIGNING_SETTLE: f64 = crate::meet_tls::SIGNER_TIMEOUT + 5.0;

    fn bound_answer(row: &Obj) -> R<Obj> {
        let state = row.get("state").and_then(Value::as_str).unwrap_or_default();
        let mut answer = obj([("delivery_bound", Value::Bool(true)), ("state", Value::from(state))]);
        match state {
            "signed" => update(&mut answer, issued(row)),
            "refused" => { answer.insert("reason".into(), Value::from(pj::s(row, "reason"))); }
            "waiting" => {}
            _ => return Err(Self::reconcile_enrollment()),
        }
        Ok(answer)
    }

    // A 200 alone is not an issuance decision. Check the returned leaf against the
    // authenticated request before replacing a durable, non-reissuable signing intent.
    fn signed_enrollment_matches(body: &Obj, answer: &Obj) -> bool {
        let Some(csr) = csr_blocks(&pj::s(body, "csr_pem")).first().and_then(|b| Csr::from_der(b)) else { return false };
        let Some(cert) = Cert::from_pem(&pj::s(answer, "cert_pem")) else { return false };
        let Some(ca) = Cert::from_pem(&pj::s(answer, "ca_pem")) else { return false };
        let chain: Vec<Cert> = pem_blocks(pj::s(answer, "chain_pem").as_bytes(), "CERTIFICATE").into_iter().filter_map(|(_, der)| Cert::from_der(&der)).collect();
        cert.spki == csr.spki && cert_emails(&cert).contains(&csr_identity(&csr).1)
            && m::uri_value(&cert.names.uris, m::DEVICE_URI_PREFIX) == csr_device(&csr).0
            && cert.verify_chain(&chain, &ca, pj::now() as i64)
    }

    // The signer need not support an idempotency key. Record the exclusive claim BEFORE
    // sending either an automatic request or an approval. A lost reply (including a crash
    // before local commit) must never turn into another signing job or an issuer-PC job.
    fn sign_bound_enrollment(&self, serial: &str, row: Obj, body: &Obj, admin: Option<(&str, &Identity)>) -> R<Obj> {
        self.delivery_storage()?;
        let Some(signer) = &self.signer else { return Err(E::Unavailable(SIGNER_DOWN.into())) };
        // An admin approval holds the serial in `enrolling` for the whole call, as the device's own request does
        // (`enroll`), so `admin_resolve_enrollment` and the `settled` flag see a call in flight however long the
        // certificate server takes (SIGNER_TIMEOUT bounds each socket operation, not the call).
        let _held = match admin {
            Some(_) => Some(EnrollingHold::take(self, serial)?),
            None => None,
        };
        let previous = self.claim_signing(serial, row, admin)?;
        let result = signer.call("sign_enrollment", body);
        self.finish_signing(serial, body, admin.is_some(), previous, result)
    }

    /// Record the `signing` claim durably before any request leaves this process; the waiting row it replaced.
    fn claim_signing(&self, serial: &str, mut row: Obj, admin: Option<(&str, &Identity)>) -> R<Option<Value>> {
        let previous = {
            let mut st = self.st.lock();
            if let Some((session, who)) = admin {
                st.check_admin(session, who)?;
                if as_obj(st.enrollments.get(serial)) != Some(&row) {
                    return Err(E::Conflict("that enrollment is no longer waiting".into()));
                }
            }
            row.insert("state".into(), Value::from("signing"));
            // Do not let retention of the old waiting row expire during a signing call.
            row.insert("ts".into(), f(pj::now()));
            st.delivery_revision += 1;
            st.dirty = true;
            st.enrollments.insert(serial.to_string(), Value::Object(row))
        };
        if let Err(e) = self.sync_delivery() {
            // No request left this process. Only this preflight failure is safe to undo.
            let mut st = self.st.lock();
            if let Some(waiting) = previous {
                st.enrollments.insert(serial.to_string(), waiting);
            } else {
                st.enrollments.shift_remove(serial);
            }
            st.delivery_revision += 1;
            st.dirty = true;
            return Err(e);
        }
        Ok(previous)
    }

    /// Apply the certificate server's answer to a claimed enrollment. A refusal (4xx) is a definitive "not
    /// signed", so it never leaves the row in `signing`: the device's own request becomes `refused` (403, 409)
    /// or waits for an admin (any other refusal), and a refused admin approval puts the waiting row back. Only a
    /// lost or unreadable answer keeps `signing`, which an admin resolves with `admin_resolve_enrollment`.
    fn finish_signing(&self, serial: &str, body: &Obj, by_admin: bool, previous: Option<Value>, result: Result<Obj, SignerErr>) -> R<Obj> {
        let answer = match result {
            Ok(a) => a,
            Err(SignerErr::Refused(e @ (E::Forbidden(_) | E::Conflict(_)))) if !by_admin => {
                obj([("state", Value::from("refused")), ("reason", Value::from(e.message()))])
            }
            Err(SignerErr::Refused(e)) if !by_admin => obj([("state", Value::from("waiting")), ("reason", Value::from(e.message()))]),
            Err(SignerErr::Refused(e)) => {
                let mut st = self.st.lock();
                let claimed = as_obj(st.enrollments.get(serial)).is_some_and(|r| r.get("state").and_then(Value::as_str) == Some("signing") && r.get("csr_pem") == body.get("csr_pem"));
                if !claimed { return Err(Self::reconcile_enrollment()); }
                match previous {
                    Some(waiting) => { st.enrollments.insert(serial.to_string(), waiting); }
                    None => { st.enrollments.shift_remove(serial); }
                }
                st.delivery_revision += 1;
                st.dirty = true;
                drop(st);
                self.wake();
                self.sync_delivery()?;
                return Err(e);
            }
            Err(SignerErr::Down(_)) => return Err(Self::reconcile_enrollment()),
        };
        let state = pj::text_of(&answer, "state");
        match state.as_str() {
            "signed" if Self::signed_enrollment_matches(body, &answer) => {}
            "waiting" | "refused" => {}
            _ => return Err(Self::reconcile_enrollment()),
        }
        let mut st = self.st.lock();
        let current = st.enrollments.get_mut(serial).and_then(Value::as_object_mut);
        let Some(current) = current.filter(|r| r.get("state").and_then(Value::as_str) == Some("signing") && r.get("csr_pem") == body.get("csr_pem")) else {
            return Err(Self::reconcile_enrollment());
        };
        current.insert("state".into(), Value::from(state.as_str()));
        current.insert("origin".into(), Value::from(pj::s(&answer, "origin")));
        if state == "signed" {
            update(current, issued(&answer));
            current.shift_remove("reason");
        } else {
            current.insert("reason".into(), Value::from(m::reason(answer.get("reason"))));
            current.insert("needs_admin".into(), Value::Bool(true));
        }
        let reply = Self::bound_answer(current)?;
        if state == "waiting" && !by_admin {
            let event = Self::enroll_request(current);
            st.tell_admins(&event);
        }
        st.delivery_revision += 1;
        st.dirty = true;
        drop(st);
        self.wake();
        self.sync_delivery()?;
        Ok(reply)
    }

    fn enroll_request(row: &Obj) -> Obj {
        let mut event = obj([("type", Value::from("enroll_request"))]);
        for field in ["principal", "name", "device_label", "origin", "ts"] {
            event.insert(field.into(), row[field].clone());
        }
        event
    }

    #[allow(clippy::too_many_arguments)]
    pub fn enroll(&self, who: &Identity, csr_pem: Body, chain: Body, proof: Body, ts: Body, delivery: Body) -> R<Obj> {
        if !who.seed {
            return forbidden("only a new device's invite can ask for a first certificate");
        }
        let csr = load_csr(csr_pem)?;
        check_csr_person(&csr, who)?;
        let (device, label) = csr_device(&csr);
        if device.is_empty() {
            return bad("the certificate request does not name this device");
        }
        let serial = m::serial(&who.serial);
        let digest = match delivery {
            None => None,
            Some(Value::String(token)) if crate::codec::lower_hex_ok(token, 64) => Some(crate::codec::sha256_hex(token.as_bytes())),
            _ => return bad("invalid enrollment delivery token"),
        };
        let bound = digest.is_some();
        if bound { self.delivery_storage()?; }
        let pem = str_value(csr_pem);
        {
            let mut st = self.st.lock();
            if bound && st.enrolling.contains(&serial) {
                // Join the first submission rather than dispatch another signer request.
                let deadline = pj::mono() + crate::meet_tls::SIGNER_TIMEOUT;
                while st.enrolling.contains(&serial) {
                    let left = deadline - pj::mono();
                    if self.stopping() || left <= 0.0 { return Err(E::Status(503, "enrollment is in progress; retry shortly".into(), false)); }
                    st.wait_for(&self.cond, Duration::from_secs_f64(left));
                }
            }
            if let Some(answer) = Self::previous_enrollment(&st, who, &serial, &pem, digest.as_deref())? {
                if st.delivery_revision == st.delivery_saved { return Ok(answer); }
                drop(st);
                self.sync_delivery()?;
                return Ok(answer);
            }
            if !st.enrolling.insert(serial.clone()) { return Err(E::Status(503, "enrollment is in progress; retry shortly".into(), false)); }
        }
        let now = pj::now();
        let mut row = obj([
            ("seed_serial", Value::from(serial.clone())),
            ("principal", Value::from(who.principal.clone())),
            ("name", Value::from(who.name.clone())),
            ("token", Value::from(who.seed_token.clone())),
            ("csr_pem", Value::from(pem.as_str())),
            ("device", Value::from(device.clone())),
            ("device_label", Value::from(label)),
            ("ts", f(now)),
            ("state", Value::from("waiting")),
            ("origin", Value::from("")),
        ]);
        update(&mut row, proof_fields(who, chain, proof, ts));
        let result = if let Some(hash) = digest {
            row.insert("delivery_hash".into(), Value::from(hash));
            row.entry("requester_pem").or_insert_with(|| Value::from(who.cert_pem.as_str()));
            if proved(who, chain, proof) && self.signer_ready() {
                let body = obj([("csr_pem", Value::from(pem)), ("cert_pem", row["requester_pem"].clone()), ("proof", row["proof"].clone()), ("ts", row["proof_ts"].clone())]);
                let result = self.sign_bound_enrollment(&serial, row, &body, None);
                self.st.lock().enrolling.remove(&serial);
                self.wake();
                return result;
            }
            Ok(None)
        } else {
            self.ask_signer("sign_enrollment", who, chain, proof, ts, obj([("csr_pem", Value::from(pem.as_str()))]))
        };
        let mut st = self.st.lock();
        st.enrolling.remove(&serial);
        self.wake();
        let answer = result?;
        if !bound { Self::previous_enrollment(&st, who, &serial, &pem, None)?; }
        let signed = answer.as_ref().is_some_and(|a| pj::text_of(a, "state") == "signed");
        let origin = answer.as_ref().map(|a| pj::s(a, "origin")).unwrap_or_default();
        if let Some(a) = &answer {
            row.insert("origin".into(), Value::from(origin.as_str()));
            if signed {
                update(&mut row, issued(a));
                row.insert("state".into(), Value::from("signed"));
            } else {
                update(&mut row, obj([("needs_admin", Value::Bool(true)), ("reason", Value::from(m::reason(a.get("reason"))))]));
            }
        }
        if bound { st.delivery_revision += 1; }
        if !signed { st.tell_admins(&Self::enroll_request(&row)); }
        st.enrollments.insert(serial.clone(), Value::Object(row));
        st.dirty = true;
        drop(st);
        log_info(&format!(
            "enrollment {} principal={} device={device} seed={serial} origin={}",
            if signed { "signed by signer" } else { "requested" },
            who.principal,
            if origin.is_empty() { "-" } else { &origin }
        ));
        let mut reply = match answer {
            Some(a) if signed => with(&issued(&a), obj([("state", Value::from("signed"))])),
            _ => obj([("state", Value::from("waiting"))]),
        };
        if bound {
            self.sync_delivery()?;
            reply.insert("delivery_bound".into(), Value::Bool(true));
        }
        Ok(reply)
    }

    pub fn enroll_status(&self, who: &Identity) -> R<Obj> {
        if !who.seed {
            return forbidden("only a new device's invite can ask that");
        }
        let serial = m::serial(&who.serial);
        let mut st = self.st.lock();
        if st.consumed_seeds.contains_key(&serial) {
            return forbidden("this invite was already used");
        }
        let Some(row) = as_obj(st.enrollments.get(&serial)).cloned() else { return Err(E::NotFound("this device has not asked for its certificate yet".into())) };
        if row.contains_key("delivery_hash") { return forbidden("resume on the requesting device"); }
        match pj::text_of(&row, "state").as_str() {
            "signed" => {
                st.enrollments.shift_remove(&serial);
                st.consumed_seeds.insert(serial.clone(), f(pj::now()));
                st.dirty = true;
                drop(st);
                log_info(&format!("enrollment delivered principal={} device={} seed={serial}", who.principal, str_value(row.get("device"))));
                let get = |k: &str| row.get(k).cloned().ok_or_else(|| E::Gone(format!("'{k}'")));
                Ok(obj([("state", Value::from("signed")), ("cert_pem", get("cert_pem")?), ("ca_pem", get("ca_pem")?), ("chain_pem", row.get("chain_pem").cloned().unwrap_or(Value::from("")))]))
            }
            "refused" => Ok(obj([("state", Value::from("refused")), ("reason", row.get("reason").cloned().unwrap_or(Value::from("")))])),
            _ => Ok(obj([("state", Value::from("waiting"))])),
        }
    }

    pub fn admin_enrollments(&self, session: &str, who: &Identity) -> R<Obj> {
        let st = self.st.lock();
        st.check_admin(session, who)?;
        let protected = self.delivery_storage().is_ok();
        let rows = Self::rows_by_ts(&st.enrollments, |r| pj::text_of(r, "state") == "waiting" && !pj::truthy(r.get("needs_admin")) && (protected || !r.contains_key("delivery_hash")));
        let fields = ["seed_serial", "principal", "name", "token", "csr_pem", "device", "device_label", "ts"];
        let out = rows.iter().map(|r| Value::Object(fields.iter().map(|k| (k.to_string(), r.get(*k).cloned().unwrap_or(Value::Null))).collect())).collect();
        Ok(obj([("requests", Value::Array(out))]))
    }

    pub fn admin_enrolled(&self, session: &str, who: &Identity, seed_serial: &str, cert_pem: Body, ca_pem: Body, refused: Body) -> R<Obj> {
        let serial = m::serial(seed_serial);
        self.check_admin(session, who)?;
        let reason = m::reason(refused);
        let (csr_pem, principal, device) = {
            let st = self.st.lock();
            let Some(row) = as_obj(st.enrollments.get(&serial)) else { return Err(E::NotFound("no enrollment is waiting for that invite".into())) };
            if row.contains_key("installed_serial") || pj::text_of(row, "state") == "signed" {
                return Err(E::Conflict("that enrollment was already signed".into()));
            }
            if row.contains_key("delivery_hash") {
                self.delivery_storage()?;
                if pj::text_of(row, "state") != "waiting" {
                    return Err(E::Conflict("that enrollment is no longer waiting".into()));
                }
            }
            (row.get("csr_pem").cloned().unwrap_or(Value::Null), pj::text_of(row, "principal"), row.get("device").cloned().unwrap_or(Value::Null))
        };
        if reason.is_empty() {
            Self::check_enrollment_cert(cert_pem, ca_pem, &principal, &device, &csr_pem)?;
        }
        let mut st = self.st.lock();
        st.check_admin(session, who)?;
        let row = st.enrollments.get_mut(&serial).and_then(Value::as_object_mut);
        let Some(row) = row.filter(|r| {
            let state = pj::text_of(r, "state");
            state == "waiting" || (!r.contains_key("delivery_hash") && state != "signed")
        }) else { return Err(E::Conflict("that enrollment was already answered".into())) };
        if row.get("csr_pem") != Some(&csr_pem) {
            return bad("the device sent a new request meanwhile; read it again");
        }
        if !reason.is_empty() {
            update(row, obj([("state", Value::from("refused")), ("reason", Value::from(reason.clone()))]));
        } else {
            update(row, obj([("state", Value::from("signed")), ("cert_pem", Value::from(str_value(cert_pem))), ("ca_pem", Value::from(str_value(ca_pem)))]));
            row.shift_remove("reason");
        }
        let principal = pj::py_str(row.get("principal").unwrap_or(&Value::Null));
        let bound = row.contains_key("delivery_hash");
        if bound { st.delivery_revision += 1; }
        st.dirty = true;
        drop(st);
        if bound { self.sync_delivery()?; }
        log_info(&format!("enrollment {} principal={principal} seed={serial} by={}", if reason.is_empty() { "signed" } else { "refused" }, who.principal));
        Ok(obj([("ok", Value::Bool(true))]))
    }

    /// The certificate an issuer posted is for this enrollment: its email, its device and its key.
    fn check_enrollment_cert(cert_pem: Body, ca_pem: Body, principal: &str, device: &Value, csr_pem: &Value) -> R<()> {
        let (cert, _) = load_issued(cert_pem, ca_pem)?;
        if !cert_emails(&cert).iter().any(|e| e == principal) {
            return bad("the certificate is for a different email");
        }
        if m::uri_value(&cert.names.uris, m::DEVICE_URI_PREFIX) != *device {
            return bad("the certificate is not for the device that asked");
        }
        if cert.spki != load_csr(Some(csr_pem))?.spki {
            return bad("the certificate is not for the key that device made");
        }
        Ok(())
    }

    /// Resolve a protected enrollment left in `signing`: its certificate server answer was lost (the call failed
    /// after it was sent, the relay stopped during the call, or the answer was no decision). Signing again could
    /// issue twice, so only an admin who checked the certificate server's own record decides, with `outcome`:
    /// `signed` (the certificate it issued, checked against the request), `refused` (with a reason), or `waiting`
    /// (it issued nothing; the request goes back to the approval list). Refused while a call may be in flight.
    #[allow(clippy::too_many_arguments)]
    pub fn admin_resolve_enrollment(&self, session: &str, who: &Identity, seed_serial: &str, outcome: &str, cert_pem: Body, ca_pem: Body, reason: Body) -> R<Obj> {
        let serial = m::serial(seed_serial);
        self.check_admin(session, who)?;
        if !matches!(outcome, "signed" | "refused" | "waiting") {
            return bad("outcome must be signed, refused or waiting");
        }
        self.delivery_storage()?;
        let stuck = |st: &State| -> R<Obj> {
            let row = as_obj(st.enrollments.get(&serial)).filter(|r| r.contains_key("delivery_hash") && pj::text_of(r, "state") == "signing");
            let Some(row) = row else { return Err(E::NotFound("no enrollment for that invite needs reconciliation".into())) };
            if st.enrolling.contains(&serial) || pj::now() - pj::num(row, "ts") < Self::SIGNING_SETTLE {
                return Err(E::Conflict("the certificate server may still be answering; try again in a minute".into()));
            }
            Ok(row.clone())
        };
        let row = stuck(&self.st.lock())?;
        let csr_pem = row.get("csr_pem").cloned().unwrap_or(Value::Null);
        if outcome == "signed" {
            Self::check_enrollment_cert(cert_pem, ca_pem, &pj::text_of(&row, "principal"), row.get("device").unwrap_or(&Value::Null), &csr_pem)?;
        }
        let reason = m::reason(reason);
        let mut st = self.st.lock();
        st.check_admin(session, who)?;
        if stuck(&st)?.get("csr_pem") != Some(&csr_pem) {
            return Err(E::Conflict("that enrollment changed; read it again".into()));
        }
        let Some(current) = st.enrollments.get_mut(&serial).and_then(Value::as_object_mut) else { return Err(E::NotFound("no enrollment for that invite needs reconciliation".into())) };
        current.insert("state".into(), Value::from(outcome));
        match outcome {
            "signed" => {
                update(current, obj([("cert_pem", Value::from(str_value(cert_pem))), ("ca_pem", Value::from(str_value(ca_pem))), ("chain_pem", Value::from(""))]));
                current.shift_remove("reason");
            }
            "refused" => {
                current.insert("reason".into(), Value::from(if reason.is_empty() { "refused by an admin".to_string() } else { reason }));
            }
            _ => {
                current.insert("needs_admin".into(), Value::Bool(true));
                current.insert("reason".into(), Value::from(if reason.is_empty() { "returned for approval after the certificate server's answer was lost".to_string() } else { reason }));
                current.insert("ts".into(), f(pj::now()));
            }
        }
        st.delivery_revision += 1;
        st.dirty = true;
        drop(st);
        self.wake();
        self.sync_delivery()?;
        self.pending_changed("enroll", &serial, outcome);
        log_info(&format!("enrollment reconciled as {outcome} principal={} seed={serial} by={}", pj::text_of(&row, "principal"), who.principal));
        Ok(obj([("ok", Value::Bool(true)), ("state", Value::from(outcome))]))
    }

    // ── add a device ─────────────────────────────────────────────────────────────────────────────────────────

    #[allow(clippy::too_many_arguments)]
    pub fn devices_add(&self, session: &str, who: &Identity, csr_pem: Body, label: Body, chain: Body, proof: Body, ts: Body) -> R<Obj> {
        let label = m::label(label)?;
        self.check_session(session, who)?;
        let csr = load_csr(csr_pem)?;
        check_csr_person(&csr, who)?;
        let pem = str_value(csr_pem);
        let answer = self.ask_signer("issue_seed", who, chain, proof, ts, obj([("csr_pem", Value::from(pem.clone())), ("origin", Value::from("device")), ("label", Value::from(label.clone()))]))?;
        let now = pj::now();
        let rid = pj::token_hex(8);
        let mut st = self.st.lock();
        st.session(session, who)?;
        if let Some(a) = answer.as_ref().filter(|a| pj::text_of(a, "state") == "seeded") {
            let iss = issued(a);
            st.seeded.insert(
                rid.clone(),
                Value::Object(with(&iss, obj([("request", Value::from(rid.clone())), ("principal", Value::from(who.principal.clone())), ("from_device", Value::from(who.device.clone())), ("ts", f(now)), ("state", Value::from("seeded"))]))),
            );
            st.dirty = true;
            st.tell_device(&who.principal, &who.device, &with(&iss, obj([("type", Value::from("seeded")), ("request", Value::from(rid.clone()))])));
            drop(st);
            self.wake();
            log_info(&format!("new device seeded principal={} from={} request={rid} by=signer", who.principal, who.device));
            return Ok(with(&iss, obj([("request", Value::from(rid)), ("state", Value::from("seeded"))])));
        }
        let mut row = obj([
            ("id", Value::from(rid.clone())),
            ("principal", Value::from(who.principal.clone())),
            ("name", Value::from(who.name.clone())),
            ("csr_pem", Value::from(pem)),
            ("label", Value::from(label.clone())),
            ("from_device", Value::from(who.device.clone())),
            ("ts", f(now)),
        ]);
        update(&mut row, proof_fields(who, chain, proof, ts));
        if let Some(a) = &answer {
            update(&mut row, obj([("needs_admin", Value::Bool(true)), ("reason", Value::from(m::reason(a.get("reason"))))]));
        }
        st.seed_requests.insert(rid.clone(), Value::Object(row));
        st.dirty = true;
        st.tell_admins(&obj([("type", Value::from("seed_request")), ("principal", Value::from(who.principal.clone())), ("name", Value::from(who.name.clone())), ("label", Value::from(label)), ("ts", f(now))]));
        drop(st);
        self.wake();
        log_info(&format!("new device requested principal={} from={} request={rid}", who.principal, who.device));
        Ok(obj([("request", Value::from(rid)), ("state", Value::from("waiting"))]))
    }

    pub fn devices_add_status(&self, session: &str, who: &Identity, request: &str) -> R<Obj> {
        let st = self.st.lock();
        st.session(session, who)?;
        if as_obj(st.seed_requests.get(request)).map(|r| pj::text_of(r, "principal") == who.principal).unwrap_or(false) {
            return Ok(obj([("request", Value::from(request)), ("state", Value::from("waiting"))]));
        }
        let Some(a) = as_obj(st.seeded.get(request)).filter(|a| pj::text_of(a, "principal") == who.principal) else { return Err(E::NotFound("no such request".into())) };
        if pj::text_of(a, "state") == "refused" {
            return Ok(obj([("request", Value::from(request)), ("state", Value::from("refused")), ("reason", a.get("reason").cloned().unwrap_or(Value::from("")))]));
        }
        // A different device appearing in the directory does not spend this seed.
        if !st.consumed_seeds.is_empty() {
            if let Some(cert) = Cert::from_pem(&pj::s(a, "cert_pem")) {
                let serial = m::serial(&cert.serial);
                if st.consumed_seeds.contains_key(&serial) {
                    return Ok(obj([("request", Value::from(request)), ("state", Value::from("consumed")), ("seed_serial", Value::from(serial))]));
                }
            }
        }
        let get = |k: &str| a.get(k).cloned().ok_or_else(|| E::Gone(format!("'{k}'")));
        Ok(obj([("request", Value::from(request)), ("state", Value::from("seeded")), ("cert_pem", get("cert_pem")?), ("ca_pem", get("ca_pem")?), ("chain_pem", a.get("chain_pem").cloned().unwrap_or(Value::from("")))]))
    }

    pub fn admin_seed_requests(&self, session: &str, who: &Identity) -> R<Obj> {
        let st = self.st.lock();
        st.check_admin(session, who)?;
        let rows = Self::rows_by_ts(&st.seed_requests, |r| !pj::truthy(r.get("needs_admin")));
        Ok(obj([("requests", Value::Array(rows.into_iter().map(Value::Object).collect()))]))
    }

    pub fn admin_seeded(&self, session: &str, who: &Identity, request: &str, cert_pem: Body, ca_pem: Body, refused: Body) -> R<Obj> {
        self.check_admin(session, who)?;
        let reason = m::reason(refused);
        let gone = || E::NotFound("that request is no longer waiting".into());
        let row = as_obj(self.st.lock().seed_requests.get(request)).cloned().ok_or_else(gone)?;
        let principal = pj::text_of(&row, "principal");
        if reason.is_empty() {
            let (cert, _) = load_issued(cert_pem, ca_pem)?;
            if !cert_emails(&cert).contains(&principal) {
                return bad("the certificate is for a different email");
            }
            if m::uri_value(&cert.names.uris, m::SEED_URI_PREFIX).is_empty() {
                return bad("that is not a seed certificate");
            }
            if cert.spki != load_csr(row.get("csr_pem"))?.spki {
                return bad("the certificate is not for the key that was sent");
            }
        }
        let from_device = row.get("from_device").cloned().unwrap_or(Value::from(""));
        let mut answer = obj([("request", Value::from(request)), ("principal", Value::from(principal.clone())), ("from_device", from_device.clone()), ("ts", f(pj::now()))]);
        let event = if !reason.is_empty() {
            update(&mut answer, obj([("state", Value::from("refused")), ("reason", Value::from(reason.clone()))]));
            obj([("type", Value::from("seed_refused")), ("request", Value::from(request)), ("reason", Value::from(reason.clone()))])
        } else {
            update(&mut answer, obj([("state", Value::from("seeded")), ("cert_pem", Value::from(str_value(cert_pem))), ("ca_pem", Value::from(str_value(ca_pem)))]));
            obj([("type", Value::from("seeded")), ("request", Value::from(request)), ("cert_pem", Value::from(str_value(cert_pem))), ("ca_pem", Value::from(str_value(ca_pem)))])
        };
        let mut st = self.st.lock();
        if st.seed_requests.shift_remove(request).is_none() {
            return Err(gone());
        }
        st.seeded.insert(request.to_string(), Value::Object(answer));
        st.dirty = true;
        st.tell_device(&principal, &pj::py_str(&from_device), &event);
        drop(st);
        self.wake();
        log_info(&format!("new device {} principal={principal} request={request} by={}", if reason.is_empty() { "seeded" } else { "refused" }, who.principal));
        Ok(obj([("ok", Value::Bool(true))]))
    }

    pub fn admin_devices(&self, session: &str, who: &Identity) -> R<Obj> {
        let st = self.st.lock();
        st.check_admin(session, who)?;
        let mut live: IndexMap<(String, String), (String, String)> = IndexMap::new();
        for s in st.sessions.values() {
            if !s.who.device.is_empty() {
                live.entry((s.who.principal.clone(), s.who.device.clone())).or_insert((s.who.device_label.clone(), String::new()));
            }
        }
        for p in st.peers.values() {
            if !p.who.device.is_empty() {
                live.insert((p.who.principal.clone(), p.who.device.clone()), (p.who.device_label.clone(), p.room.clone()));
            }
        }
        let mut rows: IndexMap<(String, String), Obj> = IndexMap::new();
        for (principal, entry) in &st.directory {
            let Some(devices) = as_obj(Some(entry)).and_then(|e| as_obj(e.get("devices"))) else { continue };
            for (device, info) in devices {
                let Some(info) = info.as_object() else { continue };
                rows.insert(
                    (principal.clone(), device.clone()),
                    obj([
                        ("principal", Value::from(principal.clone())),
                        ("device", Value::from(device.clone())),
                        ("label", Value::from(pj::s(info, "label"))),
                        ("online", Value::Bool(false)),
                        ("room", Value::from("")),
                        ("last_seen", info.get("last_seen").cloned().unwrap_or(Value::from(0))),
                    ]),
                );
            }
        }
        let now = pj::now();
        for ((principal, device), (label, room)) in live {
            let row = rows.entry((principal.clone(), device.clone())).or_insert_with(|| obj([("principal", Value::from(principal)), ("device", Value::from(device)), ("label", Value::from(label.clone()))]));
            let label = if label.is_empty() { pj::s(row, "label") } else { label };
            update(row, obj([("online", Value::Bool(true)), ("room", Value::from(room)), ("last_seen", f(now)), ("label", Value::from(label))]));
        }
        rows.sort_keys();
        Ok(obj([("devices", Value::Array(rows.into_values().map(Value::Object).collect()))]))
    }

    // ── admin approvals ──────────────────────────────────────────────────────────────────────────────────────

    pub fn admin_pending(&self, session: &str, who: &Identity) -> R<Obj> {
        let (enrolls, stuck, seeds, renews, admins, in_flight) = {
            let st = self.st.lock();
            st.check_admin(session, who)?;
            let pick = |rows: &Obj, keep: &dyn Fn(&Obj) -> bool| -> Vec<Obj> { rows.values().filter_map(Value::as_object).filter(|r| keep(r)).cloned().collect() };
            let protected = self.delivery_storage().is_ok();
            let enrollments = pick(&st.enrollments, &|r| pj::text_of(r, "state") == "waiting" && (protected || !r.contains_key("delivery_hash")));
            let stuck = pick(&st.enrollments, &|r| pj::text_of(r, "state") == "signing" && r.contains_key("delivery_hash"));
            (enrollments, stuck, pick(&st.seed_requests, &|_| true), pick(&st.renewals, &|r| pj::truthy(r.get("needs_admin"))), st.admins.clone(), st.enrolling.clone())
        };
        // Protected enrollments whose certificate server answer was lost: `admin_resolve_enrollment` decides them
        // once `settled` (no call can still be in flight: none holds the serial, and the claim is older than the
        // longest call a relay that stopped mid-call could have left behind).
        let now = pj::now();
        let reconcile: Vec<Value> = stuck
            .iter()
            .map(|r| {
                let pem = pj::s(r, "csr_pem");
                Value::Object(obj([
                    ("kind", Value::from("enroll")),
                    ("id", Value::from(pj::s(r, "seed_serial"))),
                    ("principal", r.get("principal").cloned().unwrap_or(Value::from(""))),
                    ("name", r.get("name").cloned().unwrap_or(Value::from(""))),
                    ("device", r.get("device").cloned().unwrap_or(Value::from(""))),
                    ("device_label", r.get("device_label").cloned().unwrap_or(Value::from(""))),
                    ("check_code", Value::from(check_code(&pem))),
                    ("csr_sha256", Value::from(csr_hash(&pem))),
                    ("state", Value::from("signing")),
                    ("settled", Value::Bool(!in_flight.contains(&pj::s(r, "seed_serial")) && now - pj::num(r, "ts") >= Self::SIGNING_SETTLE)),
                    ("ts", r.get("ts").cloned().unwrap_or(Value::from(0))),
                ]))
            })
            .collect();
        let get = |r: &Obj, k: &str| r.get(k).cloned().unwrap_or(Value::from(""));
        // RC-1: whether the principal is a relay admin, so the console's auto approval leaves it to a person
        let admin = |r: &Obj| Value::Bool(admins.contains(&pj::s(r, "principal")));
        let mut items: Vec<Obj> = Vec::new();
        for r in &enrolls {
            let pem = pj::s(r, "csr_pem");
            items.push(obj([
                ("kind", Value::from("enroll")),
                ("id", Value::from(pj::s(r, "seed_serial"))),
                ("principal", get(r, "principal")),
                ("admin", admin(r)),
                ("name", get(r, "name")),
                ("device", get(r, "device")),
                ("device_label", get(r, "device_label")),
                ("label", get(r, "device_label")),
                ("origin", get(r, "origin")),
                ("check_code", Value::from(check_code(&pem))),
                ("csr_pem", Value::from(pem.clone())),
                ("csr_sha256", Value::from(csr_hash(&pem))),
                ("chain", Value::Bool(pj::truthy(r.get("chain")))),
                ("reason", get(r, "reason")),
                ("ts", r.get("ts").cloned().unwrap_or(Value::from(0))),
            ]));
        }
        for r in &seeds {
            let pem = pj::s(r, "csr_pem");
            items.push(obj([
                ("kind", Value::from("seed")),
                ("id", Value::from(pj::s(r, "id"))),
                ("principal", get(r, "principal")),
                ("admin", admin(r)),
                ("name", get(r, "name")),
                ("device", get(r, "from_device")),
                ("device_label", Value::from("")),
                ("label", get(r, "label")),
                ("origin", Value::from("device")),
                ("check_code", Value::from("")),
                ("csr_pem", Value::from(pem.clone())),
                ("csr_sha256", Value::from(csr_hash(&pem))),
                ("chain", Value::Bool(pj::truthy(r.get("chain")))),
                ("reason", get(r, "reason")),
                ("ts", r.get("ts").cloned().unwrap_or(Value::from(0))),
            ]));
        }
        for r in &renews {
            let pem = pj::s(r, "csr_pem");
            items.push(obj([
                ("kind", Value::from("renew")),
                ("id", Value::from(pj::s(r, "id"))),
                ("principal", get(r, "principal")),
                ("admin", admin(r)),
                ("name", get(r, "name")),
                ("device", get(r, "device")),
                ("device_label", get(r, "device_label")),
                ("label", get(r, "device_label")),
                ("origin", Value::from("")),
                ("check_code", Value::from("")),
                ("csr_pem", Value::from(pem.clone())),
                ("csr_sha256", Value::from(csr_hash(&pem))),
                ("chain", Value::Bool(pj::truthy(r.get("chain")))),
                ("reason", get(r, "reason")),
                ("ts", r.get("ts").cloned().unwrap_or(Value::from(0))),
            ]));
        }
        items.sort_by(|a, b| {
            let t = |o: &Obj| if pj::truthy(o.get("ts")) { pj::num(o, "ts") } else { 0.0 };
            t(a).partial_cmp(&t(b)).unwrap_or(std::cmp::Ordering::Equal)
        });
        Ok(obj([("items", Value::Array(items.into_iter().map(Value::Object).collect())), ("reconcile", Value::Array(reconcile))]))
    }

    fn pending_row(st: &State, kind: &str, id: &str) -> R<Obj> {
        let row = match kind {
            "enroll" => as_obj(st.enrollments.get(&m::serial(id))).filter(|r| pj::text_of(r, "state") == "waiting").cloned(),
            "seed" => as_obj(st.seed_requests.get(id)).cloned(),
            "renew" => st.renewals.values().filter_map(Value::as_object).find(|r| pj::text_of(r, "id") == id).cloned(),
            _ => return bad("kind must be enroll, seed or renew"),
        };
        row.ok_or_else(|| E::NotFound("that request is no longer waiting".into()))
    }

    fn pending_changed(&self, kind: &str, id: &str, state: &str) {
        let mut st = self.st.lock();
        st.tell_admins(&obj([("type", Value::from("pending_changed")), ("kind", Value::from(kind)), ("id", Value::from(id)), ("state", Value::from(state)), ("ts", f(pj::now()))]));
        drop(st);
        self.wake();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn admin_approve(&self, session: &str, who: &Identity, kind: &str, id: &str, csr_sha256: &str, decision: &str, reason: Body, proof: Body, ts: Body) -> R<Obj> {
        self.check_admin(session, who)?;
        if decision != "approve" && decision != "refuse" {
            return bad("decision must be approve or refuse");
        }
        let row = Self::pending_row(&self.st.lock(), kind, id)?;
        let bound = kind == "enroll" && row.contains_key("delivery_hash");
        if bound { self.delivery_storage()?; }
        let pem = pj::s(&row, "csr_pem");
        if csr_hash(&pem) != csr_sha256.to_lowercase() {
            return bad("that request changed since you read it; read it again");
        }
        let principal = pj::text_of(&row, "principal");
        let device = pj::s(&row, "device");
        if decision == "refuse" {
            let text = Some(m::reason(reason)).filter(|t| !t.is_empty()).unwrap_or_else(|| "refused by an admin".into());
            match kind {
                "enroll" => {
                    self.admin_enrolled(session, who, id, None, None, Some(&Value::from(text.clone())))?;
                }
                "seed" => {
                    self.admin_seeded(session, who, id, None, None, Some(&Value::from(text.clone())))?;
                }
                _ => {
                    let mut st = self.st.lock();
                    let key = m::key(&principal, &device);
                    if as_obj(st.renewals.get(&key)).map(|r| pj::text_of(r, "id") == id).unwrap_or(false) {
                        st.renewals.shift_remove(&key);
                        st.dirty = true;
                    }
                    st.tell_device(&principal, &device, &obj([("type", Value::from("renew_refused")), ("reason", Value::from(text.clone()))]));
                    drop(st);
                    self.wake();
                    log_info(&format!("renewal refused principal={principal} device={} by={}", str_value(row.get("device")), who.principal));
                }
            }
            self.pending_changed(kind, id, "refused");
            return Ok(obj([("ok", Value::Bool(true)), ("state", Value::from("refused"))]));
        }
        if !pj::truthy(row.get("chain")) {
            return Err(E::Conflict(OLD_APP.into()));
        }
        if who.cert_pem.is_empty() {
            return forbidden("approve from one of your devices");
        }
        if !self.signer_ready() {
            return Err(E::Unavailable(SIGNER_DOWN.into()));
        }
        let op = match kind {
            "enroll" => "sign_enrollment",
            "seed" => "issue_seed",
            _ => "sign_renewal",
        };
        let mut body = obj([
            ("csr_pem", row.get("csr_pem").cloned().unwrap_or(Value::Null)),
            ("cert_pem", row.get("requester_pem").cloned().unwrap_or(Value::from(""))),
            ("proof", row.get("proof").cloned().unwrap_or(Value::from(""))),
            ("ts", row.get("proof_ts").cloned().unwrap_or(Value::Null)),
            (
                "approval",
                Value::Object(obj([("cert_pem", Value::from(who.cert_pem.clone())), ("proof", Value::from(pj::str_or(proof))), ("ts", proof_ts(ts)), ("kind", Value::from(kind)), ("id", Value::from(id))])),
            ),
        ]);
        if kind == "seed" {
            update(&mut body, obj([("origin", Value::from("device")), ("label", row.get("label").cloned().unwrap_or(Value::from("")))]));
        }
        if bound {
            let reply = self.sign_bound_enrollment(&m::serial(id), row, &body, Some((session, who)))?;
            let state = pj::text_of(&reply, "state");
            self.pending_changed(kind, id, &state);
            if state != "signed" { return bad("the certificate server did not sign it"); }
            log_info(&format!("{kind} approved principal={principal} id={id} by={}", who.principal));
            return Ok(obj([("ok", Value::Bool(true)), ("state", Value::from(state))]));
        }
        let answer = self.signer_call(op, &body)?;
        let state = pj::text_of(&answer, "state");
        if state != "signed" && state != "seeded" {
            let why = pj::s(&answer, "reason");
            return bad(format!("the certificate server did not sign it: {}", if why.is_empty() { "no reason given".into() } else { why }));
        }
        let iss = issued(&answer);
        let now = pj::now();
        let mut st = self.st.lock();
        match kind {
            "enroll" => {
                let current = st.enrollments.get_mut(&m::serial(id)).and_then(Value::as_object_mut);
                let Some(current) = current.filter(|c| c.get("csr_pem") == row.get("csr_pem")) else { return Err(E::Conflict("the device sent a new request meanwhile; read it again".into())) };
                update(current, iss.clone());
                current.insert("state".into(), Value::from("signed"));
                current.shift_remove("reason");
            }
            "seed" => {
                if st.seed_requests.shift_remove(id).is_none() {
                    return Err(E::NotFound("that request is no longer waiting".into()));
                }
                let from = row.get("from_device").cloned().unwrap_or(Value::from(""));
                st.seeded.insert(id.to_string(), Value::Object(with(&iss, obj([("request", Value::from(id)), ("principal", Value::from(principal.clone())), ("from_device", from.clone()), ("ts", f(now)), ("state", Value::from("seeded"))]))));
                st.tell_device(&principal, &pj::py_str(&from), &with(&iss, obj([("type", Value::from("seeded")), ("request", Value::from(id))])));
            }
            _ => {
                let key = m::key(&principal, &device);
                st.renewals.shift_remove(&key);
                let renewed = with(&iss, obj([("device", Value::from(device.clone())), ("ts", f(now))]));
                st.renewed.insert(key, Value::Object(renewed.clone()));
                st.tell_device(&principal, &device, &with(&renewed, obj([("type", Value::from("renewed"))])));
            }
        }
        st.dirty = true;
        drop(st);
        self.wake();
        self.pending_changed(kind, id, &state);
        log_info(&format!("{kind} approved principal={principal} id={id} by={}", who.principal));
        Ok(obj([("ok", Value::Bool(true)), ("state", Value::from(state))]))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn admin_invite(&self, session: &str, who: &Identity, name: Body, email: Body, days: Body, seed_csr_pem: Body, proof: Body, ts: Body) -> R<Obj> {
        self.check_admin(session, who)?;
        let name = pj::squash(&pj::str_or(name));
        let email = m::principal(email);
        if name.is_empty() || !email.contains('@') {
            return bad("an invite needs a name and an email address");
        }
        let csr = load_csr(seed_csr_pem)?;
        let (cname, cemail) = csr_identity(&csr);
        if cname.trim() != name || cemail != email {
            return bad("the seed request must carry the invited name and email");
        }
        if who.cert_pem.is_empty() {
            return forbidden("invite from one of your devices");
        }
        if !self.signer_ready() {
            return Err(E::Unavailable(SIGNER_DOWN.into()));
        }
        let answer = self.signer_call(
            "issue_seed",
            &obj([
                ("csr_pem", Value::from(str_value(seed_csr_pem))),
                ("cert_pem", Value::from(who.cert_pem.clone())),
                ("proof", Value::from(pj::str_or(proof))),
                ("ts", proof_ts(ts)),
                ("origin", Value::from("issuer")),
                ("name", Value::from(name)),
                ("email", Value::from(email.clone())),
                ("days", days.cloned().unwrap_or(Value::Null)),
            ]),
        )?;
        log_info(&format!("invite issued for={email} by={} serial={}", who.principal, answer.get("serial").map(pj::py_str).unwrap_or_default()));
        let expires = Some(pj::s(&answer, "expires")).filter(|e| !e.is_empty()).unwrap_or_else(|| pj::s(&answer, "not_after"));
        Ok(with(&issued(&answer), obj([("serial", Value::from(pj::s(&answer, "serial"))), ("expires", Value::from(expires))])))
    }
}

// ── PR-2: presence for integrations (API-1 revision 8, docs/api/contract-r8-1f.md) ────────────────────────────

/// r8 1.1: availabilities from the lowest rank to the highest (1.3 step 3; `offline` lowest, as 4.2's merge).
const PR_AVAILABILITY_RANK: [&str; 5] = ["offline", "away", "available", "busy", "dnd"];
/// r8 1.3 step 3: activities from the lowest rank to the highest, for a tie on availability (`offline` and
/// `out_of_office`, which no candidate carries, lowest).
const PR_ACTIVITY_RANK: [&str; 9] = ["offline", "out_of_office", "away", "available", "busy", "dnd", "in_meeting", "in_call", "presenting"];
/// r8 1.2 item 5: what an application session may show (never `in_meeting` or `out_of_office`).
const PR_SESSION_AVAILABILITY: [&str; 4] = ["available", "busy", "dnd", "away"];
const PR_SESSION_ACTIVITY: [&str; 6] = ["available", "away", "busy", "dnd", "in_call", "presenting"];
/// r8 1.2 limits (times in ms).
const PR_BLOCKS_MAX: usize = 200;
const PR_BLOCK_SPAN_MS: i64 = 14 * 86_400_000;
const PR_BLOCK_PAST_MS: i64 = 86_400_000;
const PR_BLOCK_AHEAD_MS: i64 = 30 * 86_400_000;
const PR_SESSIONS_PER_CLIENT: usize = 8;
const PR_SESSIONS_MAX: usize = 64;
const PR_OOO_TEXT_MAX: usize = 280;
const PR_OOO_SPAN_MS: i64 = 366 * 86_400_000;
/// r8 4.3: an application session lasts `expires_in` seconds, from 300 (the default) to 14400.
const PR_EXPIRES_MIN: i64 = 300;
const PR_EXPIRES_MAX: i64 = 14_400;
/// r8 1.4: time-driven changes are looked for this often (seconds).
const PR_CHECK_EVERY: f64 = 15.0;
/// r8 4.7: at most one `presence.changed` per person this often (seconds).
const PR_EVENT_EVERY: f64 = 5.0;
/// r8 4.3 to 4.5: the kinds of `api-presence-write`, in the order section 7's metrics list them.
const PR_WRITE_KINDS: [&str; 4] = ["session", "clear", "calendar", "ooo"];
/// The state.json `ext` slot of the r8 1.2 stores.
const PR_EXT: &str = "presence";
/// r8 1.2 item 4 and 2.2: the origin of the person's own Hub, and the `by` of what the person set.
const PR_SELF: &str = "self";

/// r8 4.7: (availability, activity, out of office on).
type PrTriple = (&'static str, &'static str, bool);
const PR_OFFLINE: PrTriple = ("offline", "offline", false);

/// int(time.time() * 1000).
fn wall_ms() -> i64 {
    (pj::now() * 1000.0) as i64
}

/// The people `presence` events are about: not the console, web guests, bridge connectors or services.
fn pr_person_like(who: &Identity) -> bool {
    !(who.is_console() || who.guest || who.connector || who.is_service())
}

fn pr_at(list: &[&str], v: &str) -> usize {
    list.iter().position(|x| *x == v).unwrap_or(0)
}

/// r8 1.3 step 3 (and 4.2's merge): the rank of a view, availability first (dnd > busy > available > away >
/// offline), then activity on a tie (presenting > in_call > in_meeting > dnd > busy > available > away).
pub fn presence_rank(availability: &str, activity: &str) -> (usize, usize) {
    (pr_at(&PR_AVAILABILITY_RANK, availability), pr_at(&PR_ACTIVITY_RANK, activity))
}

/// The entry of `list` that `v` names.
fn pr_interned(list: &[&'static str], v: Option<&Value>) -> Option<&'static str> {
    let v = v?.as_str()?;
    list.iter().copied().find(|x| *x == v)
}

/// r8 4.2 and 4.6: `org`'s newest current policy covers `principal`, a person and not a service (the rule of API
/// holds, `pc_holds_prepare_api`).
fn pr_covers(policy: Option<&Obj>, principal: &str) -> bool {
    policy.is_some_and(|p| pc::service_kind(principal).is_empty() && crate::meet_org_policy::covers(p, principal))
}

/// r8 1.2 and 4.3 to 4.5: why a presence write is refused. The API answers 400 `bad-body`, 422 `presence-value` or
/// 422 `presence-limit`; a device route (2.1, 2.2) answers 400 with the same words.
#[derive(Debug)]
enum PrErr {
    Body(String),
    Value(String),
    Limit(String),
}

impl From<PrErr> for E {
    fn from(e: PrErr) -> E {
        match e {
            PrErr::Body(w) | PrErr::Value(w) | PrErr::Limit(w) => E::Bad(w),
        }
    }
}

impl From<PrErr> for crate::fleet_wire::Refusal {
    fn from(e: PrErr) -> crate::fleet_wire::Refusal {
        match e {
            PrErr::Body(w) => crate::fleet_wire::Refusal::new(400, "bad-body", &w),
            PrErr::Value(w) => crate::fleet_wire::Refusal::new(422, "presence-value", &w),
            PrErr::Limit(w) => crate::fleet_wire::Refusal::new(422, "presence-limit", &w),
        }
    }
}

/// r8 4.3 to 4.5: an API body names only these fields (a calendar's titles, attendees and bodies are never accepted).
fn pr_keys(body: &Obj, allowed: &[&str]) -> Result<(), PrErr> {
    match body.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(PrErr::Body(format!("{k} is not a field of this body ({})", allowed.join(", ")))),
        None => Ok(()),
    }
}

/// r8 2.1 and 4.4: one calendar block `{start, end, show}` (ms; `show` busy or oof).
fn pr_block(v: &Value) -> Result<PrBlock, PrErr> {
    let shape = || PrErr::Body("a calendar block is {start, end, show}: start and end in ms, show busy or oof".into());
    let o = v.as_object().ok_or_else(shape)?;
    if o.keys().any(|k| !["start", "end", "show"].contains(&k.as_str())) {
        return Err(shape());
    }
    let (Some(start), Some(end)) = (pj::as_int(o.get("start")), pj::as_int(o.get("end"))) else { return Err(shape()) };
    let oof = match o.get("show").and_then(Value::as_str) {
        Some("busy") => false,
        Some("oof") => true,
        _ => return Err(shape()),
    };
    Ok(PrBlock { start, end, oof })
}

/// r8 2.1 and 4.4: the blocks of a write, within the 1.2 limits at `now` (ms).
fn pr_blocks(v: Option<&Value>, now: i64) -> Result<Vec<PrBlock>, PrErr> {
    let Some(Value::Array(list)) = v else { return Err(PrErr::Body("blocks must be a list of {start, end, show}".into())) };
    if list.len() > PR_BLOCKS_MAX {
        return Err(PrErr::Limit(format!("a calendar sends at most {PR_BLOCKS_MAX} blocks")));
    }
    let mut out = Vec::with_capacity(list.len());
    for v in list {
        let b = pr_block(v)?;
        if b.start >= b.end {
            return Err(PrErr::Limit("a calendar block must end after it starts".into()));
        }
        if b.end.saturating_sub(b.start) > PR_BLOCK_SPAN_MS {
            return Err(PrErr::Limit("a calendar block is at most 14 days long".into()));
        }
        if b.end <= now - PR_BLOCK_PAST_MS || b.start >= now + PR_BLOCK_AHEAD_MS {
            return Err(PrErr::Limit("a calendar block must end after a day ago and start within 30 days".into()));
        }
        out.push(b);
    }
    Ok(out)
}

/// r8 4.3: a session id, `[A-Za-z0-9_-]{1,64}`.
fn pr_session_id(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

fn pr_session_of(body: &Obj) -> Result<String, PrErr> {
    body.get("session").and_then(Value::as_str).filter(|s| pr_session_id(s)).map(str::to_string).ok_or_else(|| PrErr::Body("session must be 1 to 64 of A-Z, a-z, 0-9, _ and -".into()))
}

/// r8 4.3 `{session, availability, activity, expires_in?}`: (session, availability, activity, seconds).
fn pr_app_session(body: &Obj) -> Result<(String, &'static str, &'static str, i64), PrErr> {
    pr_keys(body, &["session", "availability", "activity", "expires_in"])?;
    let session = pr_session_of(body)?;
    let value = |key: &str, list: &[&'static str]| -> Result<&'static str, PrErr> {
        let words = format!("{key} must be one of {}", list.join(", "));
        match body.get(key) {
            Some(Value::String(_)) => pr_interned(list, body.get(key)).ok_or(PrErr::Value(words)),
            _ => Err(PrErr::Body(words)),
        }
    };
    let availability = value("availability", &PR_SESSION_AVAILABILITY[..])?;
    let activity = value("activity", &PR_SESSION_ACTIVITY[..])?;
    let expires_in = match body.get("expires_in") {
        None | Some(Value::Null) => PR_EXPIRES_MIN,
        v => match pj::as_int(v) {
            Some(s) if (PR_EXPIRES_MIN..=PR_EXPIRES_MAX).contains(&s) => s,
            Some(_) => return Err(PrErr::Limit(format!("expires_in must be {PR_EXPIRES_MIN} to {PR_EXPIRES_MAX} seconds"))),
            None => return Err(PrErr::Body("expires_in must be a whole number of seconds".into())),
        },
    };
    Ok((session, availability, activity, expires_in))
}

/// r8 2.2 and 4.5 `{on, message?, from?, until?}` at `now` (ms): None for `on: false`, else (message, from, until)
/// with `from` now when absent.
fn pr_ooo(body: &Obj, now: i64) -> Result<Option<(String, i64, Option<i64>)>, PrErr> {
    let on = match body.get("on") {
        Some(Value::Bool(b)) => *b,
        _ => return Err(PrErr::Body("on must be true or false".into())),
    };
    if !on {
        return Ok(None);
    }
    let message = match body.get("message") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => pj::squash(s),
        Some(_) => return Err(PrErr::Body("message must be a short text".into())),
    };
    if pj::char_len(&message) > PR_OOO_TEXT_MAX || !pj::printable(&message) {
        return Err(PrErr::Limit(format!("an out of office message is at most {PR_OOO_TEXT_MAX} printable characters")));
    }
    let time = |key: &str| -> Result<Option<i64>, PrErr> {
        match body.get(key) {
            None | Some(Value::Null) => Ok(None),
            v => pj::as_int(v).filter(|t| *t >= 0).map(Some).ok_or_else(|| PrErr::Body(format!("{key} must be a time in ms"))),
        }
    };
    let from = time("from")?.unwrap_or(now);
    let until = time("until")?;
    if let Some(u) = until {
        if u <= from {
            return Err(PrErr::Limit("until must be after from".into()));
        }
        if u - from > PR_OOO_SPAN_MS {
            return Err(PrErr::Limit("an out of office lasts at most 366 days".into()));
        }
    }
    Ok(Some((message, from, until)))
}

/// r8 1.2 item 4: one calendar block (ms); `oof` for `show: oof`, else `busy`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PrBlock {
    start: i64,
    end: i64,
    oof: bool,
}

impl PrBlock {
    fn live(&self, now: i64) -> bool {
        self.start <= now && now < self.end
    }

    fn value(&self) -> Value {
        let show = if self.oof { "oof" } else { "busy" };
        serde_json::json!({"start": self.start, "end": self.end, "show": show})
    }
}

/// r8 1.2 item 4: the blocks of one origin (`self` or an API client id): the name an `oof` block shows as `by` (`self`
/// or the client's name), the client's org ("" for `self`) and when they were written (ms).
#[derive(Clone, Debug)]
struct PrCalendar {
    name: String,
    org: String,
    set_at: i64,
    blocks: Vec<PrBlock>,
}

/// r8 1.2 item 5: an application session an API client keeps for a person (`expires` in ms).
#[derive(Clone, Debug)]
struct PrSession {
    client: String,
    name: String,
    org: String,
    session: String,
    availability: &'static str,
    activity: &'static str,
    expires: i64,
}

/// r8 1.2 item 6: out of office (ms). `by` is `self` or the client's name; `client` and `org` name the API client
/// that set it ("" when the person did, or for an `oof` block of `self`).
#[derive(Clone, Debug, PartialEq)]
struct PrOoo {
    message: String,
    from: Option<i64>,
    until: Option<i64>,
    by: String,
    client: String,
    org: String,
    set_at: i64,
}

impl PrOoo {
    /// On at `now`: `from <= now < until`, absent bounds open.
    fn on(&self, now: i64) -> bool {
        self.from.is_none_or(|f| f <= now) && self.until.is_none_or(|u| now < u)
    }

    /// r8 1.1, what devices see: `{message?, until?, by}`.
    fn device(&self) -> Value {
        let mut out = Obj::new();
        if !self.message.is_empty() {
            out.insert("message".into(), Value::from(self.message.clone()));
        }
        if let Some(u) = self.until {
            out.insert("until".into(), Value::from(u));
        }
        out.insert("by".into(), Value::from(self.by.clone()));
        Value::Object(out)
    }

    /// r8 4.1 and 5 (`api-presence`): `{message?, from?, until?, by, set_at}`.
    fn api(&self) -> Value {
        let mut out = Obj::new();
        if !self.message.is_empty() {
            out.insert("message".into(), Value::from(self.message.clone()));
        }
        if let Some(t) = self.from {
            out.insert("from".into(), Value::from(t));
        }
        if let Some(u) = self.until {
            out.insert("until".into(), Value::from(u));
        }
        out.insert("by".into(), Value::from(self.by.clone()));
        out.insert("set_at".into(), Value::from(self.set_at));
        Value::Object(out)
    }

    /// state.json.
    fn stored(&self) -> Value {
        let mut out = obj([("message", Value::from(self.message.clone()))]);
        if let Some(t) = self.from {
            out.insert("from".into(), Value::from(t));
        }
        if let Some(u) = self.until {
            out.insert("until".into(), Value::from(u));
        }
        out.insert("by".into(), Value::from(self.by.clone()));
        out.insert("client".into(), Value::from(self.client.clone()));
        out.insert("org".into(), Value::from(self.org.clone()));
        out.insert("set_at".into(), Value::from(self.set_at));
        Value::Object(out)
    }

    fn of_stored(o: &Obj) -> PrOoo {
        PrOoo {
            message: pj::text_of(o, "message"),
            from: pj::as_int(o.get("from")),
            until: pj::as_int(o.get("until")),
            by: pj::text_of(o, "by"),
            client: pj::text_of(o, "client"),
            org: pj::text_of(o, "org"),
            set_at: pj::as_int(o.get("set_at")).unwrap_or(0),
        }
    }
}

/// r8 1.2 items 4 to 6 of one person: calendar blocks by origin, application sessions, out of office.
#[derive(Clone, Debug, Default)]
struct PrPerson {
    calendars: IndexMap<String, PrCalendar>,
    sessions: Vec<PrSession>,
    ooo: Option<PrOoo>,
}

impl PrPerson {
    fn is_empty(&self) -> bool {
        self.calendars.is_empty() && self.sessions.is_empty() && self.ooo.is_none()
    }

    fn size(&self) -> usize {
        self.calendars.values().map(|c| c.blocks.len()).sum::<usize>() + self.sessions.len() + usize::from(self.ooo.is_some())
    }

    /// r8 1.2: what ended by `now` (ms) goes (blocks past their end, sessions past `expires`, out of office past
    /// `until`); true when something went.
    fn expire(&mut self, now: i64) -> bool {
        let before = self.size();
        for c in self.calendars.values_mut() {
            c.blocks.retain(|b| b.end > now);
        }
        self.calendars.retain(|_, c| !c.blocks.is_empty());
        self.sessions.retain(|s| s.expires > now);
        if self.ooo.as_ref().is_some_and(|o| o.until.is_some_and(|u| u <= now)) {
            self.ooo = None;
        }
        self.size() != before
    }

    /// state.json `ext.presence[principal]`.
    fn value(&self) -> Value {
        let mut out = Obj::new();
        if !self.calendars.is_empty() {
            let calendars: Obj = self
                .calendars
                .iter()
                .map(|(origin, c)| {
                    let blocks: Vec<Value> = c.blocks.iter().map(PrBlock::value).collect();
                    (origin.clone(), serde_json::json!({"name": c.name, "org": c.org, "set_at": c.set_at, "blocks": blocks}))
                })
                .collect();
            out.insert("calendars".into(), Value::Object(calendars));
        }
        if !self.sessions.is_empty() {
            let sessions: Vec<Value> = self
                .sessions
                .iter()
                .map(|s| serde_json::json!({"client": s.client, "name": s.name, "org": s.org, "session": s.session, "availability": s.availability, "activity": s.activity, "expires": s.expires}))
                .collect();
            out.insert("sessions".into(), Value::Array(sessions));
        }
        if let Some(r) = &self.ooo {
            out.insert("ooo".into(), r.stored());
        }
        Value::Object(out)
    }

    /// `value` read back; None when any part is unreadable.
    fn of_value(v: &Value) -> Option<PrPerson> {
        let o = v.as_object()?;
        let mut out = PrPerson::default();
        for (origin, c) in as_obj(o.get("calendars")).into_iter().flatten() {
            let c = c.as_object()?;
            let blocks = c.get("blocks")?.as_array()?.iter().map(|b| pr_block(b).ok()).collect::<Option<Vec<PrBlock>>>()?;
            out.calendars.insert(origin.clone(), PrCalendar { name: pj::text_of(c, "name"), org: pj::text_of(c, "org"), set_at: pj::as_int(c.get("set_at")).unwrap_or(0), blocks });
        }
        for s in o.get("sessions").and_then(Value::as_array).into_iter().flatten() {
            let s = s.as_object()?;
            out.sessions.push(PrSession {
                client: pj::text_of(s, "client"),
                name: pj::text_of(s, "name"),
                org: pj::text_of(s, "org"),
                session: pj::text_of(s, "session"),
                availability: pr_interned(&PR_SESSION_AVAILABILITY, s.get("availability"))?,
                activity: pr_interned(&PR_SESSION_ACTIVITY, s.get("activity"))?,
                expires: pj::as_int(s.get("expires"))?,
            });
        }
        out.ooo = as_obj(o.get("ooo")).map(PrOoo::of_stored);
        Some(out)
    }
}

/// r8 1.3: what is shown of a person (`presence_view`): availability, activity and the out of office on now.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PrView {
    availability: &'static str,
    activity: &'static str,
    ooo: Option<PrOoo>,
}

impl PrView {
    fn offline() -> PrView {
        PrView { availability: "offline", activity: "offline", ooo: None }
    }

    fn triple(&self) -> PrTriple {
        (self.availability, self.activity, self.ooo.is_some())
    }

    /// r8 1.1 for devices: null, or `{message?, until?, by}`.
    fn ooo_device(&self) -> Value {
        self.ooo.as_ref().map(PrOoo::device).unwrap_or(Value::Null)
    }

    /// r8 4.1 for the API: null, or `{message?, from?, until?, by, set_at}`.
    fn ooo_api(&self) -> Value {
        self.ooo.as_ref().map(PrOoo::api).unwrap_or(Value::Null)
    }

    /// r8 1.4: `availability`, `activity` and `out_of_office` of a hello entry or the `/v1/activity` answer.
    fn insert_into(&self, out: &mut Obj) {
        out.insert("availability".into(), Value::from(self.availability));
        out.insert("activity".into(), Value::from(self.activity));
        out.insert("out_of_office".into(), self.ooo_device());
    }
}

impl State {
    /// r8 1.3 `presence_view(principal, now)` (ms).
    pub(crate) fn presence_view(&self, principal: &str, now: i64) -> PrView {
        self.pr_view(principal, now, self.pr_in_meeting(principal, now))
    }

    /// r8 1.3, told whether a Lucid meeting occurrence holds the person at `now` (callers showing many people find
    /// those once, `pr_meeting_people`).
    fn pr_view(&self, principal: &str, now: i64, in_meeting: bool) -> PrView {
        self.pr_view_from(principal, now, in_meeting, self.peers_of(principal), self.sessions_of(principal))
    }

    /// `pr_view` from the person's own peers and sessions (a scan, or a PeopleIndex).
    fn pr_view_from<'p>(&self, principal: &str, now: i64, in_meeting: bool, peers: impl Iterator<Item = &'p Peer> + Clone, sessions: impl Iterator<Item = &'p Session>) -> PrView {
        let mut best: Option<(&'static str, &'static str)> = None;
        let mut offer = |pair: (&'static str, &'static str)| {
            if best.is_none_or(|b| presence_rank(pair.0, pair.1) > presence_rank(b.0, b.1)) {
                best = Some(pair);
            }
        };
        // PR-1: available, away, or no candidate when offline
        match self.presence_from(principal, now as f64 / 1000.0, peers.clone(), sessions).0 {
            "available" => offer(("available", "available")),
            "away" => offer(("away", "away")),
            _ => {}
        }
        // 1.2 item 3: a room
        for p in peers {
            offer(self.pr_room(p));
        }
        // 1.2 item 4: a `busy` block or a Lucid meeting occurrence in progress
        let kept = self.presence.get(principal);
        if in_meeting || kept.is_some_and(|k| k.calendars.values().any(|c| c.blocks.iter().any(|b| !b.oof && b.live(now)))) {
            offer(("busy", "in_meeting"));
        }
        // 1.2 item 5: each live application session
        for s in kept.into_iter().flat_map(|k| k.sessions.iter()).filter(|s| s.expires > now) {
            offer((s.availability, s.activity));
        }
        let (availability, mut activity) = match best {
            // step 1
            None => ("offline", "offline"),
            Some(pair) => {
                // step 2: the state the person sets wins over every session; step 3: the highest ranked candidate
                let manual = self.statuses.get(principal).filter(|s| parity::status_live(s, now)).and_then(|s| pr_interned(&STATUS_STATES, s.get("state")));
                match manual {
                    Some(state) => (state, state),
                    None => pair,
                }
            }
        };
        // step 4: the record, else an `oof` block in progress
        let ooo = kept.and_then(|k| k.ooo.as_ref()).filter(|o| o.on(now)).cloned().or_else(|| {
            kept.and_then(|k| k.calendars.iter().find(|(_, c)| c.blocks.iter().any(|b| b.oof && b.live(now)))).map(|(origin, c)| PrOoo {
                message: String::new(),
                from: None,
                until: None,
                by: c.name.clone(),
                client: if origin.as_str() == PR_SELF { String::new() } else { origin.clone() },
                org: c.org.clone(),
                set_at: c.set_at,
            })
        });
        if ooo.is_some() && matches!(activity, "available" | "away" | "offline") {
            activity = "out_of_office";
        }
        PrView { availability, activity, ooo }
    }

    /// r8 1.2 item 3: a peer's candidate: presenting when it is the room's stage presenter, else in a meeting when the
    /// room is a scheduled meeting's, else in a call.
    fn pr_room(&self, p: &Peer) -> (&'static str, &'static str) {
        let presenter = self.stages.get(&p.room).and_then(|s| s.get("presenter")).filter(|v| v.is_object()).map(entry_peer);
        if presenter == Some(p.peer_id.as_str()) {
            ("dnd", "presenting")
        } else if self.meetings.contains_key(&p.room) {
            ("busy", "in_meeting")
        } else {
            ("busy", "in_call")
        }
    }

    /// r8 1.2 item 4: an occurrence of a meeting the person organizes or accepted is in progress at `now` (ms).
    fn pr_in_meeting(&self, principal: &str, now: i64) -> bool {
        let t = now as f64 / 1000.0;
        self.meetings.values().filter_map(Value::as_object).any(|m| meetings::meeting_accepted(m).iter().any(|p| p == principal) && meetings::meeting_in_progress(m, t))
    }

    /// r8 1.2 item 4: everyone a Lucid meeting occurrence holds at `now` (ms).
    fn pr_meeting_people(&self, now: i64) -> HashSet<String> {
        let t = now as f64 / 1000.0;
        self.meetings.values().filter_map(Value::as_object).filter(|m| meetings::meeting_in_progress(m, t)).flat_map(meetings::meeting_accepted).collect()
    }

    /// r8 1.4 and 4.7: `view` was announced for this person at `now` (wall seconds). A change of the 4.7 triple
    /// raises `presence.changed` at once, or at the end of the person's 5 s window with the latest state.
    fn pr_note(&mut self, principal: &str, view: &PrView, now: f64) {
        let old = if *view == PrView::offline() { self.pr_shown.remove(principal) } else { self.pr_shown.insert(principal.to_string(), view.clone()) };
        if old.map(|v| v.triple()).unwrap_or(PR_OFFLINE) != view.triple() {
            self.pr_pending.insert(principal.to_string());
            self.pr_flush(now);
        }
    }

    /// r8 4.7: the `presence.changed` events due at `now` (wall seconds), owned by the person, so the org whose policy
    /// covers them gets it (none is raised for a person no current policy covers).
    fn pr_flush(&mut self, now: f64) {
        let due: Vec<String> = self.pr_pending.iter().filter(|p| self.pr_emitted.get(p.as_str()).is_none_or(|(_, at)| now - at >= PR_EVENT_EVERY)).cloned().collect();
        if due.is_empty() {
            return;
        }
        let policies = self.pc_current();
        for p in due {
            self.pr_pending.remove(&p);
            let current = self.pr_shown.get(&p).map(PrView::triple).unwrap_or(PR_OFFLINE);
            let sent = self.pr_emitted.get(&p).map(|(t, _)| *t).unwrap_or(PR_OFFLINE);
            if current == sent || pc::covering(&policies, &p).is_none() {
                continue;
            }
            let data = serde_json::json!({"principal": p, "availability": current.0, "activity": current.1, "out_of_office": current.2});
            self.pa_event("presence.changed", data, p.clone());
            self.pr_emitted.insert(p, (current, now));
        }
        self.pr_emitted.retain(|_, (t, at)| *t != PR_OFFLINE || now - *at < PR_EVENT_EVERY);
    }

    /// r8 1.4: a `presence` event about this person when what 1.3 shows at `now` (ms) is not what was last announced.
    fn pr_recheck(&mut self, principal: &str, now: i64) {
        let view = self.presence_view(principal, now);
        if self.pr_shown.get(principal).cloned().unwrap_or_else(PrView::offline) != view {
            self.tell_presence_at(principal, now);
        }
    }

    /// r8 1.4 (the reaper, at most every 15 s; `now` in wall seconds): what ended goes (1.2), then everyone whose view
    /// changed with time alone (a block, an occurrence, a session or an out of office starting or ending) is announced.
    fn pr_check(&mut self, now: f64) {
        if now - self.pr_checked < PR_CHECK_EVERY {
            return;
        }
        self.pr_checked = now;
        let ms = (now * 1000.0) as i64;
        let mut people = self.pr_expire(ms);
        let busy = self.pr_meeting_people(ms);
        people.extend(self.pr_shown.keys().cloned());
        people.extend(self.presence.keys().cloned());
        people.extend(busy.iter().cloned());
        people.sort();
        people.dedup();
        for p in people {
            let view = self.pr_view(&p, ms, busy.contains(&p));
            if self.pr_shown.get(&p).cloned().unwrap_or_else(PrView::offline) != view {
                self.tell_presence_at(&p, ms);
            }
        }
    }

    /// r8 1.2: what ended by `now` (ms) goes; the people it touched.
    fn pr_expire(&mut self, now: i64) -> Vec<String> {
        let mut touched = Vec::new();
        for (p, k) in self.presence.iter_mut() {
            if k.expire(now) {
                touched.push(p.clone());
            }
        }
        self.presence.retain(|_, k| !k.is_empty());
        if !touched.is_empty() {
            self.dirty = true;
        }
        touched
    }

    /// r8 1.2: the stores from state.json `ext.presence`, without what ended while the relay was down.
    fn pr_load(&mut self, now: i64) {
        for (principal, v) in as_obj(self.ext.get(PR_EXT)).into_iter().flatten() {
            match PrPerson::of_value(v) {
                Some(mut k) => {
                    k.expire(now);
                    if !k.is_empty() {
                        self.presence.insert(principal.clone(), k);
                    }
                }
                None => log_warn(&format!("state file: presence of {} unreadable; ignored", kv(principal))),
            }
        }
    }

    /// state.json `ext`, with the r8 stores in `ext.presence` (absent while there are none).
    fn pr_ext(&self) -> Obj {
        let mut ext = self.ext.clone();
        if self.presence.is_empty() {
            ext.shift_remove(PR_EXT);
        } else {
            ext.insert(PR_EXT.into(), Value::Object(self.presence.iter().map(|(p, k)| (p.clone(), k.value())).collect()));
        }
        ext
    }

    /// A person's stores changed: an empty entry goes, and state.json is written.
    fn pr_tidy(&mut self, principal: &str) {
        if self.presence.get(principal).is_some_and(PrPerson::is_empty) {
            self.presence.shift_remove(principal);
        }
        self.dirty = true;
    }

    /// r8 2.1 and 4.4: the blocks of `origin` replaced (an empty list clears them).
    fn pr_put_calendar(&mut self, principal: &str, origin: &str, name: &str, org: &str, blocks: Vec<PrBlock>, now: i64) {
        let k = self.presence.entry(principal.to_string()).or_default();
        if blocks.is_empty() {
            k.calendars.shift_remove(origin);
        } else {
            k.calendars.insert(origin.to_string(), PrCalendar { name: name.to_string(), org: org.to_string(), set_at: now, blocks });
        }
        self.pr_tidy(principal);
    }

    /// r8 4.3: an application session set; an existing (client, session) is replaced and renewed. 1.2's 8 per client
    /// and 64 per person count the live ones at `now` (ms).
    fn pr_put_session(&mut self, principal: &str, row: PrSession, now: i64) -> Result<(), PrErr> {
        let k = self.presence.entry(principal.to_string()).or_default();
        k.sessions.retain(|s| s.expires > now);
        let r = match k.sessions.iter().position(|s| s.client == row.client && s.session == row.session) {
            Some(i) => {
                k.sessions[i] = row;
                Ok(())
            }
            None if k.sessions.iter().filter(|s| s.client == row.client).count() >= PR_SESSIONS_PER_CLIENT => {
                Err(PrErr::Limit(format!("a client keeps at most {PR_SESSIONS_PER_CLIENT} sessions for a person")))
            }
            None if k.sessions.len() >= PR_SESSIONS_MAX => Err(PrErr::Limit(format!("a person has at most {PR_SESSIONS_MAX} application sessions"))),
            None => {
                k.sessions.push(row);
                Ok(())
            }
        };
        self.pr_tidy(principal);
        r
    }

    /// r8 4.3 `clear`: whether the client's session was there.
    fn pr_drop_session(&mut self, principal: &str, client: &str, session: &str) -> bool {
        let Some(k) = self.presence.get_mut(principal) else { return false };
        let before = k.sessions.len();
        k.sessions.retain(|s| !(s.client == client && s.session == session));
        let cleared = k.sessions.len() != before;
        self.pr_tidy(principal);
        cleared
    }

    /// r8 2.2 and 4.5: the out of office set (last writer wins) or cleared, whoever set it.
    fn pr_put_ooo(&mut self, principal: &str, record: Option<PrOoo>) {
        self.presence.entry(principal.to_string()).or_default().ooo = record;
        self.pr_tidy(principal);
    }

    /// r8 4.2, 4.6 and 5: `org`'s newest current policy (None: it covers nobody), once `org` is one this relay
    /// serves (403 `org-not-served`, as every api op: `api_fleet_request`).
    fn pr_org_policy(&mut self, org: &str) -> Result<Option<Obj>, crate::fleet_wire::Refusal> {
        if !self.organizations.values().any(|v| v.get("id").and_then(Value::as_str) == Some(org)) {
            return Err(crate::fleet_wire::Refusal::new(403, "org-not-served", "This relay does not serve that organization."));
        }
        Ok(self.pc_current().into_iter().find(|p| p.get("org").and_then(Value::as_str) == Some(org)))
    }

    /// r8 4.1 and 5 `api-presence`: one person's object (the console adds `relay`).
    fn pr_api_view(&self, principal: &str, now: i64) -> Value {
        let view = self.presence_view(principal, now);
        let (presence, mobile) = self.presence_of_at(principal, now as f64 / 1000.0);
        let status = self.statuses.get(principal).filter(|s| s.is_object() && parity::status_live(s, now)).cloned().unwrap_or(Value::Null);
        let ooo = view.ooo_api();
        serde_json::json!({"principal": principal, "availability": view.availability, "activity": view.activity, "out_of_office": ooo, "status": status, "presence": presence, "mobile": mobile})
    }
}

impl Hub {
    /// r8 2.1 `POST /v1/presence/calendar {session, blocks}`: the caller's own `self` blocks replaced (an empty list
    /// clears them) -> `{ok, blocks}`. Every session hears `presence` when what the person shows changed.
    pub fn presence_calendar(&self, session: &str, who: &Identity, blocks: Body) -> R<Obj> {
        let now = wall_ms();
        let blocks = pr_blocks(blocks, now)?;
        let count = blocks.len();
        let mut st = self.st.lock();
        st.session(session, who)?;
        let before = st.pstate(&who.principal);
        st.pr_put_calendar(&who.principal, PR_SELF, PR_SELF, "", blocks, now);
        st.presence_changed(&who.principal, &before);
        drop(st);
        self.wake();
        Ok(obj([("ok", Value::Bool(true)), ("blocks", Value::from(count))]))
    }

    /// r8 2.2 `POST /v1/ooo {session, on, message?, from?, until?}`: `on: false` clears the person's out of office
    /// (whoever set it); `on: true` sets it `by: "self"` -> `{ok, out_of_office}` (null when it is not on now).
    pub fn presence_ooo(&self, session: &str, who: &Identity, body: &Obj) -> R<Obj> {
        let now = wall_ms();
        let record = pr_ooo(body, now)?;
        let on = record.is_some();
        let mut st = self.st.lock();
        st.session(session, who)?;
        let before = st.pstate(&who.principal);
        st.pr_put_ooo(&who.principal, record.map(|(message, from, until)| PrOoo { message, from: Some(from), until, by: PR_SELF.into(), client: String::new(), org: String::new(), set_at: now }));
        st.presence_changed(&who.principal, &before);
        let shown = st.presence_view(&who.principal, now).ooo_device();
        drop(st);
        self.wake();
        log_info(&format!("ooo principal={} on={}", who.principal, if on { "yes" } else { "no" }));
        Ok(obj([("ok", Value::Bool(true)), ("out_of_office", shown)]))
    }

    /// Tests: `principal` is a person of `org`, so this hub serves `org` (r8 5 `org-not-served`).
    #[cfg(test)]
    pub(crate) fn pr_test_serve(&self, org: &str, principal: &str) {
        self.st.lock().organizations.insert(principal.to_string(), serde_json::json!({"id": org, "label": org}));
    }

    /// r8 4.2 / 5 `api-presence`: 1.3 views of people `org`'s pinned policy covers. `people` non-empty: those (uncovered ones omitted); else every covered directory person sorted by principal after `after`, at most `limit`.
    /// Answer {"presence": [{"principal","availability","activity","out_of_office": null | {"message"?,"from"?,"until"?,"by","set_at"},"status": null | {...},"presence","mobile"}], "next"?: "<last principal>"}
    pub fn api_presence_read(&self, org: &str, people: &[String], after: Option<&str>, limit: usize) -> Result<serde_json::Value, crate::fleet_wire::Refusal> {
        let now = wall_ms();
        let mut st = self.st.lock();
        let policy = st.pr_org_policy(org)?;
        let covered = |p: &str| pr_covers(policy.as_ref(), p);
        let mut next = None;
        let chosen: Vec<String> = if people.is_empty() {
            let mut all: Vec<String> = st.directory.keys().filter(|p| after.is_none_or(|a| p.as_str() > a) && covered(p.as_str())).cloned().collect();
            all.sort();
            if all.len() > limit {
                all.truncate(limit);
                next = all.last().cloned();
            }
            all
        } else {
            people.iter().map(|p| p.trim().to_lowercase()).filter(|p| covered(p.as_str())).collect()
        };
        let list: Vec<Value> = chosen.iter().map(|p| st.pr_api_view(p, now)).collect();
        drop(st);
        let mut out = serde_json::json!({ "presence": list });
        if let Some(n) = next {
            out["next"] = Value::from(n);
        }
        Ok(out)
    }

    /// r8 4.3 to 4.5 / 5 `api-presence-write`: kind "session" | "clear" | "calendar" | "ooo"; `body` is the API body (for "clear": {"session"}). Refusals: 403 not-covered, 403 org-not-served (as every api op), 422 presence-value / presence-limit, 400 bad-body. Answer: the per-route answer fields without "relays"/"partial".
    pub fn api_presence_write(&self, org: &str, client_id: &str, client_name: &str, principal: &str, kind: &str, body: &serde_json::Value) -> Result<serde_json::Value, crate::fleet_wire::Refusal> {
        let principal = principal.trim().to_lowercase();
        let Some(body) = body.as_object() else { return Err(PrErr::Body("the body must be a JSON object".into()).into()) };
        let now = wall_ms();
        let mut st = self.st.lock();
        let policy = st.pr_org_policy(org)?;
        if !pr_covers(policy.as_ref(), &principal) {
            return Err(crate::fleet_wire::Refusal::new(403, "not-covered", "A principal is not covered by the organization's policy."));
        }
        let before = st.pstate(&principal);
        let answer = match kind {
            "session" => {
                let (session, availability, activity, seconds) = pr_app_session(body)?;
                let expires = now + seconds * 1000;
                let row = PrSession { client: client_id.to_string(), name: client_name.to_string(), org: org.to_string(), session: session.clone(), availability, activity, expires };
                st.pr_put_session(&principal, row, now)?;
                serde_json::json!({"session": session, "expires": expires})
            }
            "clear" => {
                pr_keys(body, &["session"])?;
                let session = pr_session_of(body)?;
                let cleared = st.pr_drop_session(&principal, client_id, &session);
                serde_json::json!({"cleared": cleared})
            }
            "calendar" => {
                pr_keys(body, &["blocks"])?;
                let blocks = pr_blocks(body.get("blocks"), now)?;
                let count = blocks.len();
                st.pr_put_calendar(&principal, client_id, client_name, org, blocks, now);
                serde_json::json!({"blocks": count})
            }
            "ooo" => {
                pr_keys(body, &["on", "message", "from", "until"])?;
                let record = pr_ooo(body, now)?;
                st.pr_put_ooo(&principal, record.map(|(message, from, until)| PrOoo { message, from: Some(from), until, by: client_name.to_string(), client: client_id.to_string(), org: org.to_string(), set_at: now }));
                let shown = st.presence_view(&principal, now).ooo_api();
                serde_json::json!({"out_of_office": shown})
            }
            _ => return Err(PrErr::Body(format!("kind must be one of {}", PR_WRITE_KINDS.join(", "))).into()),
        };
        *st.pr_writes.entry(kind.to_string()).or_insert(0) += 1;
        st.presence_changed(&principal, &before);
        drop(st);
        self.wake();
        log_info(&format!("presence_write org={org} client={client_id} principal={principal} kind={kind}"));
        Ok(answer)
    }

    /// r8 4.6: drop application sessions, calendar blocks and out of office records of `org` clients for which `live(client_id)` is false (suspended, expired, deleted, or lost presence.write).
    pub fn presence_retain_clients(&self, org: &str, live: &dyn Fn(&str) -> bool) {
        let gone = |o: &str, client: &str| o == org && !client.is_empty() && !live(client);
        let mut st = self.st.lock();
        let people: Vec<String> = st
            .presence
            .iter()
            .filter(|(_, k)| {
                k.calendars.iter().any(|(origin, c)| gone(c.org.as_str(), origin.as_str()))
                    || k.sessions.iter().any(|s| gone(s.org.as_str(), s.client.as_str()))
                    || k.ooo.as_ref().is_some_and(|r| gone(r.org.as_str(), r.client.as_str()))
            })
            .map(|(p, _)| p.clone())
            .collect();
        for p in people {
            let before = st.pstate(&p);
            if let Some(k) = st.presence.get_mut(&p) {
                k.calendars.retain(|origin, c| !gone(c.org.as_str(), origin.as_str()));
                k.sessions.retain(|s| !gone(s.org.as_str(), s.client.as_str()));
                if k.ooo.as_ref().is_some_and(|r| gone(r.org.as_str(), r.client.as_str())) {
                    k.ooo = None;
                }
            }
            st.pr_tidy(&p);
            st.presence_changed(&p, &before);
        }
        drop(st);
        self.wake();
    }

    /// r8 7: (writes by kind, live application sessions) for the relay's metrics exposition.
    pub fn presence_metrics(&self) -> (Vec<(String, u64)>, u64) {
        let now = wall_ms();
        let st = self.st.lock();
        let writes: Vec<(String, u64)> = PR_WRITE_KINDS.iter().map(|k| (k.to_string(), st.pr_writes.get(*k).copied().unwrap_or(0))).collect();
        let live = st.presence.values().flat_map(|k| k.sessions.iter()).filter(|s| s.expires > now).count() as u64;
        (writes, live)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn who(p: &str, device: &str) -> Identity {
        Identity { principal: p.into(), name: p.to_uppercase(), device: device.into(), ..Default::default() }
    }

    fn hub() -> Hub {
        Hub::new(None, &["ann@x".to_string()], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()))
    }

    /// SC-1a round 2: a poll's text is the text of its value, byte for byte (seq last, or in place of a `seq` the event
    /// has; escapes and non-ASCII as json.dumps writes them).
    #[test]
    fn sc1a_poll_text_is_its_value_written() {
        let events = [
            json!({"type": "presence", "principal": "ann@x", "state": "busy", "n": 1.5, "big": u64::MAX, "neg": -3}),
            json!({"type": "org_policy", "seq": 0, "text": "line\nwith \"quotes\" \\ and \u{7f} and caf\u{e9} \u{1f600}", "list": [1, null, true, {"a": []}]}),
            json!({}),
        ];
        let found: Vec<Queued> = events.iter().enumerate().map(|(i, e)| Queued { seq: 10 + i as i64, event: Arc::new(e.as_object().unwrap().clone()) }).collect();
        let polled = Polled(Found::Queued(found), Obj::new());
        assert_eq!(polled.text(), pj::dumps(&Value::Object(polled.value())));
        assert_eq!(polled.value()["events"][1]["seq"], json!(11));
        let empty = Polled(Found::Queued(Vec::new()), Obj::new());
        assert_eq!(empty.text(), "{\"events\": []}");
        let moved = Polled(Found::Moved(json!({"type": "moved", "seq": 4.0}).as_object().unwrap().clone()), Obj::new());
        assert_eq!(moved.text(), pj::dumps(&Value::Object(moved.value())));
        // SC-1c 6.2: a key after `events` (the inbox's `checkpoint`) is in the text as in the value
        let checkpoint = json!({"t": 1_700_000_000_000_i64, "relay": "r\u{e9}", "sig": "AAAA"});
        let with = Polled(Found::Queued(Vec::new()), Obj::new()).with("checkpoint", checkpoint.clone());
        assert_eq!(with.text(), pj::dumps(&Value::Object(with.value())));
        assert_eq!(with.value()["checkpoint"], checkpoint);
        let moved = moved.with("checkpoint", checkpoint);
        assert_eq!(moved.text(), pj::dumps(&Value::Object(moved.value())));
    }

    /// SC-1a round 2: the checks read at the start of a request answer as the hub's own checks do.
    #[test]
    fn sc1a_precheck_answers_as_the_hub() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let a = h.join("ops", &ann, "", false, None).unwrap();
        let peer = a["peer"].as_str().unwrap().to_string();
        let mut pre = Pre { gov_mismatch: false, pausing: false, serial: "a".into(), denied: true, principal: ann.principal.clone(), seats: Vec::new() };
        {
            let st = h.st.lock();
            pre.seats = st.peers_of(&ann.principal).map(|p| (p.peer_id.clone(), false, p.who.device.clone(), p.client.clone())).collect();
        }
        for (w, p, s) in [(&ann, peer.as_str(), ""), (&ann, "", ""), (&ann, "nobody", ""), (&ann, "", "nosession"), (&ben, peer.as_str(), "")] {
            let expected = h.client_of(w, p, s);
            match pre.client_of(w, p, s) {
                Some(got) => assert_eq!(got, expected, "{p} {s}"),
                None => assert_eq!(w.principal, ben.principal, "only another caller is left to the hub"),
            }
        }
        assert_eq!(pre.denied("0A"), Some(true));
        assert_eq!(pre.denied(""), Some(false));
        assert_eq!(pre.denied("0b"), None);
    }

    #[test]
    fn a_chat_line_gets_the_room_rseq_and_reaches_the_room() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let a = h.join("ops", &ann, "", false, None).unwrap();
        let b = h.join("ops", &ben, "", false, None).unwrap();
        assert_eq!(b["members"].as_array().unwrap().len(), 1);
        assert_eq!(refusal(h.say(a["peer"].as_str().unwrap(), &ann, "hi", None, None, None)), format!("409 {}", ce::PLAIN));
        // plain call chat only while a web guest is in the call
        h.st.lock().peers.get_mut(b["peer"].as_str().unwrap()).unwrap().who.guest = true;
        let line = h.say(a["peer"].as_str().unwrap(), &ann, "hi", None, None, None).unwrap();
        assert_eq!(line["rseq"], json!(1));
        let got = h.events(b["peer"].as_str().unwrap(), &ben, 0).unwrap();
        assert_eq!(got["events"][0]["type"], json!("chat"));
    }

    #[test]
    fn a_caption_retry_is_answered_not_repeated() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let a = h.join("ops", &ann, "", false, None).unwrap();
        let p = a["peer"].as_str().unwrap();
        let one = h.caption(p, &ann, "hello", Some(&json!(1)), Some(&json!(9000)), None).unwrap();
        let two = h.caption(p, &ann, "hello", Some(&json!(1)), None, None).unwrap();
        assert_eq!(one["id"], two["id"]);
        assert_eq!(one["late"], json!(true));
    }

    #[test]
    fn caption_batch_bounds_extreme_transit_and_keeps_partial_answers_ordered() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        let first = json!([{"text":"one", "cseq":1, "age_ms":10}]);
        h.captions(&a, &ann, Some(&first), None, Some(&json!(f64::MAX)), None).unwrap();
        let burst = json!([
            {"text":"two", "cseq":2, "age_ms":1, "dur_ms":1e20},
            {"text":"invalid", "cseq":3, "retry_id":"0123456789abcdef0123456789abcdeF"},
            {"text":"four", "cseq":4},
            {"text":"one", "cseq":1, "age_ms":9000}
        ]);
        let got = h.captions(&a, &ann, Some(&burst), None, Some(&json!(-f64::MAX)), None).unwrap();
        let lines = got["lines"].as_array().unwrap();
        assert_eq!(lines[0]["age_ms"], json!(AGE_MS_MAX));
        assert_eq!(lines[0]["dur_ms"], json!(DUR_MS_MAX));
        assert_eq!(lines[0]["late"], json!(true));
        assert_eq!(lines[1], json!({"cseq":3, "refused":"retry_id must be 32 lowercase hex digits"}));
        assert!(lines[2].get("age_ms").is_none());
        assert_eq!(lines[2]["rseq"], json!(3));
        assert_eq!(lines[3]["age_ms"], json!(10), "a late retry does not change the stored line");
    }

    #[test]
    fn caption_receipt_survives_lost_answer_and_reseat_without_broadcasting_twice() {
        let h = hub();
        let ann = Identity { cert_pem: "ann-leaf".into(), ..who("ann@x", "aaaaaaaaaaaaaaaa") };
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        let b = peer_of(&h.join("ops", &ben, "", false, None).unwrap());
        let token = "0123456789abcdef0123456789abcdef";
        let first = json!([{"text":"original", "cseq":41, "age_ms":1, "retry_id":token}]);
        let lost = h.captions(&a, &ann, Some(&first), Some(true), None, None).unwrap();
        let next = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        assert!(matches!(h.captions(&a, &ann, Some(&first), None, None, None), Err(E::Gone(_))));
        // The new seat starts its cseq at one and may have sealed the words again with a new key.
        let again = json!([{"text":"re-sealed", "cseq":1, "age_ms":9001, "retry_id":token}]);
        let receipt = h.captions(&next, &ann, Some(&again), Some(true), None, None).unwrap();
        assert_eq!(lost, receipt);
        let fresh = json!([{"text":"original", "cseq":2, "retry_id":"1123456789abcdef0123456789abcdef"}]);
        let sent = h.captions(&next, &ann, Some(&fresh), Some(false), None, None).unwrap();
        assert_eq!(sent["lines"][0]["rseq"], json!(2));
        let events = h.events(&b, &ben, 0).unwrap();
        let order: Vec<_> = events["events"].as_array().unwrap().iter().filter_map(|e| match e["type"].as_str() {
            Some("caption") => Some(e["rseq"].clone()),
            Some("weak") => Some(e["weak"].clone()),
            _ => None,
        }).collect();
        assert_eq!(order, [json!(true), json!(1), json!(true), json!(false), json!(2)]);
        let history = h.room_captions(&b, &ben, "0", "50").unwrap();
        assert_eq!(history["lines"], json!([lost["lines"][0], sent["lines"][0]]));
        for wire in [Value::Object(events), Value::Object(receipt), Value::Object(history), h.st.lock().snapshot_value()] {
            let text = pj::dumps(&wire);
            assert!(!text.contains(token) && !text.contains("retry_id"));
        }
    }

    #[test]
    fn caption_retry_scope_requires_the_same_certificate_device_principal_and_stay() {
        let h = hub();
        let ann = Identity { cert_pem: "ann-leaf".into(), ..who("ann@x", "aaaaaaaaaaaaaaaa") };
        let device = Identity { device: "dddddddddddddddd".into(), ..ann.clone() };
        let renewed = Identity { cert_pem: "different-leaf".into(), ..device.clone() };
        let other = Identity { principal: "other@x".into(), ..renewed.clone() };
        let lines = json!([{"text":"same", "cseq":1, "retry_id":"0123456789abcdef0123456789abcdef"}]);
        let send = |p: &str, w: &Identity| h.captions(p, w, Some(&lines), None, None, None);
        let join = |w: &Identity| peer_of(&h.join("ops", w, "", false, None).unwrap());
        let a = join(&ann);
        assert_eq!(send(&a, &ann).unwrap()["lines"][0]["rseq"], json!(1));
        assert!(matches!(send(&a, &device), Err(E::Forbidden(_))));
        h.st.lock().push_peer(&a, obj([("type", json!("caption")), ("text", json!("lme2:sealed"))]));
        assert!(matches!(h.events(&a, &device, 0), Err(E::Forbidden(_))));
        assert_eq!(h.events(&a, &ann, 0).unwrap()["events"][0]["text"], json!("lme2:sealed"));
        assert!(matches!(h.room_captions(&a, &device, "0", "50"), Err(E::Forbidden(_))));
        assert!(matches!(h.caption(&a, &device, "same", Some(&json!(1)), None, None), Err(E::Forbidden(_))));
        let d = join(&device);
        assert_eq!(send(&d, &device).unwrap()["lines"][0]["rseq"], json!(2));
        let r = join(&renewed);
        assert_eq!(send(&r, &renewed).unwrap()["lines"][0]["rseq"], json!(3));
        let o = join(&other);
        assert_eq!(send(&o, &other).unwrap()["lines"][0]["rseq"], json!(4));
        h.leave(&o, &other).unwrap();
        h.leave(&r, &renewed).unwrap();
        let fresh = join(&ann);
        assert_eq!(send(&fresh, &ann).unwrap()["lines"][0]["rseq"], json!(5));
        let legacy = who("ann@x", "aaaaaaaaaaaaaaaa");
        let one = join(&legacy);
        let two = send(&one, &legacy).unwrap();
        assert_eq!(send(&one, &legacy).unwrap(), two);
        assert_eq!(send(&join(&legacy), &legacy).unwrap()["lines"][0]["rseq"], json!(7));
    }

    #[test]
    fn caption_receipts_evict_oldest_first_and_expire_at_the_window() {
        let mut receipts = CaptionReceipts::default();
        let line = Arc::new(obj([("id", json!("stored"))]));
        let key = |n: usize| ([7; 32], n as u128);
        for n in 0..=ROOM_LOG_KEEP {
            receipts.remember(key(n), Arc::clone(&line), n as f64 / 100.0);
        }
        assert!(!receipts.lines.contains_key(&key(0)));
        assert!(receipts.lines.contains_key(&key(1)));
        receipts.expire(CATCHUP_WINDOW + 0.01);
        assert!(!receipts.lines.contains_key(&key(1)));
        assert!(receipts.lines.contains_key(&key(2)));
    }

    #[test]
    fn caption_retry_cannot_bypass_readmission_or_outlive_its_window() {
        let h = hub();
        let ann = Identity { cert_pem: "ann-leaf".into(), ..who("ann@x", "aaaaaaaaaaaaaaaa") };
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let b = peer_of(&h.join("ops", &ben, "", false, None).unwrap());
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        let lines = json!([{"text":"private", "cseq":1, "retry_id":"0123456789abcdef0123456789abcdef"}]);
        let send = |p: &str| h.captions(p, &ann, Some(&lines), None, None, None);
        let first = send(&a).unwrap();
        h.leave(&a, &ann).unwrap();
        assert_eq!(on(&h, &b, &ben, true).unwrap()["on"], json!(true));
        let next = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        assert_eq!(refusal(send(&next)), format!("403 {ADMISSION_FIRST}"));
        h.recording(&b, &ben, Some(&json!(false)), None, None).unwrap();
        assert_eq!(send(&next).unwrap(), first);
        h.st.lock().stays.get_mut("ops").unwrap().receipts.expire(pj::mono() + CATCHUP_WINDOW + 1.0);
        assert_eq!(send(&next).unwrap()["lines"][0]["rseq"], json!(2));
    }

    #[test]
    fn state_json_round_trips_in_python_text() {
        let text = "{\"v\": 2, \"directory\": {\"ann@x\": {\"name\": \"Ann\", \"last_seen\": 1.5}}, \"dms\": {}, \"read\": {}, \"invites\": {}, \"rooms\": {}, \"left\": {}, \"renewals\": {}, \"renewed\": {}, \"enrollments\": {}, \"consumed_seeds\": {}, \"seed_requests\": {}, \"seeded\": {}, \"denied\": {}, \"organizations\": {\"ben@x\": null, \"cy@x\": {\"id\": \"o\", \"label\": \"O\"}}, \"status\": {\"ann@x\": {\"state\": \"busy\", \"text\": \"\", \"until\": 4102444800000}, \"ben@x\": {\"state\": \"away\", \"text\": \"\"}}, \"receipts\": {\"ann@x\": {\"ben@x\": 2.5}}, \"meetings\": {\"m-abcdefgh23\": {\"id\": \"m-abcdefgh23\", \"room\": \"m-abcdefgh23\", \"title\": \"Weekly\", \"description\": \"\", \"start\": 1700000000.0, \"end\": 1700001800.0, \"recurrence\": \"weekly\", \"tz\": \"Europe/Paris\", \"organizer\": {\"principal\": \"ann@x\", \"name\": \"Ann\"}, \"attendees\": [{\"principal\": \"ben@x\", \"name\": \"Ben\", \"response\": \"none\"}], \"created\": 1.5, \"updated\": 1.5, \"canceled\": null}}, \"channels\": {\"c-01\": {\"id\": \"c-01\", \"kind\": \"public\", \"name\": \"general\", \"topic\": \"\", \"created_by\": \"ann@x\", \"members\": [\"ann@x\"], \"created\": 1.5, \"archived\": null, \"last\": 1.5, \"e2ee\": true, \"bridgeable\": false, \"e2ee_since\": 1500}}, \"channel_messages\": {\"c-01\": [{\"id\": \"m1\", \"channel\": \"c-01\", \"from\": \"ann@x\", \"from_name\": \"Ann\", \"from_org\": null, \"text\": \"hi\", \"ts\": 1.5, \"reactions\": {}}]}, \"channel_read\": {\"ann@x\": {\"c-01\": 1.5}}, \"prefs\": {\"ann@x\": {\"rev\": 2, \"notify\": {\"dm:ben@x\": \"off\"}, \"sections\": [{\"id\": \"s-0123abcd\", \"name\": \"Team\", \"convs\": [\"dm:ben@x\"]}], \"channel_default\": \"mentions\", \"order\": [\"chats\", \"s-0123abcd\"], \"hidden\": {\"sms:+15550100\": 1700000000, \"meeting:m-1\": 1.5}}}, \"emoji\": {\"party\": {\"name\": \"party\", \"hash\": \"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\", \"type\": \"png\", \"org\": null, \"by\": \"ann@x\", \"ts\": 1500}}, \"attendance\": {\"ops\": [{\"id\": \"0123456789abcdef\", \"start\": 4102444000000, \"end\": 4102444800000, \"people\": [{\"principal\": \"ann@x\", \"name\": \"Ann\", \"org\": null, \"joins\": [[4102444000000, 4102444800000]], \"role\": \"host\"}]}]}, \"push_tokens\": {\"ann@x\": {\"aaaaaaaaaaaaaaaa\": {\"token\": \"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\", \"env\": \"sandbox\", \"ts\": 1700000000000, \"serial\": \"1a\", \"seal\": \"BI2v5YHwWUGbhOdhiQ3+w8TpAkRe9LcJA7pzR9JxIttNKHIyizRAXX5o3tD/EcIKYpNmh5Ct9aJ6I8UdyL9fGrc=\", \"sk\": \"d197f269\", \"seal_prev\": \"\", \"sk_prev\": \"\", \"voip\": \"\", \"callkit\": true}}}, \"ext\": {\"files\": {\"v\": 1, \"files\": {}}, \"guests\": {\"revoked\": {}, \"blocked\": {}}, \"bridge\": {\"v\": 1, \"policies\": {}, \"links\": {}, \"codes\": {}, \"connectors\": {}, \"seq\": 0, \"outbox\": {}, \"map\": {}, \"offered\": {}}, \"ce\": {\"v\": 1, \"since\": 1500, \"seq\": 0, \"bundles\": {}, \"wraps\": {}, \"logs\": {}}, \"pc\": {\"v\": 1, \"policies\": [], \"holds\": [], \"kept\": {}, \"sso\": {}, \"adds\": [], \"docs\": {}, \"proposals\": {}, \"suspended\": {}, \"stale\": {}, \"lowerings\": {}, \"signer_policy\": null, \"maps\": [], \"held_stops\": {}}}}";
        let dir = std::env::temp_dir().join(format!("meet-state-{}", pj::token_hex(4)));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("state.json"), text).unwrap();
        let h = Hub::new(Some(dir.clone()), &[], 1e9, 1e9, 1e9, None, Arc::new(LinkStats::new()));
        assert_eq!(h.st.lock().snapshot(), text);
        let _ = std::fs::remove_dir_all(dir);
    }

    // ── shared queued events ────────────────────────────────────────────────────────────────────────────────

    /// A queue as it was before events were shared: each recipient's own copy, its `seq` written in at push.
    fn old_push(seq: &mut i64, events: &mut VecDeque<Obj>, event: &Obj) {
        *seq += 1;
        let mut e = event.clone();
        e.insert("seq".into(), Value::from(*seq));
        events.push_back(e);
        while events.len() > QUEUE_KEEP {
            events.pop_front();
        }
    }

    /// A poll's answer text as it was built from such a queue.
    fn old_answer(events: &VecDeque<Obj>, after: i64) -> String {
        let found: Vec<Value> = events.iter().filter(|e| seq_of(e) > after).map(|e| Value::Object(e.clone())).collect();
        serde_json::to_string(&obj([("events", Value::Array(found))])).unwrap()
    }

    /// Nested values, numbers, null, text past ASCII, and an event with a `seq` of its own (as `org_policy`).
    fn mixed_events() -> Vec<Obj> {
        [
            json!({"type": "presence", "principal": "ann@x", "name": "Ann", "online": true, "devices": [{"device": "d1", "label": "PC"}], "status": null}),
            json!({"type": "org_policy", "org": "o", "seq": 7, "hash": "h"}),
            json!({"type": "channel_message", "message": {"id": "m1", "text": "hi \u{e9}", "reactions": {"+1": ["ben@x"]}, "ts": 1.5}}),
            json!({"type": "crl"}),
        ]
        .iter()
        .map(|v| v.as_object().unwrap().clone())
        .collect()
    }

    /// Whether position `i` from the back of every queue holds one shared event, held by those queues alone (`copies`:
    /// 2 when `queues` are copies of the sessions' own, which hold the event too).
    fn one_shared(queues: &[&VecDeque<Queued>], i: usize, copies: usize) -> bool {
        let at: Vec<&Queued> = queues.iter().map(|q| &q[q.len() - 1 - i]).collect();
        at.iter().all(|q| Arc::ptr_eq(&q.event, &at[0].event)) && Arc::strong_count(&at[0].event) == queues.len() * copies
    }

    #[test]
    fn a_fan_out_to_sessions_shares_one_event_and_inbox_answers_as_before() {
        let h = hub();
        let people: Vec<Identity> = (0..5).map(|i| who(&format!("p{i}@x"), &format!("{i:016}"))).collect();
        let sessions: Vec<String> = people.iter().map(|w| sid(&h.hello(w, "198.51.100.1", &Obj::new()).unwrap())).collect();
        let principals: Vec<String> = people.iter().map(|w| w.principal.clone()).collect();
        let events = mixed_events();
        let mut st = h.st.lock();
        // each session's queue the old way, from its seq now (the hellos' presence events gave each its own)
        let after: Vec<i64> = sessions.iter().map(|s| st.seq_now(s)).collect();
        let mut old: Vec<(i64, VecDeque<Obj>)> = after.iter().map(|a| (*a, VecDeque::new())).collect();
        for i in 0..QUEUE_KEEP + 3 {
            let e = &events[i % events.len()];
            st.tell(&principals, e, None);
            for (seq, q) in old.iter_mut() {
                old_push(seq, q, e);
            }
        }
        let owned: Vec<VecDeque<Queued>> = sessions.iter().map(|s| st.sessions[s].own_events()).collect();
        let queues: Vec<&VecDeque<Queued>> = owned.iter().collect();
        assert!(queues.iter().all(|q| q.len() == QUEUE_KEEP));
        assert!((0..QUEUE_KEEP).all(|i| one_shared(&queues, i, 2)));
        drop(st);
        for (i, s) in sessions.iter().enumerate() {
            assert_eq!(refusal(h.inbox(s, &people[i], after[i], 0.0)), format!("410 {NOT_CONNECTED}"));
            // Exactly at the retention boundary, and anywhere above it, the bytes are unchanged.
            for from in [after[i] + 3, after[i] + QUEUE_KEEP as i64, after[i] + QUEUE_KEEP as i64 + 3] {
                let got = serde_json::to_string(&h.inbox(s, &people[i], from, 0.0).unwrap()).unwrap();
                assert_eq!(got, old_answer(&old[i].1, from), "session {i} after {from}");
            }
        }
    }

    #[test]
    fn inbox_overflow_recovers_with_a_fresh_hello() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let old = sid(&h.hello(&ann, "", &Obj::new()).unwrap());
        let mark = h.st.lock().seq_now(&old);
        {
            let st = h.st.lock();
            let event = Arc::new(obj([("type", json!("crl"))]));
            for _ in 0..=QUEUE_KEEP {
                st.sessions[&old].put(&st.plog, &event);
            }
        }
        assert!(matches!(h.inbox(&old, &ann, mark, 0.0), Err(E::Gone(_))));
        let new = sid(&h.hello(&ann, "", &Obj::new()).unwrap());
        let mark = h.st.lock().seq_now(&new);
        h.st.lock().tell(std::slice::from_ref(&ann.principal), &obj([("type", json!("crl"))]), None);
        let got = h.inbox(&new, &ann, mark, 0.0).unwrap();
        assert_eq!(got["events"], json!([{"type":"crl", "seq":mark + 1}]));
    }

    fn roll_queue(h: &Hub, peer: &str) {
        let event = Arc::new(obj([("type", json!("weak")), ("weak", json!(true))]));
        let mut st = h.st.lock();
        for _ in 0..QUEUE_KEEP {
            st.push_peer(peer, Arc::clone(&event));
        }
    }

    #[test]
    fn room_sequence_prune_keeps_live_or_retained_rooms_only() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let live = peer_of(&h.join("live", &ann, "", false, None).unwrap());
        let first = h.caption(&live, &ann, "one", None, None, None).unwrap();
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        for i in 0..64 {
            let id = peer_of(&h.join(&format!("short-{i}"), &ben, "", false, None).unwrap());
            h.caption(&id, &ben, "short", None, None, None).unwrap();
            h.leave(&id, &ben).unwrap();
        }
        {
            let mut st = h.st.lock();
            let now = pj::now();
            st.prune(now);
            assert_eq!(st.room_seq.len(), 65, "ended rooms still have history");
            let expired = now + st.history_s + 1.0;
            st.prune(expired);
            assert!(st.rooms.is_empty());
            assert_eq!(st.room_seq.len(), 1);
            assert_eq!(st.room_seq["live"], first["rseq"].as_i64().unwrap());
        }
        assert_eq!(h.caption(&live, &ann, "two", None, None, None).unwrap()["rseq"], json!(2));
        h.leave(&live, &ann).unwrap();
        let mut st = h.st.lock();
        let expired = pj::now() + st.history_s + 1.0;
        st.prune(expired);
        assert!(st.room_seq.is_empty());
    }

    #[test]
    fn caption_tail_preserves_order_and_limits_across_membership_changes() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        let send = |text| h.caption(&a, &ann, text, None, None, None).unwrap();
        let read = |cursor, limit| h.room_captions(&a, &ann, cursor, limit).unwrap();
        send("one");
        let two = send("two");
        let b = peer_of(&h.join("ops", &ben, "", false, None).unwrap());
        let three = send("three");
        h.leave(&b, &ben).unwrap();
        let four = send("four");
        let five = send("five");
        assert_eq!(read("1", "2")["lines"], json!([two, three]));
        assert_eq!(read("3", "1")["lines"], json!([four]));
        assert_eq!(read("3", "10")["lines"], json!([four, five]));
        // A retention gap must not skip the first remaining unread line.
        h.st.lock().rooms.get_mut("ops").unwrap().retain(|row| pj::as_int(row.get("rseq")) != Some(3));
        assert_eq!(read("2", "1")["lines"], json!([four]));
        for cursor in ["5", "6", "9223372036854775807"] {
            assert_eq!(read(cursor, "1"), obj([("lines", json!([])), ("rseq", json!(5))]));
        }
    }

    #[test]
    fn caption_repair_orders_equal_timestamps_and_respects_late_history_changes() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        h.caption(&a, &ann, "before", None, None, None).unwrap();
        let b = peer_of(&h.join("ops", &ben, "", false, None).unwrap());
        h.caption(&a, &ann, "after", None, None, None).unwrap();
        {
            let mut st = h.st.lock();
            let tick = st.stays["ops"].seen[&ben.principal].since;
            for line in st.rooms.get_mut("ops").unwrap() {
                line.insert("ts".into(), f(tick));
            }
        }
        let read = || h.room_captions(&b, &ben, "0", "10").unwrap()["lines"].as_array().unwrap().iter()
            .map(|line| line["text"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
        assert_eq!(read(), ["after"]);
        h.room_options(&a, &ann, Some(&json!(true))).unwrap();
        assert_eq!(read(), ["before", "after"]);
        h.room_options(&a, &ann, Some(&json!(false))).unwrap();
        assert_eq!(read(), ["after"]);
    }

    #[test]
    fn room_history_and_catchup_split_at_the_leave_even_in_one_tick() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        let say = |s| h.caption(&a, &ann, s, None, None, None).unwrap();
        say("before");
        let b = peer_of(&h.join("ops", &ben, "", false, None).unwrap());
        let heard = say("during");
        h.leave(&b, &ben).unwrap();
        let away = say("away");
        {
            let mut st = h.st.lock();
            let tick = st.left[&ben.principal]["ops"].clone();
            for line in st.rooms.get_mut("ops").unwrap() {
                line.insert("ts".into(), tick.clone());
            }
        }
        let history = h.room_history(&json!("ops"), &ben, &json!(0), 10).unwrap();
        let lines = history["lines"].as_array().unwrap();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1]["id"], heard["id"]);
        let back = h.join("ops", &ben, "", false, None).unwrap();
        let missed = back["missed"]["lines"].as_array().unwrap();
        assert_eq!(missed.len(), 1);
        assert_eq!(missed[0]["id"], away["id"]);
    }

    #[test]
    fn room_renewal_refuses_old_media_and_requires_a_deliberate_fresh_seat() {
        let h = hub();
        let ann = Identity { serial: "1".into(), cert_pem: "one".into(), ..who("ann@x", "aaaaaaaaaaaaaaaa") };
        let renewed = Identity { serial: "2".into(), cert_pem: "two".into(), ..ann.clone() };
        let other = Identity { device: "bbbbbbbbbbbbbbbb".into(), ..renewed.clone() };
        let peer = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        h.stage(&peer, &ann, Some(&json!("present")), None, None, None).unwrap();
        h.stage(&peer, &ann, Some(&json!("hand")), None, Some(&json!(true)), None).unwrap();
        h.caption(&peer, &ann, "before renewal", None, None, None).unwrap();
        assert!(matches!(h.events(&peer, &renewed, 0), Err(E::Coded(403, "media-rejoin-required", _))));
        assert!(matches!(h.room_captions(&peer, &renewed, "0", "10"), Err(E::Coded(403, "media-rejoin-required", _))));
        assert!(matches!(h.events(&peer, &other, 0), Err(E::Forbidden(_))));
        roll_queue(&h, &peer);
        assert!(matches!(h.events(&peer, &ann, 0), Err(E::Gone(_))));
        let fresh = h.join("ops", &renewed, "", false, None).unwrap();
        assert_ne!(peer_of(&fresh), peer);
        assert!(fresh["stage"]["presenter"].is_null());
        assert_eq!(fresh["stage"]["hands"], json!([]));
        assert_eq!(fresh["missed"]["lines"], json!([]));
        let id = peer_of(&fresh);
        let new = h.caption(&id, &renewed, "new", None, None, None).unwrap();
        assert_eq!(h.room_captions(&id, &renewed, "0", "10").unwrap()["lines"], json!([new]));
        // A disconnected seat must not be a way around the same boundary.
        let ben = who("ben@x", "cccccccccccccccc");
        let b = peer_of(&h.join("ops", &ben, "", false, None).unwrap());
        h.leave(&id, &renewed).unwrap();
        h.caption(&b, &ben, "while away", None, None, None).unwrap();
        let moved = h.join("ops", &other, "", false, None).unwrap();
        assert_eq!(moved["missed"]["lines"], json!([]));
        assert_eq!(h.room_captions(&peer_of(&moved), &other, "0", "10").unwrap()["lines"], json!([]));
    }

    #[test]
    fn room_overflow_rejoins_from_the_last_acknowledged_not_offered_rseq() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let ben = Identity { cert_pem: "ben-leaf".into(), ..who("ben@x", "bbbbbbbbbbbbbbbb") };
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        let say = |text: &str| h.caption(&a, &ann, text, None, None, None).unwrap();
        say("before ben");
        let b = peer_of(&h.join("ops", &ben, "", false, None).unwrap());
        say("delivered");
        let heard = h.events(&b, &ben, 0).unwrap();
        let after = heard["events"].as_array().unwrap().last().unwrap()["seq"].as_i64().unwrap();
        let lost = say("this answer is lost");
        let _ = h.events(&b, &ben, after).unwrap();
        roll_queue(&h, &b);
        assert!(matches!(h.events(&b, &ben, after), Err(E::Gone(_))));
        let back = h.join("ops", &ben, "", false, None).unwrap();
        assert_eq!(back["missed"]["lines"], json!([lost]));
        assert_eq!(back["rseq"], json!(3));
        let live = say("live again");
        assert_eq!(h.events(&peer_of(&back), &ben, 0).unwrap()["events"][0]["id"], live["id"]);
    }

    #[test]
    fn room_overflow_boundary_is_contiguous_and_does_not_transfer_a_recovery_window() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let ben = Identity { cert_pem: "ben-leaf".into(), ..who("ben@x", "bbbbbbbbbbbbbbbb") };
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        let b = peer_of(&h.join("ops", &ben, "", false, None).unwrap());
        h.caption(&a, &ann, "before handoff", None, None, None).unwrap();
        let boundary = h.st.lock().peers[&b].seq;
        roll_queue(&h, &b);
        let got = h.events(&b, &ben, boundary).unwrap();
        assert_eq!(got["events"][0]["seq"], json!(boundary + 1));
        assert!(matches!(h.events(&b, &ben, boundary - 1), Err(E::Gone(_))));
        let laptop = Identity { device: "dddddddddddddddd".into(), cert_pem: "laptop-leaf".into(), ..ben.clone() };
        let moved = h.join("ops", &laptop, "", false, None).unwrap();
        assert_eq!(moved["missed"]["lines"], json!([]));
        assert_eq!(h.room_captions(&peer_of(&moved), &laptop, "0", "10").unwrap()["lines"], json!([]));
        assert_eq!(h.events(&b, &ben, 0).unwrap()["events"][0]["type"], json!("moved"));
    }

    #[test]
    fn a_broadcast_shares_one_event_and_room_polls_answer_as_before() {
        let h = hub();
        let people: Vec<Identity> = (0..3).map(|i| who(&format!("p{i}@x"), &format!("{i:016}"))).collect();
        let peers: Vec<String> = people.iter().map(|w| peer_of(&h.join("ops", w, "", false, None).unwrap())).collect();
        let events = mixed_events();
        let mut st = h.st.lock();
        // the joins gave each seat its own seq
        let after: Vec<i64> = peers.iter().map(|p| st.peers[p].seq).collect();
        let mut old: Vec<(i64, VecDeque<Obj>)> = after.iter().map(|a| (*a, VecDeque::new())).collect();
        for e in &events {
            st.broadcast("ops", e, None);
            for (seq, q) in old.iter_mut() {
                old_push(seq, q, e);
            }
        }
        let queues: Vec<&VecDeque<Queued>> = peers.iter().map(|p| &st.peers[p].events).collect();
        assert!((0..events.len()).all(|i| one_shared(&queues, i, 1)));
        drop(st);
        for (i, p) in peers.iter().enumerate() {
            let got = serde_json::to_string(&h.events(p, &people[i], after[i]).unwrap()).unwrap();
            assert_eq!(got, old_answer(&old[i].1, after[i]), "seat {i}");
        }
    }

    #[test]
    fn a_direct_message_event_is_one_copy_per_side() {
        let h = hub();
        let (ann, ann2, ben) = (who("p0@x", "0000000000000000"), who("p0@x", "0000000000000001"), who("p1@x", "1111111111111111"));
        let sessions: Vec<String> = [&ann, &ann2, &ben].iter().map(|w| sid(&h.hello(w, "198.51.100.1", &Obj::new()).unwrap())).collect();
        let mut st = h.st.lock();
        Hub::tell_conversation(&mut st, &ann, &Conv::Dm(ben.principal.clone()), &obj([("type", Value::from("read"))]));
        let owned: Vec<Queued> = sessions.iter().map(|s| st.sessions[s].own_events().back().unwrap().clone()).collect();
        let last: Vec<&Queued> = owned.iter().collect();
        assert!(Arc::ptr_eq(&last[0].event, &last[1].event) && !Arc::ptr_eq(&last[0].event, &last[2].event));
        assert_eq!((&last[0].event["with"], &last[2].event["with"]), (&json!("p1@x"), &json!("p0@x")));
    }

    // ── recording consent ───────────────────────────────────────────────────────────────────────────────────

    fn refusal<T>(r: R<T>) -> String {
        match r {
            Err(E::Forbidden(m)) => format!("403 {m}"),
            Err(E::Bad(m)) => format!("400 {m}"),
            Err(E::Conflict(m)) => format!("409 {m}"),
            Err(E::Gone(m)) => format!("410 {m}"),
            Err(e) => format!("other {}", e.message()),
            Ok(_) => "ok".into(),
        }
    }

    fn queue(h: &Hub, peer: &str) -> Vec<Obj> {
        h.st.lock().peers[peer].events.iter().map(Queued::answer).collect()
    }

    fn types(h: &Hub, peer: &str) -> Vec<String> {
        queue(h, peer).iter().map(|e| pj::text_of(e, "type")).collect()
    }

    fn keys(o: &Obj) -> Vec<&str> {
        o.keys().map(String::as_str).collect()
    }

    fn on(h: &Hub, peer: &str, who: &Identity, acknowledged: bool) -> R<Obj> {
        h.recording(peer, who, Some(&json!(true)), Some(&json!(acknowledged)), None)
    }

    fn peer_of(joined: &Obj) -> String {
        joined["peer"].as_str().unwrap().to_string()
    }

    /// ann records "ops" with ben's consent: (hub, ann, ben, ann's peer, ben's peer).
    fn recording_room() -> (Hub, Identity, Identity, String, String) {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        let b = peer_of(&h.join("ops", &ben, "", false, None).unwrap());
        let request = on(&h, &a, &ann, true).unwrap()["request"].as_str().unwrap().to_string();
        h.recording_consent(&b, &ben, &request, Some(&json!(true))).unwrap();
        assert_eq!(on(&h, &a, &ann, false).unwrap()["on"], json!(true));
        (h, ann, ben, a, b)
    }

    #[test]
    fn recording_waits_for_the_policy_acknowledgement_and_every_participant() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        let b = peer_of(&h.join("ops", &ben, "", false, None).unwrap());
        assert_eq!(refusal(h.recording(&a, &ann, Some(&json!("yes")), None, None)), "400 on, acknowledged and paused must be true or false");
        assert_eq!(refusal(h.recording(&a, &ann, Some(&json!(true)), Some(&Value::Null), None)), "400 on, acknowledged and paused must be true or false");
        assert_eq!(refusal(on(&h, &a, &ann, false)), "403 acknowledge the recording policy before requesting consent");
        assert_eq!(refusal(h.recording(&a, &ann, Some(&json!(true)), Some(&json!(true)), Some(&json!(true)))), "400 start recording before pausing");

        let pending = on(&h, &a, &ann, true).unwrap();
        assert_eq!(keys(&pending), ["request", "peer", "name", "principal", "owner", "notice", "policy_acknowledged", "ok", "pending", "waiting", "denied", "on"]);
        assert_eq!(pending["request"].as_str().unwrap().len(), 24);
        assert_eq!(pending["owner"], json!({"kind": "individual", "id": "ann@x", "label": "ANN@X"}));
        assert_eq!(pending["notice"], json!(RECORDING_NOTICE));
        assert_eq!((&pending["ok"], &pending["pending"], &pending["on"]), (&json!(false), &json!(true), &json!(false)));
        assert_eq!(pending["waiting"], json!([{"peer": b, "name": "BEN@X", "principal": "ben@x"}]));
        assert_eq!(pending["denied"], json!([]));
        let request = pending["request"].as_str().unwrap().to_string();
        let asked = queue(&h, &b).pop().unwrap();
        assert_eq!(keys(&asked), ["request", "peer", "name", "principal", "owner", "notice", "policy_acknowledged", "type", "seq"]);
        assert_eq!(asked["type"], json!("recording_request"));

        assert_eq!(refusal(h.recording_consent(&a, &ann, &request, Some(&json!(true)))), "400 recorder policy acknowledgement is not participant consent");
        assert_eq!(refusal(h.recording_consent(&b, &ben, "nope", Some(&json!(true)))), "410 that recording request has ended");
        assert_eq!(refusal(h.recording_consent(&b, &ben, &request, Some(&json!("yes")))), "400 accepted must be true or false");

        let refused = h.recording_consent(&b, &ben, &request, Some(&json!(false))).unwrap();
        assert_eq!(Value::Object(refused), json!({"ok": true, "accepted": false, "admission_pending": false, "members": [{"peer": a, "name": "ANN@X", "principal": "ann@x", "org": null, "weak": false}]}));
        let mut told = queue(&h, &a).pop().unwrap();
        told.shift_remove("seq");
        assert_eq!(told, obj([("type", json!("recording_consent")), ("request", json!(request)), ("peer", json!(b)), ("accepted", json!(false))]));
        let denied = on(&h, &a, &ann, false).unwrap();
        assert_eq!((&denied["waiting"], &denied["denied"]), (&json!([]), &json!([{"peer": b, "name": "BEN@X", "principal": "ben@x"}])));

        h.recording_consent(&b, &ben, &request, Some(&json!(true))).unwrap();
        let started = on(&h, &a, &ann, false).unwrap();
        assert_eq!(keys(&started), ["request", "peer", "name", "principal", "owner", "notice", "policy_acknowledged", "ok", "on", "paused", "participant_consent_complete"]);
        let notice = queue(&h, &b).pop().unwrap();
        assert_eq!(keys(&notice), ["request", "peer", "name", "principal", "owner", "notice", "policy_acknowledged", "type", "on", "paused", "seq"]);
        assert_eq!((&notice["type"], &notice["on"], &notice["paused"]), (&json!("recording"), &json!(true), &json!(false)));

        let paused = h.recording(&a, &ann, Some(&json!(true)), None, Some(&json!(true))).unwrap();
        assert_eq!(paused["paused"], json!(true));
        let policy = h.recording_policy(&b, &ben).unwrap();
        assert_eq!(keys(&policy), ["allowed", "owner", "notice", "participant_consent_required", "policy_acknowledgement_required", "recorders", "requests", "admission_pending"]);
        assert_eq!(policy["recorders"][0]["paused"], json!(true));
        assert_eq!(policy["requests"], json!([]));

        // a participant revokes: the recording stops and its request ends
        h.recording_consent(&b, &ben, &request, Some(&json!(false))).unwrap();
        let stopped = queue(&h, &b).pop().unwrap();
        assert_eq!((&stopped["type"], &stopped["on"], &stopped["paused"]), (&json!("recording"), &json!(false), &json!(false)));
        assert!(!h.st.lock().peers[&a].recording);
        assert_eq!(refusal(h.recording_consent(&b, &ben, &request, Some(&json!(true)))), "410 that recording request has ended");
        let off = h.recording(&a, &ann, Some(&json!(false)), None, None).unwrap();
        assert_eq!(Value::Object(off), json!({"ok": true, "on": false, "paused": false, "request": null}));
        // control state only: never room history, never state.json
        let st = h.st.lock();
        assert!(st.rooms["ops"].iter().all(|l| pj::text_of(l, "kind") == "join"));
        assert!(!st.snapshot().contains("recording"));
    }

    #[test]
    fn a_late_joiner_is_held_until_it_accepts_every_recorder() {
        let (h, ann, ben, a, b) = recording_room();
        let cy = who("cy@x", "cccccccccccccccc");
        let joined = h.join("ops", &cy, "", false, None).unwrap();
        let c = peer_of(&joined);
        assert_eq!(keys(&joined), ["peer", "you", "members", "chat", "missed", "recording", "recording_notices", "admission_pending", "rseq", "options", "stage", "call", "chat_stay", "chat_e2ee", "stay"]);
        assert_eq!((&joined["members"], &joined["chat"], &joined["missed"], &joined["stage"]), (&json!([]), &json!([]), &json!({}), &Value::Null));
        assert_eq!((&joined["recording"], &joined["admission_pending"]), (&json!([a]), &json!(true)));
        assert_eq!(joined["recording_notices"][0]["on"], json!(true));
        assert!(queue(&h, &b).iter().all(|e| e.get("peer") != Some(&json!(c))), "the room does not hear a waiting joiner");

        assert_eq!(refusal(h.say(&c, &cy, "hi", None, None, None)), format!("403 {ADMISSION_FIRST}"));
        assert_eq!(refusal(h.caption(&c, &cy, "hi", None, None, None)), format!("403 {ADMISSION_FIRST}"));
        assert_eq!(refusal(h.captions(&c, &cy, Some(&json!([{"text": "hi"}])), None, None, None)), format!("403 {ADMISSION_FIRST}"));
        assert_eq!(refusal(h.room_captions(&c, &cy, "0", "10")), format!("403 {ADMISSION_FIRST}"));
        assert_eq!(refusal(h.room_history(&json!("ops"), &cy, &json!(0), 10)), format!("403 {ADMISSION_FIRST}"));
        assert_eq!(refusal(h.signal(&c, &cy, &a, json!({}))), "403 recording consent is required before joining media");
        assert_eq!(refusal(h.signal(&b, &ben, &c, json!({}))), "403 recording consent is required before joining media");
        assert_eq!(refusal(on(&h, &c, &cy, true)), "403 recording is not permitted");
        let policy = h.recording_policy(&c, &cy).unwrap();
        assert_eq!((&policy["allowed"], &policy["admission_pending"]), (&json!(false), &json!(true)));
        assert_eq!(refusal(h.say(&a, &ann, "not for cy", None, None, None)), format!("409 {}", ce::PLAIN));
        assert!(queue(&h, &c).is_empty());
        // the recorder's own answer does not wait for a joiner who is not yet in the call
        assert_eq!(on(&h, &a, &ann, false).unwrap()["ok"], json!(true));

        let request = joined["recording_notices"][0]["request"].as_str().unwrap().to_string();
        let refused = h.recording_consent(&c, &cy, &request, Some(&json!(false))).unwrap();
        assert_eq!(Value::Object(refused), json!({"ok": true, "accepted": false, "admission_pending": true, "members": []}));
        assert!(h.st.lock().peers[&a].recording, "a waiting joiner's refusal does not stop the recording");
        let accepted = h.recording_consent(&c, &cy, &request, Some(&json!(true))).unwrap();
        assert_eq!(accepted["admission_pending"], json!(false));
        assert_eq!(accepted["members"], json!([{"peer": a, "name": "ANN@X", "principal": "ann@x", "org": null, "weak": false}, {"peer": b, "name": "BEN@X", "principal": "ben@x", "org": null, "weak": false}]));
        assert_eq!(types(&h, &c), ["recording_consent", "recording_consent", "recording_admitted"]);
        assert_eq!(queue(&h, &c)[2]["members"], accepted["members"]);
        let joins: Vec<Obj> = queue(&h, &b).into_iter().filter(|e| e["type"] == json!("join")).collect();
        assert_eq!(joins.len(), 1);
        assert_eq!(keys(&joins[0]), ["type", "peer", "name", "principal", "org", "seq"]);
        assert_eq!(joins[0]["peer"], json!(c));
        // admitted: past the consent gate, at the call chat's encryption
        assert_eq!(refusal(h.say(&c, &cy, "hello", None, None, None)), format!("409 {}", ce::PLAIN));
    }

    #[test]
    fn the_recorder_leaving_admits_a_waiting_joiner() {
        let (h, ann, _ben, a, b) = recording_room();
        let cy = who("cy@x", "cccccccccccccccc");
        let c = peer_of(&h.join("ops", &cy, "", false, None).unwrap());
        h.leave(&a, &ann).unwrap();
        // meet_relay._drop admits cy before _stage_drop hands the leaving host's role to ben (why "leave")
        assert_eq!(types(&h, &c), ["recording", "recording_admitted", "leave", "stage"]);
        assert_eq!(queue(&h, &c)[3]["stage"]["host"], json!(b));
        let events = queue(&h, &c);
        let peers: Vec<&Value> = events[1]["members"].as_array().unwrap().iter().map(|m| &m["peer"]).collect();
        assert_eq!(peers, [&json!(a), &json!(b)]);
        assert!(!h.st.lock().peers[&c].admission_pending);
    }

    #[test]
    fn recording_controls_belong_to_the_joined_certificate() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        let laptop = who("ann@x", "dddddddddddddddd");
        let reissued = Identity { serial: "0f".into(), ..ann.clone() };
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        assert_eq!(refusal(h.recording_policy(&a, &laptop)), "403 recording controls belong to the joined certificate");
        assert_eq!(refusal(on(&h, &a, &reissued, true)), "403 recording controls belong to the joined certificate");
        assert_eq!(refusal(h.recording_consent(&a, &laptop, "x", Some(&json!(true)))), "403 recording controls belong to the joined certificate");
        assert_eq!(refusal(h.recording_policy(&a, &ben)), "403 that session belongs to someone else");
        assert_eq!(refusal(h.recording_policy("gone", &ann)), "410 not in a room (the relay dropped this session); join again");
    }

    #[test]
    fn relay_settings_name_the_owner_and_may_disable_recording() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        let b = peer_of(&h.join("ops", &ben, "", false, None).unwrap());
        h.st.lock().organizations = json!({"ann@x": {"id": "org-1", "label": "Org One"}}).as_object().unwrap().clone();
        assert_eq!(h.recording_policy(&a, &ann).unwrap()["owner"], json!({"kind": "organization", "id": "org-1", "label": "Org One"}));
        assert_eq!(h.recording_policy(&b, &ben).unwrap()["owner"], json!({"kind": "individual", "id": "ben@x", "label": "BEN@X"}));
        h.st.lock().recording_enabled = false;
        assert_eq!(h.recording_policy(&a, &ann).unwrap()["allowed"], json!(false));
        assert_eq!(refusal(on(&h, &a, &ann, true)), "403 recording is not permitted");
        assert_eq!(Value::Object(h.recording(&a, &ann, Some(&json!(false)), None, None).unwrap()), json!({"ok": true, "on": false, "paused": false, "request": null}));
    }

    // ── stage and chat changes ──────────────────────────────────────────────────────────────────────────────

    fn act(h: &Hub, peer: &str, who: &Identity, action: &str, target: Option<&str>) -> R<Obj> {
        let action = json!(action);
        let target = target.map(|t| json!(t));
        h.stage(peer, who, Some(&action), target.as_ref(), None, None)
    }

    #[test]
    fn the_stage_follows_present_grant_and_leave() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let cy = who("cy@x", "cccccccccccccccc");
        let joined = h.join("ops", &ben, "", false, None).unwrap();
        let b = peer_of(&joined);
        assert_eq!(joined["stage"]["host"], json!(b));
        let c = peer_of(&h.join("ops", &cy, "", false, None).unwrap());
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        let stage = act(&h, &b, &ben, "present", None).unwrap();
        assert_eq!(keys(stage["stage"].as_object().unwrap()), ["host", "presenter", "grant", "requests", "hands", "spotlight", "cohosts", "acting_host", "host_principal"]);
        assert_eq!(refusal(act(&h, &c, &cy, "present", None)), "409 BEN@X is presenting. Ask to present.");
        act(&h, &c, &cy, "request", None).unwrap();
        let granted = act(&h, &b, &ben, "grant", Some(&c)).unwrap();
        assert_eq!(granted["stage"]["grant"]["peer"], json!(c));
        // the host takes over even while a grant is live (meet_relay.py: `not host and ...`)
        let taken = act(&h, &b, &ben, "present", None).unwrap();
        assert_eq!(taken["stage"]["presenter"]["peer"], json!(b));
        assert_eq!(taken["stage"]["grant"], Value::Null);
        assert_eq!(refusal(act(&h, &c, &cy, "mute", Some(&b))), format!("403 {NOT_HOST}"));
        assert_eq!(refusal(act(&h, &a, &ann, "grant", None)), "400 say whom to grant (target)");
        // ann is a relay admin: host in every room
        act(&h, &a, &ann, "remove", Some(&c)).unwrap();
        // cy held no stage slot after the takeover, so removing cy is a plain leave
        assert_eq!(types(&h, &b).last().map(String::as_str), Some("leave"));
        h.leave(&b, &ben).unwrap();
        assert_eq!(queue(&h, &a).last().unwrap()["stage"]["host"], json!(a));
    }

    #[test]
    fn a_deleted_line_keeps_no_words() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        let b = peer_of(&h.join("ops", &ben, "", false, None).unwrap());
        // plain call chat only while a web guest is in the call
        h.st.lock().peers.get_mut(&b).unwrap().who.guest = true;
        let line = h.say(&a, &ann, "first draft", None, None, None).unwrap();
        let id = line["id"].as_str().unwrap().to_string();
        assert!(!line.contains_key("fwd"));
        let fwd = json!({"name": "Cy", "conv": "Design", "ts": 1700000000000_i64, "kind": "channel"});
        let reply = h.say(&b, &ben, "answer", Some(&json!(id)), Some(&json!(["ann@x", "ben@x"])), Some(&fwd)).unwrap();
        assert_eq!(reply["reply_to"], json!({"id": id, "name": "ANN@X", "text": "first draft"}));
        assert_eq!(reply["mentions"], json!(["ann@x"]));
        assert_eq!(reply["fwd"], fwd);
        assert_eq!(refusal(h.say(&b, &ben, "x", None, None, Some(&json!({"name": "Cy"})))), "400 fwd must be {name, conv, ts, kind}");
        let edit = |who: &Identity, peer: &str, text: &str| h.chat_change(who, "room", &id, Some(&json!(text)), false, Some(peer.to_string()), None, None, None);
        assert_eq!(refusal(edit(&ben, &b, "mine")), "403 only the person who wrote a message can edit it");
        edit(&ann, &a, "final words").unwrap();
        let gone = h.chat_change(&ann, "room", &id, None, true, Some(a.clone()), None, None, None).unwrap();
        assert_eq!((&gone["text"], gone.contains_key("deleted")), (&json!(""), true));
        assert_eq!(h.chat_change(&ann, "room", &id, None, true, Some(a.clone()), None, None, None).unwrap(), gone);
        let text = pj::dumps(&lines_value(&h.st.lock().rooms));
        assert!(!text.contains("first draft") && !text.contains("final words"));
        assert_eq!(refusal(h.say(&b, &ben, "x", Some(&json!(id)), None, None)), "400 that message was deleted");
    }

    /// AC-2a 16.1 f-relay: the `messages` counter moves with a relayed chat message (and not with a refused one), and
    /// `fleet_counts` sees the call.
    #[test]
    fn ac2a_a_chat_message_moves_the_messages_counter_and_the_call_is_counted() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        let b = peer_of(&h.join("ops", &ben, "", false, None).unwrap());
        let counters = crate::fleet_probe::counters();
        let before = counters.messages_total();
        assert!(h.say(&a, &ann, "hi", None, None, None).is_err(), "a refused line is no message");
        h.st.lock().peers.get_mut(&b).unwrap().who.guest = true;
        h.say(&a, &ann, "hi", None, None, None).unwrap();
        // other tests run at once and may add more; this one added at least its one line
        assert!(counters.messages_total() > before);
        let c = h.fleet_counts();
        assert_eq!((c.calls_active, c.participants), (1, 2));
        assert!(c.online.contains("ann@x"));
    }

    // ── CD-1: copy detection with a session proof ───────────────────────────────────────────────────────────

    const COPY: &str = "409 this device's certificate is already signed in from another computer";

    fn conflicts(h: &Hub) -> usize {
        h.st.lock().sessions.values().flat_map(|s| s.own_events()).filter(|e| pj::text_of(&e.event, "type") == "device_conflict").count()
    }

    fn sid(o: &Obj) -> String {
        o["session"].as_str().unwrap().to_string()
    }

    fn body(session: &str) -> Obj {
        obj([("session", Value::from(session))])
    }

    #[test]
    fn cd1_a_join_from_another_address_with_the_live_session_is_accepted() {
        let h = hub();
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let s = sid(&h.hello(&ben, "198.51.100.1", &Obj::new()).unwrap());
        let p = peer_of(&h.join("ops", &ben, "203.0.113.9", false, Some(&body(&s))).unwrap());
        assert_eq!(conflicts(&h), 0);
        assert_eq!(h.st.lock().peers[&p].session, s);
        // a non-string session is ignored like an absent one
        let b = obj([("session", json!(5))]);
        assert_eq!(refusal(h.join("ops2", &ben, "192.0.2.7", false, Some(&b))), COPY);
    }

    #[test]
    fn cd1_a_join_from_another_address_without_the_session_is_refused() {
        let h = hub();
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        h.hello(&ben, "198.51.100.1", &Obj::new()).unwrap();
        assert_eq!(refusal(h.join("ops", &ben, "203.0.113.9", false, None)), COPY);
        assert_eq!(refusal(h.join("ops", &ben, "203.0.113.9", false, Some(&body("nope")))), COPY);
        assert!(conflicts(&h) > 0);
    }

    #[test]
    fn cd1_a_hello_with_resume_replaces_the_session_and_moves_its_peers() {
        let h = hub();
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let s1 = sid(&h.hello(&ben, "198.51.100.1", &Obj::new()).unwrap());
        let p = peer_of(&h.join("ops", &ben, "203.0.113.9", false, Some(&body(&s1))).unwrap());
        let s2 = sid(&h.hello_resume(&ben, "192.0.2.7", &Obj::new(), true, &s1).unwrap());
        assert_eq!(conflicts(&h), 0);
        let st = h.st.lock();
        assert!(!st.sessions.contains_key(&s1));
        assert!(st.sessions.contains_key(&s2));
        assert_eq!(st.peers[&p].session, s2);
    }

    #[test]
    fn cd1_a_resume_of_someone_elses_session_does_not_help() {
        let h = hub();
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let cy = who("cy@x", "cccccccccccccccc");
        let ben_other = who("ben@x", "dddddddddddddddd");
        h.hello(&ben, "198.51.100.1", &Obj::new()).unwrap();
        let theirs = sid(&h.hello(&cy, "192.0.2.7", &Obj::new()).unwrap());
        let other_device = sid(&h.hello(&ben_other, "192.0.2.8", &Obj::new()).unwrap());
        assert_eq!(refusal(h.hello_resume(&ben, "203.0.113.9", &Obj::new(), true, &theirs)), COPY);
        assert_eq!(refusal(h.hello_resume(&ben, "203.0.113.9", &Obj::new(), true, &other_device)), COPY);
        assert_eq!(refusal(h.join("ops", &ben, "203.0.113.9", false, Some(&body(&theirs)))), COPY);
        assert!(conflicts(&h) > 0);
    }

    // ── API-1 revision 8: presence for integrations (contract r8 section 8, Relay) ─────────────────────────────

    const ANN: &str = "ann@acme.example";
    const BEN: &str = "ben@acme.example";
    const CY: &str = "cy@acme.example";
    const DEE: &str = "dee@acme.example";

    /// A hub serving org `acme`, whose current policy covers `acme.example` (API writes, `presence.changed`).
    fn acme_hub() -> Hub {
        let h = hub();
        h.st.lock().organizations = json!({ANN: {"id": "acme", "label": "Acme"}}).as_object().unwrap().clone();
        h.pc_test_holds("acme", "acme.example");
        h
    }

    fn api_write(h: &Hub, client: &str, p: &str, kind: &str, body: Value) -> Result<Value, crate::fleet_wire::Refusal> {
        h.api_presence_write("acme", client, &format!("Mail {client}"), p, kind, &body)
    }

    fn code<T>(r: Result<T, crate::fleet_wire::Refusal>) -> String {
        match r {
            Ok(_) => "ok".into(),
            Err(r) => format!("{} {}", r.status, r.code),
        }
    }

    fn block(start: i64, end: i64, show: &str) -> Value {
        json!({"start": start, "end": end, "show": show})
    }

    /// (availability, activity) of `p` now.
    fn shown(h: &Hub, p: &str) -> (&'static str, &'static str) {
        let v = h.st.lock().presence_view(p, wall_ms());
        (v.availability, v.activity)
    }

    fn ooo_of(h: &Hub, p: &str) -> Value {
        h.st.lock().presence_view(p, wall_ms()).ooo_device()
    }

    fn presence_events(h: &Hub, session: &str) -> Vec<Obj> {
        let st = h.st.lock();
        st.sessions[session].heard(&st.plog).into_iter().filter(|e| pj::text_of(e, "type") == "presence").collect()
    }

    /// A scheduled meeting (times in seconds) as `meetings` keeps it; `attendees` are (principal, response).
    fn meeting(id: &str, organizer: &str, attendees: &[(&str, &str)], start: f64, end: f64, recurrence: &str, canceled: Value) -> Value {
        let rows: Vec<Value> = attendees.iter().map(|(p, r)| json!({"principal": p, "name": p, "response": r})).collect();
        json!({"id": id, "room": id, "title": "Review", "description": "", "start": start, "end": end, "recurrence": recurrence, "tz": "UTC",
            "organizer": {"principal": organizer, "name": organizer}, "attendees": rows, "cohosts": [], "created": start, "updated": start, "canceled": canceled})
    }

    /// r8 1.3: each candidate alone (none: offline).
    #[test]
    fn r8_each_candidate_alone() {
        let h = acme_hub();
        let (ann, ben, cy, dee) = (who(ANN, "aaaaaaaaaaaaaaaa"), who(BEN, "bbbbbbbbbbbbbbbb"), who(CY, "cccccccccccccccc"), who(DEE, "dddddddddddddddd"));
        assert_eq!(shown(&h, ANN), ("offline", "offline"));
        // PR-1: available, away
        h.hello(&ann, "", &Obj::new()).unwrap();
        assert_eq!(shown(&h, ANN), ("available", "available"));
        h.hello_active(&ben, "", &Obj::new(), false).unwrap();
        assert_eq!(shown(&h, BEN), ("away", "away"));
        // a room: a call, presenting, a scheduled meeting's room
        let c = peer_of(&h.join("ops", &cy, "", false, None).unwrap());
        assert_eq!(shown(&h, CY), ("busy", "in_call"));
        act(&h, &c, &cy, "present", None).unwrap();
        assert_eq!(shown(&h, CY), ("dnd", "presenting"));
        let now = pj::now();
        h.st.lock().meetings.insert("m-eeeeeeeeee".into(), meeting("m-eeeeeeeeee", "zed@acme.example", &[], now + 3600.0, now + 7200.0, "none", Value::Null));
        h.join("m-eeeeeeeeee", &dee, "", false, None).unwrap();
        assert_eq!(shown(&h, DEE), ("busy", "in_meeting"));
        // calendar busy time alone counts, as Outlook free/busy does
        let t = wall_ms();
        api_write(&h, "c_1", "eve@acme.example", "calendar", json!({"blocks": [block(t - 60_000, t + 3_600_000, "busy")]})).unwrap();
        assert_eq!(shown(&h, "eve@acme.example"), ("busy", "in_meeting"));
        // an application session alone
        api_write(&h, "c_1", "fay@acme.example", "session", json!({"session": "s1", "availability": "busy", "activity": "in_call"})).unwrap();
        assert_eq!(shown(&h, "fay@acme.example"), ("busy", "in_call"));
    }

    /// r8 1.3 steps 2 and 3: the manual status over a call, presenting over a busy session, a dnd session over a
    /// meeting, the tie order, and no candidate staying offline whatever the status.
    #[test]
    fn r8_status_ranks_and_ties() {
        let h = acme_hub();
        let ann = who(ANN, "aaaaaaaaaaaaaaaa");
        let sa = sid(&h.hello(&ann, "", &Obj::new()).unwrap());
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        assert_eq!(shown(&h, ANN), ("busy", "in_call"));
        // a tie on busy: in_call over busy and over in_meeting
        let t = wall_ms();
        api_write(&h, "c_1", ANN, "session", json!({"session": "s1", "availability": "busy", "activity": "busy"})).unwrap();
        api_write(&h, "c_1", ANN, "calendar", json!({"blocks": [block(t - 60_000, t + 3_600_000, "busy")]})).unwrap();
        assert_eq!(shown(&h, ANN), ("busy", "in_call"));
        // presenting (dnd) over a busy session; a tie on dnd: presenting over a dnd session
        act(&h, &a, &ann, "present", None).unwrap();
        assert_eq!(shown(&h, ANN), ("dnd", "presenting"));
        api_write(&h, "c_1", ANN, "session", json!({"session": "s2", "availability": "dnd", "activity": "dnd"})).unwrap();
        assert_eq!(shown(&h, ANN), ("dnd", "presenting"));
        // the state the person sets wins over the call and every session
        h.set_status(&sa, &ann, Some(&json!("away")), None, None).unwrap();
        assert_eq!(shown(&h, ANN), ("away", "away"));
        h.set_status(&sa, &ann, Some(&json!("auto")), None, None).unwrap();
        assert_eq!(shown(&h, ANN), ("dnd", "presenting"));
        // a dnd session over a meeting
        api_write(&h, "c_1", BEN, "calendar", json!({"blocks": [block(t - 60_000, t + 3_600_000, "busy")]})).unwrap();
        assert_eq!(shown(&h, BEN), ("busy", "in_meeting"));
        api_write(&h, "c_1", BEN, "session", json!({"session": "s1", "availability": "dnd", "activity": "dnd"})).unwrap();
        assert_eq!(shown(&h, BEN), ("dnd", "dnd"));
        // an expired session counts no more (300 s by default)
        let later = h.st.lock().presence_view(BEN, t + 301_000);
        assert_eq!((later.availability, later.activity), ("busy", "in_meeting"));
        // no candidate: offline, even with a manual status
        h.st.lock().statuses.insert(CY.into(), json!({"state": "dnd", "text": ""}));
        assert_eq!(shown(&h, CY), ("offline", "offline"));
    }

    /// r8 1.3 step 4: out of office with available, away, offline and a call; an `oof` block; `on: false` clears it
    /// whoever set it; one that starts later is not on now.
    #[test]
    fn r8_out_of_office() {
        let h = acme_hub();
        let (ann, ben) = (who(ANN, "aaaaaaaaaaaaaaaa"), who(BEN, "bbbbbbbbbbbbbbbb"));
        let sa = sid(&h.hello(&ann, "", &Obj::new()).unwrap());
        h.hello_active(&ben, "", &Obj::new(), false).unwrap();
        let until = wall_ms() + 86_400_000;
        let set = h.presence_ooo(&sa, &ann, &obj([("on", json!(true)), ("message", json!("  Back   Monday ")), ("until", json!(until))])).unwrap();
        assert_eq!(Value::Object(set), json!({"ok": true, "out_of_office": {"message": "Back Monday", "until": until, "by": "self"}}));
        assert_eq!(shown(&h, ANN), ("available", "out_of_office"));
        api_write(&h, "c_1", BEN, "ooo", json!({"on": true})).unwrap();
        assert_eq!(shown(&h, BEN), ("away", "out_of_office"));
        assert_eq!(ooo_of(&h, BEN), json!({"by": "Mail c_1"}));
        let answer = api_write(&h, "c_1", CY, "ooo", json!({"on": true, "message": "On leave"})).unwrap();
        assert_eq!(answer["out_of_office"]["by"], json!("Mail c_1"));
        assert!(answer["out_of_office"]["set_at"].is_i64() && answer["out_of_office"]["from"].is_i64());
        assert_eq!(shown(&h, CY), ("offline", "out_of_office"));
        // a call keeps in_call (Teams: "In a call, out of office")
        h.join("ops", &ann, "", false, None).unwrap();
        assert_eq!(shown(&h, ANN), ("busy", "in_call"));
        assert_eq!(ooo_of(&h, ANN)["message"], json!("Back Monday"));
        // off, whoever set it
        let off = h.presence_ooo(&sa, &ann, &obj([("on", json!(false))])).unwrap();
        assert_eq!(off["out_of_office"], Value::Null);
        api_write(&h, "c_2", CY, "ooo", json!({"on": false})).unwrap();
        assert_eq!((shown(&h, CY), ooo_of(&h, CY)), (("offline", "offline"), Value::Null));
        // one that starts later is not on now
        let later = api_write(&h, "c_1", BEN, "ooo", json!({"on": true, "from": wall_ms() + 3_600_000})).unwrap();
        assert_eq!(later["out_of_office"], Value::Null);
        assert_eq!(shown(&h, BEN), ("away", "away"));
        // an `oof` block in progress turns it on, by the block's origin
        let t = wall_ms();
        api_write(&h, "c_2", DEE, "calendar", json!({"blocks": [block(t - 60_000, t + 3_600_000, "oof")]})).unwrap();
        assert_eq!((shown(&h, DEE), ooo_of(&h, DEE)), (("offline", "out_of_office"), json!({"by": "Mail c_2"})));
    }

    /// r8 1.2 item 4: a Lucid meeting occurrence in progress for its organizer and the attendees who accepted; not
    /// for tentative, declined or unanswered, nor for a canceled meeting.
    #[test]
    fn r8_lucid_meetings_for_the_organizer_and_accepting_attendees() {
        let h = acme_hub();
        let now = pj::now();
        {
            let mut st = h.st.lock();
            let people = [(BEN, "accept"), (CY, "tentative"), (DEE, "decline"), ("eve@acme.example", "none")];
            st.meetings.insert("m-aaaaaaaaaa".into(), meeting("m-aaaaaaaaaa", ANN, &people, now - 600.0, now + 600.0, "none", Value::Null));
            st.meetings.insert("m-bbbbbbbbbb".into(), meeting("m-bbbbbbbbbb", "fay@acme.example", &[("gus@acme.example", "accept")], now - 600.0, now + 600.0, "none", json!(now)));
            // a daily meeting that began yesterday at this time: today's occurrence is in progress
            st.meetings.insert("m-cccccccccc".into(), meeting("m-cccccccccc", "hal@acme.example", &[], now - 86_400.0 - 600.0, now - 86_400.0 + 600.0, "daily", Value::Null));
            st.meetings.insert("m-dddddddddd".into(), meeting("m-dddddddddd", "ivy@acme.example", &[], now + 600.0, now + 1200.0, "none", Value::Null));
        }
        for p in [ANN, BEN, "hal@acme.example"] {
            assert_eq!(shown(&h, p), ("busy", "in_meeting"), "{p}");
        }
        for p in [CY, DEE, "eve@acme.example", "fay@acme.example", "gus@acme.example", "ivy@acme.example"] {
            assert_eq!(shown(&h, p), ("offline", "offline"), "{p}");
        }
        assert_eq!(h.st.lock().presence_view("ivy@acme.example", ((now + 700.0) * 1000.0) as i64).activity, "in_meeting");
        let busy = h.st.lock().pr_meeting_people(wall_ms());
        let mut busy: Vec<String> = busy.into_iter().collect();
        busy.sort();
        assert_eq!(busy, [ANN, BEN, "hal@acme.example"]);
    }

    /// r8 1.2 limits: 400 on the device route, 422 `presence-limit` (or `presence-value`, `bad-body`) on the API.
    #[test]
    fn r8_limits_of_section_1_2() {
        let h = acme_hub();
        let ann = who(ANN, "aaaaaaaaaaaaaaaa");
        let sa = sid(&h.hello(&ann, "", &Obj::new()).unwrap());
        let t = wall_ms();
        let day: i64 = 86_400_000;
        let cal = |blocks: Value| code(api_write(&h, "c_1", ANN, "calendar", json!({"blocks": blocks})));
        let many: Vec<Value> = (0..201).map(|i| block(t + i * 60_000, t + i * 60_000 + 30_000, "busy")).collect();
        assert_eq!(cal(json!(many)), "422 presence-limit");
        assert_eq!(cal(json!(many[..200])), "ok");
        assert_eq!(cal(json!([block(t, t + 14 * day + 1, "busy")])), "422 presence-limit");
        assert_eq!(cal(json!([block(t - 3 * day, t - day - 1, "busy")])), "422 presence-limit");
        assert_eq!(cal(json!([block(t + 30 * day + 1000, t + 30 * day + 2000, "busy")])), "422 presence-limit");
        assert_eq!(cal(json!([block(t + 2000, t + 1000, "busy")])), "422 presence-limit");
        assert_eq!(cal(json!([{"start": t, "end": t + 1000, "show": "busy", "title": "Board"}])), "400 bad-body");
        assert_eq!(cal(json!([block(t, t + 1000, "tentative")])), "400 bad-body");
        assert_eq!(code(api_write(&h, "c_1", ANN, "calendar", json!({"blocks": [], "attendees": []}))), "400 bad-body");
        assert_eq!(cal(json!([])), "ok");
        // the device route answers 400 with the limit's words
        assert_eq!(refusal(h.presence_calendar(&sa, &ann, Some(&json!([block(t, t + 14 * day + 1, "busy")])))), "400 a calendar block is at most 14 days long");
        assert_eq!(refusal(h.presence_calendar(&sa, &ann, Some(&json!("busy")))), "400 blocks must be a list of {start, end, show}");
        assert_eq!(Value::Object(h.presence_calendar(&sa, &ann, Some(&json!([block(t, t + 1000, "oof")]))).unwrap()), json!({"ok": true, "blocks": 1}));
        // sessions: 8 per client, 64 per person; the same session again is a renewal
        let session = |client: &str, s: &str| code(api_write(&h, client, ANN, "session", json!({"session": s, "availability": "busy", "activity": "busy", "expires_in": 600})));
        for i in 0..8 {
            assert_eq!(session("c_1", &format!("s{i}")), "ok");
        }
        assert_eq!(session("c_1", "s8"), "422 presence-limit");
        assert_eq!(session("c_1", "s0"), "ok");
        for c in 2..=8 {
            for i in 0..8 {
                assert_eq!(session(&format!("c_{c}"), &format!("s{i}")), "ok");
            }
        }
        assert_eq!(session("c_9", "s0"), "422 presence-limit");
        assert_eq!(h.presence_metrics().1, 64);
        // values outside 1.2 item 5, expires_in, a bad session id
        let one = |b: Value| code(api_write(&h, "c_1", BEN, "session", b));
        assert_eq!(one(json!({"session": "x", "availability": "busy", "activity": "in_meeting"})), "422 presence-value");
        assert_eq!(one(json!({"session": "x", "availability": "busy", "activity": "out_of_office"})), "422 presence-value");
        assert_eq!(one(json!({"session": "x", "availability": "offline", "activity": "busy"})), "422 presence-value");
        assert_eq!(one(json!({"session": "x", "availability": "busy", "activity": "busy", "expires_in": 299})), "422 presence-limit");
        assert_eq!(one(json!({"session": "x", "availability": "busy", "activity": "busy", "expires_in": 14_401})), "422 presence-limit");
        assert_eq!(one(json!({"session": "no spaces", "availability": "busy", "activity": "busy"})), "400 bad-body");
        assert_eq!(one(json!({"session": "x", "availability": 3, "activity": "busy"})), "400 bad-body");
        assert_eq!(one(json!({"session": "x", "availability": "busy", "activity": "busy", "note": "hi"})), "400 bad-body");
        // out of office: 280 printable characters, at most 366 days, until after from
        let ooo = |b: Value| code(api_write(&h, "c_1", BEN, "ooo", b));
        assert_eq!(ooo(json!({"on": true, "message": "a".repeat(281)})), "422 presence-limit");
        assert_eq!(ooo(json!({"on": true, "message": "a".repeat(280)})), "ok");
        assert_eq!(ooo(json!({"on": true, "message": "bell\u{7}"})), "422 presence-limit");
        assert_eq!(ooo(json!({"on": true, "from": t, "until": t + 366 * day + 1})), "422 presence-limit");
        assert_eq!(ooo(json!({"on": true, "from": t, "until": t + 366 * day})), "ok");
        assert_eq!(ooo(json!({"on": true, "from": t, "until": t})), "422 presence-limit");
        assert_eq!(ooo(json!({"on": "yes"})), "400 bad-body");
        assert_eq!(refusal(h.presence_ooo(&sa, &ann, &obj([("on", json!(true)), ("message", json!("a".repeat(281)))]))), "400 an out of office message is at most 280 printable characters");
        // who: an org this relay does not serve, a person its policy does not cover, an unknown kind
        assert_eq!(code(h.api_presence_write("other", "c_1", "Mail", ANN, "ooo", &json!({"on": false}))), "403 org-not-served");
        assert_eq!(code(api_write(&h, "c_1", "zed@elsewhere.example", "ooo", json!({"on": false}))), "403 not-covered");
        assert_eq!(code(api_write(&h, "c_1", ANN, "nap", json!({}))), "400 bad-body");
    }

    /// r8 1.4: a change that comes with time alone (a block starting, then ending) is announced by the check that runs
    /// every 15 s, so within 30 s; the check runs here on an injected clock. Each change also raises `presence.changed`.
    #[test]
    fn r8_time_driven_changes_are_announced_within_30_s() {
        let h = acme_hub();
        let ann = who(ANN, "aaaaaaaaaaaaaaaa");
        let sa = sid(&h.hello(&ann, "", &Obj::new()).unwrap());
        let checked = h.st.lock().pr_checked;
        let start = ((checked + 50.0) * 1000.0) as i64;
        api_write(&h, "c_1", BEN, "calendar", json!({"blocks": [block(start, start + 3_600_000, "busy")]})).unwrap();
        let about_ben = |h: &Hub| presence_events(h, &sa).into_iter().filter(|e| e["principal"] == json!(BEN)).collect::<Vec<Obj>>();
        assert!(about_ben(&h).is_empty(), "a block ahead changes nothing now");
        h.st.lock().pr_check(checked + 45.0);
        assert!(about_ben(&h).is_empty());
        // started at +50 s; the check at +55 s is inside the 15 s and does not look, the one at +60 s announces it
        h.st.lock().pr_check(checked + 55.0);
        assert!(about_ben(&h).is_empty());
        h.st.lock().pr_check(checked + 60.0);
        let told = about_ben(&h);
        assert_eq!(told.len(), 1);
        assert_eq!((&told[0]["online"], &told[0]["availability"], &told[0]["activity"], &told[0]["out_of_office"]), (&json!(false), &json!("busy"), &json!("in_meeting"), &Value::Null));
        // it ends at +3650 s: announced by the next check, and the block is gone from the store
        h.st.lock().pr_check(checked + 3660.0);
        let told = about_ben(&h);
        assert_eq!(told.len(), 2);
        assert_eq!((&told[1]["availability"], &told[1]["activity"]), (&json!("offline"), &json!("offline")));
        assert!(!h.st.lock().presence.contains_key(BEN));
        let changed: Vec<Value> = h.api_pending_events().into_iter().filter(|e| e.kind == "presence.changed" && e.owner == BEN).map(|e| e.data).collect();
        assert_eq!(
            changed,
            [
                json!({"principal": BEN, "availability": "busy", "activity": "in_meeting", "out_of_office": false}),
                json!({"principal": BEN, "availability": "offline", "activity": "offline", "out_of_office": false}),
            ]
        );
    }

    /// r8 1.4: the `presence` event, each `online` and `people` entry of the hello answer and the `/v1/activity` answer
    /// carry availability, activity and out_of_office after the PR-1 fields, which keep their meaning.
    #[test]
    fn r8_presence_events_hello_and_activity_carry_the_view() {
        let h = acme_hub();
        let (ann, ben, cy) = (who(ANN, "aaaaaaaaaaaaaaaa"), who(BEN, "bbbbbbbbbbbbbbbb"), who(CY, "cccccccccccccccc"));
        let sa = sid(&h.hello(&ann, "", &Obj::new()).unwrap());
        let sb = sid(&h.hello(&ben, "", &Obj::new()).unwrap());
        let e = presence_events(&h, &sa).pop().unwrap();
        assert_eq!(keys(&e), ["type", "principal", "name", "online", "room", "devices", "org", "status", "presence", "mobile", "availability", "activity", "out_of_office", "seq"]);
        assert_eq!((&e["principal"], &e["online"], &e["room"], &e["presence"], &e["mobile"]), (&json!(BEN), &json!(true), &json!(""), &json!("available"), &json!(false)));
        assert_eq!((&e["availability"], &e["activity"], &e["out_of_office"]), (&json!("available"), &json!("available"), &Value::Null));
        // a call: the PR-1 fields as before, the view says in a call
        let b = peer_of(&h.join("ops", &ben, "", false, None).unwrap());
        let e = presence_events(&h, &sa).pop().unwrap();
        assert_eq!((&e["online"], &e["room"], &e["presence"], &e["availability"], &e["activity"]), (&json!(true), &json!("ops"), &json!("available"), &json!("busy"), &json!("in_call")));
        // presenting is announced at once
        act(&h, &b, &ben, "present", None).unwrap();
        assert_eq!(presence_events(&h, &sa).pop().unwrap()["activity"], json!("presenting"));
        // out of office, set by the person
        let until = wall_ms() + 86_400_000;
        let set = h.presence_ooo(&sb, &ben, &obj([("on", json!(true)), ("message", json!("Back Monday")), ("until", json!(until))])).unwrap();
        assert_eq!(set["out_of_office"], json!({"message": "Back Monday", "until": until, "by": "self"}));
        let e = presence_events(&h, &sa).pop().unwrap();
        assert_eq!((&e["activity"], &e["out_of_office"]), (&json!("presenting"), &set["out_of_office"]));
        // another device's hello
        let hello = h.hello(&cy, "", &Obj::new()).unwrap();
        for list in ["online", "people"] {
            let e = hello[list].as_array().unwrap().iter().find(|p| p["principal"] == json!(BEN)).cloned().unwrap();
            assert_eq!((&e["presence"], &e["mobile"]), (&json!("available"), &json!(false)), "{list}");
            assert_eq!((&e["availability"], &e["activity"], &e["out_of_office"]), (&json!("dnd"), &json!("presenting"), &set["out_of_office"]), "{list}");
        }
        // /v1/activity: the caller's own
        let answer = h.activity(&sb, &ben, Some(&json!(false))).unwrap();
        assert_eq!(keys(&answer), ["ok", "presence", "mobile", "availability", "activity", "out_of_office"]);
        assert_eq!((&answer["presence"], &answer["availability"], &answer["activity"]), (&json!("available"), &json!("dnd"), &json!("presenting")));
    }

    /// r8 4.7: `presence.changed` when the triple changes, at most once per person every 5 s with the latest state,
    /// owned by the person, only for people a current policy covers, and within the event registry.
    #[test]
    fn r8_presence_changed_is_coalesced_per_person() {
        let h = acme_hub();
        let view = |availability: &'static str, activity: &'static str, on: bool| PrView {
            availability,
            activity,
            ooo: on.then(|| PrOoo { message: String::new(), from: None, until: None, by: "self".into(), client: String::new(), org: String::new(), set_at: 0 }),
        };
        let changed = |h: &Hub, p: &str| h.api_pending_events().into_iter().filter(|e| e.kind == "presence.changed" && e.owner == p).map(|e| e.data).collect::<Vec<Value>>();
        let t = pj::now() + 1000.0;
        {
            let mut st = h.st.lock();
            st.pr_note(CY, &view("busy", "in_call", false), t);
            st.pr_note(CY, &view("dnd", "presenting", false), t + 1.0);
            st.pr_note(CY, &view("available", "out_of_office", true), t + 2.0);
            st.pr_flush(t + 4.9);
        }
        assert_eq!(changed(&h, CY), [json!({"principal": CY, "availability": "busy", "activity": "in_call", "out_of_office": false})]);
        h.st.lock().pr_flush(t + 5.5);
        let got = changed(&h, CY);
        assert_eq!(got.len(), 2);
        assert_eq!(got[1], json!({"principal": CY, "availability": "available", "activity": "out_of_office", "out_of_office": true}));
        // a change and its undoing inside the window raise nothing
        {
            let mut st = h.st.lock();
            st.pr_note(CY, &view("busy", "in_call", false), t + 6.0);
            st.pr_note(CY, &view("available", "out_of_office", true), t + 7.0);
            st.pr_flush(t + 11.0);
        }
        assert_eq!(changed(&h, CY).len(), 2);
        // the message and status text never ride along; a person no current policy covers raises none
        h.st.lock().pr_note("zed@elsewhere.example", &view("busy", "in_call", false), t);
        assert!(changed(&h, "zed@elsewhere.example").is_empty());
        for data in changed(&h, CY) {
            crate::api_events::check_emit("r_00000000000000a1", "presence.changed", &data).unwrap_or_else(|why| panic!("{why}"));
        }
    }

    /// r8 1.2: the stores are in state.json (`ext.presence`) and what ended is dropped at load; r8 4.6: the entries of
    /// a client no longer live go at once; r8 7: the metrics.
    #[test]
    fn r8_stores_persist_and_dead_clients_are_dropped() {
        let dir = std::env::temp_dir().join(format!("meet-presence-{}", pj::token_hex(4)));
        std::fs::create_dir_all(&dir).unwrap();
        let h = Hub::new(Some(dir.clone()), &[], 1e9, 1e9, 1e9, None, Arc::new(LinkStats::new()));
        h.st.lock().organizations = json!({ANN: {"id": "acme", "label": "Acme"}}).as_object().unwrap().clone();
        h.pc_test_holds("acme", "acme.example");
        let t = wall_ms();
        api_write(&h, "c_1", ANN, "calendar", json!({"blocks": [block(t - 60_000, t + 3_600_000, "busy")]})).unwrap();
        api_write(&h, "c_1", ANN, "session", json!({"session": "s1", "availability": "dnd", "activity": "dnd", "expires_in": 3600})).unwrap();
        api_write(&h, "c_2", ANN, "ooo", json!({"on": true, "message": "Away"})).unwrap();
        api_write(&h, "c_2", BEN, "session", json!({"session": "s1", "availability": "busy", "activity": "in_call"})).unwrap();
        let (writes, live) = h.presence_metrics();
        assert_eq!(writes, [("session".to_string(), 2), ("clear".to_string(), 0), ("calendar".to_string(), 1), ("ooo".to_string(), 1)]);
        assert_eq!(live, 2);
        // ended while the relay was down: dropped at load
        h.st.lock().presence.get_mut(BEN).unwrap().sessions[0].expires = t - 1;
        h.save();
        assert!(std::fs::read_to_string(dir.join("state.json")).unwrap().contains("\"presence\""));
        let again = Hub::new(Some(dir.clone()), &[], 1e9, 1e9, 1e9, None, Arc::new(LinkStats::new()));
        {
            let (a, b) = (h.st.lock(), again.st.lock());
            assert_eq!(b.presence[ANN].value(), a.presence[ANN].value());
            assert!(!b.presence.contains_key(BEN));
        }
        // c_1 is no longer live: its session and blocks go, c_2's out of office stays
        h.presence_retain_clients("acme", &|c: &str| c != "c_1");
        {
            let st = h.st.lock();
            let k = &st.presence[ANN];
            assert!(k.calendars.is_empty() && k.sessions.is_empty());
            assert_eq!(k.ooo.as_ref().map(|o| o.by.as_str()), Some("Mail c_2"));
        }
        assert_eq!(shown(&h, ANN), ("offline", "out_of_office"));
        // another org's sweep leaves acme's clients alone
        h.presence_retain_clients("other", &|_: &str| false);
        assert!(h.st.lock().presence.contains_key(ANN));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// r8 4.2 / 5 `api-presence`: covered people only (a covered person never seen is offline), in the order asked or
    /// by principal with a cursor; r8 4.3 `clear`.
    #[test]
    fn r8_api_reads_name_covered_people_only() {
        let h = acme_hub();
        let (ann, ben, cy) = (who(ANN, "aaaaaaaaaaaaaaaa"), who(BEN, "bbbbbbbbbbbbbbbb"), who(CY, "cccccccccccccccc"));
        h.hello(&ann, "", &Obj::new()).unwrap();
        let sb = sid(&h.hello(&ben, "", &Obj::new()).unwrap());
        h.hello(&cy, "", &Obj::new()).unwrap();
        h.hello(&who("zed@elsewhere.example", "ffffffffffffffff"), "", &Obj::new()).unwrap();
        h.set_status(&sb, &ben, Some(&json!("busy")), Some(&json!("Quarterly review")), None).unwrap();
        let asked = vec![BEN.to_string(), "zed@elsewhere.example".to_string(), DEE.to_string()];
        assert_eq!(
            h.api_presence_read("acme", &asked, None, 100).unwrap(),
            json!({"presence": [
                {"principal": BEN, "availability": "busy", "activity": "busy", "out_of_office": null, "status": {"state": "busy", "text": "Quarterly review"}, "presence": "available", "mobile": false},
                {"principal": DEE, "availability": "offline", "activity": "offline", "out_of_office": null, "status": null, "presence": "offline", "mobile": false}
            ]})
        );
        let names = |v: &Value| v["presence"].as_array().unwrap().iter().map(|p| p["principal"].as_str().unwrap().to_string()).collect::<Vec<String>>();
        let page = h.api_presence_read("acme", &[], None, 2).unwrap();
        assert_eq!(names(&page), [ANN, BEN]);
        assert_eq!(page["next"], json!(BEN));
        let rest = h.api_presence_read("acme", &[], Some(BEN), 2).unwrap();
        assert_eq!(names(&rest), [CY]);
        assert!(rest.get("next").is_none());
        assert_eq!(code(h.api_presence_read("other", &[], None, 10)), "403 org-not-served");
        // clear: whether the client's session was there
        api_write(&h, "c_1", CY, "session", json!({"session": "s1", "availability": "dnd", "activity": "dnd"})).unwrap();
        assert_eq!(shown(&h, CY), ("dnd", "dnd"));
        assert_eq!(api_write(&h, "c_2", CY, "clear", json!({"session": "s1"})).unwrap(), json!({"cleared": false}));
        assert_eq!(api_write(&h, "c_1", CY, "clear", json!({"session": "s1"})).unwrap(), json!({"cleared": true}));
        assert_eq!(shown(&h, CY), ("available", "available"));
    }

    // ── lock time: own bells, the text of a save, last_seen stamps, the people index ─────────────────────────────

    /// A thread polling `session`'s inbox from `after` (up to 20 s): its answer and how long it took.
    fn inbox_poll(h: &Arc<Hub>, session: &str, who: &Identity, after: i64) -> std::thread::JoinHandle<(Obj, f64)> {
        let (h, session, who) = (h.clone(), session.to_string(), who.clone());
        std::thread::spawn(move || {
            let t = pj::mono();
            let got = h.inbox(&session, &who, after, 20.0).unwrap();
            (got, pj::mono() - t)
        })
    }

    /// A thread polling `peer`'s room events from `after` (up to POLL_WAIT): its answer and how long it took.
    fn events_poll(h: &Arc<Hub>, peer: &str, who: &Identity, after: i64) -> std::thread::JoinHandle<(Obj, f64)> {
        let (h, peer, who) = (h.clone(), peer.to_string(), who.clone());
        std::thread::spawn(move || {
            let t = pj::mono();
            let got = h.events(&peer, &who, after).unwrap();
            (got, pj::mono() - t)
        })
    }

    /// Until `waiting` says the poll counted itself: it holds the lock from then until its wait releases it, so once the
    /// lock is ours again the poll is parked.
    fn parked(h: &Hub, waiting: impl Fn(&State) -> bool) {
        let until = pj::mono() + 10.0;
        while !waiting(&*h.st.lock()) {
            assert!(pj::mono() < until, "the poll never parked (it answered at once?)");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A session's seq once it took the presence it has to take (what one push per session would have left).
    fn seq_now(h: &Hub, session: &str) -> i64 {
        h.st.lock().seq_now(session)
    }

    #[test]
    fn quiesce_wakes_inbox_and_room_polls_including_late_waiters() {
        let h = Arc::new(hub());
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let session = sid(&h.hello(&ann, "", &Obj::new()).unwrap());
        let peer = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        let after = seq_now(&h, &session);
        let last = h.st.lock().peers[&peer].seq;
        let inbox = inbox_poll(&h, &session, &ann, after);
        let room = events_poll(&h, &peer, &ann, last);
        parked(&h, |st| st.sessions[&session].probe().waiters == 1 && st.peers[&peer].polls == 1);
        h.quiesce();
        for reply in [inbox, room, inbox_poll(&h, &session, &ann, after), events_poll(&h, &peer, &ann, last)] {
            let (got, took) = reply.join().unwrap();
            assert_eq!(got["events"], json!([]));
            assert!(took < 5.0, "stop left the poll waiting for {took} seconds");
        }
    }

    #[test]
    fn clean_stop_includes_an_admitted_late_write_and_reports_failed_persistence() {
        let dir = std::env::temp_dir().join(format!("meet-stop-{}", pj::token_hex(8)));
        std::fs::create_dir(&dir).unwrap();
        let open = || Hub::new(Some(dir.clone()), &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        let h = open();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let session = sid(&h.hello(&ann, "", &Obj::new()).unwrap());
        let requests = m::workers::Requests::new();
        let active = requests.enter().unwrap();
        requests.close();
        h.quiesce();
        assert!(requests.enter().is_none());
        assert!(requests.drain(std::time::Instant::now()).is_err());
        h.set_status(&session, &ann, Some(&json!("busy")), Some(&json!("Testing")), None).unwrap();
        drop(active);
        requests.drain(std::time::Instant::now()).unwrap();
        let file = dir.join(STATE_FILE);
        std::fs::create_dir(&file).unwrap();
        assert!(h.close().is_err());
        std::fs::remove_dir(&file).unwrap();
        h.close().unwrap();
        let reopened = open();
        assert_eq!(reopened.st.lock().snapshot_value()["status"]["ann@x"]["state"], "busy");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Inbox polls wait on their own session's bell: a direct message wakes its receiver's poll at once with that event,
    /// another person's events leave it waiting, and ending the session ends its poll at once.
    #[test]
    fn an_inbox_poll_wakes_for_its_own_session_only() {
        let h = Arc::new(hub());
        let (ann, ben, cy) = (who("ann@x", "aaaaaaaaaaaaaaaa"), who("ben@x", "bbbbbbbbbbbbbbbb"), who("cy@x", "cccccccccccccccc"));
        let sa = sid(&h.hello(&ann, "", &Obj::new()).unwrap());
        let sb = sid(&h.hello(&ben, "", &Obj::new()).unwrap());
        let sc = sid(&h.hello(&cy, "", &Obj::new()).unwrap());
        let after = seq_now(&h, &sa);
        let waiting = inbox_poll(&h, &sa, &ann, after);
        parked(&h, |st| st.sessions[&sa].probe().waiters == 1);
        {
            let st = h.st.lock();
            // nothing waits on the shared condition or on the other sessions' bells
            assert_eq!(h.cond.notify_all(), 0);
            assert_eq!(st.sessions[&sb].mailbox.bell.notify_all(), 0);
            assert_eq!(st.sessions[&sc].mailbox.bell.notify_all(), 0);
        }
        // ben typing to cy is not ann's: her poll keeps waiting
        h.typing(&ben, "dm", None, Some(sb.clone()), Some("cy@x".into()), None).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(!waiting.is_finished());
        // ben typing to ann answers it at once, with that event only
        h.typing(&ben, "dm", None, Some(sb.clone()), Some("ann@x".into()), None).unwrap();
        let (got, took) = waiting.join().unwrap();
        assert!(took < 5.0, "{took}");
        let events = got["events"].as_array().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!((&events[0]["type"], &events[0]["with"]), (&json!("typing"), &json!("ben@x")));
        // the session ends while its poll waits: the poll returns at once, empty
        let after = seq_now(&h, &sc);
        let ending = inbox_poll(&h, &sc, &cy, after);
        parked(&h, |st| st.sessions[&sc].probe().waiters == 1);
        h.bye(&sc, &cy).unwrap();
        let (got, took) = ending.join().unwrap();
        assert!(took < 5.0, "{took}");
        assert_eq!(got["events"], json!([]));
        assert!(h.st.lock().gone.is_empty());
    }

    /// Room event polls wait on their own peer's bell: a signal to the peer wakes its poll at once, another room's
    /// events leave it waiting, and the peer leaving ends its poll at once.
    #[test]
    fn a_room_poll_wakes_for_its_own_peer_only() {
        let h = Arc::new(hub());
        let (ann, ben, cy, dee) = (who("ann@x", "aaaaaaaaaaaaaaaa"), who("ben@x", "bbbbbbbbbbbbbbbb"), who("cy@x", "cccccccccccccccc"), who("dee@x", "eeeeeeeeeeeeeeee"));
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        let b = peer_of(&h.join("ops", &ben, "", false, None).unwrap());
        let c = peer_of(&h.join("lab", &cy, "", false, None).unwrap());
        let d = peer_of(&h.join("lab", &dee, "", false, None).unwrap());
        let after = h.st.lock().peers[&a].seq;
        let waiting = events_poll(&h, &a, &ann, after);
        parked(&h, |st| st.peers[&a].polls == 1);
        assert_eq!(h.st.lock().peers[&b].bell.notify_all(), 0);
        // a signal in another room leaves ann's poll waiting
        h.signal(&c, &cy, &d, json!({"kind": "offer"})).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(!waiting.is_finished());
        // ben's signal to ann answers it at once, with that event only
        h.signal(&b, &ben, &a, json!({"kind": "offer"})).unwrap();
        let (got, took) = waiting.join().unwrap();
        assert!(took < 5.0, "{took}");
        let events = got["events"].as_array().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!((&events[0]["type"], &events[0]["from"]), (&json!("signal"), &json!(b)));
        // the peer leaves while its poll waits: the poll returns at once, empty
        let after = h.st.lock().peers[&b].seq;
        let leaving = events_poll(&h, &b, &ben, after);
        parked(&h, |st| st.peers[&b].polls == 1);
        h.leave(&b, &ben).unwrap();
        let (got, took) = leaving.join().unwrap();
        assert!(took < 5.0, "{took}");
        assert_eq!(got["events"], json!([]));
    }

    /// The serialization before the save made its text outside the lock: the whole text under the lock.
    fn snapshot_before_split(st: &State) -> String {
        let v = Value::Object(obj([
            ("v", Value::from(2)),
            ("directory", Value::Object(st.directory.clone())),
            ("dms", lines_value(&st.dms)),
            ("read", Value::Object(st.read.clone())),
            ("invites", lines_value(&st.invites)),
            ("rooms", lines_value(&st.rooms)),
            ("left", Value::Object(st.left.clone())),
            ("renewals", Value::Object(st.renewals.clone())),
            ("renewed", Value::Object(st.renewed.clone())),
            ("enrollments", Value::Object(st.enrollments.clone())),
            ("consumed_seeds", Value::Object(st.consumed_seeds.clone())),
            ("seed_requests", Value::Object(st.seed_requests.clone())),
            ("seeded", Value::Object(st.seeded.clone())),
            ("denied", Value::Object(st.denied.clone())),
            ("organizations", Value::Object(st.org_edits.clone())),
            ("status", Value::Object(st.statuses.clone())),
            ("receipts", Value::Object(st.receipts.clone())),
            ("meetings", Value::Object(st.meetings.clone())),
            ("channels", Value::Object(st.channels.clone())),
            ("channel_messages", lines_value(&st.channel_msgs)),
            ("channel_read", Value::Object(st.channel_read.clone())),
            ("prefs", Value::Object(st.prefs.clone())),
            ("emoji", Value::Object(st.emoji.clone())),
            ("attendance", Value::Object(st.attendance.clone())),
            ("push_tokens", Value::Object(st.push_tokens.clone())),
            ("ext", Value::Object(st.pr_ext())),
        ]));
        let mut v = v;
        if let (Some(o), Value::Object(out)) = (&st.orgs, &mut v) {
            out.insert("orgs".into(), o.to_value(true));
        }
        pj::dumps(&v)
    }

    #[test]
    fn bound_delivery_retries_a_failed_save_before_replaying() {
        let dir = std::env::temp_dir().join(format!("meet-bind-{}", pj::token_hex(8)));
        std::fs::create_dir(&dir).unwrap();
        let open = || Hub::new(Some(dir.clone()), &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        let h = open();
        let file = dir.join(STATE_FILE);
        std::fs::create_dir(&file).unwrap(); // a deterministic write failure, even as root
        {
            let mut st = h.st.lock();
            st.enrollments.insert("abcd".into(), json!({"delivery_hash":"digest", "state":"waiting", "csr_pem":"csr", "principal":"eve@x", "token":"seed", "ts":pj::now()}));
            st.dirty = true;
            st.delivery_revision += 1;
        }
        assert!(matches!(h.sync_delivery(), Err(E::Unavailable(_))));
        std::fs::remove_dir(&file).unwrap();
        h.sync_delivery().unwrap();
        let reopened = open();
        let st = reopened.st.lock();
        let mut seed = Identity { seed: true, serial: "abcd".into(), seed_token: "seed".into(), ..who("eve@x", "") };
        let replay = Hub::previous_enrollment(&st, &seed, "abcd", "csr", Some("digest")).unwrap().unwrap();
        assert_eq!(replay["state"], "waiting");
        assert_eq!(replay["delivery_bound"], true);
        assert!(matches!(Hub::previous_enrollment(&st, &seed, "abcd", "csr", None), Err(E::Conflict(_))));
        seed.seed_token = "another invite".into();
        assert!(matches!(Hub::previous_enrollment(&st, &seed, "abcd", "csr", Some("digest")), Err(E::Conflict(_))));
        drop(st);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A legacy (receipt-less) request that is waiting or refused is replaced by a new request from the same invite,
    /// so `admin_enrolled` can still see "a new request meanwhile"; a signed one, or a client with a receipt, is not.
    #[test]
    fn legacy_enrollment_is_replaced_until_signed() {
        let h = hub();
        let seed = Identity { seed: true, serial: "abcd".into(), seed_token: "seed".into(), ..who("eve@x", "") };
        for state in ["waiting", "refused"] {
            h.st.lock().enrollments.insert("abcd".into(), json!({"state":state, "csr_pem":"old", "principal":"eve@x", "token":"seed"}));
            let st = h.st.lock();
            assert!(Hub::previous_enrollment(&st, &seed, "abcd", "new", None).unwrap().is_none(), "{state}");
            assert!(matches!(Hub::previous_enrollment(&st, &seed, "abcd", "new", Some("digest")), Err(E::Conflict(_))), "{state}");
        }
        h.st.lock().enrollments.insert("abcd".into(), json!({"state":"signed", "csr_pem":"old", "principal":"eve@x", "token":"seed"}));
        assert!(matches!(Hub::previous_enrollment(&h.st.lock(), &seed, "abcd", "new", None), Err(E::Conflict(_))));
    }

    #[test]
    fn bound_delivery_failed_retirement_never_opens_a_session_and_retries_through_fold() {
        use crate::meet_tls::testpki::{pem, Ca, Key};
        let dir = std::env::temp_dir().join(format!("meet-retire-{}", pj::token_hex(8)));
        let open = || Hub::new(Some(dir.clone()), &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        let h = open();
        h.journal_limits(0, Some(0));
        h.save_synced().unwrap();
        let ca = Ca::new("test");
        let mut device = who("eve@x", "aaaaaaaaaaaaaaaa");
        device.serial = "42".into();
        let uri = format!("{}{}", m::DEVICE_URI_PREFIX, device.device);
        device.cert_pem = pem("CERTIFICATE", &ca.leaf(&[0x42], "Eve", Some(&device.principal), &[&uri], &Key::new(), true));
        {
            let mut st = h.st.lock();
            st.enrollments.insert("abcd".into(), json!({
                "delivery_hash":"digest", "state":"signed", "ts":pj::now(), "principal":device.principal,
                "device":device.device, "cert_pem":device.cert_pem.replace('\n', "\r\n")
            }));
            st.delivery_revision += 1;
            st.dirty = true;
        }
        h.sync_delivery().unwrap();
        assert!(h.save_lock.lock().has_segments());
        // A folder at the new segment's location would also block cleanup. Force the
        // next whole write to fail instead, leaving the previous checkpoint readable.
        h.journal_limits(usize::MAX, None);
        let blocked = dir.join("state.json.tmp");
        std::fs::create_dir(&blocked).unwrap();
        assert!(matches!(h.hello(&device, "", &Obj::new()), Err(E::Unavailable(_))));
        assert!(h.st.lock().sessions.is_empty());
        assert!(matches!(h.hello(&device, "", &Obj::new()), Err(E::Unavailable(_))));
        std::fs::remove_dir(&blocked).unwrap();
        let original = journal::read_state(&dir).unwrap();
        assert_eq!(original["enrollments"]["abcd"]["state"], "signed");
        h.hello(&device, "", &Obj::new()).unwrap();
        h.journal_limits(0, Some(0));
        h.test_post("a|b", false, obj([("id", json!("m")), ("ts", f(pj::now()))]));
        h.save_synced().unwrap();
        assert!(h.save_lock.lock().has_segments());
        h.save_synced().unwrap();
        assert!(!h.save_lock.lock().has_segments());
        drop(h);
        let restored = open();
        assert!(restored.seed_used("abcd"));
        assert!(!restored.st.lock().enrollments.contains_key("abcd"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bound_delivery_rejects_stateless_standby_and_mesh_even_on_clean_replay() {
        use crate::meet_cluster::{parse, Cluster};
        assert!(matches!(hub().sync_delivery(), Err(E::Unavailable(_))));
        for (mode, role) in [("pair", "standby"), ("mesh", "active")] {
            let dir = std::env::temp_dir().join(format!("meet-bound-{}", pj::token_hex(8)));
            std::fs::create_dir(&dir).unwrap();
            let mut settings = json!({"id":"test", "mode":mode, "node":"one", "role":role,
                "client_cert":"client.crt", "client_key":"client.key"});
            if mode == "pair" {
                settings["peer"] = json!({"node":"two", "url":"https://two.example.org", "spki_sha256":"A".repeat(43)});
            }
            let h = Hub::new(Some(dir.clone()), &["ann@x".into()], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
            h.set_cluster(Cluster::open(&parse(&settings).unwrap(), &dir).unwrap());
            let device = Identity { serial: "42".into(), cert_pem: "issued leaf".into(), ..who("eve@x", "aaaaaaaaaaaaaaaa") };
            {
                let mut st = h.st.lock();
                st.enrollments.insert("abcd".into(), json!({"delivery_hash":"digest", "state":"signed",
                    "principal":device.principal, "device":device.device, "cert_pem":device.cert_pem}));
                st.enrollments.insert("1234".into(), json!({"delivery_hash":"other", "state":"waiting"}));
            }
            assert!(matches!(h.sync_delivery(), Err(E::Status(503, _, _))));
            assert!(matches!(h.hello(&device, "", &Obj::new()), Err(E::Status(503, _, _))));
            let admin = Identity::console_admin("ann@x");
            assert_eq!(h.admin_enrollments("", &admin).unwrap()["requests"], json!([]));
            assert_eq!(h.admin_pending("", &admin).unwrap()["items"], json!([]));
            assert!(matches!(h.admin_enrolled("", &admin, "1234", None, None, Some(&json!("no"))), Err(E::Status(503, _, _))));
            assert!(!h.seed_used("abcd"));
            assert_eq!(h.st.lock().enrollments["1234"]["state"], "waiting");
            drop(h);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    fn bound_row(csr: &str, state: &str, ts: f64) -> Value {
        json!({"seed_serial":"abcd", "delivery_hash":"digest", "state":state, "principal":"eve@x", "name":"Eve",
            "device":"aaaaaaaaaaaaaaaa", "device_label":"Laptop", "csr_pem":csr, "ts":ts, "origin":""})
    }

    fn bound_hub(tag: &str) -> (Hub, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("meet-{tag}-{}", pj::token_hex(8)));
        std::fs::create_dir_all(&dir).unwrap();
        (Hub::new(Some(dir.clone()), &["ann@x".into()], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new())), dir)
    }

    /// A certificate server refusal (4xx) is a decision, so no exit leaves a protected enrollment in `signing`: a
    /// refused admin approval puts the waiting row back, and the device's own request is refused (403, 409) or waits
    /// for an admin (any other refusal). Only a lost answer keeps `signing`.
    #[test]
    fn bound_enrollment_signer_refusal_never_strands_signing() {
        let (h, dir) = bound_hub("refused");
        let admin = Identity::console_admin("ann@x");
        let body = obj([("csr_pem", Value::from("csr"))]);
        let state = |h: &Hub| pj::text_of(as_obj(h.st.lock().enrollments.get("abcd")).unwrap(), "state");
        let waiting = bound_row("csr", "waiting", pj::now() - 5.0);
        h.st.lock().enrollments.insert("abcd".into(), waiting.clone());
        let previous = h.claim_signing("abcd", waiting.as_object().unwrap().clone(), Some(("", &admin))).unwrap();
        assert_eq!(state(&h), "signing");
        let refused = h.finish_signing("abcd", &body, true, previous, Err(SignerErr::Refused(E::Forbidden("policy".into()))));
        assert!(matches!(&refused, Err(E::Forbidden(m)) if m == "policy"));
        assert_eq!(h.st.lock().enrollments["abcd"], waiting, "the admin sees the same waiting request again");
        assert_eq!(h.admin_pending("", &admin).unwrap()["items"].as_array().unwrap().len(), 1);

        for (err, want) in [(E::Bad("malformed".into()), "waiting"), (E::NotFound("unknown op".into()), "waiting"), (E::Conflict("used".into()), "refused")] {
            h.st.lock().enrollments.shift_remove("abcd");
            let previous = h.claim_signing("abcd", bound_row("csr", "waiting", pj::now()).as_object().unwrap().clone(), None).unwrap();
            let reply = h.finish_signing("abcd", &body, false, previous, Err(SignerErr::Refused(err))).unwrap();
            assert_eq!(reply["state"], want);
            assert_eq!(state(&h), want);
            assert_eq!(h.st.lock().enrollments["abcd"]["needs_admin"], true);
        }

        h.st.lock().enrollments.shift_remove("abcd");
        let previous = h.claim_signing("abcd", bound_row("csr", "waiting", pj::now()).as_object().unwrap().clone(), None).unwrap();
        assert!(matches!(h.finish_signing("abcd", &body, false, previous.clone(), Err(SignerErr::Down("timed out".into()))), Err(E::Status(503, _, _))));
        assert_eq!(state(&h), "signing", "a lost answer may have signed, so it waits for an admin");
        assert!(matches!(h.finish_signing("abcd", &body, false, previous, Ok(obj([("state", Value::from("maybe"))]))), Err(E::Status(503, _, _))));
        assert_eq!(state(&h), "signing");
        drop(h);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A protected enrollment stranded in `signing` is listed for admins and resolved only after any call in flight
    /// has ended: back to waiting, refused, or signed with a certificate that matches the request.
    #[test]
    fn stranded_signing_enrollment_is_listed_and_resolved_by_an_admin() {
        use crate::meet_tls::testpki::{pem, Ca, Key};
        let (h, dir) = bound_hub("resolve");
        let admin = Identity::console_admin("ann@x");
        let key = Key::new();
        let csr = pem("CERTIFICATE REQUEST", &key.csr("Eve"));
        let strand = |ts: f64| h.st.lock().enrollments.insert("abcd".into(), bound_row(&csr, "signing", ts));
        let resolve = |outcome: &str, cert: Option<&Value>, ca: Option<&Value>, reason: Option<&Value>| h.admin_resolve_enrollment("", &admin, "abcd", outcome, cert, ca, reason);

        strand(pj::now());
        let pending = h.admin_pending("", &admin).unwrap();
        assert_eq!(pending["items"], json!([]));
        assert_eq!((pending["reconcile"][0]["id"].as_str(), pending["reconcile"][0]["settled"].as_bool()), (Some("abcd"), Some(false)));
        assert!(matches!(resolve("waiting", None, None, None), Err(E::Conflict(_))), "a call may still be in flight");
        assert!(h.admin_resolve_enrollment("", &who("bob@x", "bbbbbbbbbbbbbbbb"), "abcd", "waiting", None, None, None).is_err());

        strand(pj::now() - 60.0);
        assert_eq!(h.admin_pending("", &admin).unwrap()["reconcile"][0]["settled"], true);
        assert!(matches!(resolve("again", None, None, None), Err(E::Bad(_))));
        assert_eq!(resolve("waiting", None, None, None).unwrap()["state"], "waiting");
        let pending = h.admin_pending("", &admin).unwrap();
        assert_eq!((pending["items"].as_array().unwrap().len(), pending["reconcile"].as_array().unwrap().len()), (1, 0));
        assert!(matches!(resolve("refused", None, None, None), Err(E::NotFound(_))), "only a stranded row resolves");

        strand(pj::now() - 60.0);
        resolve("refused", None, None, Some(&json!("not issued"))).unwrap();
        let row = h.st.lock().enrollments["abcd"].clone();
        assert_eq!((row["state"].as_str(), row["reason"].as_str()), (Some("refused"), Some("not issued")));

        strand(pj::now() - 60.0);
        let ca = Ca::new("Issuer");
        let uri = format!("{}aaaaaaaaaaaaaaaa", m::DEVICE_URI_PREFIX);
        let other = Value::from(pem("CERTIFICATE", &ca.leaf(&[7], "Eve", Some("mallory@x"), &[&uri], &key, true)));
        let cert = Value::from(pem("CERTIFICATE", &ca.leaf(&[8], "Eve", Some("eve@x"), &[&uri], &key, true)));
        let ca_pem = Value::from(ca.pem());
        assert!(matches!(resolve("signed", Some(&other), Some(&ca_pem), None), Err(E::Bad(_))));
        assert_eq!(h.st.lock().enrollments["abcd"]["state"], "signing");
        assert_eq!(resolve("signed", Some(&cert), Some(&ca_pem), None).unwrap()["state"], "signed");
        let answer = Hub::bound_answer(as_obj(h.st.lock().enrollments.get("abcd")).unwrap()).unwrap();
        assert_eq!((answer["state"].as_str(), answer["cert_pem"].as_str()), (Some("signed"), cert.as_str()));
        drop(h);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A certificate server call that outlasts SIGNING_SETTLE (each socket operation has its own timeout) is still in
    /// flight: while an approval holds the serial, the stranded row is not `settled` and cannot be resolved, and a
    /// second approval of the same request is refused. Releasing it (on any exit) makes the row resolvable.
    #[test]
    fn a_signing_call_longer_than_the_settle_time_keeps_the_row_unresolvable() {
        let (h, dir) = bound_hub("inflight");
        let admin = Identity::console_admin("ann@x");
        h.st.lock().enrollments.insert("abcd".into(), bound_row("csr", "signing", pj::now() - 60.0));
        {
            let _held = EnrollingHold::take(&h, "abcd").unwrap();
            assert!(matches!(EnrollingHold::take(&h, "abcd"), Err(E::Status(503, _, _))));
            assert_eq!(h.admin_pending("", &admin).unwrap()["reconcile"][0]["settled"], false);
            assert!(matches!(h.admin_resolve_enrollment("", &admin, "abcd", "waiting", None, None, None), Err(E::Conflict(_))));
        }
        assert!(!h.st.lock().enrolling.contains("abcd"));
        assert_eq!(h.admin_pending("", &admin).unwrap()["reconcile"][0]["settled"], true);
        assert_eq!(h.admin_resolve_enrollment("", &admin, "abcd", "waiting", None, None, None).unwrap()["state"], "waiting");
        drop(h);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A save makes state.json's text after releasing the lock: byte for byte what the serialization under the lock
    /// made, for a state with people, a call's log, a departure and a status.
    #[test]
    fn a_save_writes_what_the_serialization_under_the_lock_made() {
        let dir = std::env::temp_dir().join(format!("meet-save-{}", pj::token_hex(4)));
        std::fs::create_dir_all(&dir).unwrap();
        let h = Hub::new(Some(dir.clone()), &["ann@x".to_string()], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        let (ann, ben) = (who("ann@x", "aaaaaaaaaaaaaaaa"), who("ben@x", "bbbbbbbbbbbbbbbb"));
        h.hello(&ann, "", &Obj::new()).unwrap();
        let sb = sid(&h.hello(&ben, "", &Obj::new()).unwrap());
        h.set_status(&sb, &ben, Some(&json!("busy")), Some(&json!("Quarterly review")), None).unwrap();
        let a = peer_of(&h.join("ops", &ann, "", false, None).unwrap());
        h.join("ops", &ben, "", false, None).unwrap();
        h.leave(&a, &ann).unwrap();
        h.save_synced().unwrap();
        let written = std::fs::read_to_string(dir.join(STATE_FILE)).unwrap();
        assert_eq!(written, snapshot_before_split(&h.st.lock()));
        assert_eq!(written, h.st.lock().snapshot());
        let v: Value = serde_json::from_str(&written).unwrap();
        assert_eq!(v["status"]["ben@x"]["state"], json!("busy"));
        assert!(v["rooms"]["ops"].as_array().unwrap().len() >= 3);
        assert!(v["left"]["ann@x"]["ops"].is_number());
        assert_eq!(v["directory"].as_object().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A hello or join that only moves `last_seen` leaves the state clean until SEEN_SAVE_EVERY passed since the stamp
    /// that last dirtied it; the live stamp moves every time, any other change to the entry dirties at once, and
    /// `close` writes a stamp that waited.
    #[test]
    fn a_last_seen_stamp_alone_waits_but_stays_live() {
        let dir = std::env::temp_dir().join(format!("meet-seen-{}", pj::token_hex(4)));
        std::fs::create_dir_all(&dir).unwrap();
        let h = Hub::new(Some(dir.clone()), &[], 1e9, 1e9, 1e9, None, Arc::new(LinkStats::new()));
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let device = "aaaaaaaaaaaaaaaa";
        let stamps = |st: &State| {
            let e = st.directory["ann@x"].as_object().unwrap();
            (pj::num(e, "last_seen"), pj::num(e["devices"][device].as_object().unwrap(), "last_seen"))
        };
        h.st.lock().seen(&ann);
        assert!(h.st.lock().dirty, "a new entry");
        h.save_synced().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let mut st = h.st.lock();
        let first = stamps(&st);
        st.seen(&ann);
        let second = stamps(&st);
        assert!(second.0 > first.0 && second.1 > first.1, "the live stamps move");
        assert!(!st.dirty && st.seen_lag, "a stamp alone waits");
        std::thread::sleep(Duration::from_millis(20));
        st.touch_device(&ann);
        assert!(stamps(&st).1 > second.1);
        assert!(!st.dirty);
        // a new label is a change
        let relabeled = Identity { device_label: "Laptop".into(), ..ann.clone() };
        st.seen(&relabeled);
        assert!(st.dirty, "a new label");
        st.dirty = false;
        // the stamp that last dirtied it is SEEN_SAVE_EVERY old
        st.seen_saved.get_mut("ann@x").unwrap().insert(String::new(), pj::now() - SEEN_SAVE_EVERY);
        st.seen(&relabeled);
        assert!(st.dirty, "a stale stamp");
        st.dirty = false;
        st.seen(&relabeled);
        assert!(!st.dirty && st.seen_lag);
        let live = st.directory["ann@x"]["last_seen"].clone();
        drop(st);
        h.quiesce();
        h.close().unwrap();
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join(STATE_FILE)).unwrap()).unwrap();
        assert_eq!(saved["directory"]["ann@x"]["last_seen"], live);
        assert_eq!(saved["directory"]["ann@x"]["devices"][device]["label"], json!("Laptop"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `online` as it was before the PeopleIndex: each person's devices, presence and view from a scan of every peer
    /// and session.
    fn online_by_scan(st: &State) -> IndexMap<String, Obj> {
        let mut out: IndexMap<String, Obj> = IndexMap::new();
        let mut add = |who: &Identity, since: f64, room: &str| {
            if who.is_console() || who.guest || who.connector || who.is_service() {
                return;
            }
            match out.get_mut(&who.principal) {
                None => {
                    out.insert(who.principal.clone(), obj([("principal", Value::from(who.principal.clone())), ("name", Value::from(who.name.clone())), ("since", f(since)), ("room", Value::from(room))]));
                }
                Some(e) => {
                    let cur = pj::num(e, "since");
                    e.insert("since".into(), f(cur.min(since)));
                }
            }
        };
        for p in st.peers.values() {
            add(&p.who, p.joined, &p.room);
        }
        for s in st.sessions.values() {
            add(&s.who, s.since, "");
        }
        let now = wall_ms();
        let busy = st.pr_meeting_people(now);
        for (principal, e) in out.iter_mut() {
            e.insert("devices".into(), State::devices_value(&st.devices(principal)));
            e.insert("org".into(), st.effective_org(principal));
            e.insert("status".into(), st.status_of(principal));
            let (presence, mobile) = st.presence_of(principal);
            e.insert("presence".into(), Value::from(presence));
            e.insert("mobile".into(), Value::Bool(mobile));
            st.pr_view(principal, now, busy.contains(principal)).insert_into(e);
        }
        out
    }

    /// The hello's `online` and `people` read each person through the PeopleIndex: the same answers as a scan of every
    /// peer and session, for people in a call on two devices, presenting, away, with a status, or offline.
    #[test]
    fn hello_people_and_online_read_the_same_through_the_index() {
        let h = hub();
        let labeled = |p: &str, device: &str, label: &str| Identity { device_label: label.into(), ..who(p, device) };
        let (ann_pc, ann_phone) = (labeled("ann@x", "aaaaaaaaaaaaaaaa", "PC"), labeled("ann@x", "dddddddddddddddd", "phone"));
        let (ben, cy, dee) = (labeled("ben@x", "bbbbbbbbbbbbbbbb", "Laptop"), labeled("cy@x", "cccccccccccccccc", "Desk"), who("dee@x", "eeeeeeeeeeeeeeee"));
        // cy hosts ops and presents there without a presence session
        let c = peer_of(&h.join("ops", &cy, "", false, None).unwrap());
        act(&h, &c, &cy, "present", None).unwrap();
        // ann: in ops from her PC, her phone open in the background
        h.hello(&ann_pc, "", &Obj::new()).unwrap();
        h.hello_active(&ann_phone, "", &Obj::new(), false).unwrap();
        h.join("ops", &ann_pc, "", false, None).unwrap();
        // ben: only an inactive session, and a status
        let sb = sid(&h.hello_active(&ben, "", &Obj::new(), false).unwrap());
        h.set_status(&sb, &ben, Some(&json!("busy")), Some(&json!("Review")), None).unwrap();
        // dee: known, offline
        h.st.lock().seen(&dee);
        h.st.lock().organizations = json!({"cy@x": {"id": "o", "label": "O"}}).as_object().unwrap().clone();
        let hello = h.hello(&who("fay@x", "ffffffffffffffff"), "", &Obj::new()).unwrap();
        let st = h.st.lock();
        let scanned = online_by_scan(&st);
        assert_eq!(hello["online"], Value::Array(scanned.values().cloned().map(Value::Object).collect()));
        assert_eq!(
            scanned["ann@x"]["devices"],
            json!([{"device": "aaaaaaaaaaaaaaaa", "label": "PC", "room": "ops"}, {"device": "dddddddddddddddd", "label": "phone", "room": ""}])
        );
        let now_ms = wall_ms();
        let busy = st.pr_meeting_people(now_ms);
        let people = hello["people"].as_array().unwrap();
        assert_eq!(people.iter().map(|e| e["principal"].as_str().unwrap()).collect::<Vec<_>>(), ["ann@x", "ben@x", "cy@x", "dee@x"]);
        for e in people {
            let p = e["principal"].as_str().unwrap();
            let (presence, mobile) = st.presence_of(p);
            assert_eq!((&e["presence"], &e["mobile"]), (&json!(presence), &json!(mobile)), "{p}");
            let mut view = Obj::new();
            st.pr_view(p, now_ms, busy.contains(p)).insert_into(&mut view);
            for k in ["availability", "activity", "out_of_office"] {
                assert_eq!(e[k], view[k], "{p} {k}");
            }
            let devices = if e["online"] == json!(true) { State::devices_value(&st.devices(p)) } else { json!([]) };
            assert_eq!(e["devices"], devices, "{p}");
        }
        let person = |p: &str| people.iter().find(|e| e["principal"] == json!(p)).unwrap();
        assert_eq!((&person("ann@x")["presence"], &person("ann@x")["activity"]), (&json!("available"), &json!("in_call")));
        assert_eq!((&person("ben@x")["presence"], &person("ben@x")["availability"]), (&json!("away"), &json!("busy")));
        assert_eq!(person("cy@x")["activity"], json!("presenting"));
        assert_eq!((&person("dee@x")["presence"], &person("dee@x")["online"]), (&json!("offline"), &json!(false)));
        // and person by person, against the scan
        let ix = PeopleIndex::new(&st);
        for p in st.directory.keys().map(String::as_str).chain(["nobody@x"]) {
            assert_eq!(State::devices_from(ix.peers(p), ix.sessions(p)), st.devices(p), "{p}");
            assert_eq!(st.presence_from(p, pj::now(), ix.peers(p), ix.sessions(p)), st.presence_of(p), "{p}");
            assert_eq!(st.pr_view_from(p, now_ms, busy.contains(p), ix.peers(p), ix.sessions(p)), st.pr_view(p, now_ms, busy.contains(p)), "{p}");
        }
    }

    // ---- FE-1p: tests/org_inventory_v1.json world cases (copied byte for byte from the add-on) ----

    const FE1P_INVENTORY: &str = include_str!("../tests/org_inventory_v1.json");

    fn fe1p_strs(v: &Value) -> Vec<String> {
        v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
    }

    fn fe1p_book(c: &Value) -> op::OrgBook {
        let mut book = op::OrgBook::default();
        for (org, domains) in c["org_domains"].as_object().into_iter().flatten() {
            book.terms.org_domains.insert(org.clone(), fe1p_strs(domains));
        }
        for s in c["sso_services"].as_array().into_iter().flatten() {
            book.terms.sso_services.push((pj::py_str(&s["serial"]), fe1p_strs(&s["orgs"]), fe1p_strs(&s["domains"])));
        }
        for p in c["policies"].as_array().into_iter().flatten() {
            book.hold(p.as_object().unwrap());
        }
        book
    }

    /// A hub holding a case's world: the signed book, the `orgs` part, relay.json `organizations`, `org_edits`, the
    /// directory's people (connectors never enter it) and the bridge and contact card settings.
    fn fe1p_hub(c: &Value) -> Hub {
        let h = hub();
        {
            let w = &c["world"];
            let mut st = h.st.lock();
            st.org_book = fe1p_book(c);
            st.org_book_test = true;
            st.orgs = w.get("orgs").and_then(OrgsPart::from_value);
            st.organizations = w["settings"].as_object().cloned().unwrap_or_default();
            st.org_edits = w["edits"].as_object().cloned().unwrap_or_default();
            for (p, info) in w["directory"].as_object().into_iter().flatten() {
                if info["kind"] != json!("connector") {
                    st.directory.insert(p.clone(), json!({"name": info["name"]}));
                }
            }
            if let Some(world) = w.as_object().filter(|o| o.contains_key("policies")) {
                st.bridge_test_world(world);
            }
        }
        h
    }

    /// A refusal as the vectors hold it: `{status, error, blockers}`.
    fn fe1p_error(e: E) -> Value {
        let (status, blockers) = match &e {
            E::Bad(_) => (400, json!([])),
            E::Forbidden(_) => (403, json!([])),
            E::ConflictInfo(_, info) => (409, info.get("blockers").cloned().unwrap_or(json!([]))),
            _ => (409, json!([])),
        };
        json!({"status": status, "error": e.message(), "blockers": blockers})
    }

    fn fe1p_doc() -> Value {
        serde_json::from_str(FE1P_INVENTORY).unwrap()
    }

    fn pcj(v: &Value) -> String {
        String::from_utf8(op::preview_canonical_json(v).unwrap()).unwrap()
    }

    #[test]
    fn fe1p_first_start_and_effective_orgs() {
        let doc = fe1p_doc();
        for c in doc["first_start"].as_array().unwrap() {
            let h = fe1p_hub(c);
            let st = h.st.lock();
            assert_eq!(pcj(&st.orgs_first(c["now"].as_i64().unwrap()).to_value(true)), pcj(&c["want"]), "{}", c["name"]);
        }
        for c in doc["effective"].as_array().unwrap() {
            let h = fe1p_hub(c);
            let st = h.st.lock();
            for p in fe1p_strs(&c["principals"]) {
                assert_eq!(pcj(&st.effective_org(&p)), pcj(&c["want"][p.as_str()]), "{} {p}", c["name"]);
            }
        }
    }

    #[test]
    fn fe1p_inventory_rows_and_counts() {
        for c in fe1p_doc()["inventory"].as_array().unwrap() {
            let h = fe1p_hub(c);
            let st = h.st.lock();
            let limit = c.get("limit").map(pj::py_str).unwrap_or_default();
            let got = match st.orgs_inventory(c["after"].as_str().unwrap_or(""), &limit, &Obj::new()) {
                Ok(out) => json!({"want": {"stage": out["stage"], "since": out["since"], "rows": out["rows"], "counts": out["counts"]}}),
                Err(e) => json!({"error": fe1p_error(e)}),
            };
            let want = if c.get("want").is_some() { json!({"want": c["want"]}) } else { json!({"error": c["error"]}) };
            assert_eq!(pcj(&got), pcj(&want), "{}", c["name"]);
        }
    }

    #[test]
    fn fe1p_resolve_with_its_preview() {
        for c in fe1p_doc()["resolve"].as_array().unwrap() {
            let h = fe1p_hub(c);
            let mut st = h.st.lock();
            let (by, now) = (c["by"].as_str().unwrap(), c["now"].as_i64().unwrap());
            let names = fe1p_strs(&c["request"]["principals"]);
            let before: Obj = names.iter().map(|p| (p.clone(), st.effective_org(p))).collect();
            let mut body = c["request"].as_object().unwrap().clone();
            body.insert("dry_run".into(), json!(true));
            let got = match st.orgs_resolve(&body, by, now) {
                Err(e) => json!({"error": fe1p_error(e)}),
                Ok((dry, _)) => {
                    body.insert("dry_run".into(), json!(false));
                    body.insert("preview".into(), dry["preview"].clone());
                    st.orgs_resolve(&body, by, now).unwrap();
                    let after: Obj = names.iter().map(|p| (p.clone(), st.effective_org(p))).collect();
                    json!({"want": {"orgs": st.orgs.as_ref().unwrap().to_value(true), "effective_before": before, "effective_after": after}})
                }
            };
            let want = if c.get("want").is_some() { json!({"want": c["want"]}) } else { json!({"error": c["error"]}) };
            assert_eq!(pcj(&got), pcj(&want), "{}", c["name"]);
        }
    }

    #[test]
    fn fe1p_map_moves_settings_and_drops_ids() {
        for c in fe1p_doc()["map"].as_array().unwrap() {
            let h = fe1p_hub(c);
            let mut st = h.st.lock();
            let by = c["by"].as_str().unwrap();
            let mut body = c["request"].as_object().unwrap().clone();
            body.insert("dry_run".into(), json!(true));
            let got = match st.orgs_map(&body, by) {
                Err(e) => json!({"error": fe1p_error(e)}),
                Ok((dry, _)) => {
                    body.insert("dry_run".into(), json!(false));
                    body.insert("preview".into(), dry["preview"].clone());
                    let (out, _) = st.orgs_map(&body, by).unwrap();
                    let view = st.bridge_test_view();
                    let mut audit = view["audit"].as_array().and_then(|a| a.last()).cloned().unwrap_or(Value::Null);
                    if let Some(a) = audit.as_object_mut() {
                        a.remove("ts");
                    }
                    let effects = json!({"contact_cards": out["effects"]["contact_cards"], "partners": out["effects"]["partners"]});
                    json!({"want": {"orgs": st.orgs.as_ref().unwrap().to_value(true), "policies": view["policies"], "contact": view["contact"], "links": view["links"], "effects": effects, "audit": audit}})
                }
            };
            let want = match c.get("want") {
                Some(w) => {
                    let mut w = w.clone();
                    w["audit"].as_object_mut().map(|a| a.remove("ts"));
                    json!({"want": w})
                }
                None => json!({"error": c["error"]}),
            };
            assert_eq!(pcj(&got), pcj(&want), "{}", c["name"]);
        }
    }

    #[test]
    fn fe1p_sso_writes_and_admin_edits() {
        let doc = fe1p_doc();
        for c in doc["org_member"].as_array().unwrap() {
            let h = fe1p_hub(c);
            let mut st = h.st.lock();
            let (p, org, on) = (c["request"]["principal"].as_str().unwrap(), c["request"]["org"].as_str().unwrap(), c["request"]["on"] == json!(true));
            let label = st.org_book.held.get(org).map(|x| x.label.clone()).unwrap_or_else(|| org.to_string());
            let got = match st.orgs_sso_write(p, org, &label, on) {
                Err(e) => json!({"error": fe1p_error(e)}),
                Ok(presence) => {
                    let state = st.orgs_rows().into_iter().find(|r| r["principal"] == json!(p)).map(|r| r["state"].clone()).unwrap_or(Value::Null);
                    json!({"want": {"edit": st.org_edits[p], "state": state, "effective": st.effective_org(p), "presence": presence}})
                }
            };
            let want = if c.get("want").is_some() { json!({"want": c["want"]}) } else { json!({"error": c["error"]}) };
            assert_eq!(pcj(&got), pcj(&want), "{}", c["name"]);
        }
        for c in doc["admin_edit"].as_array().unwrap() {
            let h = hub();
            let mut st = h.st.lock();
            st.orgs = OrgsPart::from_value(&c["orgs"]);
            let got = match st.orgs_admin_edit(c["principal"].as_str().unwrap(), c["id"].as_str()) {
                Err(e) => json!({"error": fe1p_error(e)}),
                Ok(()) => json!({"want": st.orgs.as_ref().unwrap().to_value(true)}),
            };
            let want = if c.get("want").is_some() { json!({"want": c["want"]}) } else { json!({"error": c["error"]}) };
            assert_eq!(pcj(&got), pcj(&want), "{}", c["name"]);
        }
    }

    #[test]
    fn fe1p_retirement_blockers_and_sso_records() {
        let doc = fe1p_doc();
        for c in doc["retire"].as_array().unwrap() {
            let h = fe1p_hub(c);
            let mut st = h.st.lock();
            let mins = c["min_client"].as_object().cloned().unwrap_or_default();
            let got = match st.orgs_retire(&mins, c["now"].as_i64().unwrap()) {
                Ok(_) => json!({"want": {"blockers": [], "orgs": st.orgs.as_ref().unwrap().to_value(true)}}),
                Err(E::ConflictInfo(_, info)) if info["blockers"].as_array().is_some_and(|b| !b.is_empty()) => json!({"want": {"blockers": info["blockers"]}}),
                Err(e) => json!({"error": fe1p_error(e)}),
            };
            let want = if c.get("want").is_some() { json!({"want": c["want"]}) } else { json!({"error": c["error"]}) };
            assert_eq!(pcj(&got), pcj(&want), "{}", c["name"]);
        }
        for c in doc["sso"].as_array().unwrap() {
            let mut part = OrgsPart::from_value(&c["orgs"]).unwrap();
            let services: Vec<(String, Vec<String>, Vec<String>)> = c["sso_services"].as_array().unwrap().iter().map(|s| (pj::py_str(&s["serial"]), fe1p_strs(&s["orgs"]), Vec::new())).collect();
            part.sso_hello(&services, &pj::py_str(&c["serial"]), c["signed_orgs"] == json!(true), c["now"].as_i64().unwrap());
            assert_eq!(pcj(&part.to_value(true)), pcj(&c["want"]), "{}", c["name"]);
        }
    }

    /// FE-1p 3.3 (review finding 6): only an explicit `signed: null` drops an id; a missing or malformed `signed` is
    /// a 400 and the migration state stays as it was.
    #[test]
    fn fe1p_map_without_signed_changes_nothing() {
        let h = hub();
        let mut st = h.st.lock();
        st.orgs_test_migrating();
        st.org_edits.insert("ivy@acme.com".into(), json!({"id": "Old Vendor", "label": "Old Vendor"}));
        let before = st.orgs.clone();
        for body in [json!({"typed": "Old Vendor"}), json!({"typed": "Old Vendor", "dry_run": true})] {
            let e = st.orgs_map(body.as_object().unwrap(), "ann@x").unwrap_err();
            assert_eq!(fe1p_error(e), json!({"status": 400, "error": "say the signed organization (signed), or null to drop the id", "blockers": []}));
        }
        let e = st.orgs_map(json!({"typed": "Old Vendor", "signed": 5}).as_object().unwrap(), "ann@x").unwrap_err();
        assert_eq!(e.message(), "signed must be an organization id or null");
        assert_eq!(st.orgs, before);
        assert!(!st.org_dropped("Old Vendor"));
        assert_eq!(st.org_edits["ivy@acme.com"], json!({"id": "Old Vendor", "label": "Old Vendor"}));
    }

    /// FE-1p 4.4: the meeting check runs at join before the lobby, both sides, guests skipped.
    #[test]
    fn fe1p_meeting_join_checks_both_sides() {
        let h = hub();
        h.st.lock().orgs_test_signed(&[("acme.com", "acme"), ("delta.net", "delta")], &[("acme", "Acme", json!({"external_orgs": {"mode": "allow", "list": ["beta"]}})), ("delta", "Delta", Value::Null)]);
        let ann = who("ann@acme.com", "aaaaaaaaaaaaaaaa");
        let dan = who("dan@delta.net", "dddddddddddddddd");
        h.join("ops", &ann, "", false, None).unwrap();
        let e = h.join("ops", &dan, "", false, None).unwrap_err();
        assert_eq!(e.message(), "Acme's policy does not allow meetings with people from Delta.");
    }
}
