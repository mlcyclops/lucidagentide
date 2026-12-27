// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the vault tests share: a scratch directory, cryptography that ignores this machine's policy, and
//! key stores that are not the operating system's.

#![allow(
    dead_code,
    unreachable_pub,
    clippy::allow_attributes,
    clippy::unwrap_used,
    clippy::missing_panics_doc,
    clippy::missing_assert_message,
    reason = "each test file uses a part of it"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lucid_vault::engine_vault::*;
use lucid_vault::fips_crypto::{FipsCrypto, FipsPolicy};

/// A directory of its own per call, removed on drop.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Scratch {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lucid-{name}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch");
        Scratch(fs::canonicalize(&dir).expect("scratch"))
    }

    /// The vault directory; not made yet.
    pub fn vault(&self) -> PathBuf {
        self.0.join("lucid-engine-vault")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn crypto() -> Arc<FipsCrypto> {
    Arc::new(FipsCrypto::probe(FipsPolicy::new(None, None, None)))
}

pub fn random_key() -> VaultKey {
    let mut key = [0; 32];
    crypto().random(&mut key).expect("random");
    VaultKey::from(key)
}

/// A key store in memory. Clones share the record.
#[derive(Clone, Default)]
pub struct FakeStore {
    pub held: Arc<Mutex<Option<VaultKey>>>,
    pub fail: Option<MasterMiss>,
    pub creates: Arc<AtomicU32>,
}

impl FakeStore {
    pub fn with(key: &VaultKey) -> FakeStore {
        FakeStore {
            held: Arc::new(Mutex::new(Some(key.clone()))),
            ..FakeStore::default()
        }
    }

    pub fn failing(miss: MasterMiss) -> FakeStore {
        FakeStore {
            fail: Some(miss),
            ..FakeStore::default()
        }
    }

    pub fn creates(&self) -> u32 {
        self.creates.load(Ordering::SeqCst)
    }
}

impl OsKeyStore for FakeStore {
    fn kind(&self) -> VaultBackendKind {
        VaultBackendKind::Dpapi
    }
    fn read(&self) -> MasterRead {
        match &self.fail {
            Some(miss) => Err(miss.clone()),
            None => self.held.lock().unwrap().clone().ok_or(MasterMiss::Absent),
        }
    }
    fn create(&self, key: &VaultKey) -> bool {
        *self.held.lock().unwrap() = Some(key.clone());
        self.creates.fetch_add(1, Ordering::SeqCst);
        true
    }
}

/// A key store in a file, shared with other processes. `diff/interop_engine_vault.ts` has the same one.
pub struct FileStore {
    pub file: PathBuf,
    /// How long `create` takes.
    pub slow: Duration,
    pub creates: AtomicU32,
}

impl FileStore {
    pub fn new(file: &Path) -> FileStore {
        FileStore {
            file: file.to_owned(),
            slow: Duration::ZERO,
            creates: AtomicU32::new(0),
        }
    }
}

impl OsKeyStore for FileStore {
    fn kind(&self) -> VaultBackendKind {
        VaultBackendKind::Dpapi
    }
    fn read(&self) -> MasterRead {
        let bytes = fs::read(&self.file).map_err(|_| MasterMiss::Absent)?;
        let key = <[u8; 32]>::try_from(&bytes[..]);
        key.map(VaultKey::from)
            .map_err(|_| MasterMiss::Unreadable("length".into()))
    }
    fn create(&self, key: &VaultKey) -> bool {
        self.creates.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(self.slow);
        let temp = self.file.with_extension(std::process::id().to_string());
        fs::write(&temp, key.expose()).is_ok() && fs::rename(&temp, &self.file).is_ok()
    }
}

/// A vault over `store`.
pub fn vault(dir: &Path, store: impl OsKeyStore + 'static) -> EngineVault {
    EngineVault::with_store(dir, crypto(), Some(Box::new(store)))
}

pub fn delta(set: &[(&str, &str)], del: &[&str]) -> VaultDelta {
    VaultDelta {
        set: set
            .iter()
            .map(|(r, v)| ((*r).to_owned(), Secret::from(*v)))
            .collect(),
        del: del.iter().map(|r| (*r).to_owned()).collect(),
        ..VaultDelta::default()
    }
}

/// `{ref: value}` of what the vault holds.
pub fn values(entries: &VaultEntries) -> Vec<(&str, &str)> {
    entries
        .iter()
        .map(|(r, e)| (r.as_str(), e.value.expose()))
        .collect()
}

/// Names in a directory, sorted.
pub fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("directory")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A real TypeScript script of `diff/`, with a home folder that is not the user's. Needs `bun` on PATH.
pub fn bun(script: &str, scratch: &Scratch) -> Command {
    let mut command = Command::new("bun");
    command
        .arg(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("diff")
                .join(script),
        )
        .env("LUCID_GUI_SETTINGS_FILE", scratch.0.join("lucid-gui.json"))
        .env("LUCID_OMP_MODELS_YAML", scratch.0.join("models.yml"))
        .env_remove("LUCID_ENGINE_VAULT_DIR")
        .env_remove("LUCID_FIPS_REQUIRED")
        .env_remove("LUCID_MANAGED_CONFIG");
    command
}

/// Runs to the end and returns what it printed.
pub fn output(mut command: Command) -> String {
    let out = command.output().expect("bun runs");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "bun failed: {stderr}");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}
