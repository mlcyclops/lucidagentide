// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `market`: the store sign-in and the world receipts in the engine vault, the routes of
//! `desktop/market_auth_routes.ts` over [`lucid_vault::market_auth_store`]. The vault has a lock of its own between
//! programs. Renewing the sign-in asks Google over HTTPS with this program's client ([`crate::netstat::system_web`]).

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use http_body_util::{BodyExt as _, Full, Limited};
use hyper::body::Bytes;
use hyper::header::{ACCEPT, CONTENT_TYPE, USER_AGENT};
use hyper::{Request, StatusCode};
use lucid_updater::Web;
use lucid_vault::engine_vault::VaultState;
use lucid_vault::market_auth_store::{MarketAuthStore, ReceiptPatch};
use lucid_vault::market_token::{
    AuthView, FetchError, FetchRequest, FetchResponse, REFRESH_SKEW_MS, RENEW_TIMEOUT_MS,
    RenewOptions, RenewStatus, parse_token_record,
};
use lucid_vault::vault_store::VaultStore;
use serde_json::{Map, Value, json};
use tokio::runtime::Handle;
use tokio::time::timeout;

use crate::local::{Asked, Local, Outcome, number};
use crate::log::log;
use crate::netstat::system_web;

/// The longest body, in UTF-16 units.
const MAX_BODY: usize = 64 * 1024;
/// The longest answer read from Google.
const MAX_ANSWER: usize = 64 * 1024;
/// The widest renewal window a caller may ask for: an ID token's whole life.
const MAX_SKEW_MS: f64 = 3_600_000.0;

/// Sends a renewal's request and gives Google's answer: `fetch` in `desktop/market_token.ts`.
pub type Transport = Box<dyn Fn(&FetchRequest) -> Result<FetchResponse, FetchError> + Send + Sync>;

/// The POST of `request` through `web`, given up after [`RENEW_TIMEOUT_MS`]. Call it from a blocking thread of a tokio
/// runtime.
///
/// # Errors
///
/// [`FetchError`] when no whole answer came in time.
pub fn post(web: &Web, request: &FetchRequest) -> Result<FetchResponse, FetchError> {
    let sent = Request::post(&request.url)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(USER_AGENT, "LUCID")
        .header(ACCEPT, "*/*")
        .body(Full::new(Bytes::from(request.body.clone())))
        .map_err(|_| FetchError)?;
    let channel = web.channel(sent.uri());
    let answer = async {
        let answer = channel.send(sent).await.map_err(|_| FetchError)?;
        let status = answer.status().as_u16();
        let body = Limited::new(answer.into_body(), MAX_ANSWER)
            .collect()
            .await
            .map_err(|_| FetchError)?
            .to_bytes();
        Ok(FetchResponse {
            status,
            body: String::from_utf8_lossy(&body).into_owned(),
        })
    };
    Handle::current()
        .block_on(async { timeout(Duration::from_millis(RENEW_TIMEOUT_MS), answer).await })
        .map_err(|_| FetchError)?
}

/// The store's sign-in and receipts.
pub struct Market {
    store: MarketAuthStore<Arc<VaultStore>>,
    /// The vault under `store`, to say whether it opens.
    vault: Arc<VaultStore>,
    transport: Transport,
}

impl fmt::Debug for Market {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Market").finish_non_exhaustive()
    }
}

/// `ok(data)`.
fn done(data: &Value) -> Outcome {
    Outcome::json(&json!({ "ok": true, "data": data }))
}

/// `fail(status, error)`: the words are fixed, and no reply names a value.
fn fail(status: StatusCode, error: &str) -> Outcome {
    Outcome::Unstored(
        status,
        json!({ "ok": false, "error": error }).to_string().into(),
    )
}

fn view(view: &AuthView) -> Value {
    let mut out = json!({ "idToken": view.id_token, "expiresAt": view.expires_at, "renewable": view.renewable });
    if let Some(email) = &view.email {
        out["email"] = email.as_str().into();
    }
    if let Some(token) = &view.drive_token {
        out["driveToken"] = token.as_str().into();
        out["driveExpiresAt"] = view.drive_expires_at.into();
    }
    out
}

/// `fail(500, error)` for a vault that refused; why goes to the log, and a vault error names no value.
fn kept_not(error: &str, cause: &std::io::Error) -> Outcome {
    log(format_args!("{error}: {cause}"));
    fail(StatusCode::INTERNAL_SERVER_ERROR, error)
}

/// The body when it is a JSON object of a bounded size.
fn object(body: &[u8]) -> Option<Map<String, Value>> {
    // `req.text()` replaces what is not UTF-8 and drops a byte order mark.
    let text = String::from_utf8_lossy(body);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    if text.encode_utf16().count() > MAX_BODY {
        return None;
    }
    serde_json::from_str(text).ok()
}

impl Market {
    /// The vault is opened at the first request that needs it.
    #[must_use]
    pub fn new(vault: impl Into<Arc<VaultStore>>) -> Self {
        let vault = vault.into();
        Self {
            store: MarketAuthStore::new(Arc::clone(&vault)),
            vault,
            transport: Box::new(|request| post(system_web().ok_or(FetchError)?, request)),
        }
    }

    /// The same with `transport` in place of the network.
    #[must_use]
    pub fn with_transport(mut self, transport: Transport) -> Self {
        self.transport = transport;
        self
    }

    fn renew(&self, body: &Map<String, Value>) -> Outcome {
        let api_key = body
            .get("apiKey")
            .and_then(Value::as_str)
            .filter(|k| k.encode_utf16().count() <= 200)
            .unwrap_or_default()
            .to_owned();
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "clamped to an hour"
        )]
        let skew_ms = body
            .get("skewMs")
            .and_then(Value::as_f64)
            .map_or(REFRESH_SKEW_MS, |ms| ms.clamp(0.0, MAX_SKEW_MS) as i64);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        let options = RenewOptions {
            api_key,
            now,
            skew_ms: Some(skew_ms),
            force: body.get("force") == Some(&Value::Bool(true)),
        };
        let reply = self
            .store
            .renew_market_auth(&options, &mut |request| (self.transport)(request));
        let status = match reply.status {
            RenewStatus::Ok => "ok",
            RenewStatus::SignedOut => "signed-out",
            RenewStatus::Unavailable => "unavailable",
        };
        done(&json!({ "status": status, "view": reply.view.as_ref().map(view) }))
    }

    /// The answer to a write of the sign-in or the receipts that failed. On a key store that does not open
    /// nothing was changed, and the answer says so.
    fn not_written(&self, error: &str, cause: &std::io::Error) -> Outcome {
        if self.vault.status().state == VaultState::Ok {
            kept_not(error, cause)
        } else {
            kept_not(
                "the key store could not be opened, so nothing was changed",
                cause,
            )
        }
    }

    fn sign_in(&self, body: &Map<String, Value>) -> Outcome {
        let Some(record) = body.get("record").and_then(parse_token_record) else {
            return fail(StatusCode::BAD_REQUEST, "not a sign-in record");
        };
        if let Err(e) = self.store.set_market_auth(&record) {
            return self.not_written("the engine vault did not keep the sign-in", &e);
        }
        let mut data = json!({
            "signedIn": true,
            "expiresAt": record.expires_at,
            "renewable": record.refresh_token.as_deref().is_some_and(|t| !t.is_empty()),
        });
        if let Some(email) = record.email.filter(|e| !e.is_empty()) {
            data["email"] = email.into();
        }
        done(&data)
    }

    fn receipts(&self) -> Outcome {
        let receipts: Map<String, Value> = self
            .store
            .read_receipts()
            .into_iter()
            .map(|(id, at)| (id, number(at)))
            .collect();
        done(&json!({ "receipts": receipts }))
    }

    fn change_receipts(&self, mut body: Map<String, Value>) -> Outcome {
        let set = match body.remove("set") {
            Some(Value::Object(set)) => Some(set),
            _ => None,
        };
        let drop = match body.remove("drop") {
            Some(Value::Array(drop)) => Some(drop),
            _ => None,
        };
        if set.is_none() && drop.is_none() {
            return fail(StatusCode::BAD_REQUEST, "nothing to change");
        }
        let patch = ReceiptPatch {
            set: set.unwrap_or_default(),
            drop: drop.unwrap_or_default(),
        };
        self.store.write_receipts(&patch).map_or_else(
            |e| self.not_written("the engine vault did not keep the receipts", &e),
            |count| done(&json!({ "count": count })),
        )
    }
}

impl Local for Market {
    fn group(&self) -> &'static str {
        "market"
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        match (asked.method, asked.path) {
            ("GET", "/api/market/auth") => {
                let held = self.store.market_auth_view();
                done(&json!({ "view": held.as_ref().map(view) }))
            }
            ("GET", "/api/market/receipts") => self.receipts(),
            ("POST", path) => {
                let Some(body) = object(body) else {
                    return fail(StatusCode::BAD_REQUEST, "a JSON body is required");
                };
                match path {
                    "/api/market/auth" => self.sign_in(&body),
                    "/api/market/auth/renew" => self.renew(&body),
                    "/api/market/auth/clear" => self.store.clear_market_auth().map_or_else(
                        |e| kept_not("the engine vault could not be read", &e),
                        |()| done(&json!({ "signedIn": false })),
                    ),
                    _ => self.change_receipts(body),
                }
            }
            _ => fail(StatusCode::METHOD_NOT_ALLOWED, "method not allowed"),
        }
    }
}
