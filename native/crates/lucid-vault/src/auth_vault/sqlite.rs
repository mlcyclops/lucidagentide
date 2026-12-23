// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! [`AuthStore`] over omp's `agent.db`: the SQL of `auth_vault.ts`, through the SQLite compiled into this crate.
//!
//! A missing file is never created. No error carries SQLite's own message, which can name the path, and a token
//! blob is only ever hashed, from SQLite's own buffer.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::time::Duration;

use rusqlite::types::ValueRef;
use rusqlite::{
    Connection, ErrorCode, OpenFlags, Params, Row, TransactionBehavior, named_params, params,
};

use super::{
    ActiveOauth, AuthRow, AuthStore, OauthDelete, OauthRowPrint, SetDisabledCause, StoreError,
};

/// TS `PRAGMA busy_timeout = 2000`.
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);

/// The vault file at one path. Every call opens its own connection, as TS does: omp owns the file.
#[derive(Debug, Clone)]
pub struct SqliteAuthStore {
    path: PathBuf,
}

impl SqliteAuthStore {
    /// The store over `path`, normally [`super::vault_path`]. Nothing is opened here.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        SqliteAuthStore { path: path.into() }
    }

    fn open(&self) -> Result<Connection, StoreError> {
        // Without the create flag a missing file fails to open, so there is no check by name first. Without
        // the URI flag the path is never read as a `file:` URI.
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let db =
            Connection::open_with_flags(&self.path, flags).map_err(|_| StoreError::NotFound)?;
        db.busy_timeout(BUSY_TIMEOUT).map_err(|e| failed(&e))?;
        Ok(db)
    }

    /// One read, without the write lock.
    fn read<T>(
        &self,
        query: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T, StoreError> {
        query(&self.open()?).map_err(|e| failed(&e))
    }

    /// Reads, plans and writes under `BEGIN IMMEDIATE`; dropping the transaction rolls it back.
    fn write<T>(
        &self,
        read: fn(&Connection) -> rusqlite::Result<Vec<T>>,
        plan: &mut dyn FnMut(&[T]) -> Vec<SetDisabledCause>,
    ) -> Result<(), StoreError> {
        let mut db = self.open()?;
        let mut apply = || -> rusqlite::Result<()> {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let changes = plan(&read(&tx)?);
            let mut set =
                tx.prepare("update auth_credentials set disabled_cause = ?1 where id = ?2")?;
            for change in changes {
                set.execute(params![change.cause, change.id])?;
            }
            drop(set);
            tx.commit()
        };
        apply().map_err(|e| failed(&e))
    }
}

/// Fixed texts: SQLite's messages can hold the path, and a trigger can put anything in one.
fn failed(e: &rusqlite::Error) -> StoreError {
    let why = match e.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => "database is locked",
        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt) => "file is not a database",
        _ => "vault could not be read or written",
    };
    StoreError::Failed(why.to_owned())
}

fn collect<T>(
    db: &Connection,
    sql: &str,
    params: impl Params,
    row: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
) -> rusqlite::Result<Vec<T>> {
    db.prepare(sql)?.query_map(params, row)?.collect()
}

fn auth_rows(db: &Connection) -> rusqlite::Result<Vec<AuthRow>> {
    let sql = "select id, provider, credential_type, identity_key, disabled_cause from auth_credentials \
               order by id";
    collect(db, sql, [], |r| {
        Ok(AuthRow {
            id: r.get(0)?,
            provider: r.get(1)?,
            credential_type: r.get(2)?,
            identity_key: r.get(3)?,
            disabled_cause: r.get(4)?,
        })
    })
}

/// A NULL `updated_at` reads as 0 (TS `Number(null)`).
fn updated_at(r: &Row<'_>, column: usize) -> rusqlite::Result<f64> {
    Ok(r.get::<_, Option<f64>>(column)?.unwrap_or(0.0))
}

fn active_rows(db: &Connection) -> rusqlite::Result<Vec<ActiveOauth>> {
    let sql = "select id, provider, identity_key, updated_at from auth_credentials \
               where credential_type = 'oauth' and disabled_cause is null order by id";
    collect(db, sql, [], |r| {
        Ok(ActiveOauth {
            id: r.get(0)?,
            provider: r.get(1)?,
            identity_key: r.get(2)?,
            updated_at: updated_at(r, 3)?,
        })
    })
}

/// Non-cryptographic, for change detection within this process; a NULL blob hashes as empty (TS `?? ""`).
fn data_hash(data: ValueRef<'_>) -> u64 {
    let bytes = match data {
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => bytes,
        ValueRef::Null | ValueRef::Integer(_) | ValueRef::Real(_) => &[],
    };
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

impl AuthStore for SqliteAuthStore {
    fn rows(&self) -> Result<Vec<AuthRow>, StoreError> {
        self.read(auth_rows)
    }

    fn active_oauth(&self) -> Result<Vec<ActiveOauth>, StoreError> {
        self.read(active_rows)
    }

    fn prints(&self, provider: &str) -> Result<Vec<OauthRowPrint>, StoreError> {
        let sql = "select id, identity_key, data, updated_at, disabled_cause is null from auth_credentials \
                   where provider = ?1 and credential_type = 'oauth' order by id";
        self.read(|db| {
            collect(db, sql, [provider], |r| {
                Ok(OauthRowPrint {
                    id: r.get(0)?,
                    identity_key: r.get(1)?,
                    data_hash: data_hash(r.get_ref(2)?),
                    updated_at: updated_at(r, 3)?,
                    active: r.get(4)?,
                })
            })
        })
    }

    fn update(
        &self,
        plan: &mut dyn FnMut(&[AuthRow]) -> Vec<SetDisabledCause>,
    ) -> Result<(), StoreError> {
        self.write(auth_rows, plan)
    }

    fn update_active(
        &self,
        plan: &mut dyn FnMut(&[ActiveOauth]) -> Vec<SetDisabledCause>,
    ) -> Result<(), StoreError> {
        self.write(active_rows, plan)
    }

    fn delete_oauth(&self, which: OauthDelete<'_>) -> Result<usize, StoreError> {
        let db = self.open()?;
        let removed = match which {
            OauthDelete::All => db.execute(
                "delete from auth_credentials where credential_type = 'oauth'",
                [],
            ),
            OauthDelete::Provider(provider) => db.execute(
                "delete from auth_credentials where provider = ?1 and credential_type = 'oauth'",
                [provider],
            ),
            // `is` matches NULL to NULL, so one statement serves the row without an identity.
            OauthDelete::Identity {
                provider,
                identity_key,
            } => db.execute(
                "delete from auth_credentials where provider = :provider and credential_type = 'oauth' \
                 and identity_key is :identity",
                named_params! {":provider": provider, ":identity": identity_key},
            ),
        };
        removed.map_err(|e| failed(&e))
    }
}
