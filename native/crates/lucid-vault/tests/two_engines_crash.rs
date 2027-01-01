// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! This port and `desktop/engine_vault.ts` under Bun write one vault at the same time, while further writers
//! of both kinds are killed: this port before each of its file-changing calls in turn, the TypeScript at
//! any moment. Nothing that was acknowledged is lost, every state opens, and no secret is in a file or a log.
//!
//! `LUCID_VAULT_ROUNDS` says how many writers are killed (default 40). Linux, needs `cc` and `bun`.

#![cfg(target_os = "linux")]
#![expect(
    clippy::unwrap_used,
    reason = "helpers of tests: a panic is the failed assertion"
)]

mod common;
#[path = "common/preload.rs"]
mod preload;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::*;
use lucid_vault::engine_vault::*;
use preload::preload;
use serde_json::json;

const DIR: &str = "LUCID_STEADY_VAULT";
const KEY: &str = "LUCID_STEADY_KEY";
const NAME: &str = "LUCID_STEADY_NAME";
const STOP: &str = "LUCID_STEADY_STOP";
/// Is in every secret of this test.
const PLAIN: &str = "PLAIN-";
/// A write makes eight such calls. Coprime with the four rounds of a cycle, so each call has its turn.
const STEPS: u32 = 9;

fn open(dir: &Path, key: &Path) -> EngineVault {
    EngineVault::with_store(dir, crypto(), Some(Box::new(FileStore::new(key))))
}

fn count_in(entries: &VaultEntries, name: &str) -> u32 {
    let held = entries.get(name).map_or("PLAIN-0", |e| e.value.expose());
    held.strip_prefix(PLAIN).unwrap().parse().unwrap()
}

/// A writer in a process of its own. Does nothing unless the test below started it.
#[test]
fn steady_child() {
    let var = |name| std::env::var_os(name).map(PathBuf::from);
    let (Some(dir), Some(key), Some(name)) = (var(DIR), var(KEY), var(NAME)) else {
        return;
    };
    let (vault, name) = (open(&dir, &key), name.to_str().unwrap().to_owned());
    let stop = var(STOP);
    let mut acknowledged = None;
    while stop.as_ref().is_none_or(|s| !s.exists()) {
        let mut next = 0;
        let written = vault.mutate(|now| {
            let held = count_in(now, &name);
            assert!(
                acknowledged.is_none_or(|n| n == held),
                "lost an acknowledged write"
            );
            next = held + 1;
            delta(&[(&name, &format!("{PLAIN}{next}"))], &[])
        });
        match written {
            Ok(_) => acknowledged = Some(next),
            // Nothing was written: the next turn does it.
            Err(VaultError::Lock(why)) if why.contains("no longer held") => {}
            Err(e) => panic!("{e}"),
        }
        if stop.is_none() {
            break;
        }
        // Leaves the others a gap to get the lock in.
        std::thread::sleep(Duration::from_millis(2));
    }
}

struct Field {
    s: Scratch,
    key: PathBuf,
    stop: PathBuf,
}

impl Field {
    fn log(&self, name: &str) -> Stdio {
        let path = self.s.0.join(format!("{name}.log"));
        let log = fs::File::options().create(true).append(true).open(path);
        log.unwrap().into()
    }

    fn rust(&self, name: &str) -> Command {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["steady_child", "--exact", "--nocapture", "--test-threads=1"])
            .env(DIR, self.s.vault())
            .env(KEY, &self.key)
            .env(NAME, name)
            .stdout(self.log(name))
            .stderr(self.log(name));
        c
    }

    fn bun(&self, name: &str) -> Command {
        let mut c = bun("interop_engine_vault.ts", &self.s);
        c.args(["steady".as_ref(), self.s.vault().as_path(), &self.key])
            .arg(name)
            .arg(&self.stop)
            .stdout(self.log(name))
            .stderr(self.log(name));
        c
    }

    /// A writer of this port that is stopped before one of its calls. `before` is what the one before it had
    /// counted to; returns what is in the vault now.
    fn stop_rust(&self, vault: &EngineVault, library: &Path, round: u32, before: u32) -> u32 {
        let mut victim = self.rust("rust-victim");
        victim
            .env("LD_PRELOAD", library)
            .env("KILL_AT", (round % STEPS + 1).to_string());
        let mut child = victim.spawn().unwrap();
        let completed = ended(&mut child, "rust-victim");
        self.age_lock_of(child.id());
        let after = vault.read();
        assert_eq!(after.problem, None, "round {round}");
        let now = count_in(&after.entries, "rust-victim");
        let fits = now == before + 1 || (!completed && now == before);
        assert!(fits, "round {round}: {before} to {now}");
        now
    }

    /// A TypeScript writer that is killed at some moment of its writes.
    fn kill_bun(&self, vault: &EngineVault, round: u32) {
        let name = "bun-victim";
        // It counts from nothing.
        vault.update(delta(&[], &[name])).unwrap();
        let mut child = self.bun(name).spawn().unwrap();
        let start = Instant::now();
        while count_in(&vault.read().entries, name) < 2 {
            assert!(start.elapsed() < Duration::from_secs(60), "no write");
            assert!(child.try_wait().unwrap().is_none(), "it ended");
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_micros(u64::from(round * 7919 % 20_000)));
        let reached = count_in(&vault.read().entries, name);
        child.kill().unwrap();
        ended(&mut child, name);
        self.age_lock_of(child.id());
        let after = vault.read();
        assert_eq!(after.problem, None, "round {round}");
        let now = count_in(&after.entries, name);
        assert!(now >= reached, "round {round}: lost");
    }

    /// Every file of the vault, the locks and what a killed writer left: none shows a secret.
    fn assert_sealed(&self, round: u32) {
        for f in fs::read_dir(self.s.vault()).unwrap() {
            // It may be gone since the listing.
            let Ok(bytes) = fs::read(f.unwrap().path()) else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains(PLAIN), "round {round}: a secret in a file");
        }
    }

    /// Makes the lock of the dead process `pid` old enough to be taken over. Nobody else touches it before.
    fn age_lock_of(&self, pid: u32) {
        for name in ["secrets.lock", "master.lock"] {
            let lock = self.s.vault().join(name);
            let Ok(raw) = fs::read(&lock) else {
                continue;
            };
            if raw.is_empty() {
                // Killed between the create and the write, or a living one is there right now.
                // A living holder can release it between the read and this look.
                let Ok(made) = fs::metadata(&lock).and_then(|m| m.modified()) else {
                    continue;
                };
                std::thread::sleep(Duration::from_millis(300));
                let same = fs::metadata(&lock)
                    .is_ok_and(|m| m.len() == 0 && m.modified().unwrap() == made);
                if same {
                    let file = fs::File::options().write(true).open(&lock).unwrap();
                    file.set_modified(made - Duration::from_secs(300)).unwrap();
                }
                continue;
            }
            let Ok(mut body) = serde_json::from_slice::<serde_json::Value>(&raw) else {
                continue;
            };
            if body["pid"] == json!(pid) {
                body["ts"] = json!(1);
                // Not replaced by a rename: the file is the one the dead process made.
                fs::write(&lock, body.to_string()).unwrap();
            }
        }
    }
}

/// Waits for the end, and fails when that takes a minute.
fn ended(child: &mut Child, who: &str) -> bool {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status.success();
        }
        assert!(start.elapsed() < Duration::from_secs(60), "{who} hangs");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn diff_engine_vault_both_engines_write_while_writers_are_killed_at_every_step() {
    let rounds = std::env::var("LUCID_VAULT_ROUNDS").map_or(40, |n| n.parse().unwrap());
    let s = Scratch::new("steady");
    let f = Field {
        key: s.0.join("key"),
        stop: s.0.join("stop"),
        s,
    };
    let library = preload(&f.s);
    let vault = open(&f.s.vault(), &f.key);
    vault.update(delta(&[("start", "PLAIN-1")], &[])).unwrap();
    let mut steady = vec![
        ("rust", f.rust("rust").env(STOP, &f.stop).spawn().unwrap()),
        ("bun", f.bun("bun").spawn().unwrap()),
    ];
    let (mut counted, mut stops) = (0, BTreeMap::<String, u32>::new());
    for round in 0..rounds {
        // One in four is the TypeScript: it takes longer to start than to write.
        if round % 4 == 3 {
            f.kill_bun(&vault, round);
        } else {
            counted = f.stop_rust(&vault, &library, round, counted);
        }
        f.assert_sealed(round);
        for (who, child) in &mut steady {
            assert!(
                child.try_wait().unwrap().is_none(),
                "round {round}: {who} ended"
            );
        }
    }
    fs::write(&f.stop, "").unwrap();
    for (who, child) in &mut steady {
        assert!(ended(child, who), "{who} failed");
    }
    let end = vault.read();
    assert_eq!(end.problem, None);
    assert_eq!(count_in(&end.entries, "start"), 1);
    let status = vault.status();
    assert_eq!(status.set_aside_files, Vec::<String>::new());
    // No log has a secret. The killed ones say in theirs before which call they were stopped.
    for name in ["rust", "bun", "rust-victim", "bun-victim"] {
        let log = fs::read_to_string(f.s.0.join(format!("{name}.log"))).unwrap_or_default();
        assert!(!log.contains(PLAIN), "a secret in the log of {name}");
        for (_, stop) in log.lines().filter_map(|l| l.split_once("STOP before ")) {
            let what = stop.trim_end().split('.').next().unwrap_or(stop);
            *stops.entry(what.to_owned()).or_default() += 1;
        }
    }
    let killed: u32 = stops.values().sum();
    assert!(
        rounds < STEPS || killed > rounds / 4,
        "hardly any was stopped"
    );
    println!(
        "{rounds} rounds with {:?}; rust wrote {}, bun {}; stopped before {stops:?}",
        crypto().info(),
        count_in(&end.entries, "rust"),
        count_in(&end.entries, "bun"),
    );
}
