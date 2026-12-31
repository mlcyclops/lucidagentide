// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of the store half of `vault_v2.test.ts` (its three route tests belong to `vault_routes.ts`), then the
//! rules without a TypeScript test. The same calls against the real TypeScript are in `vault_store_bun.rs`.

#![expect(clippy::unwrap_used, reason = "helpers of tests")]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use lucid_vault::engine_vault::*;
use lucid_vault::market_auth_store::{MarketAuthStore, MarketVault, ReceiptPatch, VaultWrite};
use lucid_vault::market_token::{
    FetchResponse, RenewOptions, RenewStatus, TokenRecord, parse_token_record,
};
use lucid_vault::vault_store::*;
use serde_json::{Value, json};

const TEST_KEY: &str = "key:LUCID_V2_TEST_KEY";

fn store(dir: &Path, keys: FakeStore) -> VaultStore {
    VaultStore::new(vault(dir, keys))
}

fn typed<'a>(reference: &'a str, value: &'a str, kind: VaultKind) -> VaultPut<'a> {
    VaultPut::new(reference, value, kind, VaultSource::Typed)
}

fn file(s: &Scratch) -> Vec<u8> {
    fs::read(s.vault().join(SECRETS_FILE)).unwrap()
}

fn listed(v: &VaultStore) -> BTreeMap<String, VaultEntryMeta> {
    let all = v.list().into_iter();
    all.map(|m| (m.reference.clone(), m)).collect()
}

fn get(v: &VaultStore, reference: &str) -> Option<String> {
    v.get(reference).map(|s| s.expose().to_owned())
}

/// Is `text` in any file under `dir`?
fn on_disk(dir: &Path, text: &str) -> bool {
    fs::read_dir(dir).unwrap().any(|e| {
        let path = e.unwrap().path();
        if path.is_dir() {
            return on_disk(&path, text);
        }
        String::from_utf8_lossy(&fs::read(path).unwrap()).contains(text)
    })
}

// ---- v1 to v2 ----

#[test]
fn ts_vault_v2_a_v1_vault_is_read_and_becomes_v2_on_the_first_real_write() {
    let v1 = [
        (TEST_KEY, "sk-v1-UPGRADE-000000001"),
        ("mcp:docs", "tok-v1-UPGRADE-0002"),
        ("turn:credential", "short1"),
    ];
    let s = Scratch::new("store");
    let key = random_key();
    let map = v1.map(|(r, v)| (r.to_owned(), v.to_owned())).into();
    let sealed = seal_secrets(&crypto(), &key, &map).unwrap();
    fs::create_dir_all(s.vault()).unwrap();
    fs::write(s.vault().join(SECRETS_FILE), sealed.to_string()).unwrap();
    let before = file(&s);

    let v = store(&s.vault(), FakeStore::with(&key));
    assert_eq!(v.vault().read().version, Some(1));
    let meta = listed(&v);
    let m = &meta[TEST_KEY];
    assert_eq!(
        (m.kind, m.source),
        (VaultKind::Apikey, VaultSource::MigratedSettings)
    );
    assert_eq!(m.env_name.as_deref(), Some("LUCID_V2_TEST_KEY"));
    assert_eq!(m.last4.as_deref(), Some("0001"));
    assert_eq!(meta["mcp:docs"].kind, VaultKind::Bearer);
    assert_eq!(meta["turn:credential"].last4, None, "shorter than 12");

    assert!(!v.delete("key:NOT_THERE").unwrap());
    assert_eq!(file(&s), before);

    let figma = VaultPut {
        label: Some("Figma"),
        ..typed("figma_pat", "figd-NEW-ENTRY-0000000009", VaultKind::Pat)
    };
    v.put(&figma).unwrap();
    let raw: Value = serde_json::from_slice(&file(&s)).unwrap();
    assert_eq!(raw["v"], json!(2));
    for (r, value) in v1 {
        assert_eq!(get(&v, r).as_deref(), Some(value));
    }
    let after = listed(&v);
    assert_eq!(after[TEST_KEY].source, VaultSource::MigratedSettings);
    assert_eq!(after["figma_pat"].label, "Figma");
    assert_eq!(after["figma_pat"].last4.as_deref(), Some("0009"));
    assert!(!on_disk(&s.vault(), "UPGRADE"));
}

// ---- the API ----

#[test]
fn ts_vault_v2_put_keeps_first_date_and_source_rotate_stamps_delete_removes() {
    let s = Scratch::new("store");
    let v = store(&s.vault(), FakeStore::default());
    let first = VaultPut {
        source: VaultSource::EnvImport,
        env_name: Some("LUCID_V2_TEST_KEY"),
        rotation_interval_days: Some(90.0),
        ..typed(TEST_KEY, "sk-first-value-00000001", VaultKind::Apikey)
    };
    let first = v.put(&first).unwrap().value;
    assert_eq!(first.source, VaultSource::EnvImport);
    assert_eq!(first.rotation_interval_days, Some(90.0));
    assert_eq!(first.last4.as_deref(), Some("0001"));
    assert_eq!(first.rotated_at, None);
    let second = typed(TEST_KEY, "sk-second-value-0000002", VaultKind::Apikey);
    let replaced = v.put(&second).unwrap().value;
    assert_eq!(replaced.source, VaultSource::EnvImport);
    assert_eq!(replaced.added_at.to_bits(), first.added_at.to_bits());
    assert!(replaced.rotated_at.is_some());
    let far = 4_000_000_000_000.0;
    let rotated = v
        .rotate(TEST_KEY, "sk-third-value-00000003", Some(far))
        .unwrap()
        .expect("there");
    assert_eq!(rotated.expires_at, Some(far));
    assert_eq!(rotated.rotation_interval_days, Some(90.0));
    assert_eq!(
        get(&v, TEST_KEY).as_deref(),
        Some("sk-third-value-00000003")
    );
    assert_eq!(
        v.rotate("key:NOPE", "xxxxxxxxxxxxxxxxxxxx", None).unwrap(),
        None
    );
    assert!(v.delete(TEST_KEY).unwrap());
    assert_eq!(get(&v, TEST_KEY), None);
    let refused = |put: VaultPut<'_>| v.put(&put).unwrap_err().to_string();
    assert_eq!(
        refused(typed("bad ref", "v", VaultKind::Apikey)),
        "invalid vault ref"
    );
    assert!(refused(typed("key:X", "", VaultKind::Apikey)).contains("empty value"));
    let bad_env = VaultPut {
        env_name: Some("1X"),
        ..typed("key:X", "v", VaultKind::Apikey)
    };
    assert!(refused(bad_env).contains("invalid environment variable name"));
}

#[test]
fn ts_vault_v2_export_import_newer_wins_workspace_ref_status() {
    let s = Scratch::new("store");
    let v = store(&s.vault(), FakeStore::default());
    v.put(&typed("a_ref", "value-A-original-0001", VaultKind::Token))
        .unwrap();
    let exported = v.export_entries().unwrap();
    assert_eq!(exported.len(), 1);
    let entry = |reference: &str, value: &str, newer_by: f64| {
        let mut e = ImportEntry::from(&exported[0]);
        e.reference = reference.to_owned();
        e.value = Secret::from(value);
        e.meta.updated_at = e.meta.updated_at.map(|at| at + newer_by);
        e
    };
    let older = entry("a_ref", "value-A-OLDER-0000002", -10.0);
    let new = entry("b_ref", "value-B-restored-0003", 0.0);
    let counts = v.import_entries(&[older, new]).unwrap().value;
    assert_eq!((counts.added, counts.updated, counts.skipped), (1, 0, 1));
    assert_eq!(get(&v, "a_ref").as_deref(), Some("value-A-original-0001"));
    let newest = entry("a_ref", "value-A-NEWEST-000004", 10.0);
    let counts = v.import_entries(&[newest]).unwrap().value;
    assert_eq!((counts.added, counts.updated, counts.skipped), (0, 1, 0));
    assert_eq!(get(&v, "a_ref").as_deref(), Some("value-A-NEWEST-000004"));
    // The shape of the ref: diff_workspace_ref.
    assert!(workspace_ref(&crypto(), "/x", "not a name").is_err());
    let status = v.status();
    assert_eq!((status.state, status.entries), (VaultState::Ok, 2));
    assert_eq!(status.crypto, crypto().info());
}

// ---- fail closed ----

#[test]
fn ts_vault_v2_no_backend_stores_nothing_anywhere() {
    let s = Scratch::new("store");
    let v = VaultStore::new(EngineVault::with_store(&s.vault(), crypto(), None));
    let secret = "sk-NEVER-PLAINTEXT-000001";
    let e = v
        .put(&typed("key:A", secret, VaultKind::Apikey))
        .unwrap_err();
    assert!(e.to_string().contains("no OS vault backend"));
    assert!(!e.to_string().contains(secret));
    assert!(!on_disk(&s.0, secret));
}

#[test]
fn ts_vault_v2_a_master_key_that_cannot_be_read_refuses_the_write() {
    let s = Scratch::new("store");
    let v = store(&s.vault(), FakeStore::default());
    v.put(&typed("a_ref", "value-A-original-0001", VaultKind::Token))
        .unwrap();
    let before = file(&s);
    let locked = FakeStore::failing(MasterMiss::Unreadable("locked".into()));
    let v = store(&s.vault(), locked);
    let e = v
        .put(&typed("b_ref", "value-B-000000000002", VaultKind::Token))
        .unwrap_err();
    assert!(e.to_string().contains("unreadable"));
    assert_eq!(file(&s), before);
}

#[test]
fn ts_vault_v2_an_unreadable_vault_refuses_rotate_delete_export_and_put_sets_it_aside() {
    let s = Scratch::new("store");
    let other = store(&s.vault(), FakeStore::with(&random_key()));
    other
        .put(&typed("a_ref", "value-A-original-0001", VaultKind::Token))
        .unwrap();
    let before = file(&s);
    let v = store(&s.vault(), FakeStore::with(&random_key()));
    assert_eq!(v.status().state, VaultState::Unreadable);
    assert_eq!(v.list(), []);
    let unreadable = |e: VaultError| e.to_string().contains("the vault is unreadable");
    assert!(unreadable(v.delete("a_ref").unwrap_err()));
    assert!(unreadable(
        v.rotate("a_ref", "value-A-rotated-000002", None)
            .unwrap_err()
    ));
    assert!(unreadable(v.export_entries().unwrap_err()));
    assert_eq!(file(&s), before);
    let stored = v
        .put(&typed("b_ref", "value-B-000000000002", VaultKind::Token))
        .unwrap();
    assert_eq!(
        fs::read(stored.set_aside.expect("reported")).unwrap(),
        before
    );
    assert_eq!(names(&s.vault()).len(), 2);
}

#[test]
fn ts_vault_v2_a_newer_format_is_unreadable_and_never_touched() {
    let s = Scratch::new("store");
    let key = random_key();
    let mut newer = seal_entries(&crypto(), &key, &VaultEntries::new()).unwrap();
    newer["v"] = json!(3);
    fs::create_dir_all(s.vault()).unwrap();
    fs::write(s.vault().join(SECRETS_FILE), newer.to_string()).unwrap();
    let before = file(&s);
    let v = store(&s.vault(), FakeStore::with(&key));
    let status = v.status();
    assert_eq!(status.state, VaultState::Unreadable);
    let detail = status.detail.unwrap();
    assert!(detail.contains("newer LUCID build") && detail.contains("v3"));
    let e = v
        .put(&typed("b_ref", "value-B-000000000002", VaultKind::Token))
        .unwrap_err();
    assert!(e.to_string().contains("newer LUCID build"));
    assert!(v.delete("b_ref").is_err());
    assert_eq!(file(&s), before);
    assert_eq!(names(&s.vault()), [SECRETS_FILE]);
}

// ---- beyond the TypeScript tests ----

#[test]
fn char_vault_store_listeners_hear_of_new_secrets_only_and_cannot_fail_a_write() {
    let s = Scratch::new("store");
    let v = store(&s.vault(), FakeStore::default());
    let heard = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&heard);
    v.on_write(|_| panic!("a bug in a listener"));
    let id = v.on_write(move |m| sink.lock().unwrap().push(m.reference.clone()));
    v.put(&typed("a", "value", VaultKind::Token)).unwrap();
    let many = BTreeMap::from([("b".into(), "value".into()), ("c".into(), "value".into())]);
    v.put_many(many, BTreeMap::new(), VaultSource::EnvImport)
        .unwrap();
    v.rotate("a", "other", None).unwrap();
    // Neither a refusal, a restore nor a delete is a new secret.
    assert!(v.put(&typed("a", "", VaultKind::Token)).is_err());
    let mut restored = ImportEntry::from(&v.export_entries().unwrap()[0]);
    restored.reference = "d".into();
    v.import_entries(&[restored]).unwrap();
    v.delete("b").unwrap();
    assert_eq!(*heard.lock().unwrap(), ["a", "b", "c", "a"]);
    v.remove_listener(id);
    v.put(&typed("e", "value", VaultKind::Token)).unwrap();
    assert_eq!(heard.lock().unwrap().len(), 4);
}

#[test]
fn char_vault_store_put_many_is_all_or_nothing() {
    let s = Scratch::new("store");
    let v = store(&s.vault(), FakeStore::default());
    for bad in [("bad ref", "value"), ("b", "")] {
        let set = BTreeMap::from([("a".into(), "value".into()), (bad.0.into(), bad.1.into())]);
        assert!(
            v.put_many(set, BTreeMap::new(), VaultSource::EnvImport)
                .is_err()
        );
    }
    assert!(!s.vault().exists());
}

#[test]
fn char_vault_store_a_malformed_import_writes_nothing() {
    let s = Scratch::new("store");
    let v = store(&s.vault(), FakeStore::default());
    let entry = |reference: &str, value: &str, kind| ImportEntry {
        reference: reference.into(),
        value: value.into(),
        meta: VaultMetaPatch {
            kind,
            ..VaultMetaPatch::default()
        },
    };
    let good = entry("a", "value", Some(VaultKind::Token));
    for bad in [
        entry("../a", "value", Some(VaultKind::Token)),
        entry("b", "", Some(VaultKind::Token)),
        entry("b", "value", None),
    ] {
        let e = v.import_entries(&[good.clone(), bad]).unwrap_err();
        assert!(e.to_string().contains("malformed vault entry"));
    }
    assert!(!s.vault().exists());
}

fn legacy(json: Value) -> serde_json::Map<String, Value> {
    match json {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    }
}

#[test]
fn char_vault_store_legacy_import_the_newer_value_wins_and_is_in_the_vault() {
    let s = Scratch::new("store");
    let v = store(&s.vault(), FakeStore::default());
    let meta = |rotated: u64| {
        legacy(json!({"kind": "pat", "label": "L", "createdAt": 1000, "rotatedAt": rotated}))
    };
    let import = |value: &str, meta: &serde_json::Map<String, Value>| {
        v.import_legacy_credential("figma_pat", value, meta)
            .unwrap()
    };
    let (outcome, m) = import("one", &meta(2000));
    assert_eq!(outcome, LegacyImportOutcome::Stored);
    assert_eq!(
        (m.source, m.kind),
        (VaultSource::MigratedSafestorage, VaultKind::Pat)
    );
    assert_eq!(
        (m.added_at.to_bits(), m.updated_at.to_bits()),
        (1000f64.to_bits(), 2000f64.to_bits())
    );
    let before = file(&s);
    // The caller crashed before it deleted its copy, and asks again.
    assert_eq!(import("one", &meta(2000)).0, LegacyImportOutcome::Present);
    // As old, older or undated: the vault's value stays.
    for old in [meta(2000), meta(1500), legacy(json!({}))] {
        assert_eq!(import("two", &old).0, LegacyImportOutcome::Superseded);
    }
    assert_eq!(file(&s), before);
    assert_eq!(
        import("three", &meta(3000)).0,
        LegacyImportOutcome::Replaced
    );
    assert_eq!(get(&v, "figma_pat").as_deref(), Some("three"));
}

#[test]
fn char_vault_store_legacy_import_needs_a_vault_that_is_ok() {
    let s = Scratch::new("store");
    let first = store(&s.vault(), FakeStore::with(&random_key()));
    first.put(&typed("a", "value", VaultKind::Token)).unwrap();
    let before = file(&s);
    let none = legacy(json!({}));
    let v = store(&s.vault(), FakeStore::with(&random_key()));
    let e = v.import_legacy_credential("b", "value", &none).unwrap_err();
    assert!(e.to_string().contains("the engine vault is unreadable"));
    assert_eq!(names(&s.vault()), [SECRETS_FILE], "never set aside");
    assert_eq!(file(&s), before);
    let none_available = VaultStore::new(EngineVault::with_store(&s.0.join("x"), crypto(), None));
    let e = none_available
        .import_legacy_credential("b", "value", &none)
        .unwrap_err();
    assert!(e.to_string().contains("the engine vault is unavailable"));
    assert!(
        first
            .import_legacy_credential("key:X", "value", &none)
            .is_err()
    );
    assert!(first.import_legacy_credential("b", "", &none).is_err());
}

#[test]
fn char_vault_store_a_change_to_a_vault_that_just_became_unreadable_is_refused() {
    let s = Scratch::new("store");
    let key = FakeStore::with(&random_key());
    let v = store(&s.vault(), key);
    v.put(&typed("a", "value", VaultKind::Token)).unwrap();
    fs::write(s.vault().join(SECRETS_FILE), "cut").unwrap();
    // Past the check of the store, inside the lock.
    let e = v
        .vault()
        .mutate_readable(|_| VaultDelta::default())
        .unwrap_err();
    assert!(matches!(e, VaultError::NotARecord));
    assert_eq!(names(&s.vault()), [SECRETS_FILE]);
}

#[test]
fn char_vault_store_is_the_vault_of_the_store_sign_in() {
    let s = Scratch::new("store");
    let v = Arc::new(store(&s.vault(), FakeStore::default()));
    let write = VaultWrite {
        reference: "market:auth",
        value: "record",
        kind: VaultKind::Oauth,
        label: "LUCID store sign-in",
    };
    MarketVault::put(&v, &write).unwrap();
    assert_eq!(
        MarketVault::get(&v, "market:auth").unwrap().as_deref(),
        Some("record")
    );
    assert_eq!(v.list()[0].label, "LUCID store sign-in");
    MarketVault::delete(&v, "market:auth").unwrap();
    MarketVault::delete(&v, "market:auth").expect("absent is fine");
    assert_eq!(MarketVault::get(&v, "market:auth").unwrap(), None);
    fs::write(s.vault().join(SECRETS_FILE), "{").unwrap();
    assert!(MarketVault::delete(&v, "market:auth").is_err());
    assert!(
        MarketVault::get(&v, "market:auth").is_err(),
        "not the same as absent"
    );
}

const CUT: &str = "{";

fn sign_in() -> TokenRecord {
    parse_token_record(&json!({"idToken": "ID", "expiresAt": 1, "refreshToken": "R"})).unwrap()
}

#[test]
fn char_vault_store_a_sign_in_over_an_unreadable_vault_refuses_and_leaves_it() {
    let s = Scratch::new("store");
    let v = Arc::new(store(&s.vault(), FakeStore::with(&random_key())));
    let file = s.vault().join(SECRETS_FILE);
    fs::create_dir_all(s.vault()).unwrap();
    fs::write(&file, CUT).unwrap();
    let auth = MarketAuthStore::new(Arc::clone(&v));
    assert!(auth.set_market_auth(&sign_in()).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), CUT);
    assert_eq!(names(&s.vault()), [SECRETS_FILE]);
}

/// A vault whose file is cut right after its `reads`th read, as by another engine.
struct CutAfter {
    vault: Arc<VaultStore>,
    file: PathBuf,
    reads: AtomicUsize,
}

impl MarketVault for &CutAfter {
    fn get(&self, reference: &str) -> io::Result<Option<String>> {
        let read = MarketVault::get(&self.vault, reference);
        if self.reads.fetch_sub(1, Ordering::SeqCst) == 1 {
            fs::write(&self.file, CUT).unwrap();
        }
        read
    }
    fn put(&self, write: &VaultWrite<'_>) -> io::Result<()> {
        MarketVault::put(&self.vault, write)
    }
    fn update(
        &self,
        reference: &str,
        kind: VaultKind,
        label: &str,
        change: &mut dyn FnMut(Option<&str>) -> Option<String>,
    ) -> io::Result<()> {
        MarketVault::update(&self.vault, reference, kind, label, change)
    }
    fn delete(&self, reference: &str) -> io::Result<()> {
        MarketVault::delete(&self.vault, reference)
    }
}

#[test]
fn char_vault_store_receipts_and_renewals_never_set_a_vault_aside() {
    let s = Scratch::new("store");
    let vault = Arc::new(store(&s.vault(), FakeStore::default()));
    let cut = CutAfter {
        vault,
        file: s.vault().join(SECRETS_FILE),
        reads: AtomicUsize::new(0),
    };
    let auth = MarketAuthStore::new(&cut);

    auth.set_market_auth(&sign_in()).unwrap();
    fs::write(&cut.file, CUT).unwrap();
    let patch = ReceiptPatch {
        set: json!({"world": 5}).as_object().unwrap().clone(),
        drop: Vec::new(),
    };
    assert!(auth.write_receipts(&patch).is_err());
    assert_eq!(fs::read_to_string(&cut.file).unwrap(), CUT);
    assert_eq!(names(&s.vault()), [SECRETS_FILE]);

    fs::remove_file(&cut.file).unwrap();
    auth.set_market_auth(&sign_in()).unwrap();
    // The renewal reads before it asks, and again before it stores.
    cut.reads.store(2, Ordering::SeqCst);
    let forced = RenewOptions {
        api_key: "public-web-key".into(),
        force: true,
        ..RenewOptions::default()
    };
    let reply = auth.renew_market_auth(&forced, &mut |_| {
        Ok(FetchResponse {
            status: 200,
            body: r#"{"id_token":"RENEWED","expires_in":"3600"}"#.into(),
        })
    });
    assert_eq!(reply.status, RenewStatus::Ok);
    assert_eq!(fs::read_to_string(&cut.file).unwrap(), CUT);
    assert_eq!(names(&s.vault()), [SECRETS_FILE]);
}

#[test]
fn char_vault_store_the_credentials_list_leaves_out_scoped_refs() {
    let s = Scratch::new("store");
    let v = store(&s.vault(), FakeStore::default());
    for r in [
        "key:A",
        "mcp:x",
        "ws:0123456789abcdef:A",
        "git_pat_x-y",
        "figma_pat",
        "Figma_pat",
    ] {
        v.put(&typed(r, "value", VaultKind::Token)).unwrap();
    }
    let refs: Vec<String> = v.cred_list().into_iter().map(|c| c.reference).collect();
    assert_eq!(refs, ["figma_pat", "Figma_pat", "git_pat_x-y"]);
}

#[test]
fn char_vault_store_debug_prints_no_secret() {
    let s = Scratch::new("store");
    let v = store(&s.vault(), FakeStore::default());
    // Letters for the last four: times are printed too, and their digits can be any four.
    let put = typed("a", "sk-HIDDEN-00000qzvk", VaultKind::Token);
    let stored = v.put(&put).unwrap();
    let export = v.export_entries().unwrap();
    let import = ImportEntry::from(&export[0]);
    let shown = format!(
        "{put:?}{stored:?}{export:?}{import:?}{:?}{v:?}{:?}",
        v.cred_list(),
        v.get("a")
    );
    assert!(
        !shown.contains("HIDDEN") && !shown.contains("qzvk"),
        "{shown}"
    );
}

#[test]
fn char_vault_store_receipts_written_by_two_apps_are_all_kept() {
    let s = Scratch::new("store");
    let key = random_key();
    let app = || MarketAuthStore::new(Arc::new(store(&s.vault(), FakeStore::with(&key))));
    std::thread::scope(|scope| {
        for name in ["a", "b"] {
            let app = app();
            scope.spawn(move || {
                for i in 0..25 {
                    let mut set = serde_json::Map::new();
                    set.insert(format!("{name}{i}"), json!(1));
                    let patch = ReceiptPatch {
                        set,
                        drop: Vec::new(),
                    };
                    app.write_receipts(&patch).unwrap();
                }
            });
        }
    });
    assert_eq!(app().read_receipts().len(), 50);
}
