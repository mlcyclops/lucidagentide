// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! [`AuthStore`] over omp's `agent.db`: the SQL of `auth_vault.ts`, through the SQLite compiled into this crate.
//!
//! A missing file is never created, and reads open the file read-only. No error carries SQLite's own message,
//! which can name the path, and a token blob is only ever hashed, from SQLite's own buffer.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rusqlite::types::ValueRef;
use rusqlite::{
    Connection, ErrorCode, OpenFlags, Params, Row, TransactionBehavior, named_params, params,
};

use super::{
    ActiveOauth, AuthRow, AuthStore, OauthDelete, OauthRowPrint, SetDisabledCause, StoreError,
};

/// TS `PRAGMA busy_timeout = 2000`. Measured on the clock: SQLite's own timeout adds up the pauses it asked
/// for, so a machine where a pause or a try for the lock takes longer waits for a multiple of it.
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);

/// The pause before the next try for a lock that was tried `tries` times and waited for `waited` long; `None`
/// when the time is over. The pauses grow as SQLite's own do.
fn pause(tries: i32, waited: Duration) -> Option<Duration> {
    const STEPS: [u64; 12] = [1, 2, 5, 10, 15, 20, 25, 25, 25, 50, 50, 100];
    let left = BUSY_TIMEOUT
        .checked_sub(waited)
        .filter(|left| !left.is_zero())?;
    let step = usize::try_from(tries).ok().and_then(|t| STEPS.get(t));
    Some(Duration::from_millis(step.copied().unwrap_or(100)).min(left))
}

/// SQLite's busy handler for one connection: called with 0 at the first failed try for a lock, then counting
/// up. Says whether to try again.
fn wait_for_lock() -> impl FnMut(i32) -> bool + Send + 'static {
    let mut since = Instant::now();
    move |tries| {
        if tries <= 0 {
            since = Instant::now();
        }
        pause(tries, since.elapsed())
            .map(std::thread::sleep)
            .is_some()
    }
}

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

    /// `access` is `SQLITE_OPEN_READ_ONLY` or `SQLITE_OPEN_READ_WRITE`.
    fn open(&self, access: OpenFlags) -> Result<Connection, StoreError> {
        // Neither creates the file. The bundled SQLite is built with `SQLITE_USE_URI`, so a path starting with
        // `file:` is read as a URI whatever the flags; [`super::vault_path`] gives an absolute path.
        let flags = access | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut db = Connection::open_with_flags(&self.path, flags).map_err(|_| {
            // Asked only after the failure: a vault that is there must not be reported as absent, or a
            // disconnect would read as "nothing to sign out of" while the token is on disk.
            if matches!(self.path.try_exists(), Ok(false)) {
                StoreError::NotFound
            } else {
                StoreError::Failed("vault could not be opened".to_owned())
            }
        })?;
        db.busy_handler(Some(wait_for_lock()))
            .map_err(|e| failed(&e))?;
        Ok(db)
    }

    /// One read, without the write lock. Read-only, so closing never checkpoints a WAL into the file.
    fn read<T>(
        &self,
        query: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T, StoreError> {
        query(&self.open(OpenFlags::SQLITE_OPEN_READ_ONLY)?).map_err(|e| failed(&e))
    }

    /// Reads, plans and writes under `BEGIN IMMEDIATE`; dropping the transaction rolls it back.
    fn write<T>(
        &self,
        read: impl Fn(&Connection) -> rusqlite::Result<Vec<T>>,
        plan: &mut dyn FnMut(&[T]) -> Vec<SetDisabledCause>,
    ) -> Result<(), StoreError> {
        let mut db = self.open(OpenFlags::SQLITE_OPEN_READ_WRITE)?;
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

/// SQLite stores any type in any column. Whatever is not NULL reads as text, so one odd row (another tool,
/// damage) cannot fail the statement and with it every other row.
fn text(r: &Row<'_>, column: usize) -> rusqlite::Result<Option<String>> {
    Ok(match r.get_ref(column)? {
        ValueRef::Null => None,
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => {
            Some(String::from_utf8_lossy(bytes).into_owned())
        }
        ValueRef::Integer(i) => Some(i.to_string()),
        ValueRef::Real(f) => Some(f.to_string()),
    })
}

/// A NULL (TS `Number(null)`) or non-numeric `updated_at` reads as 0.
fn updated_at(r: &Row<'_>, column: usize) -> rusqlite::Result<f64> {
    match r.get_ref(column)? {
        ValueRef::Integer(_) | ValueRef::Real(_) => r.get(column),
        ValueRef::Null | ValueRef::Text(_) | ValueRef::Blob(_) => Ok(0.0),
    }
}

fn auth_rows(db: &Connection, provider: &str) -> rusqlite::Result<Vec<AuthRow>> {
    let sql = "select id, credential_type, identity_key, disabled_cause from auth_credentials \
               where provider = ?1 order by id";
    collect(db, sql, [provider], |r| {
        Ok(AuthRow {
            id: r.get(0)?,
            credential_type: text(r, 1)?.unwrap_or_default(),
            identity_key: text(r, 2)?,
            disabled_cause: text(r, 3)?,
        })
    })
}

fn active_rows(db: &Connection) -> rusqlite::Result<Vec<ActiveOauth>> {
    let sql = "select id, provider, identity_key, updated_at from auth_credentials \
               where credential_type = 'oauth' and disabled_cause is null order by id";
    collect(db, sql, [], |r| {
        Ok(ActiveOauth {
            id: r.get(0)?,
            provider: text(r, 1)?.unwrap_or_default(),
            identity_key: text(r, 2)?,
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
    fn rows(&self, provider: &str) -> Result<Vec<AuthRow>, StoreError> {
        self.read(|db| auth_rows(db, provider))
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
                    identity_key: text(r, 1)?,
                    data_hash: data_hash(r.get_ref(2)?),
                    updated_at: updated_at(r, 3)?,
                    active: r.get(4)?,
                })
            })
        })
    }

    fn update(
        &self,
        provider: &str,
        plan: &mut dyn FnMut(&[AuthRow]) -> Vec<SetDisabledCause>,
    ) -> Result<(), StoreError> {
        self.write(|db| auth_rows(db, provider), plan)
    }

    fn update_active(
        &self,
        plan: &mut dyn FnMut(&[ActiveOauth]) -> Vec<SetDisabledCause>,
    ) -> Result<(), StoreError> {
        self.write(active_rows, plan)
    }

    fn delete_oauth(&self, which: OauthDelete<'_>) -> Result<usize, StoreError> {
        let db = self.open(OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        // Overwrites the deleted token in the pages it frees; older WAL frames keep it until reused.
        db.pragma_update(None, "secure_delete", "on")
            .map_err(|e| failed(&e))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The time a wait has taken ends it, however few tries that were.
    #[test]
    fn a_wait_for_the_lock_ends_after_two_seconds_on_the_clock() {
        let ms = Duration::from_millis;
        assert_eq!(pause(0, Duration::ZERO), Some(ms(1)));
        assert_eq!(pause(11, ms(300)), Some(ms(100)));
        assert_eq!(pause(1000, ms(300)), Some(ms(100)));
        // Never past the end.
        assert_eq!(pause(30, ms(1950)), Some(ms(50)));
        for tries in [0, 1, 11, 12, 1000, -1] {
            assert_eq!(pause(tries, ms(2000)), None, "{tries}");
            assert_eq!(pause(tries, ms(5130)), None, "{tries}");
        }
    }

    /// A machine where every pause takes four times as long still gives up after two seconds.
    #[test]
    fn slow_pauses_do_not_make_the_wait_longer() {
        let (mut waited, mut tries) = (Duration::ZERO, 0);
        while let Some(pause) = pause(tries, waited) {
            waited += pause * 4;
            tries += 1;
        }
        assert!(waited < Duration::from_millis(2400), "{waited:?}");
    }
}
