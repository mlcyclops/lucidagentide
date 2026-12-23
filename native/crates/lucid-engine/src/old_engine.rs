// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One data folder, one engine: whether an engine of an earlier start still uses the folder.
//!
//! [`OldEngine`] is the place for the common lock (`docs/parity/common-lock.md`). Until the engines hold that,
//! [`LastEngine`] leaves a note about each engine in the data folder and asks the noted one whether it still runs.

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use lucid_base::port_guard::HealthVerdict;
use serde::{Deserialize, Serialize};

use crate::health::{self, Asked, Identity};

/// Whether the data folder is free for a new engine.
pub trait OldEngine: Send {
    /// Why no engine may start now, or `None` when the folder is free.
    fn in_the_way(&mut self) -> impl Future<Output = Option<String>> + Send;

    /// An engine has started and listens on `port`.
    ///
    /// # Errors
    /// The next start could not find it.
    fn started(&mut self, port: u16) -> io::Result<()>;

    /// The engine that was told of last has ended.
    fn ended(&mut self);
}

/// The note's file in the data folder.
pub const NOTE: &str = "lucid-front-door.json";
const ANSWER: Duration = Duration::from_secs(1);

/// The engine that the last front door on this data folder started.
#[derive(Debug)]
pub struct LastEngine {
    folder: PathBuf,
    public_port: u16,
    nonce: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Note {
    v: u8,
    /// The engine's private port.
    port: u16,
    /// The port it expects in `Host`.
    public: u16,
    /// What it answers to a health question (ADR-0305).
    nonce: String,
}

impl LastEngine {
    /// `nonce` and `public_port` are those of the engines this program starts.
    pub fn new(folder: &Path, public_port: u16, nonce: &str) -> Self {
        Self {
            folder: folder.to_owned(),
            public_port,
            nonce: nonce.to_owned(),
        }
    }

    fn reason(&self, why: &str) -> String {
        format!("{why} the data folder {}", self.folder.display())
    }
}

impl OldEngine for LastEngine {
    async fn in_the_way(&mut self) -> Option<String> {
        let note = match std::fs::read(self.folder.join(NOTE)) {
            Ok(note) => note,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
            Err(e) => return Some(self.reason(&format!("LUCID cannot read ({e})"))),
        };
        // It is written in one step, so a broken one is not ours.
        let note: Note = serde_json::from_slice(&note).ok()?;
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, note.port));
        let who = Identity {
            public_port: note.public,
            nonce: note.nonce.into(),
        };
        match health::ask(addr, &who, ANSWER).await {
            Asked::Answered(HealthVerdict::Ours) => {
                Some(self.reason("an earlier LUCID engine still uses"))
            }
            Asked::Silent => {
                Some(self.reason("an earlier LUCID engine that does not answer may still use"))
            }
            // Another program may have the port by now.
            Asked::Nobody | Asked::Answered(_) => None,
        }
    }

    fn started(&mut self, port: u16) -> io::Result<()> {
        let note = Note {
            v: 1,
            port,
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
