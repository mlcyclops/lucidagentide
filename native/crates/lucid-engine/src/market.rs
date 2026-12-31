// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `market`: the store sign-in and the world receipts in the engine vault, the routes of
//! `desktop/market_auth_routes.ts` over [`lucid_vault::market_auth_store`]. The vault has a lock of its own between
//! programs. Renewing the sign-in is lent to the TypeScript engine: it asks Google over HTTPS.

use std::fmt;
use std::sync::Arc;

use hyper::StatusCode;
use lucid_vault::engine_vault::VaultState;
use lucid_vault::market_auth_store::{MarketAuthStore, ReceiptPatch};
use lucid_vault::market_token::{AuthView, parse_token_record};
use lucid_vault::vault_store::VaultStore;
use serde_json::{Map, Value, json};

use crate::local::{Asked, Local, Outcome, number};
use crate::log::log;

/// The longest body, in UTF-16 units.
const MAX_BODY: usize = 64 * 1024;
const RENEW: &str = "/api/market/auth/renew";

/// The store's sign-in and receipts.
pub struct Market {
    store: MarketAuthStore<Arc<VaultStore>>,
    /// The vault under `store`, to say whether it opens.
    vault: Arc<VaultStore>,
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
        }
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

    fn takes(&self, asked: &Asked<'_>) -> bool {
        (asked.method, asked.path) != ("POST", RENEW)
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
