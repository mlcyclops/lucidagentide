// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The encrypted personal store: the files of `harness/personal/store.ts` and `protectors.ts`, in the same format and
//! with the same key derivation.
//!
//! [`Store`] is a folder and nothing more. It opens nothing by itself and holds no key: a caller unlocks with a
//! passphrase, keeps the [`VaultKey`] it gets, and passes it to every read and write. So the key, and with it the
//! open store, lives in the one engine that asked for it.
//!
//! Every write takes the one lock of the folder ([`LOCK`], which `harness/personal/lock.ts` takes too), reads the
//! file whole, changes what it read and replaces the file in one step. A file that cannot be read whole is never
//! written.

pub mod adapters;
pub mod agent_kg;
pub mod distiller;
mod envelope;
pub mod export;
pub mod graph;
pub mod importer;
pub mod json;
pub mod ops;
pub mod protectors;
pub mod recall;
pub use lucid_base::unzip;

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use lucid_base::atomic_file::{is_temp_name, write_atomic};
use lucid_base::common_lock::{FileLock, group_lock};

pub use graph::{Entity, Export, Fact, Graph, Link};
pub use json::{Object, Text, Value};
pub use protectors::Protectors;

use self::envelope::Envelope;
use self::protectors::same;
use crate::fips_crypto::{CryptoError, FipsCrypto, KEY_LEN, wipe};
use crate::vault_types::{Secret, VaultKey};

/// The lock group in the personal folder, for every write of a store file or of the protector file.
pub const LOCK: &str = "personal-store";
/// PBKDF2-HMAC-SHA256 rounds of a new envelope or password protector.
pub const KDF_ROUNDS: u32 = 600_000;
/// The protector file of the main store.
const PROTECTORS_FILE: &str = "lucid-personal.kg.protectors.json";
/// The shortest passphrase a new store or a change takes, in UTF-16 units.
const PASSPHRASE_MIN: usize = 8;
/// How long a write waits for the lock. A holder derives at most a few keys under it.
const LOCK_WAIT: Duration = Duration::from_secs(10);

/// Which of the two stores. Each has its own file and its own key (ADR-0014).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "there are two stores")]
pub enum Which {
    /// Work and personal facts.
    Main,
    /// CUI facts only.
    Cui,
}

impl Which {
    /// The format name in the envelope.
    pub const fn version(self) -> &'static str {
        match self {
            Self::Main => "personal-kg.v1",
            Self::Cui => "personal-cui.v1",
        }
    }

    const fn file(self) -> &'static str {
        match self {
            Self::Main => "lucid-personal.kg.enc",
            Self::Cui => "lucid-cui.kg.enc",
        }
    }
}

/// What is wrong with a protector file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProtectorProblem {
    /// Malformed, or its key check does not fit.
    Format,
    /// Written by a newer schema.
    Version,
    /// A protector type this build does not know.
    Unsupported,
}

/// Why nothing was done. No variant and no message carries a passphrase, a key or stored text.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// There is no store file.
    Missing,
    /// There already is a store file.
    Exists,
    /// The store file cannot be read whole.
    Damaged(&'static str),
    /// The store has no passphrase envelope.
    NotPassphrase,
    /// The passphrase does not open the store.
    WrongPassphrase,
    /// The key does not open the store.
    WrongKey,
    /// The protector file cannot be used.
    Protectors(ProtectorProblem, String),
    /// The protector file holds the key of another store.
    ForeignProtectors,
    /// A new passphrase has fewer than eight characters.
    ShortPassphrase,
    /// The new passphrase is the current one.
    SamePassphrase,
    /// The new passphrase is set in the protector file, but the store file could not be rewritten. Changing it once
    /// more with the new one finishes this.
    StoreNotRewritten(Box<Error>),
    /// Another process holds the lock.
    Busy,
    /// The store is a link to a file that is not there, such as one on a drive that is not connected.
    Unreachable,
    /// What an unfinished write left beside a store cannot be removed. Nothing was done.
    Leftover(io::Error),
    /// A cryptographic operation was refused or failed, [`CryptoError::FipsRequired`] among them.
    Crypto(CryptoError),
    /// A file operation failed.
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing => f.write_str("there is no store"),
            Self::Exists => f.write_str("a store already exists"),
            Self::Damaged(what) => f.write_str(what),
            Self::NotPassphrase => f.write_str("store is not passphrase-sealed"),
            Self::WrongPassphrase => f.write_str("wrong passphrase"),
            Self::WrongKey => f.write_str("that key does not open this store"),
            Self::Protectors(_, message) => f.write_str(message),
            Self::ForeignProtectors => {
                f.write_str("the protector file does not belong to this store")
            }
            Self::ShortPassphrase => f.write_str("passphrase must be at least 8 characters"),
            Self::SamePassphrase => f.write_str("the new passphrase is the current one"),
            Self::StoreNotRewritten(e) => write!(f, "the store file could not be rewritten: {e}"),
            Self::Busy => f.write_str("the personal store is busy in another LUCID process"),
            Self::Unreachable => f.write_str(
                "The store is a link to a file that is not there. Connect the drive it is on, or remove the link.",
            ),
            Self::Leftover(e) => write!(
                f,
                "an unfinished copy of the store could not be removed, so nothing was done: {e}"
            ),
            Self::Crypto(e) => e.fmt(f),
            Self::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

fn derive(
    crypto: &FipsCrypto,
    passphrase: &Secret,
    salt: &[u8],
    rounds: u32,
) -> Result<VaultKey, Error> {
    let mut out = [0; KEY_LEN];
    let derived = crypto.pbkdf2_sha256(passphrase.expose().as_bytes(), salt, rounds, &mut out);
    let key = VaultKey::from(out);
    wipe(&mut out);
    derived.map_err(Error::Crypto)?;
    Ok(key)
}

/// A key from its plaintext, which is overwritten.
fn key_from(mut plain: Vec<u8>) -> Option<VaultKey> {
    let key = <[u8; KEY_LEN]>::try_from(plain.as_slice()).ok();
    wipe(&mut plain);
    key.map(VaultKey::from)
}

/// `new Date().toISOString()`, the time stamps of the graph.
pub fn now_iso() -> String {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let ms = i64::try_from(since.as_millis()).unwrap_or(i64::MAX);
    lucid_base::port_guard::iso_string(ms).unwrap_or_default()
}

/// Replaces the file in one step, for the user alone. A link stays a link: its target is replaced.
fn write(path: &Path, data: &[u8]) -> Result<(), Error> {
    let target = match std::fs::canonicalize(path) {
        Ok(target) => target,
        Err(e) if e.kind() == io::ErrorKind::NotFound => path.to_owned(),
        Err(e) => return Err(Error::Io(e)),
    };
    write_atomic(&target, data).map(drop).map_err(Error::Io)
}

/// Whether `path` is a link whose target is not there. Such a store is not gone, and nothing is put in its place.
fn dangling(path: &Path) -> bool {
    path.is_symlink() && !path.exists()
}

/// Removes what writes that never finished left beside `path`: files named as [`write_atomic`] names its temporary
/// file, and no others. The caller holds the lock, so no writer is at one of them.
fn remove_leftovers(path: &Path) -> io::Result<()> {
    // Where the store file is a link, writes go beside the file it leads to, and one from before
    // that file was moved may still lie beside the link.
    if path.is_symlink()
        && let Ok(target) = std::fs::canonicalize(path)
    {
        remove_beside(&target)?;
    }
    remove_beside(path)
}

fn remove_beside(target: &Path) -> io::Result<()> {
    let (Some(folder), Some(file)) = (
        target.parent(),
        target.file_name().and_then(|name| name.to_str()),
    ) else {
        return Ok(());
    };
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        if !name.to_str().is_some_and(|name| is_temp_name(name, file)) {
            continue;
        }
        match std::fs::remove_file(entry.path()) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// The personal folder (`personalBaseDir()`).
#[derive(Debug, Clone)]
pub struct Store {
    folder: PathBuf,
    crypto: Arc<FipsCrypto>,
}

impl Store {
    /// The stores of `folder`, with this machine's cryptography. Reads nothing.
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self::with_crypto(folder, Arc::clone(FipsCrypto::system()))
    }

    /// [`Store::new`] with the given cryptography.
    pub fn with_crypto(folder: impl Into<PathBuf>, crypto: Arc<FipsCrypto>) -> Self {
        Self {
            folder: folder.into(),
            crypto,
        }
    }

    /// The store file.
    pub fn path(&self, which: Which) -> PathBuf {
        self.folder.join(which.file())
    }

    /// The protector file of the main store.
    pub fn protectors_path(&self) -> PathBuf {
        self.folder.join(PROTECTORS_FILE)
    }

    /// Whether the store file is there. A link counts, also when its target is not there.
    pub fn configured(&self, which: Which) -> bool {
        let path = self.path(which);
        path.exists() || path.is_symlink()
    }

    /// Whether the store file is a link whose target is not there.
    pub fn unreachable(&self, which: Which) -> bool {
        dangling(&self.path(which))
    }

    /// Removes what writes that never finished left of the stores and the protector file, as a store is opened. Best
    /// effort, and not at all while somebody else writes.
    pub fn tidy(&self) {
        let Ok(Some(_lock)) = group_lock(&self.folder, LOCK, Duration::ZERO) else {
            return;
        };
        for path in [
            self.path(Which::Main),
            self.protectors_path(),
            self.path(Which::Cui),
        ] {
            // A store is opened also when such a file stays; destroying or rewrapping one says so.
            let _ = remove_leftovers(&path);
        }
    }

    /// The checked protector file, `None` when there is none.
    ///
    /// # Errors
    /// [`Error::Protectors`] when there is one that cannot be used.
    pub fn protectors(&self) -> Result<Option<Protectors>, Error> {
        match std::fs::read(self.protectors_path()) {
            Ok(bytes) => Protectors::parse(&bytes).map(Some),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(Error::Protectors(
                ProtectorProblem::Format,
                "the protector file cannot be read".into(),
            )),
        }
    }

    /// Makes a new store under `passphrase`, and for the main store its protector file. Gives its key.
    ///
    /// # Errors
    /// [`Error::ShortPassphrase`], [`Error::Exists`], [`Error::Unreachable`], [`Error::Busy`], [`Error::Crypto`] or
    /// [`Error::Io`]. When only
    /// the protector file failed to land, the store opens by its passphrase and gets the file then.
    pub fn setup(&self, which: Which, passphrase: &Secret) -> Result<VaultKey, Error> {
        if passphrase.expose().encode_utf16().count() < PASSPHRASE_MIN {
            return Err(Error::ShortPassphrase);
        }
        let _lock = self.lock()?;
        let path = self.path(which);
        if dangling(&path) {
            return Err(Error::Unreachable);
        }
        if path.try_exists().map_err(Error::Io)? {
            return Err(Error::Exists);
        }
        let mut random = [0; KEY_LEN];
        self.crypto.random(&mut random).map_err(Error::Crypto)?;
        let key = VaultKey::from(random);
        wipe(&mut random);
        let mut envelope = Envelope::new(&self.crypto, which, &key, passphrase)?;
        envelope.set_graph(&self.crypto, &key, &Graph::new(which))?;
        write(&path, &envelope.encode())?;
        if which == Which::Main {
            let protectors = Protectors::create(&self.crypto, &key, passphrase)?;
            write(&self.protectors_path(), protectors.encode().as_bytes())?;
        }
        Ok(key)
    }

    /// The key of the store `passphrase` opens, proven on the whole file.
    ///
    /// The main store opens through its protector file when it has one, and then only so: an unusable file is an
    /// error, never a fall back to the envelope. Without one, the envelope opens it and the protector file is made.
    ///
    /// # Errors
    /// Any [`Error`]; the files are as they were.
    pub fn unlock(&self, which: Which, passphrase: &Secret) -> Result<VaultKey, Error> {
        if self.unreachable(which) {
            return Err(Error::Unreachable);
        }
        if !self.path(which).try_exists().map_err(Error::Io)? {
            return Err(Error::Missing);
        }
        self.tidy();
        if which == Which::Main
            && let Some(protectors) = self.protectors()?
        {
            let key = protectors.unlock_with_password(&self.crypto, passphrase)?;
            return match self.read(which, &key) {
                Ok(_) => Ok(key),
                Err(Error::WrongKey) => Err(Error::ForeignProtectors),
                Err(e) => Err(e),
            };
        }
        let envelope = Envelope::read(&self.path(which), which)?;
        let key = envelope.unwrap_key(&self.crypto, passphrase)?;
        envelope.graph(&self.crypto, &key, which)?;
        // Best effort: without the lock or the file, the envelope keeps opening the store.
        if which == Which::Main
            && let Ok(_lock) = self.lock()
        {
            self.migrate(&key, passphrase);
        }
        Ok(key)
    }

    /// The graph, read from the file now. This is also how a key that was released elsewhere is checked.
    ///
    /// # Errors
    /// [`Error::Missing`], [`Error::WrongKey`], [`Error::Damaged`], [`Error::Crypto`] or [`Error::Io`].
    pub fn read(&self, which: Which, key: &VaultKey) -> Result<Graph, Error> {
        Ok(self.open(which, key)?.1)
    }

    /// Changes the store: under the lock, reads it, applies `apply` to the graph and writes it when the graph
    /// changed. What `apply` refuses is not written.
    ///
    /// # Errors
    /// What `apply` returns, or any [`Error`] of reading and writing; the file is as it was.
    pub fn update<T, E: From<Error>>(
        &self,
        which: Which,
        key: &VaultKey,
        apply: impl FnOnce(&mut Graph) -> Result<T, E>,
    ) -> Result<T, E> {
        let _lock = self.lock()?;
        let (mut envelope, mut graph) = self.open(which, key)?;
        let before = graph.clone();
        let out = apply(&mut graph)?;
        if graph != before {
            envelope.set_graph(&self.crypto, key, &graph)?;
            write(&self.path(which), &envelope.encode())?;
        }
        Ok(out)
    }

    /// Changes the passphrase of an unlocked store. A re-wrap: the key and the data stay. `key` is the open store's.
    ///
    /// For the main store the protector file is written first, then the envelope, so that the old passphrase opens
    /// neither.
    ///
    /// # Errors
    /// Any [`Error`]. Only after [`Error::StoreNotRewritten`] has anything changed.
    pub fn change_passphrase(
        &self,
        which: Which,
        key: &VaultKey,
        current: &Secret,
        next: &Secret,
    ) -> Result<(), Error> {
        if next.expose().encode_utf16().count() < PASSPHRASE_MIN {
            return Err(Error::ShortPassphrase);
        }
        if next == current {
            return Err(Error::SamePassphrase);
        }
        let _lock = self.lock()?;
        let path = self.path(which);
        // A copy that an unfinished write left behind may still open with the current passphrase.
        remove_leftovers(&path).map_err(Error::Leftover)?;
        if which == Which::Main {
            remove_leftovers(&self.protectors_path()).map_err(Error::Leftover)?;
        }
        let (mut envelope, _) = self.open(which, key)?;
        if which == Which::Main
            && let Some(protectors) = self.protectors()?
        {
            let vmk = protectors.unlock_with_password(&self.crypto, current)?;
            // The envelope is not asked for `current`: an interrupted change leaves it on the passphrase before.
            if !envelope.passphrase_sealed() {
                return Err(Error::NotPassphrase);
            }
            if !same(vmk.expose(), key.expose()) {
                return Err(Error::ForeignProtectors);
            }
            envelope.wrap(&self.crypto, key, next)?;
            let protectors = protectors.rewrap_password(&self.crypto, &vmk, next)?;
            write(&self.protectors_path(), protectors.encode().as_bytes())?;
            return write(&path, &envelope.encode())
                .map_err(|e| Error::StoreNotRewritten(Box::new(e)));
        }
        let proven = envelope.unwrap_key(&self.crypto, current)?;
        if !same(proven.expose(), key.expose()) {
            return Err(Error::WrongPassphrase);
        }
        envelope.wrap(&self.crypto, key, next)?;
        write(&path, &envelope.encode())?;
        if which == Which::Main {
            self.migrate(key, next);
        }
        Ok(())
    }

    /// Deletes the CUI store file and what unfinished writes left of it. Where the store file is a link, the file it
    /// leads to goes first, then the link. `false` when there was no store file.
    ///
    /// # Errors
    /// [`Error::Unreachable`], [`Error::Leftover`], [`Error::Busy`] or [`Error::Io`].
    pub fn destroy_cui(&self) -> Result<bool, Error> {
        let _lock = self.lock()?;
        let path = self.path(Which::Cui);
        if dangling(&path) {
            return Err(Error::Unreachable);
        }
        remove_leftovers(&path).map_err(Error::Leftover)?;
        // The store is the file a link leads to: saves go there.
        if path.is_symlink() {
            std::fs::canonicalize(&path)
                .and_then(std::fs::remove_file)
                .map_err(Error::Io)?;
        }
        match std::fs::remove_file(path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(Error::Io(e)),
        }
    }

    fn lock(&self) -> Result<FileLock, Error> {
        group_lock(&self.folder, LOCK, LOCK_WAIT)
            .map_err(Error::Io)?
            .ok_or(Error::Busy)
    }

    fn open(&self, which: Which, key: &VaultKey) -> Result<(Envelope, Graph), Error> {
        let envelope = Envelope::read(&self.path(which), which)?;
        let graph = envelope.graph(&self.crypto, key, which)?;
        Ok((envelope, graph))
    }

    /// Makes the protector file of a store that has none, with its key unchanged as the VMK. Written, read back and
    /// proven; a file that does not prove is removed. The caller holds the lock.
    fn migrate(&self, key: &VaultKey, passphrase: &Secret) {
        if !matches!(self.protectors(), Ok(None)) {
            return;
        }
        let made = Protectors::create(&self.crypto, key, passphrase).and_then(|doc| {
            write(&self.protectors_path(), doc.encode().as_bytes())?;
            let read_back = self.protectors()?.ok_or(Error::Missing)?;
            let proven = read_back.unlock_with_password(&self.crypto, passphrase)?;
            if !same(proven.expose(), key.expose()) {
                return Err(Error::ForeignProtectors);
            }
            Ok(())
        });
        if made.is_err() {
            let _ = std::fs::remove_file(self.protectors_path());
        }
    }
}
