// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One data folder, one engine: whether an engine of an earlier start still uses the folder.
//!
//! [`DataFolder`] holds the common lock of the group [`GROUP`] (`docs/parity/common-lock.md`) from its first start of an
//! engine to its own end, so there is one front door on a data folder. An engine can outlive its front door by a
//! moment, and does not hold that lock: a note about each engine lies in the folder, and the noted one is asked whether
//! it still runs.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use lucid_base::common_lock::{FileLock, group_lock};
use lucid_base::port_guard::HealthVerdict;
use serde::{Deserialize, Serialize};

use crate::health::{self, Asked, Identity};
use crate::link::Place;

/// Whether the data folder is free for a new engine.
pub trait OldEngine: Send {
    /// Why no engine may start now, or `None` when the folder is free.
    fn in_the_way(&mut self) -> impl Future<Output = Option<String>> + Send;

    /// An engine has started and listens on `socket`.
    ///
    /// # Errors
    /// The next start could not find it.
    fn started(&mut self, socket: &Path) -> io::Result<()>;

    /// The engine that was told of last has ended.
    fn ended(&mut self);
}

/// The note's file in the data folder.
pub const NOTE: &str = "lucid-front-door.json";
/// The lock's group.
pub const GROUP: &str = "front-door";
const ANSWER: Duration = Duration::from_secs(1);

/// The data folder of this front door's engines.
#[derive(Debug)]
pub struct DataFolder {
    folder: PathBuf,
    lock: Option<FileLock>,
    public_port: u16,
    nonce: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Note {
    v: u8,
    /// The engine's socket file.
    socket: PathBuf,
    /// The port it expects in `Host`.
    public: u16,
    /// What it answers to a health question (ADR-0305).
    nonce: String,
}

impl DataFolder {
    /// `nonce` and `public_port` are those of the engines this program starts.
    pub fn new(folder: &Path, public_port: u16, nonce: &str) -> Self {
        Self {
            folder: folder.to_owned(),
            lock: None,
            public_port,
            nonce: nonce.to_owned(),
        }
    }

    fn reason(&self, why: &str) -> String {
        format!("{why} the data folder {}", self.folder.display())
    }
}

impl OldEngine for DataFolder {
    async fn in_the_way(&mut self) -> Option<String> {
        if self.lock.is_none() {
            // One try: whoever waits for this asks again.
            match group_lock(&self.folder, GROUP, Duration::ZERO) {
                Ok(Some(lock)) => self.lock = Some(lock),
                Ok(None) => return Some(self.reason("another LUCID uses")),
                Err(e) => return Some(self.reason(&format!("LUCID cannot lock ({e})"))),
            }
        }
        let note = match std::fs::read(self.folder.join(NOTE)) {
            Ok(note) => note,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
            Err(e) => return Some(self.reason(&format!("LUCID cannot read ({e})"))),
        };
        // It is written in one step, so a broken one is not ours.
        let note: Note = serde_json::from_slice(&note).ok()?;
        let place = Place::Socket(note.socket.into());
        let who = Identity {
            public_port: note.public,
            nonce: note.nonce.into(),
            secret: None,
        };
        match health::ask(&place, None, &who, ANSWER).await {
            Asked::Answered(HealthVerdict::Ours) => {
                Some(self.reason("an earlier LUCID engine still uses"))
            }
            Asked::Silent => {
                Some(self.reason("an earlier LUCID engine that does not answer may still use"))
            }
            Asked::Nobody | Asked::Another | Asked::Answered(_) => None,
        }
    }

    fn started(&mut self, socket: &Path) -> io::Result<()> {
        let note = Note {
            v: 1,
            socket: socket.to_owned(),
            public: self.public_port,
            nonce: self.nonce.clone(),
        };
        std::fs::create_dir_all(&self.folder)?;
        lucid_base::atomic_file::write_atomic(
            &self.folder.join(NOTE),
            &serde_json::to_vec(&note)?,
        )?;
        Ok(())
    }

    fn ended(&mut self) {
        // A note that stays is asked for at the next start, and then nobody is there.
        let _ = std::fs::remove_file(self.folder.join(NOTE));
    }
}

/// The data folder as the engine finds it (`discoveryDir`, `desktop/engine_discovery.ts`).
pub fn data_folder() -> Option<PathBuf> {
    let named = std::env::var_os("LUCID_DATA_ROOT").filter(|v| !v.is_empty());
    named
        .map(PathBuf::from)
        .or_else(|| Some(std::env::home_dir()?.join(".omp")))
}
