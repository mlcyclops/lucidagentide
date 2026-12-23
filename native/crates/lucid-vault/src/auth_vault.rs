// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Narrow helpers over omp's credential vault, `~/.omp/agent/agent.db`, table `auth_credentials` (port of
//! `auth_vault.ts`): which OAuth account of a provider is active.
//!
//! omp's active selection is `disabled_cause IS NULL`, so parking a row under LUCID's cause is stable,
//! reversible and lossless. A row omp disabled for its own reason is only resurrected by the explicit repair
//! ([`clear_disabled_credential`]) or a login to that identity ([`activate_landed_identity`]).
//!
//! Every decision is made here over [`AuthStore`], and [`sqlite::SqliteAuthStore`] implements it over the
//! database file. Each method is one narrow query, so a token blob is read only for a snapshot and a disconnect
//! reads no row.
//!
//! Best effort, as in TS: any failure is reported as nothing done, never a panic. It is a convenience repair,
//! not a security gate.
//!
//! **Every function blocks**: it opens the database and waits up to 2 s for each lock, and
//! [`clear_disabled_credential`] and [`enforce_one_active_oauth`] open it twice. Call them off the UI thread.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use lucid_policy::account_policy::{ActiveRow, LUCID_INACTIVE_CAUSE, one_active_keep};

pub use lucid_policy::account_policy::OauthRowLite;

pub mod sqlite;

/// The default profile vault, or an explicit path.
pub fn vault_path(explicit: Option<&Path>, home: &Path) -> PathBuf {
    explicit.map_or_else(
        || home.join(".omp").join("agent").join("agent.db"),
        Path::to_path_buf,
    )
}

/// The columns of one `auth_credentials` row that the account decisions need. No token blob.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the columns the adapter fills")]
pub struct AuthRow {
    /// Primary key.
    pub id: i64,
    /// `oauth` or an API key kind.
    pub credential_type: String,
    /// Account identity.
    pub identity_key: Option<String>,
    /// Why the row is disabled; `None` is active.
    pub disabled_cause: Option<String>,
}

impl AuthRow {
    fn is_oauth(&self) -> bool {
        self.credential_type == "oauth"
    }
}

impl fmt::Debug for AuthRow {
    /// The identity is an e-mail address, and omp writes a sign-in server's raw response into `disabled_cause`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = match self.disabled_cause.as_deref() {
            None => "active",
            Some(LUCID_INACTIVE_CAUSE) => "parked by LUCID",
            Some(_) => "disabled by omp",
        };
        f.debug_struct("AuthRow")
            .field("id", &self.id)
            .field("credential_type", &self.credential_type)
            .field("state", &state)
            .finish_non_exhaustive()
    }
}

/// An active OAuth row (`credential_type = 'oauth' and disabled_cause is null`) with its age.
#[derive(Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the columns the adapter fills")]
pub struct ActiveOauth {
    /// Primary key.
    pub id: i64,
    /// Provider id.
    pub provider: String,
    /// Account identity.
    pub identity_key: Option<String>,
    /// Last write, seconds since the epoch; 0 when NULL.
    pub updated_at: f64,
}

impl fmt::Debug for ActiveOauth {
    /// The identity is an e-mail address.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActiveOauth")
            .field("id", &self.id)
            .field("provider", &self.provider)
            .field("updated_at", &self.updated_at)
            .finish_non_exhaustive()
    }
}

/// `set disabled_cause = ?` on one row, the only column ever written.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the one update auth_vault.ts makes"
)]
pub struct SetDisabledCause {
    /// The row.
    pub id: i64,
    /// The new value.
    pub cause: Option<String>,
}

/// Which OAuth rows a disconnect deletes, token blobs included. API-key rows are never among them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the three deletes auth_vault.ts makes"
)]
pub enum OauthDelete<'a> {
    /// Every OAuth row.
    All,
    /// One provider's OAuth rows.
    Provider(&'a str),
    /// One identity's OAuth rows.
    Identity {
        /// Provider id.
        provider: &'a str,
        /// `None` is `identity_key is null`.
        identity_key: Option<&'a str>,
    },
}

/// Why the vault could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StoreError {
    /// There is no vault file.
    NotFound,
    /// Locked, corrupt, unexpected schema: the adapter's message, which must hold no row content.
    Failed(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::NotFound => f.write_str("vault not found"),
            StoreError::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for StoreError {}

/// One vault file, one narrow query per method. A SQLite implementation must not create a missing file, waits
/// up to 2 s for another writer (TS `PRAGMA busy_timeout = 2000`), reads only the columns a method returns,
/// and orders rows by ascending `id`.
pub trait AuthStore {
    /// Every row of `provider`, without its token blob or date; no write lock.
    ///
    /// # Errors
    /// [`StoreError`] when the vault cannot be read.
    fn rows(&self, provider: &str) -> Result<Vec<AuthRow>, StoreError>;
    /// Every active OAuth row; no write lock.
    ///
    /// # Errors
    /// [`StoreError`] when the vault cannot be read.
    fn active_oauth(&self) -> Result<Vec<ActiveOauth>, StoreError>;
    /// Every OAuth row of `provider`, disabled or not. The blob is hashed inside the adapter and goes no
    /// further.
    ///
    /// # Errors
    /// [`StoreError`] when the vault cannot be read.
    fn prints(&self, provider: &str) -> Result<Vec<OauthRowPrint>, StoreError>;
    /// Under one write lock (`BEGIN IMMEDIATE`): reads as [`AuthStore::rows`] does, asks `plan` what to
    /// change, applies all of it and commits. Any failure applies nothing.
    ///
    /// # Errors
    /// [`StoreError`] when nothing was changed.
    fn update(
        &self,
        provider: &str,
        plan: &mut dyn FnMut(&[AuthRow]) -> Vec<SetDisabledCause>,
    ) -> Result<(), StoreError>;
    /// [`AuthStore::update`], reading as [`AuthStore::active_oauth`] does.
    ///
    /// # Errors
    /// [`StoreError`] when nothing was changed.
    fn update_active(
        &self,
        plan: &mut dyn FnMut(&[ActiveOauth]) -> Vec<SetDisabledCause>,
    ) -> Result<(), StoreError>;
    /// One `delete` statement that reads no row; the number of rows removed.
    ///
    /// # Errors
    /// [`StoreError`] when nothing was deleted.
    fn delete_oauth(&self, which: OauthDelete<'_>) -> Result<usize, StoreError>;
}

/// The result of [`clear_disabled_credential`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct ReenableResult {
    /// Rows re-enabled.
    pub cleared: usize,
    /// The first row's identity.
    pub identity: Option<String>,
    /// Why nothing was done.
    pub reason: Option<String>,
}

/// The result of a disconnect.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct DisconnectResult {
    /// Rows deleted.
    pub removed: usize,
    /// Why nothing was done.
    pub reason: Option<String>,
}

/// The result of switching accounts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct AccountApplyResult {
    /// Rows parked under LUCID's cause.
    pub parked: usize,
    /// Rows re-enabled.
    pub unparked: usize,
    /// Why nothing was done.
    pub reason: Option<String>,
}

const NO_PROVIDER: &str = "no provider";
const NOTHING_MATCHED: &str = "no matching sign-in";

/// Clears a stale `disabled_cause` for `provider` (a login after omp's `logout` leaves it set). Judged on the
/// provider's first row; when that one is disabled, every disabled row of the provider is cleared.
pub fn clear_disabled_credential(provider: &str, store: &dyn AuthStore) -> ReenableResult {
    let nothing = |identity: Option<String>, reason: &str| ReenableResult {
        cleared: 0,
        identity,
        reason: Some(reason.to_owned()),
    };
    if provider.is_empty() {
        return nothing(None, NO_PROVIDER);
    }
    let rows = match store.rows(provider) {
        Ok(rows) => rows,
        Err(e) => return nothing(None, &e.to_string()),
    };
    let Some(first) = rows.first() else {
        return nothing(None, "no credential for provider");
    };
    let identity = first.identity_key.clone();
    if first.disabled_cause.as_deref().is_none_or(str::is_empty) {
        return nothing(identity, "already active");
    }
    let mut cleared = 0;
    let written = store.update(provider, &mut |rows| {
        let changes: Vec<SetDisabledCause> = rows
            .iter()
            .filter(|r| r.disabled_cause.is_some())
            .map(|r| SetDisabledCause {
                id: r.id,
                cause: None,
            })
            .collect();
        cleared = changes.len();
        changes
    });
    match written {
        Ok(()) => ReenableResult {
            cleared,
            identity,
            reason: None,
        },
        Err(e) => nothing(None, &e.to_string()),
    }
}

fn delete(store: &dyn AuthStore, which: OauthDelete<'_>) -> DisconnectResult {
    match store.delete_oauth(which) {
        Ok(removed) => DisconnectResult {
            removed,
            reason: (removed == 0).then(|| NOTHING_MATCHED.to_owned()),
        },
        Err(e) => DisconnectResult {
            removed: 0,
            reason: Some(e.to_string()),
        },
    }
}

fn not_disconnected() -> DisconnectResult {
    DisconnectResult {
        removed: 0,
        reason: Some(NO_PROVIDER.into()),
    }
}

/// Disconnects a provider's OAuth logins: DELETES the rows (a soft disable would keep the token). API-key
/// rows are never touched.
pub fn disconnect_credential(provider: &str, store: &dyn AuthStore) -> DisconnectResult {
    if provider.is_empty() {
        return not_disconnected();
    }
    delete(store, OauthDelete::Provider(provider))
}

/// Deletes every OAuth row, orphans included; API keys stay.
pub fn clear_all_oauth_credentials(store: &dyn AuthStore) -> DisconnectResult {
    delete(store, OauthDelete::All)
}

/// Deletes one identity's OAuth rows; `None` is the row without an identity.
pub fn disconnect_oauth_identity(
    provider: &str,
    identity_key: Option<&str>,
    store: &dyn AuthStore,
) -> DisconnectResult {
    if provider.is_empty() {
        return not_disconnected();
    }
    delete(
        store,
        OauthDelete::Identity {
            provider,
            identity_key,
        },
    )
}

/// The OAuth rows accounts are derived from: active and LUCID-parked only.
pub fn list_oauth_rows(provider: &str, store: &dyn AuthStore) -> Vec<OauthRowLite> {
    if provider.is_empty() {
        return Vec::new();
    }
    store
        .rows(provider)
        .unwrap_or_default()
        .into_iter()
        .filter(|r| {
            r.is_oauth()
                && r.disabled_cause
                    .as_deref()
                    .is_none_or(|c| c == LUCID_INACTIVE_CAUSE)
        })
        .map(|r| OauthRowLite {
            identity_key: r.identity_key,
            disabled_cause: r.disabled_cause,
        })
        .collect()
}

/// The write that parks one row under LUCID's cause.
fn park(id: i64) -> SetDisabledCause {
    SetDisabledCause {
        id,
        cause: Some(LUCID_INACTIVE_CAUSE.to_owned()),
    }
}

/// In one transaction: re-enables the rows of `identity_key` that `wake` accepts and parks every other active
/// OAuth row of the provider.
fn switch_to(
    provider: &str,
    identity_key: Option<&str>,
    store: &dyn AuthStore,
    wake: impl Fn(&str) -> bool,
) -> AccountApplyResult {
    let nothing = |reason: String| AccountApplyResult {
        reason: Some(reason),
        ..AccountApplyResult::default()
    };
    if provider.is_empty() {
        return nothing(NO_PROVIDER.into());
    }
    let (mut parked, mut unparked) = (0, 0);
    let written = store.update(provider, &mut |rows| {
        let mut changes: Vec<SetDisabledCause> = rows
            .iter()
            .filter(|r| {
                r.is_oauth()
                    && r.identity_key.as_deref() == identity_key
                    && r.disabled_cause.as_deref().is_some_and(&wake)
            })
            .map(|r| SetDisabledCause {
                id: r.id,
                cause: None,
            })
            .collect();
        unparked = changes.len();
        let others: Vec<SetDisabledCause> = rows
            .iter()
            .filter(|r| {
                r.is_oauth()
                    && r.disabled_cause.is_none()
                    && r.identity_key.as_deref() != identity_key
            })
            .map(|r| park(r.id))
            .collect();
        parked = others.len();
        changes.extend(others);
        changes
    });
    match written {
        Ok(()) => AccountApplyResult {
            parked,
            unparked,
            reason: None,
        },
        Err(e) => nothing(e.to_string()),
    }
}

/// Makes one OAuth identity the provider's active credential. Only LUCID's own parking is undone.
pub fn activate_oauth_identity(
    provider: &str,
    identity_key: Option<&str>,
    store: &dyn AuthStore,
) -> AccountApplyResult {
    switch_to(provider, identity_key, store, |cause| {
        cause == LUCID_INACTIVE_CAUSE
    })
}

/// The user just signed in to `identity_key`: its rows lose ANY disabled cause and every other active OAuth
/// row is parked.
pub fn activate_landed_identity(
    provider: &str,
    identity_key: Option<&str>,
    store: &dyn AuthStore,
) -> AccountApplyResult {
    switch_to(provider, identity_key, store, |_| true)
}

/// Parks every active OAuth row of `provider`, so an env API key becomes the credential omp resolves.
pub fn park_all_oauth(provider: &str, store: &dyn AuthStore) -> AccountApplyResult {
    let nothing = |reason: String| AccountApplyResult {
        reason: Some(reason),
        ..AccountApplyResult::default()
    };
    if provider.is_empty() {
        return nothing(NO_PROVIDER.into());
    }
    let mut parked = 0;
    let written = store.update(provider, &mut |rows| {
        let changes: Vec<SetDisabledCause> = rows
            .iter()
            .filter(|r| r.is_oauth() && r.disabled_cause.is_none())
            .map(|r| park(r.id))
            .collect();
        parked = changes.len();
        changes
    });
    match written {
        Ok(()) => AccountApplyResult {
            parked,
            ..AccountApplyResult::default()
        },
        Err(e) => nothing(e.to_string()),
    }
}

/// What [`enforce_one_active_oauth`] did for one provider.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS object")]
pub struct Enforced {
    /// The provider.
    pub provider: String,
    /// The identity left active.
    pub kept: Option<String>,
    /// Rows parked.
    pub parked: usize,
}

/// The providers with more than one active identity, in first-row order, with the identity to keep.
fn plans(
    rows: &[ActiveOauth],
    active_id_for: &dyn Fn(&str) -> Option<String>,
) -> Vec<(String, Option<String>)> {
    let mut order: Vec<&str> = Vec::new();
    let mut active: HashMap<&str, Vec<ActiveRow>> = HashMap::new();
    for r in rows {
        let list = active.entry(&r.provider).or_default();
        if list.is_empty() {
            order.push(&r.provider);
        }
        list.push(ActiveRow {
            identity_key: r.identity_key.clone(),
            updated_at: r.updated_at,
        });
    }
    order
        .into_iter()
        .filter_map(|provider| {
            let keep = one_active_keep(&active[provider], active_id_for(provider).as_deref())?;
            Some((provider.to_owned(), keep.identity_key))
        })
        .collect()
}

/// "One active OAuth account per provider", enforced at engine start and before every omp spawn. For each
/// provider with several active identities, keeps the one `active_id_for` names (else the newest) and parks
/// the rest. The common case is a read; the write lock is taken only when a provider needs it.
pub fn enforce_one_active_oauth(
    active_id_for: &dyn Fn(&str) -> Option<String>,
    store: &dyn AuthStore,
) -> Vec<Enforced> {
    match store.active_oauth() {
        Ok(rows) if !plans(&rows, active_id_for).is_empty() => {}
        _ => return Vec::new(),
    }
    let mut out = Vec::new();
    let written = store.update_active(&mut |rows| {
        out.clear();
        let mut changes = Vec::new();
        for (provider, kept) in plans(rows, active_id_for) {
            let others: Vec<SetDisabledCause> = rows
                .iter()
                .filter(|r| r.provider == provider && r.identity_key != kept)
                .map(|r| park(r.id))
                .collect();
            out.push(Enforced {
                provider,
                kept,
                parked: others.len(),
            });
            changes.extend(others);
        }
        changes
    });
    if written.is_ok() { out } else { Vec::new() }
}

/// Enough of one OAuth row to tell which identity a later login wrote. No token, only a hash of it.
#[derive(Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS interface")]
pub struct OauthRowPrint {
    /// Primary key.
    pub id: i64,
    /// Account identity.
    pub identity_key: Option<String>,
    /// Last write.
    pub updated_at: f64,
    /// Non-cryptographic hash of the token blob, for change detection within this process only.
    pub data_hash: u64,
    /// `disabled_cause` is null.
    pub active: bool,
}

impl fmt::Debug for OauthRowPrint {
    /// The hash of a token is never logged.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OauthRowPrint")
            .field("id", &self.id)
            .field("updated_at", &self.updated_at)
            .field("active", &self.active)
            .finish_non_exhaustive()
    }
}

/// Every OAuth row of a provider, disabled or not. Empty on any failure.
pub fn credential_snapshot(provider: &str, store: &dyn AuthStore) -> Vec<OauthRowPrint> {
    if provider.is_empty() {
        return Vec::new();
    }
    store.prints(provider).unwrap_or_default()
}

/// How `auth-broker login` ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "TS `exitedOk`")]
pub enum BrokerExit {
    /// Exit code 0.
    Clean,
    /// Any other end.
    Failed,
}

/// The identity a login landed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS object")]
pub struct Landed {
    /// Account identity.
    pub identity_key: Option<String>,
}

/// The newest of `rows`; the later one wins a tie.
fn newest<'a>(rows: impl Iterator<Item = &'a OauthRowPrint>) -> Option<&'a OauthRowPrint> {
    rows.reduce(|a, r| if r.updated_at >= a.updated_at { r } else { a })
}

/// The identity a login attempt landed, `None` when no fresh token was written. A NEW row wins over a
/// rewritten one. A rewritten row that was ACTIVE counts only when the broker exited 0, since the running omp
/// refreshes that token on its own.
pub fn landed_identity(
    before: &[OauthRowPrint],
    after: &[OauthRowPrint],
    exit: BrokerExit,
) -> Option<Landed> {
    let old: HashMap<i64, &OauthRowPrint> = before.iter().map(|r| (r.id, r)).collect();
    let added = newest(after.iter().filter(|r| !old.contains_key(&r.id)));
    let landed = added.or_else(|| {
        newest(after.iter().filter(|r| {
            old.get(&r.id).is_some_and(|o| {
                !(o.active && exit == BrokerExit::Failed)
                    && (r.data_hash != o.data_hash || r.updated_at > o.updated_at)
            })
        }))
    })?;
    Some(Landed {
        identity_key: landed.identity_key.clone(),
    })
}
