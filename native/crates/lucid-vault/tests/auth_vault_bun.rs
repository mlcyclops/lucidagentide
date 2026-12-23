// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One `agent.db` used by both SQLite builds: the adapter's and Bun's (omp's), running `desktop/auth_vault.ts`.
//! Needs `bun` on PATH. Fake tokens, temporary files.

use std::fs;
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use lucid_vault::auth_vault::sqlite::SqliteAuthStore;
use lucid_vault::auth_vault::*;
use serde_json::{Value, json};

const P: &str = "openai-codex";
const A: &str = "email:a@example.com";
const B: &str = "email:b@example.com";
const C: &str = "email:c@example.com";
const INACTIVE: &str = "lucid:inactive-account";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn bun(mode: &str, db: &Path) -> Command {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("diff/interop_auth_vault.ts");
    let mut command = Command::new("bun");
    command.arg(script).arg(mode).arg(db);
    command
}

/// Runs to the end and returns what it printed.
fn run(mut command: Command) -> String {
    let out = command.output().expect("bun runs");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "bun failed: {stderr}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// What the adapter reads, in the shape the Bun side prints.
fn seen_by_rust(store: &SqliteAuthStore) -> Value {
    let rows: Vec<Value> = store
        .rows()
        .expect("rows")
        .into_iter()
        .map(|r| {
            json!({"id": r.id, "provider": r.provider, "credential_type": r.credential_type,
                "identity_key": r.identity_key, "disabled_cause": r.disabled_cause})
        })
        .collect();
    let list: Vec<Value> = list_oauth_rows(P, store)
        .into_iter()
        .map(|r| json!({"identityKey": r.identity_key, "disabledCause": r.disabled_cause}))
        .collect();
    let snapshot: Vec<Value> = credential_snapshot(P, store)
        .into_iter()
        .map(|r| {
            // JS prints a whole number without ".0".
            let updated_at: i64 = format!("{}", r.updated_at).parse().expect("whole");
            json!({"id": r.id, "identityKey": r.identity_key, "updatedAt": updated_at, "active": r.active})
        })
        .collect();
    json!({"rows": rows, "list": list, "snapshot": snapshot})
}

fn seen_by_bun(db: &Path) -> Value {
    serde_json::from_str(&run(bun("read", db))).expect("json")
}

/// `identity_key` and `disabled_cause` of the three logins.
fn causes(store: &SqliteAuthStore) -> Vec<(String, Option<String>)> {
    store
        .rows()
        .expect("rows")
        .into_iter()
        .filter(|r| r.credential_type == "oauth")
        .map(|r| (r.identity_key.expect("identity"), r.disabled_cause))
        .collect()
}

fn pairs(expected: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
    expected
        .iter()
        .map(|(who, why)| ((*who).to_owned(), why.map(str::to_owned)))
        .collect()
}

#[test]
fn diff_auth_vault_bun_and_rust_share_one_wal_vault() {
    let scratch =
        Scratch(std::env::temp_dir().join(format!("lucid-auth-bun-test-{}", std::process::id())));
    let _ = fs::remove_dir_all(&scratch.0);
    fs::create_dir_all(&scratch.0).expect("scratch");
    let db = scratch.0.join("agent.db");
    let store = SqliteAuthStore::new(&db);

    // Bun writes, Rust reads.
    run(bun("seed", &db));
    let header = fs::read(&db).expect("database");
    assert_eq!(header.get(18..20), Some(&[2u8, 2][..]), "a WAL database");
    assert_eq!(seen_by_rust(&store), seen_by_bun(&db));
    assert_eq!(
        causes(&store),
        pairs(&[(A, None), (B, None), (C, Some(INACTIVE))])
    );

    // Rust writes, Bun reads.
    let keep = |provider: &str| (provider == P).then(|| format!("oauth:{A}"));
    assert_eq!(enforce_one_active_oauth(&keep, &store)[0].parked, 1);
    assert_eq!(disconnect_oauth_identity(P, Some(C), &store).removed, 1);
    assert_eq!(causes(&store), pairs(&[(A, None), (B, Some(INACTIVE))]));
    assert_eq!(seen_by_bun(&db), seen_by_rust(&store));

    // The TypeScript switches the account, Rust reads it.
    let mut switch = bun("switch", &db);
    switch.arg(B);
    assert_eq!(run(switch).trim(), r#"{"parked":1,"unparked":1}"#);
    assert_eq!(causes(&store), pairs(&[(A, Some(INACTIVE)), (B, None)]));

    // Bun holds the write lock across a process boundary.
    let mut hold = bun("hold", &db);
    hold.arg(B).stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut holder = hold.spawn().expect("bun runs");
    let mut line = String::new();
    BufReader::new(holder.stdout.take().expect("stdout"))
        .read_line(&mut line)
        .expect("the holder reports");
    assert_eq!(line.trim(), "held");
    let during = causes(&store);
    let refused = park_all_oauth(P, &store).reason;
    drop(holder.stdin.take());
    assert!(holder.wait().expect("holder ends").success());
    assert_eq!(
        during,
        pairs(&[(A, Some(INACTIVE)), (B, None)]),
        "the uncommitted change is not read"
    );
    assert_eq!(refused.as_deref(), Some("database is locked"));
    assert_eq!(
        causes(&store),
        pairs(&[(A, Some(INACTIVE)), (B, Some("held"))])
    );
    assert_eq!(activate_landed_identity(P, Some(B), &store).unparked, 1);
    assert_eq!(seen_by_bun(&db), seen_by_rust(&store));
}
