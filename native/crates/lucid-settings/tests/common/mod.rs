// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the tests pass in: clocks, a vault in memory, a log, and an owner's route without a network.
#![allow(dead_code, reason = "each test file uses its own part")]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lucid_base::origin_guard::ReqShape;
use lucid_settings::change::Change;
use lucid_settings::clock::Clock;
use lucid_settings::owner::{FollowUp, Owner, Request, Response};
use lucid_settings::registry::Effect;
use lucid_settings::sender::{Delivery, Sender, Transport};
use lucid_settings::vault_names::{Secret, Vault, VaultChange, VaultError};
use serde_json::{Value, json};

pub(crate) const TOKEN: &str = "a token for the tests";
pub(crate) const PORT: u16 = 4317;

/// A folder that goes away with the test.
pub(crate) struct Scratch(pub(crate) PathBuf);

impl Scratch {
    pub(crate) fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("lucid-settings-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a folder");
        Self(dir)
    }

    pub(crate) fn file(&self) -> PathBuf {
        self.0.join("lucid-gui.json")
    }

    pub(crate) fn put(&self, text: &str) {
        std::fs::write(self.file(), text).expect("written");
    }

    pub(crate) fn text(&self) -> String {
        std::fs::read_to_string(self.file()).expect("the settings file")
    }

    pub(crate) fn json(&self) -> Value {
        serde_json::from_str(&self.text()).expect("JSON")
    }

    /// The names of the other files in the folder.
    pub(crate) fn others(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .expect("the folder")
            .map(|e| {
                e.expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|name| {
                !["lucid-gui.json", "lucid-gui.json.bak", "locks"].contains(&name.as_str())
            })
            .collect();
        names.sort();
        names
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A clock that moves only when someone waits or a test sets it.
#[derive(Default)]
pub(crate) struct FakeClock {
    pub(crate) wall: AtomicI64,
    pub(crate) steady: AtomicU64,
}

pub(crate) const NOW: i64 = 1_766_500_000_000;

impl FakeClock {
    pub(crate) fn new() -> Arc<Self> {
        let clock = Self::default();
        clock.wall.store(NOW, Ordering::SeqCst);
        Arc::new(clock)
    }

    pub(crate) fn pass(&self, ms: u32) {
        self.wall.fetch_add(i64::from(ms), Ordering::SeqCst);
        self.steady.fetch_add(u64::from(ms), Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn wall_ms(&self) -> i64 {
        self.wall.load(Ordering::SeqCst)
    }
    fn monotonic(&self) -> Duration {
        Duration::from_millis(self.steady.load(Ordering::SeqCst))
    }
    fn sleep(&self, time: Duration) {
        self.pass(u32::try_from(time.as_millis()).expect("short"));
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A vault in memory.
#[derive(Default)]
pub(crate) struct MemoryVault {
    pub(crate) secrets: Mutex<BTreeMap<String, Secret>>,
    pub(crate) locked: AtomicBool,
    /// It cannot be decrypted: reading fails, and a write sets it aside and starts an empty one, as the engine's
    /// vault does.
    pub(crate) unreadable: AtomicBool,
    /// How often that happened.
    pub(crate) set_aside: AtomicU32,
    /// How often it was asked for anything while it could not be decrypted.
    pub(crate) asked: AtomicU32,
    /// This machine can keep none.
    pub(crate) absent: AtomicBool,
}

impl MemoryVault {
    pub(crate) fn with(secrets: &[(&str, &str)]) -> Arc<Self> {
        let vault = Self::default();
        for (name, secret) in secrets {
            vault
                .secrets
                .lock()
                .expect("no test panicked")
                .insert((*name).into(), Secret::new(*secret));
        }
        Arc::new(vault)
    }

    pub(crate) fn names(&self) -> Vec<String> {
        self.secrets
            .lock()
            .expect("no test panicked")
            .keys()
            .cloned()
            .collect()
    }

    pub(crate) fn get(&self, name: &str) -> Option<String> {
        Some(
            self.secrets
                .lock()
                .expect("no test panicked")
                .get(name)?
                .expose()
                .to_owned(),
        )
    }

    fn open(&self) -> Result<(), VaultError> {
        if self.locked.load(Ordering::SeqCst) || self.absent.load(Ordering::SeqCst) {
            Err(VaultError("no key store".into()))
        } else {
            Ok(())
        }
    }
}

impl Vault for MemoryVault {
    fn is_there(&self) -> bool {
        !self.absent.load(Ordering::SeqCst)
    }
    fn read(&self) -> Result<BTreeMap<String, Secret>, VaultError> {
        self.open()?;
        if self.unreadable.load(Ordering::SeqCst) {
            self.asked.fetch_add(1, Ordering::SeqCst);
            return Err(VaultError("it cannot be decrypted".into()));
        }
        Ok(self.secrets.lock().expect("no test panicked").clone())
    }
    fn write(&self, changes: &[(String, Option<Secret>)]) -> Result<(), VaultError> {
        self.open()?;
        let mut secrets = self.secrets.lock().expect("no test panicked");
        if self.unreadable.swap(false, Ordering::SeqCst) {
            secrets.clear();
            self.set_aside.fetch_add(1, Ordering::SeqCst);
            self.asked.fetch_add(1, Ordering::SeqCst);
        }
        for (name, secret) in changes {
            match secret {
                Some(secret) => secrets.insert(name.clone(), secret.clone()),
                None => secrets.remove(name),
            };
        }
        Ok(())
    }
    fn update(&self, change: &mut VaultChange<'_>) -> Result<(), VaultError> {
        self.open()?;
        if self.unreadable.load(Ordering::SeqCst) {
            self.asked.fetch_add(1, Ordering::SeqCst);
            return Err(VaultError("it cannot be decrypted".into()));
        }
        // Read and written under one lock, as the engine's vault does under its lock file.
        let mut secrets = self.secrets.lock().expect("no test panicked");
        for (name, secret) in change(&secrets) {
            match secret {
                Some(secret) => secrets.insert(name, secret),
                None => secrets.remove(&name),
            };
        }
        Ok(())
    }
}

/// Something a test does in the middle of a call, once.
pub(crate) type Once = Mutex<Option<Box<dyn FnOnce() + Send>>>;

/// A vault in front of another, to step in between.
pub(crate) struct Hooked {
    pub(crate) inner: Arc<MemoryVault>,
    /// Before the next read.
    pub(crate) on_read: Once,
    /// After the next read that is not part of an update: whoever writes what it read then writes over this.
    pub(crate) after_read: Once,
    /// After the next write that stores a secret.
    pub(crate) on_store: Once,
    /// An update reads and then cannot store, as on a full disk.
    pub(crate) cannot_store: AtomicBool,
}

impl Hooked {
    pub(crate) fn new(inner: &Arc<MemoryVault>) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::clone(inner),
            on_read: Once::default(),
            after_read: Once::default(),
            on_store: Once::default(),
            cannot_store: AtomicBool::new(false),
        })
    }
}

fn run_once(once: &Once) {
    let step = once.lock().expect("no test panicked").take();
    if let Some(step) = step {
        step();
    }
}

impl Vault for Hooked {
    fn read(&self) -> Result<BTreeMap<String, Secret>, VaultError> {
        run_once(&self.on_read);
        let read = self.inner.read();
        run_once(&self.after_read);
        read
    }
    fn write(&self, changes: &[(String, Option<Secret>)]) -> Result<(), VaultError> {
        let written = self.inner.write(changes);
        if changes.iter().any(|(_, secret)| secret.is_some()) {
            run_once(&self.on_store);
        }
        written
    }
    fn update(&self, change: &mut VaultChange<'_>) -> Result<(), VaultError> {
        if self.cannot_store.load(Ordering::SeqCst) {
            change(&self.inner.read()?);
            return Err(VaultError("the disk is full".into()));
        }
        let mut stores = false;
        let written = self.inner.update(&mut |now| {
            let changes = change(now);
            stores = changes.iter().any(|(_, secret)| secret.is_some());
            changes
        });
        if stores {
            run_once(&self.on_store);
        }
        written
    }
}

/// Writes down what the owner does after a change.
#[derive(Default, Clone)]
pub(crate) struct Followed(pub(crate) Arc<Mutex<Vec<Effect>>>);

impl FollowUp for Followed {
    fn run(&self, effect: Effect, _changes: &[Change]) -> Result<(), String> {
        self.0.lock().expect("no test panicked").push(effect);
        Err("this error changes nothing".into())
    }
}

/// The log of a test.
#[derive(Default, Clone)]
pub(crate) struct Lines(pub(crate) Arc<Mutex<Vec<String>>>);

impl Lines {
    pub(crate) fn log(&self) -> lucid_settings::Log {
        let lines = Arc::clone(&self.0);
        Arc::new(move |line| {
            lines
                .lock()
                .expect("no test panicked")
                .push(line.to_owned());
        })
    }

    pub(crate) fn text(&self) -> String {
        self.0.lock().expect("no test panicked").join("\n")
    }
}

pub(crate) fn owner<C: Clock + 'static, V: Vault + 'static>(
    scratch: &Scratch,
    clock: &Arc<C>,
    vault: &Arc<V>,
) -> Arc<Owner> {
    let (clock, vault) = (Arc::<C>::clone(clock), Arc::<V>::clone(vault));
    let log = Lines::default().log();
    Arc::new(
        Owner::open(
            scratch.file(),
            TOKEN,
            clock,
            vault,
            Box::new(Followed::default()),
            log,
        )
        .expect("an owner"),
    )
}

pub(crate) fn shape() -> ReqShape {
    ReqShape {
        method: "POST".into(),
        host: Some(format!("127.0.0.1:{PORT}")),
        origin: None,
        content_type: Some("application/json".into()),
    }
}

pub(crate) fn post(owner: &Owner, body: &str) -> Response {
    owner.handle(&Request {
        shape: &shape(),
        port: PORT,
        token: Some(TOKEN),
        body: body.as_bytes(),
    })
}

pub(crate) fn body(id: &str, expires: i64, changes: &Value) -> String {
    json!({"v": 1, "id": id, "expires": expires, "changes": changes}).to_string()
}

/// `status result`.
pub(crate) fn told(response: &Response) -> String {
    let body: Value = serde_json::from_str(&response.body).expect("a JSON body");
    assert_eq!(body["v"], 1, "the version");
    format!(
        "{} {}",
        response.status,
        body["result"].as_str().unwrap_or("-")
    )
}

pub(crate) type Script = Box<dyn FnMut(&str, Duration) -> Delivery + Send>;

/// A transport a test writes itself. Each call sees the body and how long the sender listens.
pub(crate) struct Scripted(pub(crate) Mutex<Script>);

impl Transport for Scripted {
    fn send(&self, body: &str, timeout: Duration) -> Delivery {
        (self.0.lock().expect("no test panicked"))(body, timeout)
    }
}

/// Straight into the owner's route.
pub(crate) fn deliver(owner: &Owner, body: &str) -> Delivery {
    let Response { status, body } = post(owner, body);
    Delivery::Answer {
        status,
        body: body.into_bytes(),
    }
}

pub(crate) fn sender<C: Clock + 'static>(
    scratch: &Scratch,
    clock: &Arc<C>,
    vault: &Arc<MemoryVault>,
    lines: &Lines,
    script: impl FnMut(&str, Duration) -> Delivery + Send + 'static,
) -> Sender {
    let (clock, vault) = (Arc::<C>::clone(clock), Arc::<MemoryVault>::clone(vault));
    let transport = Box::new(Scripted(Mutex::new(Box::new(script))));
    Sender::open(
        scratch.file(),
        clock,
        vault,
        transport,
        Box::new(|| {}),
        lines.log(),
    )
    .expect("a sender")
}

/// Waits until it is so.
pub(crate) fn until(what: &str, mut so: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !so() {
        assert!(
            // Only ends a hang: processes restarted on a loaded machine need more than twenty seconds.
            start.elapsed() < Duration::from_secs(60),
            "it never happened: {what}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}
