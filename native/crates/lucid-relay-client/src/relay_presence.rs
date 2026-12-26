//! Metadata-only relay presence telemetry written to Firestore: an in-memory lifecycle reducer plus a
//! bounded, coalescing, sequential writer. Sync port: hooks enqueue, `flush` drains.

use crate::support::{
    Clock, Fetch, HttpRequest, iso_from_ms, js_number_from_str, js_trim, system_clock,
};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt::{self, Write as _};

/// Which side of a relay room a connection plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TypeScript union"
)]
pub enum RelayPresenceRole {
    /// The connection that created the room and owns its session.
    Host,
    /// A peer that joined an existing room.
    Guest,
}

impl RelayPresenceRole {
    fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Guest => "guest",
        }
    }
}

/// Kind of traffic seen on a connection; each kind is throttled separately.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TypeScript union"
)]
pub enum RelayPresenceActivity {
    /// A keep-alive ping; counted in the session's `heartbeatCount`.
    Heartbeat,
    /// A binary data frame; refreshes last-seen times only.
    Binary,
}

impl RelayPresenceActivity {
    fn as_str(self) -> &'static str {
        match self {
            Self::Heartbeat => "heartbeat",
            Self::Binary => "binary",
        }
    }
}

/// Authenticated identity retained by the relay only. `user_agent` is never serialized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayPresencePrincipal {
    /// Firebase user id, written as the participant's `uid`.
    pub uid: String,
    /// Account email, written as the participant's `email`.
    pub email: String,
    /// Whether the account holds the admin claim.
    pub admin: bool,
    /// Whether the account has a paid premium plan.
    pub premium: bool,
    /// Premium after admin and trial grants are applied (`effectivePremium`).
    pub effective_premium: bool,
    /// Client user agent; kept in memory only, never written to Firestore.
    pub user_agent: String,
}

/// Lifecycle callbacks the relay fires for each room. Implementations must never fail the relay:
/// every hook is fail-soft.
pub trait RelayPresenceHooks {
    /// A host opened a new room; starts a fresh session record.
    fn host_started(&mut self, room_id: &str, host: &RelayPresencePrincipal);
    /// A host reconnected to a room still open; the session becomes active again.
    fn host_reclaimed(&mut self, room_id: &str, host: &RelayPresencePrincipal);
    /// The host dropped and the room entered its reconnect grace period.
    fn host_grace(&mut self, room_id: &str);
    /// The room closed; open participants are marked left and the session is finalized.
    fn host_closed(&mut self, room_id: &str);
    /// A guest joined as `peer_id`; re-joining the same peer id replaces its record in place.
    fn guest_joined(&mut self, room_id: &str, peer_id: u32, guest: &RelayPresencePrincipal);
    /// The guest `peer_id` left; ignored when it already left or never joined.
    fn guest_left(&mut self, room_id: &str, peer_id: u32);
    /// Traffic from one connection, throttled per room, role, peer and kind.
    fn activity(
        &mut self,
        room_id: &str,
        role: RelayPresenceRole,
        peer_id: u32,
        kind: RelayPresenceActivity,
    );
    /// Sends every queued write. Hooks only enqueue; the default does nothing.
    fn flush(&mut self) {}
}

/// Log sink: a message plus optional structured detail.
pub type OnLog = Box<dyn FnMut(&str, Option<&Value>)>;

/// Settings for [`FirestoreRelayPresence::new`]; `None` takes the TS default.
pub struct FirestoreRelayPresenceConfig {
    /// Google Cloud project holding the Firestore database; must be non-blank.
    pub project_id: String,
    /// Firestore database id; blank or `None` means `(default)`.
    pub database_id: Option<String>,
    /// Days a document lives after its session ends (`expireAt`); default 30, must be positive.
    pub retention_days: Option<f64>,
    /// Most rooms with an unsent write; the oldest is dropped beyond this. Default 128, must be positive.
    pub max_pending_rooms: Option<usize>,
    /// Minimum gap between recorded activity of one kind on one connection; default 30 000.
    pub activity_throttle_ms: Option<f64>,
    /// Timeout for each metadata and Firestore request; default 5 000, must be positive.
    pub request_timeout_ms: Option<f64>,
    /// GCE metadata endpoint that issues the access token; blank means the standard one.
    pub metadata_token_url: Option<String>,
    /// Firestore REST base URL; blank means the public endpoint. Trailing slashes are dropped.
    pub firestore_url: Option<String>,
    /// Millisecond clock; defaults to the system clock.
    pub now: Option<Clock>,
    /// Receives aggregated write-failure reports.
    pub on_log: Option<OnLog>,
}

impl fmt::Debug for FirestoreRelayPresenceConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FirestoreRelayPresenceConfig")
            .field("project_id", &self.project_id)
            .field("database_id", &self.database_id)
            .field("retention_days", &self.retention_days)
            .field("max_pending_rooms", &self.max_pending_rooms)
            .field("activity_throttle_ms", &self.activity_throttle_ms)
            .field("request_timeout_ms", &self.request_timeout_ms)
            .field("metadata_token_url", &self.metadata_token_url)
            .field("firestore_url", &self.firestore_url)
            .field("now", &self.now.as_ref().map(|_| "<clock>"))
            .field("on_log", &self.on_log.as_ref().map(|_| "<fn>"))
            .finish()
    }
}

/// Display text equals the TS `Error.message`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresenceError(pub String);

impl fmt::Display for PresenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PresenceError {}

const METADATA_TOKEN_URL: &str =
    "http://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/token";
const FIRESTORE_URL: &str = "https://firestore.googleapis.com";
const DAY_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Active,
    Grace,
    Closed,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Grace => "grace",
            Self::Closed => "closed",
        }
    }
}

struct Participant {
    who: RelayPresencePrincipal,
    joined_at: i64,
    last_seen_at: i64,
    left_at: Option<i64>,
}

struct Session {
    status: Status,
    host: RelayPresencePrincipal,
    /// Insertion ordered, like a JS `Map`: re-setting a peer keeps its position.
    participants: Vec<(u32, Participant)>,
    created_at: i64,
    last_seen_at: i64,
    closed_at: Option<i64>,
    guest_peak_count: i64,
    guest_join_count: i64,
    heartbeat_count: i64,
}

struct PendingWrite {
    fields: Value,
    terminal: bool,
}

/// Firestore-backed [`RelayPresenceHooks`]: one `remote_sessions` document per room, keyed by the
/// room id hash.
pub struct FirestoreRelayPresence {
    project_id: String,
    database_id: String,
    retention_ms: f64,
    max_pending_rooms: usize,
    activity_throttle_ms: f64,
    request_timeout_ms: f64,
    metadata_token_url: String,
    firestore_url: String,
    fetch: Box<dyn Fetch>,
    now: Clock,
    on_log: Option<OnLog>,
    sessions: HashMap<String, Session>,
    last_activity: HashMap<String, i64>,
    /// Insertion ordered; re-enqueueing a room moves it to the back.
    pending: Vec<(String, PendingWrite)>,
    token: Option<(String, i64)>,
    failed_writes: u64,
    dropped_writes: u64,
}

/// Counts only: room ids and the access token stay out of debug output.
impl fmt::Debug for FirestoreRelayPresence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FirestoreRelayPresence")
            .field("project_id", &self.project_id)
            .field("database_id", &self.database_id)
            .field("firestore_url", &self.firestore_url)
            .field("sessions", &self.sessions.len())
            .field("pending", &self.pending.len())
            .field("has_token", &self.token.is_some())
            .field("failed_writes", &self.failed_writes)
            .field("dropped_writes", &self.dropped_writes)
            .finish_non_exhaustive()
    }
}

/// JS number of an integer millisecond value. Values past 2^53 round, exactly as in the TS.
#[expect(
    clippy::cast_precision_loss,
    clippy::as_conversions,
    reason = "ports JS number semantics: i64 -> f64 rounds like the TS arithmetic"
)]
fn js_num(n: i64) -> f64 {
    n as f64
}

/// f64 -> i64 toward zero; `as` saturates out-of-range values and maps NaN to 0.
#[expect(
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "truncation toward zero is the ported TS behavior (new Date(x), ms arithmetic)"
)]
fn trunc_i64(x: f64) -> i64 {
    x as i64
}

/// Stable Firestore document id. The raw room id never leaves the process.
pub fn hash_relay_room_id(room_id: &str) -> String {
    let digest = Sha256::digest(room_id.as_bytes());
    let mut hex = String::with_capacity(71);
    hex.push_str("sha256:");
    for b in digest {
        write!(hex, "{b:02x}").expect("writing to a String cannot fail");
    }
    hex
}

fn timestamp(ms: f64) -> Option<Value> {
    // `new Date(value)` truncates toward zero; `toISOString` throws outside its range.
    iso_from_ms(trunc_i64(ms.trunc())).map(|t| json!({ "timestampValue": t }))
}

fn ts(ms: i64) -> Result<Value, ()> {
    timestamp(js_num(ms)).ok_or(())
}

fn identity_fields(i: &RelayPresencePrincipal) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("uid".into(), json!({ "stringValue": i.uid }));
    m.insert("email".into(), json!({ "stringValue": i.email }));
    m.insert("admin".into(), json!({ "booleanValue": i.admin }));
    m.insert("premium".into(), json!({ "booleanValue": i.premium }));
    m.insert(
        "effectivePremium".into(),
        json!({ "booleanValue": i.effective_premium }),
    );
    m
}

fn int(n: i64) -> Value {
    json!({ "integerValue": n.to_string() })
}

/// The complete allowlisted document body; no in-memory state is spread into it.
fn serialize_session(s: &Session, retention_ms: f64) -> Result<Value, ()> {
    let mut participants = Vec::new();
    let mut active = 0i64;
    for (_, p) in &s.participants {
        if p.left_at.is_none() {
            active += 1;
        }
        let mut f = identity_fields(&p.who);
        f.insert("role".into(), json!({ "stringValue": "guest" }));
        f.insert("joinedAt".into(), ts(p.joined_at)?);
        f.insert("lastSeenAt".into(), ts(p.last_seen_at)?);
        if let Some(l) = p.left_at {
            f.insert("leftAt".into(), ts(l)?);
        }
        participants.push(json!({ "mapValue": { "fields": f } }));
    }
    let expiry_base = s.closed_at.unwrap_or(s.last_seen_at);
    let mut f = Map::new();
    f.insert("status".into(), json!({ "stringValue": s.status.as_str() }));
    f.insert(
        "host".into(),
        json!({ "mapValue": { "fields": identity_fields(&s.host) } }),
    );
    f.insert(
        "participants".into(),
        json!({ "arrayValue": { "values": participants } }),
    );
    f.insert("createdAt".into(), ts(s.created_at)?);
    f.insert("lastSeenAt".into(), ts(s.last_seen_at)?);
    f.insert(
        "expireAt".into(),
        timestamp(js_num(expiry_base) + retention_ms).ok_or(())?,
    );
    f.insert("guestActiveCount".into(), int(active));
    f.insert("guestPeakCount".into(), int(s.guest_peak_count));
    f.insert("guestJoinCount".into(), int(s.guest_join_count));
    f.insert("heartbeatCount".into(), int(s.heartbeat_count));
    f.insert(
        "geo".into(),
        json!({ "mapValue": { "fields": { "status": { "stringValue": "unavailable" } } } }),
    );
    if let Some(c) = s.closed_at {
        f.insert("closedAt".into(), ts(c)?);
    }
    Ok(Value::Object(f))
}

impl FirestoreRelayPresence {
    /// Validates `config` and builds an idle writer; nothing is sent until [`RelayPresenceHooks::flush`].
    ///
    /// # Errors
    ///
    /// [`PresenceError`] with the TS message when the project id is blank, `retention_days` or
    /// `request_timeout_ms` is not a positive finite number, `max_pending_rooms` is 0, or
    /// `activity_throttle_ms` is negative or not finite.
    pub fn new(
        config: FirestoreRelayPresenceConfig,
        fetch: Box<dyn Fetch>,
    ) -> Result<Self, PresenceError> {
        let project_id = js_trim(&config.project_id).to_string();
        if project_id.is_empty() {
            return Err(PresenceError(
                "Firestore relay presence requires a project id".into(),
            ));
        }
        let retention_days = config.retention_days.unwrap_or(30.0);
        let max_pending_rooms = config.max_pending_rooms.unwrap_or(128);
        let activity_throttle_ms = config.activity_throttle_ms.unwrap_or(30_000.0);
        let request_timeout_ms = config.request_timeout_ms.unwrap_or(5_000.0);
        if !retention_days.is_finite() || retention_days <= 0.0 {
            return Err(PresenceError("retentionDays must be positive".into()));
        }
        if max_pending_rooms == 0 {
            return Err(PresenceError(
                "maxPendingRooms must be a positive integer".into(),
            ));
        }
        if !activity_throttle_ms.is_finite() || activity_throttle_ms < 0.0 {
            return Err(PresenceError(
                "activityThrottleMs must be non-negative".into(),
            ));
        }
        if !request_timeout_ms.is_finite() || request_timeout_ms <= 0.0 {
            return Err(PresenceError("requestTimeoutMs must be positive".into()));
        }
        let non_empty = |v: &Option<String>| {
            v.as_deref()
                .map(js_trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        Ok(Self {
            project_id,
            database_id: non_empty(&config.database_id).unwrap_or_else(|| "(default)".into()),
            retention_ms: retention_days * DAY_MS,
            max_pending_rooms,
            activity_throttle_ms,
            request_timeout_ms,
            metadata_token_url: non_empty(&config.metadata_token_url)
                .unwrap_or_else(|| METADATA_TOKEN_URL.into()),
            firestore_url: non_empty(&config.firestore_url)
                .unwrap_or_else(|| FIRESTORE_URL.into())
                .trim_end_matches('/')
                .to_string(),
            fetch,
            now: config.now.unwrap_or_else(system_clock),
            on_log: config.on_log,
            sessions: HashMap::new(),
            last_activity: HashMap::new(),
            pending: Vec::new(),
            token: None,
            failed_writes: 0,
            dropped_writes: 0,
        })
    }

    /// Request timeout as whole milliseconds; validated positive and finite in `new`.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::as_conversions,
        reason = "fractional timeouts truncate (huge ones saturate), matching the TS setTimeout delay"
    )]
    fn timeout_ms(&self) -> u64 {
        self.request_timeout_ms as u64
    }

    /// Fail-soft wrapper: a failing operation is counted, never surfaced to the hook caller.
    fn soft(&mut self, op: impl FnOnce(&mut Self) -> Result<(), ()>) {
        if op(self).is_err() {
            self.failed_writes += 1;
            self.report_aggregates();
        }
    }

    fn enqueue(&mut self, room_id: &str) -> Result<(), ()> {
        let Some(session) = self.sessions.get(room_id) else {
            return Ok(());
        };
        let write = PendingWrite {
            fields: serialize_session(session, self.retention_ms)?,
            terminal: session.status == Status::Closed,
        };
        if let Some(i) = self.pending.iter().position(|(r, _)| r == room_id) {
            self.pending.remove(i);
        } else if self.pending.len() >= self.max_pending_rooms {
            self.pending.remove(0);
            self.dropped_writes += 1;
        }
        self.pending.push((room_id.to_string(), write));
        Ok(())
    }

    fn drain(&mut self) {
        while !self.pending.is_empty() {
            let (room_id, write) = self.pending.remove(0);
            if self.write_one(&room_id, &write).is_err() {
                self.failed_writes += 1;
            }
        }
    }

    fn write_one(&mut self, room_id: &str, write: &PendingWrite) -> Result<(), ()> {
        let _ = write.terminal; // the TS drops its room-hash cache here; this port keeps no cache
        let room_hash = hash_relay_room_id(room_id);
        let token = self.access_token()?;
        let enc = crate::support::encode_uri_component;
        let url = format!(
            "{}/v1/projects/{}/databases/{}/documents/remote_sessions/{}",
            self.firestore_url,
            enc(&self.project_id),
            enc(&self.database_id),
            enc(&room_hash)
        );
        let req = HttpRequest {
            method: "PATCH".into(),
            url,
            headers: vec![
                ("authorization".into(), format!("Bearer {token}")),
                ("content-type".into(), "application/json".into()),
            ],
            body: Some(json!({ "fields": write.fields }).to_string()),
            timeout_ms: Some(self.timeout_ms()),
            max_body_bytes: None,
        };
        let resp = self.fetch.fetch(&req).map_err(|_| ())?;
        if resp.ok() { Ok(()) } else { Err(()) }
    }

    fn access_token(&mut self) -> Result<String, ()> {
        let now = (self.now)();
        if let Some((v, refresh_at)) = &self.token
            && now < *refresh_at
        {
            return Ok(v.clone());
        }
        let req = HttpRequest {
            headers: vec![("metadata-flavor".into(), "Google".into())],
            timeout_ms: Some(self.timeout_ms()),
            ..HttpRequest::get(&self.metadata_token_url)
        };
        let resp = self.fetch.fetch(&req).map_err(|_| ())?;
        if !resp.ok() {
            return Err(());
        }
        let body: Value = serde_json::from_str(&resp.body).map_err(|_| ())?;
        let access = body
            .get("access_token")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or(())?
            .to_string();
        let expires_sec = body
            .get("expires_in")
            .and_then(Value::as_f64)
            .unwrap_or(300.0);
        let refresh_at = now + trunc_i64((expires_sec - 60.0).max(1.0) * 1000.0);
        self.token = Some((access.clone(), refresh_at));
        Ok(access)
    }

    fn report_aggregates(&mut self) {
        if self.failed_writes == 0 && self.dropped_writes == 0 {
            return;
        }
        let detail =
            json!({ "failedWrites": self.failed_writes, "droppedWrites": self.dropped_writes });
        self.failed_writes = 0;
        self.dropped_writes = 0;
        if let Some(log) = self.on_log.as_mut() {
            log("relay telemetry: write failures", Some(&detail));
        }
    }
}

impl RelayPresenceHooks for FirestoreRelayPresence {
    fn host_started(&mut self, room_id: &str, host: &RelayPresencePrincipal) {
        self.soft(|s| {
            let now = (s.now)();
            s.sessions.insert(
                room_id.to_string(),
                Session {
                    status: Status::Active,
                    host: host.clone(),
                    participants: Vec::new(),
                    created_at: now,
                    last_seen_at: now,
                    closed_at: None,
                    guest_peak_count: 0,
                    guest_join_count: 0,
                    heartbeat_count: 0,
                },
            );
            s.enqueue(room_id)
        });
    }

    fn host_reclaimed(&mut self, room_id: &str, host: &RelayPresencePrincipal) {
        self.soft(|s| {
            let now = (s.now)();
            match s.sessions.get_mut(room_id) {
                Some(x) if x.status != Status::Closed => {
                    x.host = host.clone();
                    x.status = Status::Active;
                    x.last_seen_at = now;
                }
                _ => return Ok(()),
            }
            s.enqueue(room_id)
        });
    }

    fn host_grace(&mut self, room_id: &str) {
        self.soft(|s| {
            let now = (s.now)();
            match s.sessions.get_mut(room_id) {
                Some(x) if x.status != Status::Closed => {
                    x.status = Status::Grace;
                    x.last_seen_at = now;
                }
                _ => return Ok(()),
            }
            s.enqueue(room_id)
        });
    }

    fn host_closed(&mut self, room_id: &str) {
        self.soft(|s| {
            let now = (s.now)();
            match s.sessions.get_mut(room_id) {
                Some(x) if x.status != Status::Closed => {
                    x.status = Status::Closed;
                    x.closed_at = Some(now);
                    x.last_seen_at = now;
                    for (_, p) in &mut x.participants {
                        if p.left_at.is_none() {
                            p.left_at = Some(now);
                            p.last_seen_at = now;
                        }
                    }
                }
                _ => return Ok(()),
            }
            let queued = s.enqueue(room_id);
            s.sessions.remove(room_id);
            let prefix = format!("{room_id}\0");
            s.last_activity.retain(|k, _| !k.starts_with(&prefix));
            queued
        });
    }

    fn guest_joined(&mut self, room_id: &str, peer_id: u32, guest: &RelayPresencePrincipal) {
        self.soft(|s| {
            let now = (s.now)();
            match s.sessions.get_mut(room_id) {
                Some(x) if x.status != Status::Closed => {
                    let p = Participant {
                        who: guest.clone(),
                        joined_at: now,
                        last_seen_at: now,
                        left_at: None,
                    };
                    match x.participants.iter_mut().find(|(id, _)| *id == peer_id) {
                        Some(slot) => slot.1 = p,
                        None => x.participants.push((peer_id, p)),
                    }
                    x.last_seen_at = now;
                    x.guest_join_count += 1;
                    let active = i64::try_from(
                        x.participants
                            .iter()
                            .filter(|(_, p)| p.left_at.is_none())
                            .count(),
                    )
                    .expect("participant count fits in i64");
                    x.guest_peak_count = x.guest_peak_count.max(active);
                }
                _ => return Ok(()),
            }
            s.enqueue(room_id)
        });
    }

    fn guest_left(&mut self, room_id: &str, peer_id: u32) {
        self.soft(|s| {
            let now = (s.now)();
            let Some(x) = s.sessions.get_mut(room_id) else {
                return Ok(());
            };
            if x.status == Status::Closed {
                return Ok(());
            }
            let Some((_, p)) = x.participants.iter_mut().find(|(id, _)| *id == peer_id) else {
                return Ok(());
            };
            if p.left_at.is_some() {
                return Ok(());
            }
            p.left_at = Some(now);
            p.last_seen_at = now;
            x.last_seen_at = now;
            s.enqueue(room_id)
        });
    }

    fn activity(
        &mut self,
        room_id: &str,
        role: RelayPresenceRole,
        peer_id: u32,
        kind: RelayPresenceActivity,
    ) {
        self.soft(|s| {
            let now = (s.now)();
            let throttle = s.activity_throttle_ms;
            let Some(x) = s.sessions.get_mut(room_id) else {
                return Ok(());
            };
            if x.status == Status::Closed {
                return Ok(());
            }
            let key = format!("{room_id}\0{}\0{peer_id}\0{}", role.as_str(), kind.as_str());
            if let Some(prev) = s.last_activity.get(&key)
                && js_num(now - prev) < throttle
            {
                return Ok(());
            }
            s.last_activity.insert(key, now);
            x.last_seen_at = now;
            if role == RelayPresenceRole::Guest
                && let Some((_, p)) = x.participants.iter_mut().find(|(id, _)| *id == peer_id)
                && p.left_at.is_none()
            {
                p.last_seen_at = now;
            }
            if kind == RelayPresenceActivity::Heartbeat {
                x.heartbeat_count += 1;
            }
            s.enqueue(room_id)
        });
    }

    fn flush(&mut self) {
        self.drain();
        self.report_aggregates();
    }
}

/// Outcome of [`relay_presence_from_env`]: the writer when telemetry is on, plus a log line.
#[derive(Debug)]
pub struct RelayPresenceEnvResult {
    /// The Firestore writer, or `None` when telemetry is off.
    pub presence: Option<FirestoreRelayPresence>,
    /// One-line startup summary of the telemetry mode.
    pub summary: String,
}

/// Telemetry is off unless explicitly selected. Bad telemetry config disables only telemetry (an error
/// here, never an open relay).
///
/// # Errors
///
/// [`PresenceError`] when `RELAY_TELEMETRY` names a mode other than `off` or `firestore`, or when
/// the Firestore settings fail [`FirestoreRelayPresence::new`] validation.
pub fn relay_presence_from_env<S: std::hash::BuildHasher>(
    env: &HashMap<String, String, S>,
    fetch: Box<dyn Fetch>,
    on_log: Option<OnLog>,
) -> Result<RelayPresenceEnvResult, PresenceError> {
    let mode = env
        .get("RELAY_TELEMETRY")
        .map_or(String::new(), |m| js_trim(m).to_lowercase());
    if mode.is_empty() || mode == "off" {
        return Ok(RelayPresenceEnvResult {
            presence: None,
            summary: "relay telemetry: off".into(),
        });
    }
    if mode != "firestore" {
        return Err(PresenceError("unsupported RELAY_TELEMETRY mode".into()));
    }
    let retention = match env.get("RELAY_FIRESTORE_RETENTION_DAYS") {
        Some(v) if !v.is_empty() => js_number_from_str(v),
        _ => 30.0,
    };
    let project_id = env
        .get("RELAY_FIRESTORE_PROJECT")
        .or_else(|| env.get("RELAY_FIREBASE_PROJECT"))
        .cloned()
        .unwrap_or_default();
    let presence = FirestoreRelayPresence::new(
        FirestoreRelayPresenceConfig {
            project_id,
            database_id: Some(
                env.get("RELAY_FIRESTORE_DATABASE")
                    .cloned()
                    .unwrap_or_else(|| "(default)".into()),
            ),
            retention_days: Some(retention),
            max_pending_rooms: None,
            activity_throttle_ms: None,
            request_timeout_ms: None,
            metadata_token_url: env.get("RELAY_METADATA_TOKEN_URL").cloned(),
            firestore_url: env.get("RELAY_FIRESTORE_URL").cloned(),
            now: None,
            on_log,
        },
        fetch,
    )?;
    Ok(RelayPresenceEnvResult {
        presence: Some(presence),
        summary: "relay telemetry: metadata-only Firestore presence enabled".into(),
    })
}
