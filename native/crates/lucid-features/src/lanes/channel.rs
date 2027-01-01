// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A lane's channel back to the engine (`harness/omp/engine_channel.ts`, `desktop/lane_channel.ts`,
//! `harness/omp/engine_endpoint.ts`; ADR-0544, ADR-0789).
//!
//! A lane's agent calls the engine with a nonce, the time and a MAC over the request, keyed with the
//! lane's channel key. The engine knows the key of every lane it runs, opens [`CHANNEL_ROUTES`] only
//! to such a request, and answers with a proof over the request's MAC, the status and the body. The
//! key itself never travels.

use std::collections::HashMap;
use std::fmt;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use hmac::{Hmac, Mac as _};
use lucid_base::origin_guard::token_valid;
use serde_json::Value;
use sha2::{Digest as _, Sha256};

/// The variable a lane finds its channel key in.
pub const CHANNEL_ENV: &str = "LUCID_LANE_CHANNEL";
/// The request's nonce.
pub const CHANNEL_NONCE_HEADER: &str = "x-lucid-channel-nonce";
/// The request's time, epoch ms in decimal.
pub const CHANNEL_TIME_HEADER: &str = "x-lucid-channel-time";
/// The request's MAC.
pub const CHANNEL_MAC_HEADER: &str = "x-lucid-channel-mac";
/// The reply's proof.
pub const CHANNEL_PROOF_HEADER: &str = "x-lucid-channel-proof";
/// How far a request's time may be from the engine's clock, in ms.
pub const CHANNEL_WINDOW_MS: i64 = 60_000;
/// The variable a held lane finds the endpoint file in.
pub const ENDPOINT_ENV: &str = "LUCID_ENGINE_ENDPOINT";
/// The endpoint file's name inside the lane-holders folder.
pub const ENDPOINT_FILE: &str = "engine-endpoint.json";
/// Nonces remembered at once. Past this many live ones a new request is refused; a remembered nonce
/// is never forgotten early.
const SEEN_MAX: usize = 8192;

const REQUEST_LABEL: &[u8] = b"lucid-lane-channel/v2/request\0";
const REPLY_LABEL: &[u8] = b"lucid-lane-channel/v2/reply\0";

/// `n` bytes from the OS random source, in lowercase hex.
///
/// # Errors
/// The OS gave no random bytes.
pub fn random_hex(n: usize) -> io::Result<String> {
    let mut buf = vec![0_u8; n];
    getrandom::fill(&mut buf).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(hex(&buf))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

/// `Buffer.from(text, "hex")`: whole pairs up to the first that is no hex.
fn unhex(text: &str) -> Vec<u8> {
    let digit = |b: u8| {
        char::from(b)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    };
    let (pairs, _) = text.as_bytes().as_chunks::<2>();
    pairs
        .iter()
        .map_while(|[high, low]| Some(digit(*high)? << 4 | digit(*low)?))
        .collect()
}

fn is_lower_hex(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes a key of any length");
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

/// A new per-lane channel key: 32 random bytes in hex.
///
/// # Errors
/// The OS gave no random bytes.
pub fn mint_channel_key() -> io::Result<String> {
    random_hex(32)
}

/// Whether `key` has the shape [`mint_channel_key`] gives.
pub fn is_channel_key(key: &str) -> bool {
    is_lower_hex(key, 64)
}

/// Whether `nonce` has the shape a lane sends (16 random bytes in hex).
pub fn is_channel_nonce(nonce: &str) -> bool {
    is_lower_hex(nonce, 32)
}

/// Whether `time` has the shape a lane sends (1 to 15 decimal digits).
pub fn is_channel_time(time: &str) -> bool {
    (1..=15).contains(&time.len()) && time.bytes().all(|b| b.is_ascii_digit())
}

/// What the lane sends to authenticate one request:
/// HMAC(key, label | method | path?query | time | nonce | SHA-256(body)), in hex.
pub fn channel_request_mac(
    key: &str,
    nonce: &str,
    method: &str,
    target: &str,
    time: &str,
    body: &[u8],
) -> String {
    let head = format!("{method}\0{target}\0{time}\0");
    hex(&hmac_sha256(
        &unhex(key),
        &[
            REQUEST_LABEL,
            head.as_bytes(),
            &unhex(nonce),
            &Sha256::digest(body),
        ],
    ))
}

/// What the engine answers with: bound to the request (its MAC), the status and the exact body.
pub fn channel_proof(key: &str, request_mac: &str, status: u16, body: &[u8]) -> String {
    let status = format!("{status}\0");
    hex(&hmac_sha256(
        &unhex(key),
        &[
            REPLY_LABEL,
            &unhex(request_mac),
            status.as_bytes(),
            &Sha256::digest(body),
        ],
    ))
}

/// Where a route's request names who is speaking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SpeakerIn {
    /// A query parameter.
    Query,
    /// A top-level string field of the JSON body.
    Body,
}

/// What a speaker's name must be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SpeakerIs {
    /// The lane's id.
    Lane,
    /// The omp session the lane runs.
    Session,
}

/// Where a route's request names its speaker, and what that name must be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChannelSpeaker {
    /// Query or body.
    pub within: SpeakerIn,
    /// The field's name.
    pub field: &'static str,
    /// The lane or its session.
    pub is: SpeakerIs,
}

const fn speaker(within: SpeakerIn, field: &'static str, is: SpeakerIs) -> ChannelSpeaker {
    ChannelSpeaker { within, field, is }
}

/// The routes a lane's channel opens, each with its speaker (`None`: the route names none).
pub const CHANNEL_ROUTES: &[(&str, Option<ChannelSpeaker>)] = &[
    (
        "/api/git/exec",
        Some(speaker(SpeakerIn::Body, "target", SpeakerIs::Lane)),
    ),
    (
        "/api/interject/pending",
        Some(speaker(SpeakerIn::Query, "target", SpeakerIs::Lane)),
    ),
    (
        "/api/checkout/peers",
        Some(speaker(SpeakerIn::Query, "target", SpeakerIs::Lane)),
    ),
    (
        "/api/checkout/gate",
        Some(speaker(SpeakerIn::Query, "target", SpeakerIs::Lane)),
    ),
    (
        "/api/checkout/write",
        Some(speaker(SpeakerIn::Query, "target", SpeakerIs::Lane)),
    ),
    (
        "/api/checkin",
        Some(speaker(SpeakerIn::Body, "from", SpeakerIs::Lane)),
    ),
    (
        "/api/checkin/reply",
        Some(speaker(SpeakerIn::Query, "target", SpeakerIs::Lane)),
    ),
    (
        "/api/agent/beat",
        Some(speaker(SpeakerIn::Body, "session", SpeakerIs::Session)),
    ),
    (
        "/api/agent/web-read",
        Some(speaker(SpeakerIn::Body, "target", SpeakerIs::Lane)),
    ),
    (
        "/api/agent/tool-approval",
        Some(speaker(SpeakerIn::Body, "target", SpeakerIs::Lane)),
    ),
    (
        "/api/judgment/trace",
        Some(speaker(SpeakerIn::Body, "target", SpeakerIs::Lane)),
    ),
    ("/api/tool/meta", None),
    ("/api/usage/limits/report", None),
    ("/api/kb/retrieve", None),
    ("/api/kg/recall", None),
    ("/api/kg/retain", None),
    ("/api/fleet/status", None),
    ("/api/preview/shot", None),
    ("/api/preview/open", None),
    ("/api/preview/inspect", None),
    ("/api/preview/act", None),
    ("/api/browser/open", None),
    ("/api/browser/capture", None),
    ("/api/browser/scroll", None),
    ("/api/browser/close", None),
    ("/api/browser/shot", None),
    ("/api/browser/click", None),
    ("/api/browser/type", None),
    ("/api/browser/drag", None),
    ("/api/browser/keys", None),
    ("/api/browser/snapshot", None),
    ("/api/browser/act", None),
    ("/api/creator/design/manifest", None),
    ("/api/creator/design/ops", None),
    ("/api/creator/design/ops/result", None),
    ("/api/creator/drift/status", None),
    ("/api/creator/drift/call", None),
    ("/api/creator/drift/library", None),
    ("/api/creator/openfilm/look", None),
    ("/api/creator/openfilm/render", None),
    ("/api/creator/openfilm/job", None),
];

/// A request target as the lane signed it: the path and the query of the URL, parsed as a browser
/// parses them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelTarget {
    path: String,
    /// Without the `?`; empty when there is none.
    query: String,
}

impl ChannelTarget {
    /// Parse the request line's target (`/api/x?y=z`). `None` when it is no origin-form target.
    pub fn parse(target: &str) -> Option<Self> {
        if !target.starts_with('/') {
            return None;
        }
        let url = url::Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
        Some(Self {
            path: url.path().to_owned(),
            query: url.query().unwrap_or("").to_owned(),
        })
    }

    /// The path.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The first value of query parameter `name`.
    pub fn param(&self, name: &str) -> Option<String> {
        url::form_urlencoded::parse(self.query.as_bytes())
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
    }

    /// Every value of query parameter `name`, in order.
    pub fn params(&self, name: &str) -> Vec<String> {
        url::form_urlencoded::parse(self.query.as_bytes())
            .filter(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
            .collect()
    }

    /// What the MAC covers: the path, and `?query` when there is a query.
    pub fn signed(&self) -> String {
        if self.query.is_empty() {
            self.path.clone()
        } else {
            format!("{}?{}", self.path, self.query)
        }
    }
}

/// The channel headers of one request, as sent.
#[derive(Debug, Clone, Copy, Default)]
#[expect(clippy::exhaustive_structs, reason = "the three request headers")]
pub struct ChannelHeaders<'a> {
    /// [`CHANNEL_NONCE_HEADER`].
    pub nonce: Option<&'a str>,
    /// [`CHANNEL_TIME_HEADER`].
    pub time: Option<&'a str>,
    /// [`CHANNEL_MAC_HEADER`].
    pub mac: Option<&'a str>,
}

/// A request that authenticated as one lane. `Debug` prints no key.
#[derive(Clone, PartialEq, Eq)]
pub struct ChannelRequest {
    lane_id: String,
    key: String,
    mac: String,
}

impl fmt::Debug for ChannelRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChannelRequest")
            .field("lane_id", &self.lane_id)
            .finish_non_exhaustive()
    }
}

impl ChannelRequest {
    /// The lane that sent it.
    pub fn lane_id(&self) -> &str {
        &self.lane_id
    }

    /// The value of [`CHANNEL_PROOF_HEADER`] for the reply with this status and exactly these body
    /// bytes.
    pub fn proof(&self, status: u16, body: &[u8]) -> String {
        channel_proof(&self.key, &self.mac, status, body)
    }
}

#[derive(Default)]
struct Channels {
    /// Lane id and key, in the order the lanes were registered.
    lanes: Vec<(String, String)>,
    /// Nonce, and until when it must be remembered.
    seen: HashMap<String, i64>,
}

/// Another engine that takes the calls of these lanes, and so has to know their keys.
pub trait ChannelMirror: Send + Sync {
    /// Let it accept `key` for `lane`. Blocks until it has said so.
    ///
    /// # Errors
    /// It did not take the key.
    fn register(&self, lane: &str, key: &str) -> Result<(), String>;

    /// `key` of `lane` is no longer accepted here: let it refuse it too. It does not wait, and a key
    /// the lane got since stays.
    fn forget(&self, lane: &str, key: &str);
}

/// The channel keys of the lanes this engine runs.
#[derive(Default)]
pub struct LaneChannels {
    inner: Mutex<Channels>,
    mirror: OnceLock<Arc<dyn ChannelMirror>>,
}

impl fmt::Debug for LaneChannels {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LaneChannels")
            .field("lanes", &self.lock().lanes.len())
            .finish_non_exhaustive()
    }
}

impl LaneChannels {
    /// No lane yet.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Channels> {
        // The maps stay consistent line by line; a panic elsewhere must not open the channel.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every key from here on, and every one taken back, goes to `mirror` too. Set once, before
    /// the first lane.
    pub fn mirror(&self, mirror: Arc<dyn ChannelMirror>) {
        let _ = self.mirror.set(mirror);
    }

    /// Accept `key` for `lane_id`.
    ///
    /// # Errors
    /// The key is malformed, or the mirror did not take it. It is then accepted nowhere here: that
    /// lane has no channel and its calls are refused.
    pub fn register(&self, lane_id: &str, key: &str) -> Result<(), String> {
        if !is_channel_key(key) {
            return Err("the lane's channel key is malformed".to_owned());
        }
        if let Some(mirror) = self.mirror.get() {
            mirror.register(lane_id, key)?;
        }
        let mut inner = self.lock();
        match inner.lanes.iter_mut().find(|(id, _)| id == lane_id) {
            Some(entry) => key.clone_into(&mut entry.1),
            None => inner.lanes.push((lane_id.to_owned(), key.to_owned())),
        }
        Ok(())
    }

    /// Every lane and its key: what a mirror that started again has lost.
    pub fn all(&self) -> Vec<(String, String)> {
        self.lock().lanes.clone()
    }

    /// The lane's calls are refused from now on.
    pub fn forget(&self, lane_id: &str) {
        let key = {
            let mut inner = self.lock();
            let at = inner.lanes.iter().position(|(id, _)| id == lane_id);
            at.map(|at| inner.lanes.remove(at).1)
        };
        if let (Some(mirror), Some(key)) = (self.mirror.get(), key) {
            mirror.forget(lane_id, &key);
        }
    }

    /// Whether `lane_id` is registered with exactly `key`.
    pub fn knows(&self, lane_id: &str, key: &str) -> bool {
        self.lock()
            .lanes
            .iter()
            .any(|(id, held)| id == lane_id && token_valid(Some(key), held))
    }

    /// The lane the request authenticated as, or `None`: no channel headers, a time outside the
    /// window, a MAC no lane's key gives for this method, target, time and body, or a nonce already
    /// used. `now` is epoch ms.
    pub fn authenticate(
        &self,
        headers: ChannelHeaders<'_>,
        method: &str,
        target: &ChannelTarget,
        body: &[u8],
        now: i64,
    ) -> Option<ChannelRequest> {
        let nonce = headers.nonce.filter(|n| is_channel_nonce(n))?;
        let time = headers.time.filter(|t| is_channel_time(t))?;
        let mac = headers.mac?;
        let at: i64 = time.parse().ok()?;
        if (now - at).abs() > CHANNEL_WINDOW_MS {
            return None;
        }
        let signed = target.signed();
        let mut inner = self.lock();
        let (lane_id, key, expected) = inner.lanes.iter().find_map(|(lane_id, key)| {
            let expected = channel_request_mac(key, nonce, method, &signed, time, body);
            token_valid(Some(mac), &expected).then(|| (lane_id.clone(), key.clone(), expected))
        })?;
        // Remember the nonce; a replay, or a cache full of live nonces, is refused.
        if inner.seen.contains_key(nonce) {
            return None;
        }
        if inner.seen.len() >= SEEN_MAX {
            inner.seen.retain(|_, until| *until >= now);
        }
        if inner.seen.len() >= SEEN_MAX {
            return None;
        }
        inner.seen.insert(nonce.to_owned(), at + CHANNEL_WINDOW_MS);
        Some(ChannelRequest {
            lane_id,
            key,
            mac: expected,
        })
    }
}

/// A top-level string field of a JSON object body.
fn body_field(body: &[u8], field: &str) -> Option<String> {
    let parsed = lucid_base::json::parse(&String::from_utf8_lossy(body)).ok()?;
    match parsed.as_object()?.get(field)? {
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

/// May the authenticated lane's request go to `target`? Only a [`CHANNEL_ROUTES`] path, a query
/// `target` (on any route) that is the lane, and the route's speaker present and equal to the lane
/// (or to `session_of(lane)`, the omp session the lane runs).
pub fn channel_admits(
    ch: &ChannelRequest,
    target: &ChannelTarget,
    body: &[u8],
    session_of: impl FnOnce(&str) -> Option<String>,
) -> bool {
    let Some((_, speaker)) = CHANNEL_ROUTES
        .iter()
        .find(|(route, _)| *route == target.path())
    else {
        return false;
    };
    if target.param("target").is_some_and(|t| t != ch.lane_id) {
        return false;
    }
    let Some(speaker) = speaker else { return true };
    let named = match speaker.within {
        SpeakerIn::Query => target.param(speaker.field),
        SpeakerIn::Body => body_field(body, speaker.field),
    };
    let expected = match speaker.is {
        SpeakerIs::Lane => Some(ch.lane_id.clone()),
        SpeakerIs::Session => session_of(&ch.lane_id),
    };
    named.is_some() && named == expected
}

/// A lane's environment without the engine's agent token: the `t` of every `LUCID_*` URL is emptied
/// (the parameter stays) and any other variable holding one of those tokens is dropped.
pub fn without_agent_token(env: &[(String, String)]) -> Vec<(String, String)> {
    let mut rewritten: HashMap<&str, String> = HashMap::new();
    let mut tokens: Vec<String> = Vec::new();
    for (k, v) in env {
        let scheme = v.get(..8).unwrap_or(v).to_ascii_lowercase();
        if !k.starts_with("LUCID_")
            || !(scheme.starts_with("http://") || scheme.starts_with("https://"))
        {
            continue;
        }
        let Ok(mut url) = url::Url::parse(v) else {
            continue;
        };
        let mut pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
        let Some(first) = pairs.iter().position(|(name, _)| name == "t") else {
            continue;
        };
        if pairs[first].1.is_empty() {
            continue;
        }
        let token = std::mem::take(&mut pairs[first].1);
        // `searchParams.set`: the first `t` keeps its place, later ones go.
        let mut index = 0;
        pairs.retain(|(name, _)| {
            index += 1;
            name != "t" || index - 1 == first
        });
        url.query_pairs_mut().clear().extend_pairs(&pairs);
        if !tokens.contains(&token) {
            tokens.push(token);
        }
        rewritten.insert(k, url.into());
    }
    env.iter()
        .filter_map(|(k, v)| match rewritten.remove(k.as_str()) {
            Some(url) => Some((k.clone(), url)),
            None => {
                (!tokens.iter().any(|t| v.contains(t.as_str()))).then(|| (k.clone(), v.clone()))
            }
        })
        .collect()
}

/// The endpoint file of a lane-holders folder.
pub fn endpoint_path(dir: &Path) -> PathBuf {
    dir.join(ENDPOINT_FILE)
}

/// Owner-only, temp then rename: a reader sees the old file or the new one, never half of one.
pub(crate) fn write_private(path: &Path, tmp: &Path, data: &[u8]) -> io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(tmp).and_then(|mut file| file.write_all(data));
    written
        .and_then(|()| std::fs::rename(tmp, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(tmp); // never created, or the rename failed
        })
}

/// Record the port this engine is bound to, for the lanes an earlier engine started. A write that
/// fails removes the old file before it answers: no file sends lanes to the port they were started
/// with, a stale one to a port nobody may hold.
///
/// # Errors
/// The port is 0, or the file could not be written.
pub fn write_engine_endpoint(path: &Path, port: u16, pid: u32) -> io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{pid}.tmp"));
    let result = if port == 0 {
        Err(io::Error::new(io::ErrorKind::InvalidInput, "not a port: 0"))
    } else {
        let text = format!("{{\"v\":1,\"port\":{port},\"pid\":{pid}}}");
        write_private(path, Path::new(&tmp), text.as_bytes())
    };
    if result.is_err() {
        let _ = std::fs::remove_file(path); // best effort: nothing more to do
    }
    result
}

/// The port the endpoint file names, or `None` when there is no file or it is unreadable or
/// off-shape.
pub fn read_engine_port(path: &Path) -> Option<u16> {
    let text = crate::state_file::read_capped(path, 4096).ok()?;
    let value = lucid_base::json::parse(&text).ok()?;
    let record = value.as_object()?;
    if record.get("v")?.as_u64()? != 1 {
        return None;
    }
    u16::try_from(record.get("port")?.as_u64()?)
        .ok()
        .filter(|port| *port > 0)
}
