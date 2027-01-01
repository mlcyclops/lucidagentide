// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Two owners of one settings file, as with two LUCIDs on one data folder. Each has a lock of its own in memory, so
//! only the lock file keeps them apart.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use common::*;
use lucid_settings::owner::Owner;
use lucid_settings::settings::SaveError;
use lucid_settings::vault_names::{Secret, Vault, VaultChange, VaultError};
use lucid_settings::{FileError, lock_file};
use serde_json::{Value, json};

/// A vault whose key store takes its time before it stores anything.
struct Slow(Arc<MemoryVault>, Duration);

impl Vault for Slow {
    fn read(&self) -> Result<BTreeMap<String, Secret>, VaultError> {
        self.0.read()
    }
    fn write(&self, changes: &[(String, Option<Secret>)]) -> Result<(), VaultError> {
        std::thread::sleep(self.1);
        self.0.write(changes)
    }
    fn update(&self, change: &mut VaultChange<'_>) -> Result<(), VaultError> {
        std::thread::sleep(self.1);
        self.0.update(change)
    }
}

fn two(scratch: &Scratch, vault: &Arc<MemoryVault>, takes: Duration) -> [Arc<Owner>; 2] {
    [(); 2].map(|()| {
        let slow = Arc::new(Slow(Arc::<MemoryVault>::clone(vault), takes));
        owner(scratch, &FakeClock::new(), &slow)
    })
}

fn put(owner: &Owner, key: &str, value: Value) {
    owner
        .update(|s| {
            s.values.insert(key.into(), value);
        })
        .expect("saved");
}

fn account(id: &str, key: &str) -> Value {
    json!({"openai": [{"id": id, "key": key}]})
}

/// Runs both, `b` that much later.
fn both(a: impl FnOnce() + Send, b: impl FnOnce() + Send, later: Duration) {
    std::thread::scope(|threads| {
        threads.spawn(a);
        std::thread::sleep(later);
        threads.spawn(b);
    });
}

#[test]
fn saves_at_the_same_time_all_arrive() {
    for apart in [0, 1, 2] {
        let scratch = Scratch::new();
        let [a, b] = two(&scratch, &MemoryVault::with(&[]), Duration::ZERO);
        for n in 0..100 {
            both(
                || put(&a, &format!("a{n}"), json!(n)),
                || put(&b, &format!("b{n}"), json!(n)),
                Duration::from_millis(apart),
            );
        }
        let saved = scratch.json();
        assert_eq!(saved.as_object().map(serde_json::Map::len), Some(200));
    }
}

#[test]
fn a_save_during_a_slow_one_of_a_secret_arrives() {
    for later in [0, 100, 200, 300, 400] {
        let scratch = Scratch::new();
        let vault = MemoryVault::with(&[]);
        let [a, b] = two(&scratch, &vault, Duration::from_millis(500));
        both(
            || put(&a, "accounts", account("one", "sk-made-up-1")),
            || put(&b, "theme", json!("dark")),
            Duration::from_millis(later),
        );
        let saved = scratch.json();
        assert_eq!(saved["theme"], "dark", "{later} ms later");
        assert_eq!(saved["accounts"]["openai"][0]["id"], "one", "{later} ms");
    }
}

#[test]
fn a_token_replaced_while_the_other_stores_a_key_is_kept() {
    let server = |token: &str| json!([{"id": "s1", "url": "https://mcp.example", "token": token}]);
    for later in [0, 20, 60, 100] {
        let scratch = Scratch::new();
        let vault = MemoryVault::with(&[]);
        let [a, b] = two(&scratch, &vault, Duration::from_millis(100));
        put(&a, "mcpServers", server("made-up-old"));
        both(
            || put(&b, "accounts", account("one", "sk-made-up-1")),
            || put(&a, "mcpServers", server("made-up-new")),
            Duration::from_millis(later),
        );
        let seen = b.load().expect("read");
        assert_eq!(
            seen.values["mcpServers"][0]["token"], "made-up-new",
            "{later} ms later"
        );
        assert_eq!(seen.values["accounts"]["openai"][0]["key"], "sk-made-up-1");
    }
}

#[test]
fn a_file_another_program_holds_is_read_and_not_written() {
    let scratch = Scratch::new();
    let [a, _] = two(&scratch, &MemoryVault::with(&[]), Duration::ZERO);
    put(&a, "theme", json!("dark"));
    let held = lock_file(&scratch.file()).expect("free");
    let saved = a.update(|s| {
        s.values.insert("theme".into(), json!("light"));
    });
    assert!(
        matches!(saved, Err(SaveError::File(FileError::InUse))),
        "{saved:?}"
    );
    assert_eq!(a.load().expect("read").values["theme"], "dark");
    drop(held);
    assert_eq!(scratch.json()["theme"], "dark");
}
