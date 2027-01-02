// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One data folder and port, one engine: whether an engine of an earlier start is still there.
//!
//! [`DataFolder`] holds the common lock of its port (`docs/parity/common-lock.md`) from its first start of an engine to
//! its own end, so there is one front door on a data folder and port. Front doors on other ports have a lock, a note and
//! a folder for socket files of their own and run beside it. An engine can outlive its front door by a moment, and does
//! not hold that lock: a note about each engine lies in the folder, and the noted one is asked whether it still runs.
//! As long as such an engine holds the lock of the port, the front door that waits for it does not keep its own.
//!
//! Two things exist only once: the folder's agent holders, and the port of the user's dictation server. The first start
//! of an engine takes their locks when they are free. A program that did not get one does without for its whole run
//! ([`OldEngine::not_shared`]), also when the other LUCID ends: its agents wait for its own next start.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use lucid_base::common_lock::{FileLock, group_lock};
use lucid_base::port_guard::HealthVerdict;
use serde::{Deserialize, Serialize};

use crate::chat::routes::ChatGroup;
use crate::health::{self, Asked, Identity};
use crate::link::Place;
use crate::log::log;
use crate::owners::OwnerTable;
use crate::plugins::Plugins;
use crate::settings::SettingsGroup;
use crate::voice::Voice;

/// Why no engine may start now.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "who waits has to decide about each"
)]
pub enum InTheWay {
    /// A LUCID that runs, until its user closes it.
    OtherLucid(String),
    /// An engine whose front door is gone. It ends by itself.
    OldEngine(String),
    /// The folder cannot be used, which waiting does not change.
    Unusable(String),
}

/// Whether the data folder is free for a new engine.
pub trait OldEngine: Send {
    /// Why no engine may start now, or `None` when the folder is free.
    fn in_the_way(&mut self) -> impl Future<Output = Option<InTheWay>> + Send;

    /// Variables for the engine that starts now, which keep it off what another LUCID has and only one can have.
    fn not_shared(&mut self) -> Vec<(&'static str, String)> {
        Vec::new()
    }

    /// An engine is about to start with the owners in `owners`. It starts when this has returned.
    fn starting(&mut self, owners: &OwnerTable) -> impl Future<Output = ()> + Send {
        let _ = owners;
        std::future::ready(())
    }

    /// The engine is about to be ended for one with other owners. It still answers.
    fn ending(&mut self) -> impl Future<Output = ()> + Send {
        std::future::ready(())
    }

    /// An engine has started and listens on `socket`.
    ///
    /// # Errors
    /// The next start could not find it.
    fn started(&mut self, socket: &Path) -> io::Result<()>;

    /// The engine that was told of last has ended.
    fn ended(&mut self);
}

/// The group of the lock on the folder's agent holders. An engine takes back every one it finds there.
const HOLDERS: &str = "lane-holders";
/// The port of the dictation server without `LUCID_WHISPER_PORT` (`desktop/whisper_runtime.ts`). An engine expects no
/// other server there.
const WHISPER_PORT: u16 = 9111;
/// The variable that names the dictation server's port.
const PORT: &str = "LUCID_WHISPER_PORT";
const ANSWER: Duration = Duration::from_secs(1);

/// The data folder of this front door's engines.
#[derive(Debug)]
pub struct DataFolder {
    folder: PathBuf,
    /// Asked for at the first start only; `None` before it.
    holders: Option<Holders>,
    whisper: Option<FileLock>,
    /// The dictation server's port when another LUCID has the usual one. It stays for the run: the next engine finds and
    /// ends the server of one that was killed.
    whisper_port: Option<u16>,
    /// The group `voice` of this program, which is told before each start whose it is.
    voice: Option<Arc<Voice>>,
    /// The group `settings` of this program, which has the file in order before an engine reads it.
    settings: Option<Arc<SettingsGroup>>,
    /// The group `chat` of this program, which gives its session to that engine and takes it from there.
    chat: Option<Arc<ChatGroup>>,
    /// The group `plugins` of this program, whose programs end before an engine runs them.
    plugins: Option<Arc<Plugins>>,
    public_port: u16,
    nonce: String,
    /// Dropped last: whoever gets it next finds the others free.
    lock: Option<FileLock>,
}

/// Who has the folder's agent holders during this run.
#[derive(Debug)]
enum Holders {
    Ours { _lock: FileLock },
    AnotherLucid,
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
            holders: None,
            whisper: None,
            whisper_port: None,
            voice: None,
            settings: None,
            chat: None,
            plugins: None,
            public_port,
            nonce: nonce.to_owned(),
            lock: None,
        }
    }

    /// Tells `voice` before each start of an engine whose the group is and which port the engine got for the dictation
    /// server.
    #[must_use]
    pub fn with_voice(mut self, voice: Arc<Voice>) -> Self {
        self.voice = Some(voice);
        self
    }

    /// Has `settings` open its file before each start of an engine that does not own it.
    #[must_use]
    pub fn with_settings(mut self, settings: Arc<SettingsGroup>) -> Self {
        self.settings = Some(settings);
        self
    }

    /// Has `chat` go to or come from each engine with its session.
    #[must_use]
    pub fn with_chat(mut self, chat: Arc<ChatGroup>) -> Self {
        self.chat = Some(chat);
        self
    }

    /// Engines that own the group `plugins` start once `plugins` runs and writes nothing.
    #[must_use]
    pub fn with_plugins(mut self, plugins: Arc<Plugins>) -> Self {
        self.plugins = Some(plugins);
        self
    }

    /// The port for the dictation server when another LUCID has the usual one. Asked for once.
    fn dictation_port(&mut self) -> Option<u16> {
        if self.whisper.is_none() && self.whisper_port.is_none() {
            let given = std::env::var(PORT).ok().and_then(|p| p.parse().ok());
            let port: u16 = given.filter(|p| *p > 0).unwrap_or(WHISPER_PORT);
            // One for each user, whatever the data folder is.
            let user = std::env::home_dir().map(|home| home.join(".omp"));
            self.whisper = user.and_then(|user| take(&user, &format!("whisper-{port}")));
            if self.whisper.is_none() {
                self.whisper_port = free_port().ok();
            }
        }
        self.whisper_port
    }

    fn reason(&self, why: &str) -> String {
        format!("{why} the data folder {}", self.folder.display())
    }

    /// The note's file.
    fn note(&self) -> PathBuf {
        let port = self.public_port;
        self.folder.join(format!("lucid-front-door-{port}.json"))
    }
}

/// The lock of `group` in `folder`, if it is free.
fn take(folder: &Path, group: &str) -> Option<FileLock> {
    // A program that has just ended gives its locks back one after the other.
    const MOMENT: Duration = Duration::from_millis(50);
    // Without a lock file it is the other one's: that costs little, and the opposite takes something away.
    group_lock(folder, group, MOMENT).ok().flatten()
}

/// A port that is free now.
fn free_port() -> io::Result<u16> {
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    Ok(listener.local_addr()?.port())
}

impl OldEngine for DataFolder {
    async fn in_the_way(&mut self) -> Option<InTheWay> {
        // Taken now by a program that does not hold it yet, and kept only once no engine holds the lock of the port.
        let mut front = None;
        if self.lock.is_none() {
            let folder = self.folder.display();
            let todo = "make sure that your user may write there and that the disk is not full";
            if let Err(e) = std::fs::create_dir_all(&self.folder) {
                let why = format!("the data folder {folder} cannot be made ({e}); {todo}");
                return Some(InTheWay::Unusable(why));
            }
            // One try: whoever waits for this asks again.
            let port = self.public_port;
            match group_lock(&self.folder, &format!("front-door-{port}"), Duration::ZERO) {
                Ok(Some(lock)) => front = Some(lock),
                Ok(None) => {
                    let who = format!("another LUCID on port {port} uses");
                    return Some(InTheWay::OtherLucid(self.reason(&who)));
                }
                Err(e) => {
                    let why = format!("the data folder {folder} cannot be locked ({e}); {todo}");
                    return Some(InTheWay::Unusable(why));
                }
            }
        }
        // The engine of a front door that was killed ends a moment after it, and holds the lock of its port until then
        // (`takeGroups`). With the front door's lock free, or just taken here, such an engine is nobody's. The front
        // doors on other ports wait for one only while that lock is free (`orphan` in `owner_switch.rs`).
        let engine = format!("engine-{}", self.public_port);
        match group_lock(&self.folder, &engine, Duration::ZERO) {
            Ok(Some(_free)) => {}
            Ok(None) => {
                let why = self.reason("an earlier LUCID engine still uses");
                return Some(InTheWay::OldEngine(why));
            }
            Err(e) => {
                let folder = self.folder.display();
                let why = format!("the data folder {folder} cannot be locked ({e})");
                return Some(InTheWay::Unusable(why));
            }
        }
        self.lock = self.lock.take().or(front);
        let old = |why: &str| Some(InTheWay::OldEngine(self.reason(why)));
        let note = match std::fs::read(self.note()) {
            Ok(note) => note,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
            Err(e) => return old(&format!("LUCID cannot read its note ({e}) in")),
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
            Asked::Answered(HealthVerdict::Ours) => old("an earlier LUCID engine still uses"),
            Asked::Silent => old("an earlier LUCID engine that does not answer may still use"),
            Asked::Nobody | Asked::Another | Asked::Answered(_) => None,
        }
    }

    fn not_shared(&mut self) -> Vec<(&'static str, String)> {
        let mut env = Vec::new();
        let holders = self
            .holders
            .get_or_insert_with(|| match take(&self.folder, HOLDERS) {
                Some(lock) => Holders::Ours { _lock: lock },
                None => Holders::AnotherLucid,
            });
        if matches!(holders, Holders::AnotherLucid) {
            // The engine's own switch: its agents then end with it.
            env.push(("LUCID_LANE_HOLDERS", "0".to_owned()));
        }
        if let Some(port) = self.dictation_port() {
            env.push((PORT, port.to_string()));
        }
        env
    }

    fn starting(&mut self, owners: &OwnerTable) -> impl Future<Output = ()> + Send {
        let port = self.dictation_port();
        let (voice, chat, owners) = (self.voice.clone(), self.chat.clone(), owners.clone());
        let ours = self.settings.clone().filter(|_| owners.is_ours("settings"));
        let plugins = self.plugins.clone().filter(|_| !owners.is_ours("plugins"));
        async move {
            if let Some(plugins) = plugins {
                plugins.hand_back().await;
            }
            if let Some(settings) = ours {
                let opened = tokio::task::spawn_blocking(move || settings.open());
                // The next request tries again.
                if let Err(e) = opened.await {
                    log(format_args!("settings: not opened: {e}"));
                }
            }
            if let Some(chat) = chat {
                let of = owners.clone();
                let changed = tokio::task::spawn_blocking(move || chat.engine_starts(&of));
                if let Err(e) = changed.await {
                    log(format_args!("chat: its owner changed without it: {e}"));
                }
            }
            if let Some(voice) = voice {
                voice.engine_starts(&owners, port).await;
            }
        }
    }

    fn ending(&mut self) -> impl Future<Output = ()> + Send {
        let chat = self.chat.clone();
        async move {
            if let Some(chat) = chat {
                chat.engine_ends().await;
            }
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
        lucid_base::atomic_file::write_atomic(&self.note(), &serde_json::to_vec(&note)?)?;
        Ok(())
    }

    fn ended(&mut self) {
        // A note that stays is asked for at the next start, and then nobody is there.
        let _ = std::fs::remove_file(self.note());
    }
}

/// The data folder as the engine finds it (`engineDataDir`, `desktop/engine_discovery.ts`).
pub fn data_folder() -> Option<PathBuf> {
    let named = std::env::var_os("LUCID_DATA_ROOT").filter(|v| !v.is_empty());
    named
        .map(PathBuf::from)
        .or_else(|| Some(std::env::home_dir()?.join(".omp")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The front doors on other ports wait for an engine whose front door's lock is free.
    #[tokio::test]
    async fn the_front_door_lock_is_not_kept_while_an_engine_holds_the_port() {
        let folder = std::env::temp_dir().join(format!("loe-{}", std::process::id()));
        let lock = |name| group_lock(&folder, name, Duration::ZERO).expect("a lock file");
        let engine = lock("engine-9").expect("free");
        let mut old = DataFolder::new(&folder, 9, "nonce");
        let way = old.in_the_way().await;
        assert!(matches!(way, Some(InTheWay::OldEngine(_))), "{way:?}");
        assert!(lock("front-door-9").is_some(), "not kept");
        drop(engine);
        assert_eq!(old.in_the_way().await, None);
        assert!(lock("front-door-9").is_none(), "kept");
        drop(old);
        std::fs::remove_dir_all(&folder).expect("it is ours");
    }
}
