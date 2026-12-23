// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The engine half of the Meetings panel (port of `meetings_hub.ts`): a thin client of the Lucid Meeting Hub
//! on this machine. Nothing about a meeting is persisted; the one write is marking an action item done.
//!
//! LOOPBACK ONLY: the bearer and the pairing code go to an explicit loopback origin and nowhere else, and a
//! Hub found through its endpoint file must first prove it holds that file's key.
//!
//! The HTTP client is injected ([`HubTransport`]); this module decides what is sent where and reads the replies.

use std::fmt::{self, Write as _};
use std::io::{self, Read as _};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, Mac as _};
use serde::{Serialize, Serializer};
use serde_json::{Value, json};
use sha2::Sha256;
use url::form_urlencoded;

use crate::secret_fallback::{Access, HostEnv, open_existing};
use crate::{js, js_trim};

/// Non-secret handle of the pairing bearer inside the OS-encrypted credential vault.
pub const MEETING_HUB_CRED_REF: &str = "meeting_hub_token";
/// The env var the vault-held bearer is injected as.
pub const MEETING_HUB_TOKEN_ENV: &str = "LUCID_MEETING_HUB_TOKEN";
/// The dormancy probe budget: short enough that opening the panel with no Hub feels instant.
pub const HUB_PROBE_TIMEOUT: Duration = Duration::from_millis(300);
/// Content requests get a real budget, but the panel never hangs on a wedged Hub.
const HUB_REQUEST_TIMEOUT: Duration = Duration::from_secs(4);
/// A reply larger than this is refused (TS has no limit).
pub const MAX_HUB_BODY: usize = 4 * 1024 * 1024;
/// An endpoint file is a few hundred bytes.
const MAX_ENDPOINT_FILE: u64 = 64 * 1024;
/// Where the Hub listens when `LUCID_MEETING_HUB_URL` is unset.
pub const DEFAULT_HUB_ORIGIN: &str = "http://127.0.0.1:5123";
/// Shown when `LUCID_MEETING_HUB_URL` names anything but plain http on a loopback host.
pub const HUB_URL_REFUSED: &str = "LUCID_MEETING_HUB_URL must be http:// on 127.0.0.1, localhost or [::1] (any port); the Meetings panel will not contact any other address.";
/// Shown on a multi-session host with no Hub of this user's.
pub const HUB_NOT_FOUND: &str = "No Lucid Meeting Hub is running for you on this computer.";

const UNREACHABLE: &str = "unreachable";
const NO_ANSWER: &str = "The Meeting Hub did not answer.";

/// Takes the vault-injected bearer out of the process environment, so no child process inherits it
/// (TS does this when the module loads).
///
/// Call it as the first statement of a synchronous `main`: before [`HostEnv::current`], logging setup, any
/// thread and any child. Not inside `#[tokio::main]`, whose worker threads already run by then.
/// [`HostEnv::current`] leaves the bearer out whatever the order; a child that inherits the environment does not.
///
/// # Safety
/// As [`std::env::remove_var`]: no other thread may be reading or writing the environment, which is only
/// certain before the first one starts.
pub unsafe fn take_env_token() -> String {
    let token = std::env::var_os(MEETING_HUB_TOKEN_ENV)
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_default();
    // SAFETY: the caller guarantees no other thread touches the environment.
    unsafe { std::env::remove_var(MEETING_HUB_TOKEN_ENV) };
    token
}

// ---- transport ----

/// The request methods the client uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the methods meetings_hub.ts sends")]
pub enum HubMethod {
    /// The dormancy probe.
    Head,
    /// A read.
    Get,
    /// A write or the pairing claim.
    Post,
}

/// One request. It can carry the bearer or a pairing code, so `Debug` prints neither headers nor body.
#[derive(Clone)]
#[expect(clippy::exhaustive_structs, reason = "the whole transport contract")]
pub struct HubRequest {
    /// Method.
    pub method: HubMethod,
    /// Absolute loopback URL.
    pub url: String,
    /// Header names (lowercase) and values.
    pub headers: Vec<(&'static str, String)>,
    /// Request body.
    pub body: Option<String>,
    /// The whole exchange must be over within this.
    pub timeout: Duration,
    /// Stop reading the reply body past this many bytes and fail.
    pub max_body: usize,
}

impl fmt::Debug for HubRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubRequest")
            .field("method", &self.method)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

/// One reply. It can carry a fresh token or meeting content, so `Debug` prints only the status.
#[derive(Clone)]
#[expect(clippy::exhaustive_structs, reason = "the whole transport contract")]
pub struct HubResponse {
    /// HTTP status.
    pub status: u16,
    /// Body bytes.
    pub body: Vec<u8>,
}

impl fmt::Debug for HubResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubResponse")
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

/// No reply. Carries no detail, so a transport cannot leak a URL or a header through it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "a unit error implementors construct"
)]
pub struct HubTransportError;

impl fmt::Display for HubTransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(UNREACHABLE)
    }
}

impl std::error::Error for HubTransportError {}

/// The HTTP client. Invariants a real one MUST honor: never follow a redirect (return the 3xx reply as it is),
/// never use a proxy, give up at `timeout`, stop at `max_body`, and never log a header or a body.
pub trait HubTransport: Send + Sync {
    /// Performs one request.
    ///
    /// # Errors
    /// No complete reply within the limits.
    fn send(&self, request: &HubRequest) -> Result<HubResponse, HubTransportError>;
}

// ---- where the Hub is ----

/// The endpoint file's path: `LUCID_MEETING_HUB_ENDPOINT`, else `~/.lucid-meetings/hub-endpoint.json`.
pub fn hub_endpoint_path(host: &HostEnv) -> PathBuf {
    let moved = host.var("LUCID_MEETING_HUB_ENDPOINT").map_or("", js_trim);
    if moved.is_empty() {
        Path::new(&host.home)
            .join(".lucid-meetings")
            .join("hub-endpoint.json")
    } else {
        PathBuf::from(moved)
    }
}

/// A running Hub's port and per-launch key.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct HubEndpoint {
    /// Loopback port.
    pub port: u16,
    /// 64 lowercase hex digits.
    pub key: String,
}

impl fmt::Debug for HubEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubEndpoint")
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

/// The endpoint file's port and key; `None` for anything malformed.
pub fn parse_hub_endpoint(text: &str) -> Option<HubEndpoint> {
    let raw = js::parse_json(text)?;
    let port = raw.get("port")?.as_f64()?;
    if raw.get("v")?.as_f64() != Some(1.0)
        || port.fract() != 0.0
        || !(1.0..=65_535.0).contains(&port)
    {
        return None;
    }
    let key = raw.get("key")?.as_str()?;
    if key.len() != 64 || !key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    Some(HubEndpoint {
        port: u16::try_from(crate::trunc_i64(port)).ok()?,
        key: key.to_owned(),
    })
}

/// Where requests go. With a `key`, the listener must prove it before anything secret is sent.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct HubTarget {
    /// `http://host[:port]`.
    pub origin: String,
    /// Port, 80 when the origin names none.
    pub port: u16,
    /// The endpoint file's key; `None` for an operator-set URL or a Hub that writes no file.
    pub key: Option<String>,
}

impl fmt::Debug for HubTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubTarget")
            .field("origin", &self.origin)
            .field("port", &self.port)
            .field("keyed", &self.key.is_some())
            .finish()
    }
}

/// The outcome of [`resolve_hub`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed TS union")]
pub enum HubResolution {
    /// A Hub to try.
    Hub(HubTarget),
    /// `LUCID_MEETING_HUB_URL` is set to something that must not be contacted.
    Refused,
    /// A multi-session host with no endpoint file: nothing is contacted.
    Absent,
}

/// Reads the endpoint file: one open, a regular file, bounded.
fn read_endpoint_file(path: &Path) -> Option<String> {
    let f = open_existing(path, Access::Read).ok()?;
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    f.take(MAX_ENDPOINT_FILE).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// An explicit loopback origin, or `None`: non-http, another host, credentials, a path, a query or a fragment.
fn loopback_target(raw: &str) -> Option<HubTarget> {
    let u = url::Url::parse(raw).ok()?;
    let loopback = matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    let bare = u.username().is_empty()
        && u.password().is_none_or(str::is_empty)
        && u.path() == "/"
        && u.query().is_none_or(str::is_empty)
        && u.fragment().is_none_or(str::is_empty);
    (u.scheme() == "http" && loopback && bare).then(|| HubTarget {
        origin: u.origin().ascii_serialization(),
        port: u.port().unwrap_or(80),
        key: None,
    })
}

fn resolve_with(host: &HostEnv, read: &dyn Fn(&Path) -> Option<String>) -> HubResolution {
    let raw = host.var("LUCID_MEETING_HUB_URL").map_or("", js_trim);
    if !raw.is_empty() {
        return loopback_target(raw).map_or(HubResolution::Refused, HubResolution::Hub);
    }
    if let Some(e) = read(&hub_endpoint_path(host)).and_then(|t| parse_hub_endpoint(&t)) {
        return HubResolution::Hub(HubTarget {
            origin: format!("http://127.0.0.1:{}", e.port),
            port: e.port,
            key: Some(e.key),
        });
    }
    if host.var("LUCID_SHARED_HOST") == Some("1") {
        return HubResolution::Absent;
    }
    HubResolution::Hub(HubTarget {
        origin: DEFAULT_HUB_ORIGIN.into(),
        port: 5123,
        key: None,
    })
}

/// Where the Hub is, read per call: the operator's URL, else the endpoint file, else (never on a
/// multi-session host) the default port.
pub fn resolve_hub(host: &HostEnv) -> HubResolution {
    resolve_with(host, &read_endpoint_file)
}

// ---- shapes: the Hub ships on its own cadence, so every field is re-typed here ----

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde's signature")]
fn js_num<S: Serializer>(n: &f64, s: S) -> Result<S::Ok, S::Error> {
    js::number_value(*n).serialize(s)
}

/// One listing row. Under a locked Hub vault this is metadata only.
#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct MeetingRow {
    /// The id for the detail call.
    pub filename: String,
    /// Meeting date.
    pub date: String,
    /// Recording app.
    pub app: String,
    /// Title.
    pub title: String,
    /// Duration, when known.
    pub duration: Option<String>,
    /// Action item count.
    #[serde(serialize_with = "js_num")]
    pub todos: f64,
    /// There is a video.
    pub has_video: bool,
}

impl fmt::Debug for MeetingRow {
    /// The title is meeting content.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MeetingRow")
            .field("filename", &self.filename)
            .finish_non_exhaustive()
    }
}

/// One page of the listing.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct MeetingsPage {
    /// The Hub vault is locked.
    pub locked: bool,
    /// Meetings in all.
    #[serde(serialize_with = "js_num")]
    pub total: f64,
    /// Page size.
    #[serde(serialize_with = "js_num")]
    pub limit: f64,
    /// Page offset.
    #[serde(serialize_with = "js_num")]
    pub offset: f64,
    /// The rows.
    pub rows: Vec<MeetingRow>,
}

/// A decrypted meeting, without its transcript.
#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct MeetingDetail {
    /// File name.
    pub filename: String,
    /// Recording app.
    pub app: String,
    /// Title.
    pub title: String,
    /// Start time.
    pub start: String,
    /// End time.
    pub end: String,
    /// The Hub's markdown notes.
    pub notes: String,
    /// Extracted action items.
    pub todos: Vec<String>,
    /// There is a video.
    pub has_video: bool,
}

impl fmt::Debug for MeetingDetail {
    /// Title, notes and action items are private content.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MeetingDetail")
            .field("filename", &self.filename)
            .finish_non_exhaustive()
    }
}

/// A normalized detail reply.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS object")]
pub struct NormalizedDetail {
    /// The Hub vault is locked.
    pub locked: bool,
    /// The meeting, when it could be read.
    pub meeting: Option<MeetingDetail>,
}

/// One action item, with the Hub's content-addressed id.
#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct TodoRow {
    /// The id marking uses.
    pub id: String,
    /// The text.
    pub todo: String,
    /// Date of its meeting.
    pub meeting_date: String,
    /// App of its meeting.
    pub app: String,
    /// File name of its meeting.
    pub meeting_file: String,
    /// Done.
    pub done: bool,
}

impl fmt::Debug for TodoRow {
    /// The text is meeting content.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TodoRow")
            .field("id", &self.id)
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}

/// The open action items.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS object")]
pub struct Todos {
    /// The Hub vault is locked.
    pub locked: bool,
    /// The items.
    pub todos: Vec<TodoRow>,
}

/// The next calendar event inside the Hub's lead window.
#[derive(Clone, PartialEq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct UpcomingEvent {
    /// Subject.
    pub subject: String,
    /// Start time.
    pub start: String,
}

impl fmt::Debug for UpcomingEvent {
    /// The subject is private.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UpcomingEvent")
            .field("start", &self.start)
            .finish_non_exhaustive()
    }
}

/// JS `typeof v === "string" ? v : ""`, for a field.
fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_owned()
}

/// A finite number field, else 0.
fn num(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

fn flag(v: &Value, key: &str) -> bool {
    v.get(key) == Some(&Value::Bool(true))
}

fn non_empty(s: String, fallback: impl FnOnce() -> String) -> String {
    if s.is_empty() { fallback() } else { s }
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// JS truthiness.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `None` for a row without a file name: it could never be opened.
fn normalize_row(r: &Value) -> Option<MeetingRow> {
    let filename = js_trim(&text(r, "filename")).to_owned();
    if filename.is_empty() {
        return None;
    }
    let app = non_empty(text(r, "app"), || "unknown".into());
    Some(MeetingRow {
        filename,
        date: text(r, "date"),
        title: non_empty(text(r, "title"), || format!("{app} Meeting")),
        app,
        duration: Some(text(r, "duration")).filter(|d| !d.is_empty()),
        todos: num(r, "todos"),
        has_video: flag(r, "has_video"),
    })
}

/// A listing reply.
pub fn normalize_meetings_page(raw: &Value) -> MeetingsPage {
    let rows: Vec<MeetingRow> = list(raw, "rows").iter().filter_map(normalize_row).collect();
    let count = u32::try_from(rows.len()).map_or(f64::from(u32::MAX), f64::from);
    let or_count = |n: f64| if n == 0.0 { count } else { n };
    MeetingsPage {
        locked: flag(raw, "locked"),
        total: or_count(num(raw, "total")),
        limit: or_count(num(raw, "limit")),
        offset: num(raw, "offset"),
        rows,
    }
}

/// A detail reply; the record carries no file name, so the requested one is the id.
pub fn normalize_meeting_detail(raw: &Value, filename: &str) -> NormalizedDetail {
    let locked = flag(raw, "locked");
    let Some(m) = raw.get("meeting").filter(|m| !locked && truthy(m)) else {
        return NormalizedDetail {
            locked,
            meeting: None,
        };
    };
    let app = non_empty(text(m, "app"), || "unknown".into());
    let window = m.get("metadata").map(|meta| text(meta, "window_title"));
    let meeting = MeetingDetail {
        filename: non_empty(text(m, "filename"), || filename.to_owned()),
        title: non_empty(window.unwrap_or_default(), || format!("{app} Meeting")),
        app,
        start: text(m, "start_time"),
        end: text(m, "end_time"),
        notes: text(m, "notes"),
        todos: list(m, "todos")
            .iter()
            .filter_map(Value::as_str)
            .filter(|t| !js_trim(t).is_empty())
            .map(str::to_owned)
            .collect(),
        has_video: flag(m, "has_video"),
    };
    NormalizedDetail {
        locked: false,
        meeting: Some(meeting),
    }
}

/// `None` without a stable id and text: it could never be marked done.
fn normalize_todo(t: &Value) -> Option<TodoRow> {
    let id = js_trim(&text(t, "id")).to_owned();
    let todo = js_trim(&text(t, "todo")).to_owned();
    (!id.is_empty() && !todo.is_empty()).then(|| TodoRow {
        id,
        todo,
        meeting_date: text(t, "meeting_date"),
        app: text(t, "app"),
        meeting_file: text(t, "meeting_file"),
        done: flag(t, "done"),
    })
}

/// An open-items reply.
pub fn normalize_todos(raw: &Value) -> Todos {
    Todos {
        locked: flag(raw, "locked"),
        todos: list(raw, "todos")
            .iter()
            .filter_map(normalize_todo)
            .collect(),
    }
}

/// A pre-meeting reply.
pub fn normalize_upcoming(raw: &Value) -> Option<UpcomingEvent> {
    let ev = raw.get("next_event")?;
    let subject = js_trim(&text(ev, "subject")).to_owned();
    (!subject.is_empty()).then(|| UpcomingEvent {
        subject,
        start: text(ev, "start"),
    })
}

// ---- replies to the panel ----

/// Everything one panel paint needs. `installed` false: no Hub. `paired` false: no bearer yet. `locked`:
/// the rows are metadata, not "no meetings". `open_todos` `None`: unknown, never "all done".
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct MeetingsView {
    /// A Hub answered.
    pub installed: bool,
    /// The IDE holds a bearer.
    pub paired: bool,
    /// The Hub vault is locked.
    pub locked: bool,
    /// Meetings in all.
    #[serde(serialize_with = "js_num")]
    pub total: f64,
    /// Page size.
    #[serde(serialize_with = "js_num")]
    pub limit: f64,
    /// Page offset.
    #[serde(serialize_with = "js_num")]
    pub offset: f64,
    /// The page.
    pub rows: Vec<MeetingRow>,
    /// Open action items.
    pub open_todos: Option<Vec<TodoRow>>,
    /// The next event.
    pub upcoming: Option<UpcomingEvent>,
    /// What went wrong.
    pub error: Option<String>,
    /// The validated origin the panel links to.
    pub dashboard_url: Option<String>,
}

/// The panel's query.
#[derive(Clone, Default, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct MeetingsQuery {
    /// Page size, a JS number; 50 when unset, clamped to 1..=200.
    pub limit: Option<f64>,
    /// Page offset; 0 when unset.
    pub offset: Option<f64>,
    /// Search text, cut to 200 UTF-16 units.
    pub q: Option<String>,
}

impl fmt::Debug for MeetingsQuery {
    /// The search text is about meeting content.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MeetingsQuery")
            .field("limit", &self.limit)
            .field("offset", &self.offset)
            .finish_non_exhaustive()
    }
}

/// The reply of [`MeetingHub::meeting_detail`].
#[derive(Debug, Clone, PartialEq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS object")]
pub struct DetailReply {
    /// The read worked.
    pub ok: bool,
    /// The Hub vault is locked.
    pub locked: bool,
    /// The meeting.
    pub meeting: Option<MeetingDetail>,
    /// What went wrong.
    pub error: Option<String>,
}

/// The reply of [`MeetingHub::mark_todo`].
#[derive(Debug, Clone, PartialEq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS object")]
pub struct MarkReply {
    /// The mark worked.
    pub ok: bool,
    /// The item as the Hub now has it.
    pub todo: Option<TodoRow>,
    /// What went wrong.
    pub error: Option<String>,
}

/// The reply of [`MeetingHub::claim_pairing`]. The token is handed back once, for the OS vault.
#[derive(Clone, PartialEq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS object")]
pub struct ClaimReply {
    /// Paired.
    pub ok: bool,
    /// The bearer; empty when not paired.
    pub token: String,
    /// What went wrong.
    pub error: Option<String>,
}

impl fmt::Debug for ClaimReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClaimReply")
            .field("ok", &self.ok)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

// ---- the client ----

/// A failed `/ext/*` call. Status 0: no usable reply.
struct HubFailure {
    status: u16,
    error: String,
}

impl HubFailure {
    fn unreachable() -> Self {
        HubFailure {
            status: 0,
            error: UNREACHABLE.into(),
        }
    }
}

/// JS `String(v)`.
fn js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => js::number_text(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(|x| {
                if x.is_null() {
                    String::new()
                } else {
                    js_string(x)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// `String(body?.error ?? fallback)`.
fn error_text(body: &Value, fallback: impl FnOnce() -> String) -> String {
    body.get("error")
        .filter(|e| !e.is_null())
        .map_or_else(fallback, js_string)
}

fn is_ok(status: u16) -> bool {
    (200..300).contains(&status)
}

/// Equality in time that depends only on the lengths.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len()
        && std::hint::black_box(a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y))) == 0
}

type EndpointReader = Box<dyn Fn(&Path) -> Option<String> + Send + Sync>;

/// The Meetings client of this engine session: the transport, the environment and the held bearer.
pub struct MeetingHub {
    transport: Arc<dyn HubTransport>,
    host: HostEnv,
    token: Mutex<String>,
    read_endpoint: EndpointReader,
}

impl fmt::Debug for MeetingHub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MeetingHub")
            .field("paired", &self.paired())
            .finish_non_exhaustive()
    }
}

impl MeetingHub {
    /// A client holding `token` (empty when never paired); see [`take_env_token`].
    pub fn new(transport: Arc<dyn HubTransport>, host: HostEnv, token: &str) -> Self {
        MeetingHub {
            transport,
            host,
            token: Mutex::new(token.to_owned()),
            read_endpoint: Box::new(read_endpoint_file),
        }
    }

    /// Replaces the endpoint file reader (the TS tests spy on `readFileSync`).
    #[must_use]
    pub fn with_endpoint_reader(
        mut self,
        read: impl Fn(&Path) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.read_endpoint = Box::new(read);
        self
    }

    /// Holds a freshly claimed token for this session.
    pub fn set_token(&self, token: &str) {
        token.clone_into(&mut self.token.lock().unwrap_or_else(PoisonError::into_inner));
    }

    /// The bearer to present, or "" when never paired.
    pub fn token(&self) -> String {
        self.token
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Is a bearer held?
    pub fn paired(&self) -> bool {
        !self.token().is_empty()
    }

    fn resolve(&self) -> HubResolution {
        resolve_with(&self.host, &self.read_endpoint)
    }

    /// One exchange within the limits; `None` for no reply or one past the size cap.
    fn exchange(&self, mut request: HubRequest) -> Option<HubResponse> {
        request.max_body = MAX_HUB_BODY;
        self.transport
            .send(&request)
            .ok()
            .filter(|r| r.body.len() <= MAX_HUB_BODY)
    }

    /// An exchange that must not have been redirected (TS `redirect: "error"`), with its JSON body
    /// (`None` when the body is not JSON).
    fn direct(
        &self,
        method: HubMethod,
        url: String,
        headers: Vec<(&'static str, String)>,
        body: Option<String>,
        timeout: Duration,
    ) -> Option<(u16, Option<Value>)> {
        let response = self.exchange(HubRequest {
            method,
            url,
            headers,
            body,
            timeout,
            max_body: MAX_HUB_BODY,
        })?;
        if (300..400).contains(&response.status) {
            return None;
        }
        let text = String::from_utf8_lossy(&response.body);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        Some((response.status, js::parse_json(text)))
    }

    /// Does the listener hold the endpoint key? Another user's process on the port cannot answer this.
    fn proves_key(&self, target: &HubTarget, timeout: Duration) -> bool {
        let Some(key) = &target.key else {
            return true;
        };
        let mut random = [0u8; 24];
        if getrandom::fill(&mut random).is_err() {
            return false;
        }
        let nonce = URL_SAFE_NO_PAD.encode(random);
        let url = format!("{}/ext/hello?nonce={nonce}", target.origin);
        let Some((status, body)) = self.direct(HubMethod::Get, url, Vec::new(), None, timeout)
        else {
            return false;
        };
        let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(key.as_bytes()) else {
            return false;
        };
        mac.update(format!("lucid-hub-hello|{}|{nonce}", target.port).as_bytes());
        let mut want = String::with_capacity(64);
        for b in mac.finalize().into_bytes() {
            // Writing to a String cannot fail.
            let _ = write!(want, "{b:02x}");
        }
        let body = body.unwrap_or_default();
        is_ok(status) && constant_time_eq(text(&body, "proof").as_bytes(), want.as_bytes())
    }

    /// The origin to send a bearer or pairing code to, after the listener proved itself.
    fn proven(&self) -> Result<String, &'static str> {
        match self.resolve() {
            HubResolution::Refused => Err(HUB_URL_REFUSED),
            HubResolution::Absent => Err(HUB_NOT_FOUND),
            HubResolution::Hub(t) if self.proves_key(&t, HUB_REQUEST_TIMEOUT) => Ok(t.origin),
            HubResolution::Hub(_) => Err(UNREACHABLE),
        }
    }

    /// One authenticated `/ext/*` call to a proven origin; `Ok(None)` for a 2xx body that is not JSON.
    fn call(
        &self,
        method: HubMethod,
        url: String,
        body: Option<String>,
    ) -> Result<Option<Value>, HubFailure> {
        let token = self.token();
        if token.is_empty() {
            return Err(HubFailure {
                status: 401,
                error: "not paired".into(),
            });
        }
        let mut headers = vec![("authorization", format!("Bearer {token}"))];
        if body.is_some() {
            headers.push(("content-type", "application/json".into()));
        }
        let (status, reply) = self
            .direct(method, url, headers, body, HUB_REQUEST_TIMEOUT)
            .ok_or_else(HubFailure::unreachable)?;
        if is_ok(status) {
            Ok(reply)
        } else {
            Err(HubFailure {
                status,
                error: error_text(&reply.unwrap_or_default(), || format!("hub error {status}")),
            })
        }
    }

    fn get(&self, url: String) -> Result<Option<Value>, HubFailure> {
        self.call(HubMethod::Get, url, None)
    }

    /// Probes exactly the snapshot whose origin will receive the credentials.
    fn probe(&self, target: &HubTarget, timeout: Duration) -> bool {
        if target.key.is_some() {
            return self.proves_key(target, timeout);
        }
        // Any HTTP answer counts, a redirect or an error status included.
        self.exchange(HubRequest {
            method: HubMethod::Head,
            url: format!("{}/", target.origin),
            headers: Vec::new(),
            body: None,
            timeout,
            max_body: MAX_HUB_BODY,
        })
        .is_some()
    }

    /// Is a Hub listening?
    pub fn probe_hub(&self, timeout: Duration) -> bool {
        match self.resolve() {
            HubResolution::Hub(t) => self.probe(&t, timeout),
            HubResolution::Refused | HubResolution::Absent => false,
        }
    }

    /// The panel's whole view: probe, then the listing, the open items and the next event together.
    pub fn meetings_view(&self, query: &MeetingsQuery) -> MeetingsView {
        let dormant = MeetingsView {
            paired: self.paired(),
            ..MeetingsView::default()
        };
        let target = match self.resolve() {
            HubResolution::Hub(t) => t,
            // A refused URL is not "no Hub": nothing is contacted, and the panel says why.
            HubResolution::Refused => {
                return MeetingsView {
                    error: Some(HUB_URL_REFUSED.into()),
                    ..dormant
                };
            }
            HubResolution::Absent => return dormant,
        };
        let origin = &target.origin;
        let dormant = MeetingsView {
            dashboard_url: Some(format!("{origin}/")),
            ..dormant
        };
        if !self.probe(&target, HUB_PROBE_TIMEOUT) {
            return dormant;
        }
        let installed = MeetingsView {
            installed: true,
            ..dormant
        };
        if !installed.paired {
            return installed;
        }

        // `f64::min`/`max` would drop a NaN that JS carries into the query as "NaN".
        let bounded = |v: f64, low: f64, high: f64| {
            if v.is_nan() {
                v
            } else {
                v.floor().min(high).max(low)
            }
        };
        let mut params = form_urlencoded::Serializer::new(String::new());
        params.append_pair(
            "limit",
            &js::number_text(bounded(query.limit.unwrap_or(50.0), 1.0, 200.0)),
        );
        params.append_pair(
            "offset",
            &js::number_text(bounded(query.offset.unwrap_or(0.0), 0.0, f64::INFINITY)),
        );
        let q = js_trim(query.q.as_deref().unwrap_or(""));
        if !q.is_empty() {
            params.append_pair("q", js::utf16_head(q, 200));
        }
        let listing = format!("{origin}/ext/meetings?{}", params.finish());

        let (page, todos, next) = thread::scope(|scope| {
            let spawn =
                |url: String| thread::Builder::new().spawn_scoped(scope, move || self.get(url));
            let todos = spawn(format!("{origin}/ext/todos?open=1"));
            let next = spawn(format!("{origin}/ext/premeeting"));
            // A transport that panics, or a thread the OS refuses, is a call that got no answer.
            let silent = || Err(HubFailure::unreachable());
            let page = panic::catch_unwind(AssertUnwindSafe(|| self.get(listing)))
                .unwrap_or_else(|_| silent());
            let join = |h: io::Result<thread::ScopedJoinHandle<'_, _>>| {
                h.ok().and_then(|h| h.join().ok()).unwrap_or_else(silent)
            };
            (page, join(todos), join(next))
        });

        let page = match page {
            Ok(body) => normalize_meetings_page(&body.unwrap_or_default()),
            Err(failure) => {
                // 401: the bearer was revoked on the Hub side, so the panel offers a fresh code.
                let revoked = failure.status == 401;
                return MeetingsView {
                    paired: !revoked,
                    error: (!revoked).then_some(failure.error),
                    ..installed
                };
            }
        };
        MeetingsView {
            paired: true,
            locked: page.locked,
            total: page.total,
            limit: page.limit,
            offset: page.offset,
            rows: page.rows,
            // A failed read is unknown, not empty: the panel reads absence from this list as "done".
            open_todos: todos.ok().flatten().map(|b| normalize_todos(&b).todos),
            upcoming: next.ok().flatten().and_then(|b| normalize_upcoming(&b)),
            ..installed
        }
    }

    /// One meeting's detail. A locked Hub answers `locked` with no meeting.
    pub fn meeting_detail(&self, filename: &str) -> DetailReply {
        let failed = |locked, error: String| DetailReply {
            ok: false,
            locked,
            meeting: None,
            error: Some(error),
        };
        let name = js_trim(filename);
        // TS refuses separators; "." and ".." would be folded out of the URL path, so they are refused too.
        if name.is_empty() || name.contains(['\\', '/']) || name == "." || name == ".." {
            return failed(false, "invalid meeting id".into());
        }
        let origin = match self.proven() {
            Ok(origin) => origin,
            Err(why) => return failed(false, why.into()),
        };
        match self.get(format!(
            "{origin}/ext/meeting/{}",
            js::encode_uri_component(name)
        )) {
            Ok(body) => {
                let d = normalize_meeting_detail(&body.unwrap_or_default(), name);
                DetailReply {
                    ok: true,
                    locked: d.locked,
                    meeting: d.meeting,
                    error: None,
                }
            }
            Err(f) => failed(f.status == 403, f.error),
        }
    }

    /// The panel's only write.
    #[expect(clippy::fn_params_excessive_bools, reason = "the TS signature")]
    pub fn mark_todo(&self, id: &str, done: bool) -> MarkReply {
        let failed = |error: String| MarkReply {
            ok: false,
            todo: None,
            error: Some(error),
        };
        let id = js_trim(id);
        if id.is_empty() {
            return failed("id required".into());
        }
        let origin = match self.proven() {
            Ok(origin) => origin,
            Err(why) => return failed(why.into()),
        };
        let body = json!({"id": id, "done": done}).to_string();
        match self.call(
            HubMethod::Post,
            format!("{origin}/ext/todos/mark"),
            Some(body),
        ) {
            Ok(reply) => MarkReply {
                ok: true,
                todo: reply
                    .as_ref()
                    .and_then(|r| r.get("todo"))
                    .and_then(normalize_todo),
                error: None,
            },
            Err(f) => failed(f.error),
        }
    }

    /// Exchanges the Hub dashboard's 6-digit code for a bearer and holds it. The claim carries no bearer.
    pub fn claim_pairing(&self, code: &str) -> ClaimReply {
        let failed = |error: String| ClaimReply {
            ok: false,
            token: String::new(),
            error: Some(error),
        };
        let digits: String = code.chars().filter(char::is_ascii_digit).collect();
        if digits.len() != 6 {
            return failed("Enter the 6-digit code from the Hub dashboard.".into());
        }
        // The code is a credential: it goes only to a Hub that proved itself.
        let origin = match self.proven() {
            Ok(origin) => origin,
            Err(UNREACHABLE) => return failed(NO_ANSWER.into()),
            Err(why) => return failed(why.into()),
        };
        let reply = self.direct(
            HubMethod::Post,
            format!("{origin}/ext/pair/claim"),
            vec![("content-type", "application/json".into())],
            Some(json!({"code": digits}).to_string()),
            HUB_REQUEST_TIMEOUT,
        );
        let Some((status, body)) = reply else {
            return failed(NO_ANSWER.into());
        };
        let body = body.unwrap_or_default();
        if !is_ok(status) {
            return failed(error_text(&body, || format!("pairing failed ({status})")));
        }
        let token = text(&body, "token");
        if token.is_empty() {
            return failed("the Hub returned no token".into());
        }
        self.set_token(&token);
        ClaimReply {
            ok: true,
            token,
            error: None,
        }
    }
}
