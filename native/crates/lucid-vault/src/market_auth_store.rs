// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Engine custody of the LUCID store sign-in and the world receipts (port of `market_auth_store.ts`,
//! P-MARKET.AUTH2). Both live in the engine vault, so a port roll, a restart and an app update find them.
//! The refresh token goes in and never comes back out: readers get [`view_of`], and renewal runs here.
//!
//! The vault is the [`MarketVault`] trait; [`crate::vault_store::VaultStore`] implements it.

use std::collections::{HashMap, HashSet};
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

/// The `vault_store` calls this module makes.
pub trait MarketVault {
    /// `vaultGet`: `Ok(None)` when the ref is absent.
    ///
    /// # Errors
    ///
    /// The vault could not be read, so whether the ref is held is unknown.
    fn get(&self, reference: &str) -> io::Result<Option<String>>;
    /// `vaultPut` into a vault that opens: one that does not refuses and is left where it is.
    ///
    /// # Errors
    ///
    /// Any refusal: the value was not stored. There is no plaintext fallback.
    fn put(&self, write: &VaultWrite<'_>) -> io::Result<()>;
    /// Stores what `change` makes of the held value, read and written in one mutation under the vault's lock;
    /// `None` removes the ref. A vault that does not open refuses, as with [`MarketVault::put`].
    ///
    /// # Errors
    ///
    /// Any refusal: the held value is unchanged.
    fn update(
        &self,
        reference: &str,
        kind: VaultKind,
        label: &str,
        change: &mut dyn FnMut(Option<&str>) -> Option<String>,
    ) -> io::Result<()>;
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

fn ok(rec: &TokenRecord) -> RenewReply {
    RenewReply {
        status: RenewStatus::Ok,
        view: Some(view_of(rec)),
    }
}

/// The vault could not be read: nothing is known about the sign-in, so nothing is changed.
fn unreadable() -> RenewReply {
    RenewReply {
        status: RenewStatus::Unavailable,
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
        self.try_read_market_auth().ok().flatten()
    }

    fn try_read_market_auth(&self) -> io::Result<Option<TokenRecord>> {
        let raw = self.vault.get(MARKET_AUTH_REF)?;
        Ok(raw.and_then(|raw| parse_token_record(&lucid_base::json::parse(&raw).ok()?)))
    }

    /// Holds `rec` (a sign-in, a migrated record).
    ///
    /// # Errors
    ///
    /// The vault refused, as one that does not open does; the held record is unchanged.
    pub fn set_market_auth(&self, rec: &TokenRecord) -> io::Result<()> {
        let _writes = lock(&self.writes);
        self.vault.put(&Self::record_write(&record_json(rec)))
    }

    fn record_write(value: &str) -> VaultWrite<'_> {
        VaultWrite {
            reference: MARKET_AUTH_REF,
            value,
            kind: VaultKind::Oauth,
            label: "LUCID store sign-in",
        }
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
            .try_read_market_auth()
            .map(|held| held.map(|rec| (renew_record(&rec, options, fetch), rec)));
        let _writes = lock(&self.writes);
        let reply = match renewed {
            Err(_) => unreadable(),
            Ok(Some((result, rec))) => self.commit(&rec, result),
            // A sign-in may have landed since that read, which did not hold the write lock.
            Ok(None) => match self.try_read_market_auth() {
                Err(_) => unreadable(),
                Ok(current) => current.as_ref().map_or_else(signed_out, ok),
            },
        };
        // Retired under the write lock: a call made after a later sign-out starts a new renewal.
        *lock(&self.flight) = None;
        reply
    }

    /// Stores what the renewal of `rec` found. The caller holds the write lock.
    fn commit(&self, rec: &TokenRecord, result: RenewResult) -> RenewReply {
        // A sign-in that landed while Google answered is newer than this renewal: leave it and report it.
        match self.try_read_market_auth() {
            Err(_) => return unreadable(),
            Ok(None) => return signed_out(),
            Ok(Some(current))
                if current.refresh_token != rec.refresh_token
                    || current.id_token != rec.id_token =>
            {
                return ok(&current);
            }
            Ok(Some(_)) => {}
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
                    let value = record_json(&rec);
                    let _ = self.vault.put(&Self::record_write(&value));
                }
                ok(&rec)
            }
        }
    }

    /// Every held receipt as `(worldId, at)`; empty when there is none or it is unreadable.
    pub fn read_receipts(&self) -> Vec<(String, f64)> {
        let held = self.vault.get(MARKET_RECEIPTS_REF).ok().flatten();
        parse_receipts(held.as_deref())
    }

    /// Merges receipt changes in one vault mutation. Returns the count held.
    ///
    /// # Errors
    ///
    /// The vault could not be read or refused the write; the held receipts are unchanged.
    pub fn write_receipts(&self, patch: &ReceiptPatch) -> io::Result<usize> {
        let mut count = 0;
        self.vault.update(
            MARKET_RECEIPTS_REF,
            VaultKind::Json,
            "LUCID store world receipts",
            &mut |held| {
                let all = merged(parse_receipts(held), patch);
                count = all.len();
                let value = all.into_iter().map(|(id, at)| (id, js::number_value(at)));
                (count > 0).then(|| Value::Object(value.collect()).to_string())
            },
        )?;
        Ok(count)
    }
}

fn parse_receipts(raw: Option<&str>) -> Vec<(String, f64)> {
    let Some(Value::Object(held)) = raw.and_then(|raw| lucid_base::json::parse(raw).ok()) else {
        return Vec::new();
    };
    held.into_iter()
        .filter_map(|(id, at)| {
            let at = stamp(&at)?;
            is_receipt_id(&id).then_some((id, at))
        })
        .collect()
}

/// The held receipts with the changes of `patch`, newest first, at most `MAX_RECEIPTS`.
fn merged(mut all: Vec<(String, f64)>, patch: &ReceiptPatch) -> Vec<(String, f64)> {
    // Hashed, so a large patch over many receipts stays linear under the vault's lock.
    let mut set: HashMap<&str, f64> = patch
        .set
        .iter()
        .filter(|(id, _)| is_receipt_id(id))
        .filter_map(|(id, at)| Some((id.as_str(), stamp(at)?)))
        .collect();
    for (id, held) in &mut all {
        if let Some(at) = set.remove(id.as_str()) {
            *held = held.max(at);
        }
    }
    // What is left is new, and keeps the request's order.
    all.extend(
        patch
            .set
            .keys()
            .filter_map(|id| Some((id.clone(), *set.get(id.as_str())?))),
    );
    let dropped: HashSet<&str> = patch.drop.iter().filter_map(Value::as_str).collect();
    all.retain(|(id, _)| !dropped.contains(id.as_str()));
    // Stable, so equal stamps keep their order.
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    all.truncate(MAX_RECEIPTS);
    all
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;

    const DEADLINE: Duration = Duration::from_secs(30);

    /// Holds one expired sign-in and keeps it: renewals are forced, so what is stored does not matter.
    struct OneRecord;

    impl MarketVault for OneRecord {
        fn get(&self, _: &str) -> io::Result<Option<String>> {
            Ok(Some(
                r#"{"idToken":"ID","expiresAt":1,"refreshToken":"R"}"#.into(),
            ))
        }
        fn put(&self, _: &VaultWrite<'_>) -> io::Result<()> {
            Ok(())
        }
        fn update(
            &self,
            _: &str,
            _: VaultKind,
            _: &str,
            _: &mut dyn FnMut(Option<&str>) -> Option<String>,
        ) -> io::Result<()> {
            Ok(())
        }
        fn delete(&self, _: &str) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn char_market_auth_store_concurrent_callers_share_one_renewal() {
        let s = MarketAuthStore::new(OneRecord);
        let forced = RenewOptions {
            api_key: "public-web-key".into(),
            force: true,
            ..RenewOptions::default()
        };
        let calls = AtomicUsize::new(0);
        let google = |_: &FetchRequest| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(FetchResponse {
                status: 200,
                body: r#"{"id_token":"RENEWED","expires_in":"3600"}"#.into(),
            })
        };
        let (entered_tx, entered) = mpsc::channel();
        let (release, held) = mpsc::channel::<()>();
        thread::scope(|scope| {
            // Owned here, so a failed assert drops it and lets the leader go.
            let release = release;
            let (s, forced, google) = (&s, &forced, &google);
            let leader = scope.spawn(move || {
                s.renew_market_auth(forced, &mut |req| {
                    entered_tx.send(()).unwrap();
                    let _ = held.recv_timeout(DEADLINE);
                    google(req)
                })
            });
            entered.recv_timeout(DEADLINE).unwrap();
            // Forced, so a caller that did not join the flight would have to ask Google itself.
            let followers: Vec<_> = (0..4)
                .map(|_| scope.spawn(move || s.renew_market_auth(forced, &mut |req| google(req))))
                .collect();
            // The flight slot, the leader and each follower hold one reference.
            let joined = 2 + followers.len();
            let start = Instant::now();
            while lock(&s.flight).as_ref().map_or(0, Arc::strong_count) < joined {
                assert!(start.elapsed() < DEADLINE, "a follower did not join");
                thread::yield_now();
            }
            release.send(()).unwrap();
            let first = leader.join().unwrap();
            assert_eq!(first.status, RenewStatus::Ok);
            for f in followers {
                assert_eq!(f.join().unwrap(), first);
            }
        });
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // The next call after the flight starts a new one.
        s.renew_market_auth(&forced, &mut |req| google(req));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}
