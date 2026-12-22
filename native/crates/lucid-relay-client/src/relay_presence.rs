//! Metadata-only relay presence telemetry written to Firestore: an in-memory lifecycle reducer plus a
//! bounded, coalescing, sequential writer. Sync port: hooks enqueue, `flush` drains.

use crate::support::{
    Clock, Fetch, HttpRequest, iso_from_ms, js_number_from_str, js_trim, system_clock,
};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayPresenceRole {
    Host,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayPresenceActivity {
    Heartbeat,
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
    pub uid: String,
    pub email: String,
    pub admin: bool,
    pub premium: bool,
    pub effective_premium: bool,
    pub user_agent: String,
}

pub trait RelayPresenceHooks {
    fn host_started(&mut self, room_id: &str, host: &RelayPresencePrincipal);
    fn host_reclaimed(&mut self, room_id: &str, host: &RelayPresencePrincipal);
    fn host_grace(&mut self, room_id: &str);
    fn host_closed(&mut self, room_id: &str);
    fn guest_joined(&mut self, room_id: &str, peer_id: u32, guest: &RelayPresencePrincipal);
    fn guest_left(&mut self, room_id: &str, peer_id: u32);
    fn activity(
        &mut self,
        room_id: &str,
        role: RelayPresenceRole,
        peer_id: u32,
        kind: RelayPresenceActivity,
    );
    fn flush(&mut self) {}
}

pub type OnLog = Box<dyn FnMut(&str, Option<&Value>)>;

pub struct FirestoreRelayPresenceConfig {
    pub project_id: String,
    pub database_id: Option<String>,
    pub retention_days: Option<f64>,
    pub max_pending_rooms: Option<usize>,
    pub activity_throttle_ms: Option<f64>,
    pub request_timeout_ms: Option<f64>,
    pub metadata_token_url: Option<String>,
    pub firestore_url: Option<String>,
    pub now: Option<Clock>,
    pub on_log: Option<OnLog>,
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

/// Stable Firestore document id. The raw room id never leaves the process.
pub fn hash_relay_room_id(room_id: &str) -> String {
    let digest = Sha256::digest(room_id.as_bytes());
    let mut hex = String::with_capacity(71);
    hex.push_str("sha256:");
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    hex
}

fn timestamp(ms: f64) -> Option<Value> {
    // `new Date(value)` truncates toward zero; `toISOString` throws outside its range.
    iso_from_ms(ms.trunc() as i64).map(|t| json!({ "timestampValue": t }))
}

fn ts(ms: i64) -> Result<Value, ()> {
    timestamp(ms as f64).ok_or(())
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
        timestamp(expiry_base as f64 + retention_ms).ok_or(())?,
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
            timeout_ms: Some(self.request_timeout_ms as u64),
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
            timeout_ms: Some(self.request_timeout_ms as u64),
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
        let refresh_at = now + ((expires_sec - 60.0).max(1.0) * 1000.0) as i64;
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
                    let active = x
                        .participants
                        .iter()
                        .filter(|(_, p)| p.left_at.is_none())
                        .count() as i64;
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
                && ((now - prev) as f64) < throttle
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

pub struct RelayPresenceEnvResult {
    pub presence: Option<FirestoreRelayPresence>,
    pub summary: String,
}

/// Telemetry is off unless explicitly selected. Bad telemetry config disables only telemetry (an error
/// here, never an open relay).
pub fn relay_presence_from_env(
    env: &HashMap<String, String>,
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
