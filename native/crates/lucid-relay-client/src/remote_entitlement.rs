// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/remote_entitlement.ts` (P-REMOTE.6, ADR-0227): the client side of the
//! "not entitled, subscribe" path.
//!
//! The relay is the gate (`relay_auth`). Nothing here admits anyone: claims are read unverified to drive the
//! interface, and every malformed or failed answer reads as no entitlement and no checkout URL.

use lucid_policy::json::Value as Js;
use serde_json::json;

use crate::support::{Fetch, HttpRequest, atob};

/// The entitlement id of the hosted Remote Access subscription.
pub const REMOTE_ACCESS_ID: &str = "remote-access";
/// The close reason the relay client shows for a 4403 (`collab/relay_client.ts`, not ported).
pub const RELAY_NOT_ENTITLED_REASON: &str = "signed in but not entitled to remote access";
/// How long a checkout request may take.
pub const CHECKOUT_TIMEOUT_MS: u64 = 30_000;
/// Longest checkout reply that is read, in bytes.
pub const CHECKOUT_REPLY_MAX_BYTES: usize = 64 * 1024;

/// The claims of an ID token that decide remote admission, as found: the token is untrusted. `Debug`
/// prints only whether `premium` and `admin` are strictly `true`.
#[derive(Clone, Default, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct RemoteClaims {
    /// The paid claim.
    pub premium: Option<Js>,
    /// The admin claim, which implies premium.
    pub admin: Option<Js>,
    /// The signed-in address.
    pub email: Option<Js>,
    /// Expiry, epoch seconds.
    pub exp: Option<Js>,
}

impl std::fmt::Debug for RemoteClaims {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteClaims")
            .field("premium", &(self.premium == Some(Js::Bool(true))))
            .field("admin", &(self.admin == Some(Js::Bool(true))))
            .finish_non_exhaustive()
    }
}

/// Decode an ID token's payload without verifying it. `None` for a missing or malformed token, or a
/// payload that is not an object.
#[must_use]
pub fn decode_claims(id_token: Option<&str>) -> Option<RemoteClaims> {
    let mut parts = id_token?.split('.');
    let (_, payload, _) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || payload.is_empty() {
        return None;
    }
    let mut b64 = payload.replace('-', "+").replace('_', "/");
    for _ in 0..(4 - b64.len() % 4) % 4 {
        b64.push('=');
    }
    // `atob` yields one character per byte.
    let text: String = atob(&b64)?.into_iter().map(char::from).collect();
    let value = Js::parse(&text).ok()?;
    // An array is an object to the TS and carries none of the claims.
    if !matches!(value, Js::Object(_) | Js::Array(_)) {
        return None;
    }
    Some(RemoteClaims {
        premium: value.get("premium").cloned(),
        admin: value.get("admin").cloned(),
        email: value.get("email").cloned(),
        exp: value.get("exp").cloned(),
    })
}

/// True only for a boolean `true` premium or admin claim, as the relay decides it.
#[must_use]
pub fn has_remote_access(claims: Option<&RemoteClaims>) -> bool {
    claims.is_some_and(|c| c.admin == Some(Js::Bool(true)) || c.premium == Some(Js::Bool(true)))
}

/// Whether this token already carries the entitlement (after checkout and a token refresh).
#[must_use]
pub fn entitlement_active(id_token: Option<&str>) -> bool {
    has_remote_access(decode_claims(id_token).as_ref())
}

/// Whether a guest view ended because the relay refused the token for lack of entitlement.
#[must_use]
pub fn is_entitlement_denied(phase: &str, note: Option<&str>) -> bool {
    phase == "ended" && note == Some(RELAY_NOT_ENTITLED_REASON)
}

/// Whether the user is signed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "signed in or not")]
pub enum Account {
    /// No session.
    SignedOut,
    /// A session.
    SignedIn,
}

/// What the relay last said about this account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "refused for entitlement or not")]
pub enum Admission {
    /// No entitlement refusal (yet).
    NotDenied,
    /// A 4403 close.
    Denied,
}

/// The state of the phone's entry flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum RemoteGate {
    /// Ask the user to sign in.
    Signin,
    /// Try the relay.
    Connect,
    /// Offer the subscription.
    Subscribe,
}

/// The entry decision. The client does not pre-check claims: a self-hosted relay may admit by email
/// allowlist, so it connects and lets a 4403 lead to `Subscribe`.
#[must_use]
pub fn remote_gate(account: Account, admission: Admission) -> RemoteGate {
    match (account, admission) {
        (Account::SignedOut, _) => RemoteGate::Signin,
        (Account::SignedIn, Admission::Denied) => RemoteGate::Subscribe,
        (Account::SignedIn, Admission::NotDenied) => RemoteGate::Connect,
    }
}

/// An `https://` URL (scheme in any case) with a host, without whitespace or control characters.
fn is_https(url: &str) -> bool {
    url.split_at_checked("https://".len())
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("https://"))
        .and_then(|(_, rest)| rest.chars().next())
        .is_some_and(|first| !matches!(first, '/' | '\\' | '?' | '#' | ':' | '@'))
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Ask the entitlement backend for a hosted checkout URL (a Firebase callable). `None` without a token of
/// printable ASCII or an `https://` base URL (no request is made), on a transport failure, a non-2xx status,
/// a reply over [`CHECKOUT_REPLY_MAX_BYTES`] or with an `error` member, or without an `https://` url.
#[must_use]
pub fn create_remote_checkout(
    fetch: &dyn Fetch,
    functions_base_url: &str,
    token: Option<&str>,
    pack_id: &str,
) -> Option<String> {
    let token = token.filter(|t| !t.is_empty() && t.bytes().all(|b| matches!(b, b' '..=b'~')))?;
    if !is_https(functions_base_url) {
        return None;
    }
    let base = functions_base_url
        .strip_suffix('/')
        .unwrap_or(functions_base_url);
    let res = fetch
        .fetch(&HttpRequest {
            method: "POST".into(),
            url: format!("{base}/createCheckout"),
            headers: vec![
                ("content-type".into(), "application/json".into()),
                ("authorization".into(), format!("Bearer {token}")),
            ],
            body: Some(json!({ "data": { "packId": pack_id } }).to_string()),
            timeout_ms: Some(CHECKOUT_TIMEOUT_MS),
            max_body_bytes: Some(CHECKOUT_REPLY_MAX_BYTES),
        })
        .ok()?;
    if !res.ok() || res.body.len() > CHECKOUT_REPLY_MAX_BYTES {
        return None;
    }
    // `Response.json()` drops a byte order mark.
    let body = res.body.strip_prefix('\u{feff}').unwrap_or(&res.body);
    let reply = Js::parse(body).ok()?;
    if reply.get("error").is_some() {
        return None;
    }
    let url = reply.get("result")?.get("url")?.as_str()?;
    is_https(url).then(|| url.to_owned())
}
