// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Engine custody of the LUCID store sign-in and the world receipts (port of `market_auth_store.ts`,
//! P-MARKET.AUTH2). Both live in the engine vault, so a port roll, a restart and an app update find them.
//! The refresh token goes in and never comes back out: readers get [`view_of`], and renewal runs here.
//!
//! The vault is the [`MarketVault`] trait: `vault_store.ts` and `engine_vault.ts` are not ported.

use std::io;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use serde_json::{Map, Value};

use crate::js;
use crate::market_token::{
    AuthView, FetchError, FetchRequest, FetchResponse, RenewOptions, RenewReply, RenewResult,
    RenewStatus, TokenRecord, parse_token_record, renew_record, view_of,
};
use crate::vault_types::VaultKind;

/// The sign-in record: the `TokenRecord` as JSON, kind oauth.
pub const MARKET_AUTH_REF: &str = "market:auth";
/// `{ [worldId]: atEpochMs }` as JSON: when an entitlement was last seen active.
pub const MARKET_RECEIPTS_REF: &str = "market:receipts";
/// The oldest receipts go first beyond this many.
pub const MAX_RECEIPTS: usize = 500;

/// One `vaultPut`; the source is always `typed`.
#[derive(Clone, Copy)]
pub struct VaultWrite<'a> {
    /// Vault ref.
    pub reference: &'a str,
    /// Plaintext value: a secret.
    pub value: &'a str,
    /// What the entry holds.
    pub kind: VaultKind,
    /// Shown in Settings.
    pub label: &'a str,
}

impl std::fmt::Debug for VaultWrite<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultWrite")
            .field("reference", &self.reference)
            .field("kind", &self.kind)
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

/// The three `vault_store` calls this module makes.
pub trait MarketVault {
    /// `vaultGet`: `None` when the ref is absent or the vault is unreadable.
    fn get(&self, reference: &str) -> Option<String>;
    /// `vaultPut`.
    ///
    /// # Errors
    ///
    /// Any refusal: the value was not stored. There is no plaintext fallback.
    fn put(&self, write: &VaultWrite<'_>) -> io::Result<()>;
    /// `vaultDelete`; deleting an absent ref succeeds.
    ///
    /// # Errors
    ///
    /// The vault could not be read or written; nothing changed.
    fn delete(&self, reference: &str) -> io::Result<()>;
}

/// Receipt changes: `set` stamps (a newer stamp wins), `drop` removes. The values are whatever the
/// request carried; malformed ids and times are skipped.
#[derive(Debug, Clone, Default)]
pub struct ReceiptPatch {
    /// World id to epoch ms.
    pub set: Map<String, Value>,
    /// World ids to forget.
    pub drop: Vec<Value>,
}

/// World package ids: `^[a-z0-9][a-z0-9._-]{0,99}$`, so a receipt key is never markup or a path.
fn is_receipt_id(id: &str) -> bool {
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    id.len() <= 100
        && id.bytes().next().is_some_and(plain)
        && id
            .bytes()
            .all(|b| plain(b) || matches!(b, b'.' | b'_' | b'-'))
}

fn stamp(at: &Value) -> Option<f64> {
    at.as_f64().filter(|at| at.is_finite() && *at > 0.0)
}

/// `JSON.stringify` of a record, keys in the order `parseTokenRecord` builds them.
fn record_json(rec: &TokenRecord) -> String {
    let mut m = Map::new();
    m.insert("idToken".into(), rec.id_token.as_str().into());
    m.insert("expiresAt".into(), rec.expires_at.into());
    if let Some(v) = &rec.email {
        m.insert("email".into(), v.as_str().into());
    }
    if let Some(v) = &rec.refresh_token {
        m.insert("refreshToken".into(), v.as_str().into());
    }
    if let Some(v) = &rec.drive_token {
        m.insert("driveToken".into(), v.as_str().into());
    }
    if let Some(v) = rec.drive_expires_at {
        m.insert("driveExpiresAt".into(), v.into());
    }
    Value::Object(m).to_string()
}

fn signed_out() -> RenewReply {
    RenewReply {
        status: RenewStatus::SignedOut,
        view: None,
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // Neither lock guards data a panic could leave half changed.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The store over one vault. Methods block; share it by reference between threads.
pub struct MarketAuthStore<V> {
    vault: V,
    /// Held across every read-then-write. TS gets this from its one thread.
    writes: Mutex<()>,
    /// The renewal in progress.
    flight: Mutex<Option<Arc<OnceLock<RenewReply>>>>,
}

impl<V> std::fmt::Debug for MarketAuthStore<V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MarketAuthStore").finish_non_exhaustive()
    }
}

impl<V: MarketVault> MarketAuthStore<V> {
    /// A store over `vault`.
    pub fn new(vault: V) -> Self {
        Self {
            vault,
            writes: Mutex::new(()),
            flight: Mutex::new(None),
        }
    }

    /// The held record; `None` when there is none or the vault holds something that is not one.
    pub fn read_market_auth(&self) -> Option<TokenRecord> {
        let raw = self.vault.get(MARKET_AUTH_REF)?;
        parse_token_record(&js::parse_json(&raw)?)
    }

    /// Holds `rec` (a sign-in, a migrated record, a renewal).
    ///
    /// # Errors
    ///
    /// The vault refused; the held record is unchanged.
    pub fn set_market_auth(&self, rec: &TokenRecord) -> io::Result<()> {
        let _writes = lock(&self.writes);
        self.put_record(rec)
    }

    fn put_record(&self, rec: &TokenRecord) -> io::Result<()> {
        self.vault.put(&VaultWrite {
            reference: MARKET_AUTH_REF,
            value: &record_json(rec),
            kind: VaultKind::Oauth,
            label: "LUCID store sign-in",
        })
    }

    /// Forgets the sign-in. Receipts stay: they are the offline grace.
    ///
    /// # Errors
    ///
    /// The vault refused; the sign-in is still held.
    pub fn clear_market_auth(&self) -> io::Result<()> {
        let _writes = lock(&self.writes);
        self.vault.delete(MARKET_AUTH_REF)
    }

    /// What the renderer may hold, or `None` when signed out.
    pub fn market_auth_view(&self) -> Option<AuthView> {
        self.read_market_auth().map(|rec| view_of(&rec))
    }

    /// Renews the held ID token when it is within the skew window. One renewal at a time: concurrent
    /// callers share its reply, so a rolled refresh token is never raced. `fetch` owns the
    /// `RENEW_TIMEOUT_MS` timeout and must not call back into this method.
    pub fn renew_market_auth(
        &self,
        options: &RenewOptions,
        fetch: &mut dyn FnMut(&FetchRequest) -> Result<FetchResponse, FetchError>,
    ) -> RenewReply {
        let flight = Arc::clone(lock(&self.flight).get_or_insert_default());
        // A panic in the leader leaves the cell empty, and the next caller renews.
        flight
            .get_or_init(|| self.renew_once(options, fetch))
            .clone()
    }

    fn renew_once(
        &self,
        options: &RenewOptions,
        fetch: &mut dyn FnMut(&FetchRequest) -> Result<FetchResponse, FetchError>,
    ) -> RenewReply {
        let renewed = self
            .read_market_auth()
            .map(|rec| (renew_record(&rec, options, fetch), rec));
        let _writes = lock(&self.writes);
        let reply = renewed.map_or_else(signed_out, |(result, rec)| self.commit(&rec, result));
        // Retired under the write lock: a call made after a later sign-out starts a new renewal.
        *lock(&self.flight) = None;
        reply
    }

    /// Stores what the renewal of `rec` found. The caller holds the write lock.
    fn commit(&self, rec: &TokenRecord, result: RenewResult) -> RenewReply {
        let ok = |rec: &TokenRecord| RenewReply {
            status: RenewStatus::Ok,
            view: Some(view_of(rec)),
        };
        // A sign-in that landed while Google answered is newer than this renewal: leave it and report it.
        match self.read_market_auth() {
            None => return signed_out(),
            Some(current)
                if current.refresh_token != rec.refresh_token
                    || current.id_token != rec.id_token =>
            {
                return ok(&current);
            }
            Some(_) => {}
        }
        match result {
            RenewResult::SignedOut => {
                // An unreadable vault: the dead record is refused again next time.
                let _ = self.vault.delete(MARKET_AUTH_REF);
                signed_out()
            }
            RenewResult::Unavailable { rec } => RenewReply {
                status: RenewStatus::Unavailable,
                view: Some(view_of(&rec)),
            },
            RenewResult::Ok { rec, changed } => {
                // A vault that refuses the renewed record leaves the held one, whose refresh token still
                // renews next time; the session still gets the live token.
                if changed {
                    let _ = self.put_record(&rec);
                }
                ok(&rec)
            }
        }
    }

    /// Every held receipt as `(worldId, at)`; empty when there is none or it is unreadable.
    pub fn read_receipts(&self) -> Vec<(String, f64)> {
        let Some(Value::Object(held)) = self
            .vault
            .get(MARKET_RECEIPTS_REF)
            .and_then(|raw| js::parse_json(&raw))
        else {
            return Vec::new();
        };
        held.into_iter()
            .filter_map(|(id, at)| {
                let at = stamp(&at)?;
                is_receipt_id(&id).then_some((id, at))
            })
            .collect()
    }

    /// Merges receipt changes in one vault write. Returns the count held.
    ///
    /// # Errors
    ///
    /// The vault refused; the held receipts are unchanged.
    pub fn write_receipts(&self, patch: &ReceiptPatch) -> io::Result<usize> {
        let _writes = lock(&self.writes);
        let mut all = self.read_receipts();
        for (id, at) in &patch.set {
            let Some(at) = stamp(at).filter(|_| is_receipt_id(id)) else {
                continue;
            };
            match all.iter_mut().find(|(held, _)| held == id) {
                Some((_, held)) => *held = held.max(at),
                None => all.push((id.clone(), at)),
            }
        }
        for id in patch.drop.iter().filter_map(Value::as_str) {
            all.retain(|(held, _)| held != id);
        }
        // Stable, so equal stamps keep their order.
        all.sort_by(|a, b| b.1.total_cmp(&a.1));
        all.truncate(MAX_RECEIPTS);
        let count = all.len();
        if count == 0 {
            self.vault.delete(MARKET_RECEIPTS_REF)?;
            return Ok(0);
        }
        let value: Map<String, Value> = all
            .into_iter()
            .map(|(id, at)| (id, js::number_value(at)))
            .collect();
        self.vault.put(&VaultWrite {
            reference: MARKET_RECEIPTS_REF,
            value: &Value::Object(value).to_string(),
            kind: VaultKind::Json,
            label: "LUCID store world receipts",
        })?;
        Ok(count)
    }
}
