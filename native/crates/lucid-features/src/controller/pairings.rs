// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pairing file as several programs use it (`PairingStore` of `desktop/controller/store.ts`): every question is
//! answered from the file, and every change reads and writes it under its lock.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, PoisonError};

use lucid_relay_client::store::{Crl, PairOptions, Paired, Pairing, PairingStore};

use super::{StoreError, as_only_writer};

/// A token check takes 64 MiB and a moment: this many run at once, the rest wait.
const CHECKS_AT_ONCE: usize = 4;
static CHECKS: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// One of the places for a check, free again when dropped.
struct Check;

impl Check {
    fn wait() -> Self {
        let (running, free) = &CHECKS;
        let mut running = running.lock().unwrap_or_else(PoisonError::into_inner);
        while *running >= CHECKS_AT_ONCE {
            running = free.wait(running).unwrap_or_else(PoisonError::into_inner);
        }
        *running += 1;
        Self
    }
}

impl Drop for Check {
    fn drop(&mut self) {
        let (running, free) = &CHECKS;
        *running.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        free.notify_one();
    }
}

/// Why no pairing was made.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "each has its own answer")]
pub enum NotPaired {
    /// The name is taken, or the file cannot be used: nothing to retry.
    Refused(String),
    /// The change did not happen.
    Store(StoreError),
}

/// The pairings in `file`.
#[derive(Debug, Clone)]
pub struct Pairings {
    file: PathBuf,
}

impl Pairings {
    /// `controller-pairings.json` of a data folder.
    #[must_use]
    pub const fn new(file: PathBuf) -> Self {
        Self { file }
    }

    fn read(&self) -> PairingStore {
        PairingStore::open(&self.file)
    }

    /// Why the file refuses everything, or `None`.
    #[must_use]
    pub fn broken(&self) -> Option<String> {
        self.read().broken().map(str::to_owned)
    }

    /// The live pairing a header token belongs to. The check takes a moment: a revoke meanwhile wins.
    #[must_use]
    pub fn verify(&self, token: Option<&str>) -> Option<Pairing> {
        let found = {
            let _turn = Check::wait();
            self.read().verify(token)?
        };
        let now = self.read();
        let still = now.broken().is_none().then(|| now.by_id(&found.id))??;
        (still.hash == found.hash).then(|| still.clone())
    }

    /// The live pairing `id`; none of a file that cannot be used.
    #[must_use]
    pub fn by_id(&self, id: &str) -> Option<Pairing> {
        self.read().by_id(id).cloned()
    }

    /// The pairing that spawned `lane_id`.
    #[must_use]
    pub fn for_lane(&self, lane_id: &str) -> Option<Pairing> {
        self.read().pairing_for_lane(lane_id).cloned()
    }

    fn change<T>(
        &self,
        change: impl FnOnce(&mut PairingStore) -> Result<T, String>,
    ) -> Result<T, StoreError> {
        as_only_writer(&self.file, || change(&mut self.read()))?.map_err(StoreError::Failed)
    }

    /// A new pairing and its token, which is returned this once.
    ///
    /// # Errors
    /// See [`NotPaired`].
    pub fn pair(
        &self,
        name: &str,
        workspace: &str,
        options: PairOptions,
    ) -> Result<Paired, NotPaired> {
        let paired = as_only_writer(&self.file, || {
            let mut store = self.read();
            if let Some(why) = store.broken() {
                return Err(NotPaired::Refused(why.to_owned()));
            }
            store.pair(name, workspace, options).map_err(|why| {
                if why == "a pairing with that name exists" {
                    NotPaired::Refused(why)
                } else {
                    NotPaired::Store(StoreError::Failed(why))
                }
            })
        });
        paired.map_err(NotPaired::Store)?
    }

    /// Revokes by name; its token stops working at once. `None`: no such pairing.
    ///
    /// # Errors
    /// Nothing was written.
    pub fn unpair(&self, name: &str) -> Result<Option<Pairing>, StoreError> {
        self.change(|store| store.unpair(name))
    }

    /// # Errors
    /// Nothing was written.
    pub fn add_lane(&self, pairing_id: &str, lane_id: &str) -> Result<(), StoreError> {
        self.change(|store| store.add_lane(pairing_id, lane_id))
    }

    /// # Errors
    /// Nothing was written.
    pub fn remove_lane(&self, pairing_id: &str, lane_id: &str) -> Result<(), StoreError> {
        self.change(|store| store.remove_lane(pairing_id, lane_id))
    }

    /// Keeps only the lane ids of `keep`.
    ///
    /// # Errors
    /// Nothing was written.
    pub fn retain_lanes(&self, keep: &HashSet<String>) -> Result<(), StoreError> {
        self.change(|store| store.retain_lanes(keep))
    }

    /// # Errors
    /// Nothing was written.
    pub fn advance_crl(&self, pairing_id: &str, crl: &Crl) -> Result<(), StoreError> {
        self.change(|store| store.advance_crl(pairing_id, crl))
    }
}
