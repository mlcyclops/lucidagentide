// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_drift.ts` (CREATOR-DRIFT): `CutWire` Drift as a Creator provider.
//!
//! Drift serves a localhost MCP endpoint when the user turns on agent access, and writes `mcp-session.json`
//! with its port and bearer token. This module finds and reads that file, talks JSON-RPC over HTTP through a
//! [`ComfyTransport`] and keeps the activity feed. Nothing here starts or bundles Drift. The token only ever
//! reaches an `authorization` header. A dead or odd editor is a refusal value, never "ok".

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fmt;

use lucid_policy::creator_registry::CreatorEndpointDef;
use serde::Serialize;
use serde_json::{Value, json};
use url::Url;

use crate::comfy_stream::sniff_mime;
use crate::creator_image::{
    ArtifactKind, ComfyBody, ComfyMethod, ComfyRequest, ComfyResponse, ComfyTransport,
    MAX_JSON_BYTES, may_contact,
};
use crate::jsutil::{js_num_string, js_trim, parse_json, prefix_utf16, read_json, slice_utf16};
use lucid_base::json;

// ── session discovery ────────────────────────────────────────────────────────

/// A live agent-access session. `Debug` shows no address and no token.
#[derive(Clone, PartialEq, Eq)]
pub struct DriftSession {
    /// The port.
    pub port: u16,
    /// The MCP URL.
    pub url: String,
    /// The bearer token.
    pub token: String,
    /// Drift's process.
    pub pid: u64,
}

impl fmt::Debug for DriftSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DriftSession")
            .field("port", &self.port)
            .field("pid", &self.pid)
            .finish_non_exhaustive()
    }
}

/// A variable's value. Windows names variables without case.
fn env_var<'a>(env: &'a [(OsString, OsString)], key: &str) -> &'a str {
    env.iter()
        .find(|(name, _)| {
            if cfg!(windows) {
                name.eq_ignore_ascii_case(key)
            } else {
                name == key
            }
        })
        .and_then(|(_, value)| value.to_str())
        .unwrap_or("")
}

/// Where Drift writes `mcp-session.json`: `$DRIFT_MCP_SESSION_PATH` wins, else its runtime folder under
/// `home` (Windows, macOS) or `$XDG_RUNTIME_DIR` or `/tmp` (elsewhere). `platform` is node's name.
pub fn drift_session_path(env: &[(OsString, OsString)], platform: &str, home: &str) -> String {
    let explicit = js_trim(env_var(env, "DRIFT_MCP_SESSION_PATH"));
    if !explicit.is_empty() {
        return explicit.to_string();
    }
    let base = home.trim_end_matches(['\\', '/']);
    match platform {
        "win32" => format!("{base}/drift/mcp-session.json"),
        "darwin" => format!("{base}/Library/Application Support/drift/mcp-session.json"),
        _ => {
            let runtime = js_trim(env_var(env, "XDG_RUNTIME_DIR")).trim_end_matches('/');
            let runtime = if runtime.is_empty() { "/tmp" } else { runtime };
            format!("{runtime}/drift/mcp-session.json")
        }
    }
}

/// A positive whole number no larger than `max`.
fn whole(value: &Value, max: f64) -> Option<u64> {
    let n = value.as_f64()?;
    if !(n.fract() == 0.0 && n > 0.0 && n <= max) {
        return None;
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole number in range"
    )]
    let whole = n as u64;
    Some(whole)
}

/// Read `mcp-session.json`. `None` for anything incomplete (a half-written file is no session) and for an
/// address that is not loopback `http`: such a file is not Drift's.
pub fn parse_drift_session(text: &str) -> Option<DriftSession> {
    /// 2^53, past which a JSON number is not a whole number any more.
    const MAX_PID: f64 = 9_007_199_254_740_992.0;
    let raw = parse_json(text.as_bytes())?;
    let port = u16::try_from(whole(&raw["port"], 65_535.0)?).ok()?;
    let token = js_trim(raw["token"].as_str()?);
    let pid = whole(&raw["pid"], MAX_PID)?;
    let url = match raw["url"].as_str().map(js_trim) {
        Some(url) if !url.is_empty() => url.to_string(),
        _ => format!("http://127.0.0.1:{port}/mcp"),
    };
    let parsed = Url::parse(&url).ok()?;
    let loopback = matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if token.is_empty() || parsed.scheme() != "http" || !loopback || !may_contact(&url) {
        return None;
    }
    Some(DriftSession {
        port,
        url,
        token: token.to_string(),
        pid,
    })
}

/// Where a stock install puts Drift, so a missing session can still say "installed, agent access off".
pub fn default_drift_exe_paths(platform: &str, env: &[(OsString, OsString)]) -> Vec<String> {
    let strings = |list: &[&str]| list.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    match platform {
        "win32" => {
            let mut out = strings(&["C:\\Program Files\\Drift\\drift.exe"]);
            let local = js_trim(env_var(env, "LOCALAPPDATA")).trim_end_matches(['\\', '/']);
            if !local.is_empty() {
                out.push(format!("{local}\\Programs\\Drift\\drift.exe"));
            }
            out
        }
        "darwin" => strings(&["/Applications/Drift.app/Contents/MacOS/Drift"]),
        _ => {
            let mut out = strings(&[
                "/usr/bin/drift",
                "/usr/local/bin/drift",
                "/var/lib/flatpak/exports/bin/org.cutwire.Drift",
            ]);
            let home = js_trim(env_var(env, "HOME")).trim_end_matches('/');
            if !home.is_empty() {
                out.push(format!(
                    "{home}/.local/share/flatpak/exports/bin/org.cutwire.Drift"
                ));
            }
            out
        }
    }
}

/// The id of the declaration a session stands for.
pub const DRIFT_SESSION_ENDPOINT_ID: &str = "drift-session";

/// The session as a Creator declaration, so the gate and the registry treat it like any endpoint. Loopback,
/// and never the token.
pub fn drift_session_endpoint_def(session: &DriftSession) -> CreatorEndpointDef {
    CreatorEndpointDef {
        id: DRIFT_SESSION_ENDPOINT_ID.to_string(),
        provider_id: "drift".to_string(),
        label: "Drift (Agent access session)".to_string(),
        base_url: Some(format!("http://127.0.0.1:{}", session.port)),
        zone: "local".to_string(),
        enabled: true,
        ..CreatorEndpointDef::default()
    }
}

/// What the engine read from the session file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriftSessionState {
    /// The file.
    pub path: String,
    /// The session, when the file held one.
    pub session: Option<DriftSession>,
    /// Why not.
    pub error: String,
}

/// The `session` block of the status reply: it has no field a token could be in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DriftSessionStatus {
    /// The file.
    pub path: String,
    /// A session was read.
    pub present: bool,
    /// Its port, or 0.
    pub port: u16,
    /// Its process, or 0.
    pub pid: u64,
    /// Why not.
    pub error: String,
}

/// Build the status block.
pub fn drift_session_status(state: &DriftSessionState) -> DriftSessionStatus {
    let session = state.session.as_ref();
    DriftSessionStatus {
        path: state.path.clone(),
        present: session.is_some(),
        port: session.map_or(0, |s| s.port),
        pid: session.map_or(0, |s| s.pid),
        error: state.error.clone(),
    }
}

// ── the JSON-RPC client ──────────────────────────────────────────────────────

/// An image block of a tool result. `Debug` shows the size only.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriftImage {
    /// Its media type.
    pub mime_type: String,
    /// Base64.
    pub data: String,
}

impl fmt::Debug for DriftImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DriftImage")
            .field("data_bytes", &self.data.len())
            .finish_non_exhaustive()
    }
}

/// What a tool call gave. `Debug` shows no content.
#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriftToolResult {
    /// Not an error.
    pub ok: bool,
    /// Drift's flag, a `{ok:false}` payload, or no result at all.
    pub is_error: bool,
    /// The text blocks.
    pub text: String,
    /// The text read as JSON, else null.
    pub payload: Value,
    /// The image blocks.
    pub images: Vec<DriftImage>,
    /// Why, on an error.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The HTTP status of a failed request, 0 for no answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
}

impl fmt::Debug for DriftToolResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DriftToolResult")
            .field("ok", &self.ok)
            .field("text_bytes", &self.text.len())
            .field("images", &self.images.len())
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

impl DriftToolResult {
    fn failed(error: String, status: Option<u16>) -> Self {
        Self {
            ok: false,
            is_error: true,
            text: String::new(),
            payload: Value::Null,
            images: Vec::new(),
            error: Some(error),
            status,
        }
    }
}

/// What `initialize` learned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DriftInit {
    /// Drift's version.
    pub version: String,
    /// Drift's instructions to an agent: untrusted text.
    pub instructions: String,
}

/// Why a request failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DriftRpcError {
    /// One line.
    pub error: String,
    /// The HTTP status, 0 for no answer.
    pub status: u16,
}

/// The answer to `GET /health`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DriftHealth {
    /// Drift said it is up.
    pub ok: bool,
    /// The HTTP status, 0 for no answer.
    pub status: u16,
}

const DEFAULT_TIMEOUT_MS: u64 = 30_000;
const HEALTH_TIMEOUT_MS: u64 = 8_000;
const INIT_TIMEOUT_MS: u64 = 10_000;
/// The longest text kept from one tool result, in UTF-16 units.
const MAX_TEXT_UNITS: usize = 4 * 1024 * 1024;
const MAX_INSTRUCTION_UNITS: usize = 20_000;

/// A remote string as part of an error line.
fn bounded(value: &Value) -> String {
    let Some(text) = value.as_str() else {
        return String::new();
    };
    let text: String = text
        .chars()
        .map(|c| if c < ' ' || c == '\u{7f}' { ' ' } else { c })
        .collect();
    slice_utf16(js_trim(&text), 200)
}

/// JSON-RPC 2.0 over `POST /mcp`. `Debug` hides the address and the token.
pub struct DriftClient {
    base: String,
    token: String,
    timeout_ms: u64,
    seq: u64,
}

impl fmt::Debug for DriftClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DriftClient")
            .field("timeout_ms", &self.timeout_ms)
            .finish_non_exhaustive()
    }
}

impl DriftClient {
    /// A client for `base_url`. `None` is a 30 s timeout.
    pub fn new(base_url: &str, token: &str, timeout_ms: Option<u64>) -> Self {
        Self {
            base: base_url.trim_end_matches('/').to_string(),
            token: token.to_string(),
            timeout_ms: timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS),
            seq: 0,
        }
    }

    /// The base URL without trailing slashes.
    pub fn base_url(&self) -> &str {
        &self.base
    }

    /// One request, or `None` when nothing came back or the address may not be contacted.
    fn send(
        transport: &mut impl ComfyTransport,
        method: ComfyMethod,
        url: &str,
        headers: Vec<(String, String)>,
        body: ComfyBody<'_>,
        timeout_ms: u64,
    ) -> Option<ComfyResponse> {
        if !may_contact(url) {
            return None;
        }
        let request = ComfyRequest {
            method,
            url,
            headers,
            body,
            timeout_ms,
            max_bytes: MAX_JSON_BYTES,
        };
        transport
            .send(&request)
            .ok()
            .filter(|r| r.body.len() <= MAX_JSON_BYTES)
    }

    /// `GET /health`, without the token.
    pub fn health(&self, transport: &mut impl ComfyTransport) -> DriftHealth {
        let url = format!("{}/health", self.base);
        let timeout = self.timeout_ms.min(HEALTH_TIMEOUT_MS);
        let reply = Self::send(
            transport,
            ComfyMethod::Get,
            &url,
            Vec::new(),
            ComfyBody::None,
            timeout,
        );
        reply.map_or(
            DriftHealth {
                ok: false,
                status: 0,
            },
            |r| {
                let said_ok = parse_json(&r.body).is_some_and(|b| b["ok"] == true);
                DriftHealth {
                    ok: (200..300).contains(&r.status) && said_ok,
                    status: r.status,
                }
            },
        )
    }

    fn rpc(
        &mut self,
        transport: &mut impl ComfyTransport,
        method: &str,
        params: &Value,
        timeout_ms: u64,
    ) -> Result<(Value, u16), DriftRpcError> {
        self.seq += 1;
        let body = json!({"jsonrpc": "2.0", "id": self.seq, "method": method, "params": params})
            .to_string();
        let headers = [
            ("content-type", "application/json".to_string()),
            ("accept", "application/json".to_string()),
            ("authorization", format!("Bearer {}", self.token)),
        ];
        let reply = Self::send(
            transport,
            ComfyMethod::Post,
            &format!("{}/mcp", self.base),
            headers.map(|(k, v)| (k.to_string(), v)).into(),
            ComfyBody::Json(&body),
            timeout_ms,
        );
        let Some(reply) = reply else {
            return Err(DriftRpcError {
                error: "Drift did not answer. In Drift: Settings -> Agent access -> On (the session file may be stale if Drift was closed).".to_string(),
                status: 0,
            });
        };
        let status = reply.status;
        let fail = |error: String| Err(DriftRpcError { error, status });
        if matches!(status, 401 | 403) {
            return fail("unauthorized".to_string());
        }
        let body = parse_json(&reply.body).unwrap_or(Value::Null);
        if !(200..300).contains(&status) {
            let remote = bounded(&body["error"]);
            return fail(if remote.is_empty() {
                format!("Drift answered {status}.")
            } else {
                format!("Drift answered {status}: {remote}")
            });
        }
        let error = &body["error"];
        if !error.is_null() {
            let message = [bounded(&error["message"]), bounded(error)]
                .into_iter()
                .find(|m| !m.is_empty())
                .unwrap_or_else(|| "rpc error".to_string());
            let code = error["code"]
                .as_f64()
                .map_or_else(String::new, |c| format!(" ({})", js_num_string(c)));
            return fail(format!("Drift rejected {method}{code}: {message}"));
        }
        // Stricter than the original: a 2xx without a result is not an answer.
        match body.get("result") {
            Some(result) => Ok((result.clone(), status)),
            None => fail("Drift answered with something that is not a JSON-RPC reply.".to_string()),
        }
    }

    /// `initialize`: proves the token and names the Drift version.
    ///
    /// # Errors
    ///
    /// No answer, a refused token or a JSON-RPC error.
    pub fn initialize(
        &mut self,
        transport: &mut impl ComfyTransport,
    ) -> Result<DriftInit, DriftRpcError> {
        let params = json!({
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": {"name": "lucid-creator", "version": "1"},
        });
        let timeout = self.timeout_ms.min(INIT_TIMEOUT_MS);
        let (result, _) = self.rpc(transport, "initialize", &params, timeout)?;
        Ok(DriftInit {
            version: bounded(&result["serverInfo"]["version"]),
            instructions: slice_utf16(
                result["instructions"].as_str().unwrap_or(""),
                MAX_INSTRUCTION_UNITS,
            ),
        })
    }

    /// `tools/call`. `args` is the tool's argument object.
    pub fn call(
        &mut self,
        transport: &mut impl ComfyTransport,
        tool: &str,
        args: &Value,
        timeout_ms: Option<u64>,
    ) -> DriftToolResult {
        let name = js_trim(tool);
        if name.is_empty() {
            return DriftToolResult::failed("A tool name is required.".to_string(), None);
        }
        let params = json!({"name": name, "arguments": args});
        let timeout = timeout_ms.unwrap_or(self.timeout_ms);
        let result = match self.rpc(transport, "tools/call", &params, timeout) {
            Ok((result, _)) => result,
            Err(e) => return DriftToolResult::failed(e.error, Some(e.status)),
        };
        let mut texts = Vec::new();
        let mut images = Vec::new();
        for block in result["content"].as_array().into_iter().flatten() {
            match (
                block["type"].as_str(),
                block["text"].as_str(),
                block["data"].as_str(),
            ) {
                (Some("text"), Some(text), _) => texts.push(text),
                (Some("image"), _, Some(data)) => images.push(DriftImage {
                    mime_type: block["mimeType"]
                        .as_str()
                        .unwrap_or("image/png")
                        .to_string(),
                    data: data.to_string(),
                }),
                _ => {}
            }
        }
        let mut text = texts.join("\n");
        // Stricter than the original: the flags are read from the whole text, the result keeps its start.
        // Text that is not JSON carries no payload. JSON that cannot be held may say the call failed.
        let (payload, unreadable) = match read_json(text.as_bytes()) {
            Ok(payload) => (payload, false),
            Err(error) => (Value::Null, matches!(error, json::Error::Unheld(_))),
        };
        let is_error = unreadable || result["isError"] == true || payload["ok"] == false;
        let error = is_error.then(|| {
            if unreadable {
                return format!("{name} returned a result that cannot be read.");
            }
            let (code, detail) = (bounded(&payload["error"]), bounded(&payload["detail"]));
            match (code.is_empty(), detail.is_empty()) {
                (true, _) => format!("{name} reported an error."),
                (false, true) => format!("{name}: {code}"),
                (false, false) => format!("{name}: {code} ({detail})"),
            }
        });
        text.truncate(prefix_utf16(&text, MAX_TEXT_UNITS).len());
        DriftToolResult {
            ok: !is_error,
            is_error,
            text,
            payload,
            images,
            error,
            status: None,
        }
    }
}

// ── the collaboration feed ───────────────────────────────────────────────────

/// Who made a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum DriftActivitySource {
    /// The agent.
    Agent,
    /// The user.
    Ui,
}

/// One call, before it has a number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DriftActivity {
    /// Epoch ms.
    pub at: i64,
    /// Who.
    pub source: DriftActivitySource,
    /// The tool.
    pub tool: String,
    /// It worked.
    pub ok: bool,
    /// One line.
    pub summary: String,
    /// It can be undone.
    pub undoable: bool,
    /// Drift's revision after it.
    pub revision: Option<i64>,
}

/// One numbered call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DriftActivityEntry {
    /// Counts up from 1.
    pub seq: u64,
    /// The call.
    #[serde(flatten)]
    pub entry: DriftActivity,
}

const RING_SIZE: usize = 200;

/// The last 200 calls, agent's and user's, in memory.
#[derive(Debug, Clone, Default)]
pub struct DriftActivityLog {
    entries: VecDeque<DriftActivityEntry>,
    seq: u64,
}

impl DriftActivityLog {
    /// Add a call and give it its number.
    pub fn push(&mut self, entry: DriftActivity) -> DriftActivityEntry {
        self.seq += 1;
        let entry = DriftActivityEntry {
            seq: self.seq,
            entry,
        };
        if self.entries.len() == RING_SIZE {
            self.entries.pop_front();
        }
        self.entries.push_back(entry.clone());
        entry
    }

    /// Entries after `seq`, oldest first, for a poll. A `seq` that is not finite is 0.
    pub fn since(&self, seq: f64) -> Vec<DriftActivityEntry> {
        let floor = if seq.is_finite() { seq } else { 0.0 };
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "a call counter stays far below 2^53"
        )]
        let after = self.entries.iter().filter(|e| e.seq as f64 > floor);
        after.cloned().collect()
    }

    /// The newest `limit` entries, newest first. As in TS, 0 gives all of them.
    pub fn latest(&self, limit: usize) -> Vec<DriftActivityEntry> {
        let n = if limit == 0 { RING_SIZE } else { limit };
        self.entries.iter().rev().take(n).cloned().collect()
    }
}

// ── library import ───────────────────────────────────────────────────────────

/// Check a finished export before it goes into the library. The magic bytes decide, never the extension.
///
/// # Errors
///
/// No path, a relative one, an empty file or bytes that are not MP4, `WebM` or GIF.
pub fn plan_drift_library_import(
    path: &str,
    bytes: &[u8],
) -> Result<(ArtifactKind, &'static str), String> {
    let p = js_trim(path);
    if p.is_empty() {
        return Err("A path is required.".to_string());
    }
    let b = p.as_bytes();
    let drive =
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/');
    if !(drive || p.starts_with("\\\\") || p.starts_with('/')) {
        return Err("The export path must be absolute.".to_string());
    }
    if bytes.is_empty() {
        return Err(format!(
            "{p} is empty: the export has not finished writing."
        ));
    }
    match sniff_mime(bytes) {
        Some(mime @ ("video/mp4" | "video/webm")) => Ok((ArtifactKind::Video, mime)),
        Some(mime @ "image/gif") => Ok((ArtifactKind::Gif, mime)),
        other => {
            let reads_as = other.map_or_else(String::new, |m| format!(" (it reads as {m})"));
            Err(format!(
                "{p} is not an MP4, WebM, or GIF by its bytes{reads_as}."
            ))
        }
    }
}
