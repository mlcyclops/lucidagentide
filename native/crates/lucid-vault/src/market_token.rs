// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The LUCID store sign-in record and its silent renewal (port of `market_token.ts`).
//!
//! Only `RenewResult::SignedOut` signs anyone out; offline, 5xx and missing-key outcomes keep the record.
//! Time fields are `i64` ms since epoch (TS used JS floats; fractional ms are truncated).

use std::fmt::Write as _;

use serde_json::Value;

use crate::js_trim;

/// The stored sign-in record.
#[derive(Clone, PartialEq, Eq)]
pub struct TokenRecord {
    /// Firebase ID token.
    pub id_token: String,
    /// Account email.
    pub email: Option<String>,
    /// ID token expiry (ms since epoch).
    pub expires_at: i64,
    /// Refresh token (never shown to the renderer).
    pub refresh_token: Option<String>,
    /// Drive token.
    pub drive_token: Option<String>,
    /// Drive token expiry (ms since epoch).
    pub drive_expires_at: Option<i64>,
}

impl std::fmt::Debug for TokenRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenRecord")
            .field("email", &self.email)
            .field("expires_at", &self.expires_at)
            .field("has_refresh_token", &self.refresh_token.is_some())
            .field("has_drive_token", &self.drive_token.is_some())
            .finish_non_exhaustive()
    }
}

/// What the renderer holds: the record without its refresh token.
#[derive(Clone, PartialEq, Eq)]
pub struct AuthView {
    /// Firebase ID token.
    pub id_token: String,
    /// Account email.
    pub email: Option<String>,
    /// ID token expiry (ms since epoch).
    pub expires_at: i64,
    /// A refresh token exists.
    pub renewable: bool,
    /// Drive token.
    pub drive_token: Option<String>,
    /// Drive token expiry (ms since epoch).
    pub drive_expires_at: Option<i64>,
}

impl std::fmt::Debug for AuthView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthView")
            .field("email", &self.email)
            .field("expires_at", &self.expires_at)
            .field("renewable", &self.renewable)
            .finish_non_exhaustive()
    }
}

/// Renewal outcome as a custody reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring a fixed TS string union"
)]
pub enum RenewStatus {
    /// ID token is live.
    Ok,
    /// The sign-in is over.
    SignedOut,
    /// Could not renew now; retry later.
    Unavailable,
}

/// A custody's answer to a renewal: the view after it (`None` when signed out).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenewReply {
    /// Outcome.
    pub status: RenewStatus,
    /// View after the renewal.
    pub view: Option<AuthView>,
}

/// Result of [`renew_record`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring a fixed TS string union"
)]
pub enum RenewResult {
    /// Live token (renewed when `changed`).
    Ok {
        /// The record to keep.
        rec: TokenRecord,
        /// The record differs from the input.
        changed: bool,
    },
    /// The sign-in is over.
    SignedOut,
    /// Keep the record, retry later.
    Unavailable {
        /// The record to keep.
        rec: TokenRecord,
    },
}

/// Renew when the ID token has less than this left (ms).
pub const REFRESH_SKEW_MS: i64 = 5 * 60_000;
/// The TS transport aborted after this many ms; the injected transport owns the timeout.
pub const RENEW_TIMEOUT_MS: u64 = 8_000;
const MAX_TOKEN: usize = 8192;
const DEFINITIVE: [&str; 4] = [
    "INVALID_REFRESH_TOKEN",
    "TOKEN_EXPIRED",
    "USER_DISABLED",
    "USER_NOT_FOUND",
];

fn str_ok(v: Option<&Value>, max: usize) -> Option<&str> {
    match v {
        // JS length counts UTF-16 units.
        Some(Value::String(s)) if !s.is_empty() && s.encode_utf16().count() <= max => Some(s),
        _ => None,
    }
}

fn time_ok(v: Option<&Value>) -> Option<i64> {
    let f = v?.as_f64()?;
    (f.is_finite() && f > 0.0).then_some(crate::trunc_i64(f))
}

/// A stored or posted record checked field by field; `None` for anything else.
pub fn parse_token_record(v: &Value) -> Option<TokenRecord> {
    let o = v.as_object()?;
    let id_token = str_ok(o.get("idToken"), MAX_TOKEN)?;
    let expires_at = time_ok(o.get("expiresAt"))?;
    let email = o.get("email");
    if email.is_some() && str_ok(email, 320).is_none() {
        return None;
    }
    let refresh = o.get("refreshToken");
    if refresh.is_some() && str_ok(refresh, MAX_TOKEN).is_none() {
        return None;
    }
    let drive = str_ok(o.get("driveToken"), MAX_TOKEN).zip(time_ok(o.get("driveExpiresAt")));
    Some(TokenRecord {
        id_token: id_token.to_owned(),
        email: str_ok(email, 320).map(str::to_owned),
        expires_at,
        refresh_token: str_ok(refresh, MAX_TOKEN).map(str::to_owned),
        drive_token: drive.map(|(t, _)| t.to_owned()),
        drive_expires_at: drive.map(|(_, e)| e),
    })
}

/// The renderer's view of a record: never the refresh token.
pub fn view_of(rec: &TokenRecord) -> AuthView {
    AuthView {
        id_token: rec.id_token.clone(),
        email: rec.email.clone().filter(|e| !e.is_empty()),
        expires_at: rec.expires_at,
        renewable: rec.refresh_token.as_deref().is_some_and(|t| !t.is_empty()),
        // TS: `rec.driveToken ?` truthy spread; drive_expires_at rides along.
        drive_token: rec.drive_token.clone().filter(|t| !t.is_empty()),
        drive_expires_at: rec
            .drive_token
            .as_deref()
            .filter(|t| !t.is_empty())
            .and(rec.drive_expires_at),
    }
}

/// Options for [`renew_record`].
#[derive(Clone, Default)]
pub struct RenewOptions {
    /// Firebase API key; empty means "unavailable".
    pub api_key: String,
    /// Now, ms since epoch.
    pub now: i64,
    /// Skew override; `None` uses [`REFRESH_SKEW_MS`].
    pub skew_ms: Option<i64>,
    /// Renew even when outside the skew window.
    pub force: bool,
}

/// The POST the transport must send (`content-type: application/x-www-form-urlencoded`).
#[derive(Clone, PartialEq, Eq)]
pub struct FetchRequest {
    /// Full URL including the key.
    pub url: String,
    /// Form body.
    pub body: String,
}

/// The transport's reply. `Debug` prints the status and body length only: a 200 body carries tokens.
#[derive(Clone, PartialEq, Eq)]
pub struct FetchResponse {
    /// HTTP status.
    pub status: u16,
    /// Response body text.
    pub body: String,
}

/// The transport failed (offline, timeout); never a sign-out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FetchError;

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("token renewal request failed")
    }
}

impl std::error::Error for FetchError {}

/// JS `encodeURIComponent`.
fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            write!(out, "%{b:02X}").expect("writing to a String cannot fail");
        }
    }
    out
}

fn error_code(body: &str) -> String {
    let Ok(j) = serde_json::from_str::<Value>(body) else {
        return String::new();
    };
    let Some(m) = j
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
    else {
        return String::new();
    };
    js_trim(m)
        .split(|c: char| c == ':' || crate::is_js_space(c))
        .next()
        .unwrap_or("")
        .to_owned()
}

/// JS `Number(v)` for the shapes a JSON body can hold.
fn js_number(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::String(s)) => {
            let t = js_trim(s);
            match t {
                "" => 0.0,
                "Infinity" | "+Infinity" => f64::INFINITY,
                "-Infinity" => f64::NEG_INFINITY,
                _ if t
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b)) =>
                {
                    t.parse().unwrap_or(f64::NAN)
                }
                _ => f64::NAN,
            }
        }
        _ => f64::NAN,
    }
}

/// Renews `rec` when its ID token is within the skew of expiry (always with `force`) via the securetoken endpoint.
///
/// `fetch` is the injected synchronous transport and owns the [`RENEW_TIMEOUT_MS`] timeout.
pub fn renew_record(
    rec: &TokenRecord,
    o: &RenewOptions,
    fetch: &mut dyn FnMut(&FetchRequest) -> Result<FetchResponse, FetchError>,
) -> RenewResult {
    let skew = o.skew_ms.unwrap_or(REFRESH_SKEW_MS);
    let keep = || RenewResult::Ok {
        rec: rec.clone(),
        changed: false,
    };
    if !o.force && rec.expires_at.saturating_sub(skew) > o.now {
        return keep();
    }
    let Some(refresh) = rec.refresh_token.as_deref().filter(|t| !t.is_empty()) else {
        return if rec.expires_at > o.now {
            keep()
        } else {
            RenewResult::SignedOut
        };
    };
    let unavailable = || RenewResult::Unavailable { rec: rec.clone() };
    if o.api_key.is_empty() {
        return unavailable();
    }
    let req = FetchRequest {
        url: format!(
            "https://securetoken.googleapis.com/v1/token?key={}",
            encode_uri_component(&o.api_key)
        ),
        body: format!(
            "grant_type=refresh_token&refresh_token={}",
            encode_uri_component(refresh)
        ),
    };
    let Ok(res) = fetch(&req) else {
        return unavailable();
    };
    if !(200..=299).contains(&res.status) {
        return if res.status == 400 && DEFINITIVE.contains(&error_code(&res.body).as_str()) {
            RenewResult::SignedOut
        } else {
            unavailable()
        };
    }
    let Ok(data) = serde_json::from_str::<Value>(&res.body) else {
        return unavailable();
    };
    let Some(id_token) = str_ok(data.get("id_token"), MAX_TOKEN) else {
        return unavailable();
    };
    let n = js_number(data.get("expires_in"));
    let ttl_sec = if n > 0.0 { n } else { 3600.0 };
    let rolled = str_ok(data.get("refresh_token"), MAX_TOKEN);
    let next = TokenRecord {
        id_token: id_token.to_owned(),
        expires_at: o.now.saturating_add(crate::trunc_i64(ttl_sec * 1000.0)),
        refresh_token: Some(rolled.unwrap_or(refresh).to_owned()),
        ..rec.clone()
    };
    RenewResult::Ok {
        rec: next,
        changed: true,
    }
}

impl std::fmt::Debug for RenewOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenewOptions")
            .field("has_api_key", &!self.api_key.is_empty())
            .field("now", &self.now)
            .field("skew_ms", &self.skew_ms)
            .field("force", &self.force)
            .finish()
    }
}

impl std::fmt::Debug for FetchResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FetchResponse")
            .field("status", &self.status)
            .field("body_len", &self.body.len())
            .finish()
    }
}

impl std::fmt::Debug for FetchRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FetchRequest").finish_non_exhaustive()
    }
}
