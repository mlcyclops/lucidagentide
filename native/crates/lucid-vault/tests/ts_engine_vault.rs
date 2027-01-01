// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `engine_vault.test.ts`, then each rule of the module without a TypeScript test. What crosses
//! processes and languages is in `engine_vault_bun.rs`.

#![expect(
    clippy::unwrap_used,
    reason = "helpers of tests: a panic is the failed assertion"
)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::*;
use lucid_vault::engine_vault::*;
use lucid_vault::fips_crypto::{FipsCrypto, FipsPolicy};
use serde_json::{Value, json};

const MAP: [(&str, &str); 2] = [
    ("key:OPENAI_API_KEY", "sk-test-ROUNDTRIP-1234"),
    ("mcp:docs", "tok-ROUNDTRIP-5678"),
];

fn map() -> std::collections::BTreeMap<String, String> {
    MAP.map(|(r, v)| (r.to_owned(), v.to_owned())).into()
}

fn put(v: &EngineVault, set: &[(&str, &str)]) -> VaultWritten {
    v.update(delta(set, &[])).expect("stored")
}

fn secrets(dir: &Path) -> PathBuf {
    dir.join(SECRETS_FILE)
}

fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(since.as_millis()).unwrap()
}

fn status(custody: VaultCustody, state: VaultState, v: &EngineVault) -> VaultStatus {
    let s = v.status();
    assert_eq!((s.custody, s.state), (custody, state), "{s:?}");
    s
}

const DPAPI: VaultCustody = VaultCustody::Backend(VaultBackendKind::Dpapi);

// ---- sealing ----

#[test]
fn ts_engine_vault_seal_open_round_trip_carries_the_key_id_and_no_plaintext() {
    let (c, key) = (crypto(), random_key());
    let sealed = seal_secrets(&c, &key, &map()).expect("seal");
    assert_eq!(
        (&sealed["v"], &sealed["alg"]),
        (&json!(1), &json!("A256GCM"))
    );
    let hash = c.sha256(key.expose()).unwrap();
    let kid = hash[..8]
        .iter()
        .fold(String::new(), |t, b| format!("{t}{b:02x}"));
    assert_eq!(sealed["kid"], json!(kid));
    assert!(!sealed.to_string().contains("ROUNDTRIP"));
    let opened = open_vault(&c, &key, &sealed, 5.0).expect("open");
    assert_eq!((opened.version, values(&opened.entries)), (1, MAP.to_vec()));
}

#[test]
fn ts_engine_vault_a_wrong_key_is_named_by_its_key_id() {
    let c = crypto();
    let sealed = seal_secrets(&c, &random_key(), &map()).expect("seal");
    let e = open_vault(&c, &random_key(), &sealed, 0.0).expect_err("another key");
    assert!(matches!(e, VaultError::WrongKey { .. }));
    assert!(e.to_string().contains("different master key"));
}

// ---- vault files ----

#[test]
fn ts_engine_vault_the_first_write_creates_one_key_and_a_v2_file_later_writes_are_deltas() {
    let s = Scratch::new("vault");
    let (dir, store) = (s.vault(), FakeStore::default());
    let v = vault(&dir, store.clone());
    status(DPAPI, VaultState::Ok, &v);
    let r = v.read();
    assert!(!r.exists && r.entries.is_empty() && r.problem.is_none());
    put(&v, &MAP);
    assert_eq!(store.creates(), 1);
    let raw: Value = serde_json::from_slice(&fs::read(secrets(&dir)).unwrap()).unwrap();
    let keys: Vec<&String> = raw.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["v", "alg", "kid", "iv", "tag", "ct"]);
    assert_eq!(raw["v"], json!(2));
    let r = v.read();
    assert_eq!((r.version, values(&r.entries)), (Some(2), MAP.to_vec()));
    put(&v, &[("key:A", "1")]);
    assert_eq!(store.creates(), 1);
    assert_eq!(v.read().entries.len(), 3);
    v.update(delta(&[], &[MAP[0].0, MAP[1].0]))
        .expect("deleted");
    assert_eq!(values(&v.read().entries), [("key:A", "1")]);
    assert_eq!(names(&dir), [SECRETS_FILE], "no lock and no temporary file");
}

#[test]
fn ts_engine_vault_wrong_master_key_is_unreadable_and_the_file_untouched() {
    let s = Scratch::new("vault");
    let dir = s.vault();
    put(&vault(&dir, FakeStore::with(&random_key())), &MAP);
    let before = fs::read(secrets(&dir)).unwrap();
    let v = vault(&dir, FakeStore::with(&random_key()));
    let r = v.read();
    assert!(r.exists && r.entries.is_empty());
    assert!(r.problem.unwrap().contains("different master key"));
    status(DPAPI, VaultState::Unreadable, &v);
    assert_eq!(fs::read(secrets(&dir)).unwrap(), before);
}

#[test]
fn ts_engine_vault_tampered_ciphertext_is_unreadable_and_the_file_untouched() {
    let s = Scratch::new("vault");
    let (dir, store) = (s.vault(), FakeStore::with(&random_key()));
    put(&vault(&dir, store.clone()), &MAP);
    let whole = fs::read_to_string(secrets(&dir)).unwrap();
    let raw: Value = serde_json::from_str(&whole).unwrap();
    // One changed character in each part that is authenticated or names the key.
    for field in ["ct", "tag", "iv", "kid"] {
        let mut changed = raw.clone();
        let text = raw[field].as_str().unwrap();
        let first = if text.starts_with('1') { "2" } else { "1" };
        changed[field] = json!(format!("{first}{}", &text[1..]));
        fs::write(secrets(&dir), changed.to_string()).unwrap();
        let v = vault(&dir, store.clone());
        let problem = v.read().problem.expect("unreadable");
        assert!(
            problem.contains("authentication failed") || field == "kid",
            "{field}: {problem}"
        );
        assert!(v.read().entries.is_empty());
        status(DPAPI, VaultState::Unreadable, &v);
        assert_eq!(
            fs::read_to_string(secrets(&dir)).unwrap(),
            changed.to_string()
        );
    }
}

#[test]
fn ts_engine_vault_a_master_record_that_cannot_be_read_is_never_replaced() {
    let s = Scratch::new("vault");
    let dir = s.vault();
    put(&vault(&dir, FakeStore::with(&random_key())), &MAP);
    let before = fs::read(secrets(&dir)).unwrap();
    let locked = FakeStore::failing(MasterMiss::Unreadable("keychain locked".into()));
    let v = vault(&dir, locked.clone());
    status(DPAPI, VaultState::Unreadable, &v);
    let e = v
        .update(delta(&[("key:B", "2")], &[]))
        .expect_err("refused");
    assert_eq!(
        e.to_string(),
        "the vault master key is unreadable (keychain locked)"
    );
    assert_eq!(locked.creates(), 0);
    assert_eq!(fs::read(secrets(&dir)).unwrap(), before);
    let empty = Scratch::new("vault");
    status(
        DPAPI,
        VaultState::Unreadable,
        &vault(&empty.vault(), locked),
    );
}

#[test]
fn ts_engine_vault_an_unreadable_file_is_set_aside_never_overwritten() {
    let s = Scratch::new("vault");
    let dir = s.vault();
    put(&vault(&dir, FakeStore::with(&random_key())), &MAP);
    let before = fs::read(secrets(&dir)).unwrap();
    let v = vault(&dir, FakeStore::with(&random_key()));
    let aside = put(&v, &[("key:NEW", "n")]).set_aside.expect("reported");
    assert!(aside.to_string_lossy().contains(".unreadable-"));
    assert_eq!(fs::read(aside).unwrap(), before);
    assert_eq!(names(&dir).len(), 2);
    assert_eq!(values(&v.read().entries), [("key:NEW", "n")]);
}

#[test]
fn ts_engine_vault_a_missing_master_key_over_sealed_data_is_refused() {
    let s = Scratch::new("vault");
    let dir = s.vault();
    put(&vault(&dir, FakeStore::with(&random_key())), &MAP);
    let before = fs::read(secrets(&dir)).unwrap();
    let empty = FakeStore::default();
    let v = vault(&dir, empty.clone());
    status(DPAPI, VaultState::Unreadable, &v);
    let e = v
        .update(delta(&[("key:NEW", "n")], &[]))
        .expect_err("refused");
    assert!(
        e.to_string()
            .contains("master key missing for an existing vault")
    );
    assert_eq!(empty.creates(), 0);
    assert_eq!(fs::read(secrets(&dir)).unwrap(), before);
    assert_eq!(names(&dir), [SECRETS_FILE]);
}

#[test]
fn ts_engine_vault_a_set_aside_copy_without_its_key_refuses_a_new_key_until_moved_out() {
    let s = Scratch::new("vault");
    let dir = s.vault();
    fs::create_dir_all(&dir).unwrap();
    let aside = dir.join(format!("{SECRETS_FILE}.unreadable-1700000000000"));
    let sealed = seal_secrets(&crypto(), &random_key(), &map()).unwrap();
    fs::write(&aside, sealed.to_string()).unwrap();
    let empty = FakeStore::default();
    let v = vault(&dir, empty.clone());
    let detail = status(DPAPI, VaultState::Unreadable, &v).detail.unwrap();
    assert!(detail.contains("master key missing"));
    let e = v
        .update(delta(&[("key:NEW", "n")], &[]))
        .expect_err("refused");
    assert!(matches!(e, VaultError::MasterMissing(_)));
    assert_eq!(empty.creates(), 0);
    fs::remove_file(&aside).unwrap();
    put(&v, &[("key:NEW", "n")]);
    assert_eq!(empty.creates(), 1);
    assert_eq!(values(&v.read().entries), [("key:NEW", "n")]);
}

#[test]
fn ts_engine_vault_no_os_backend_creates_nothing() {
    let s = Scratch::new("vault");
    let v = EngineVault::with_store(&s.vault(), crypto(), None);
    status(VaultCustody::PlaintextFile, VaultState::Unavailable, &v);
    let e = v.update(delta(&MAP, &[])).expect_err("refused");
    assert!(e.to_string().contains("no OS vault backend"));
    assert!(!s.vault().exists());
}

// ---- owner-token lock ----

fn quick(ms: u64) -> LockOptions {
    LockOptions {
        wait: Duration::from_millis(ms),
        ..LockOptions::default()
    }
}

/// The pid of a process that has ended.
fn dead_pid() -> u32 {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--list")
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("child");
    child.wait().expect("ended");
    child.id()
}

fn lock_body(pid: u32, token: &str, ts: u64) -> String {
    json!({"pid": pid, "token": token, "ts": ts}).to_string()
}

#[test]
fn ts_engine_vault_a_live_owners_lock_is_never_stolen() {
    let s = Scratch::new("lock");
    let lock = s.0.join("secrets.lock");
    // As its owner wrote it, two minutes ago.
    let ours = with_file_lock(&lock, quick(2000), || Ok(fs::read(&lock).unwrap())).expect("free");
    let mut held: Value = serde_json::from_slice(&ours).unwrap();
    held["ts"] = json!(now_ms() - 120_000);
    let held = held.to_string();
    fs::write(&lock, &held).unwrap();
    let mut ran = false;
    let r = with_file_lock(&lock, quick(150), || {
        ran = true;
        Ok(())
    });
    assert!(r.unwrap_err().to_string().contains("is held by pid"));
    assert!(!ran);
    assert_eq!(fs::read_to_string(&lock).unwrap(), held);
}

#[test]
fn ts_engine_vault_a_dead_owners_stale_lock_is_taken_over_and_released() {
    let s = Scratch::new("lock");
    let lock = s.0.join("secrets.lock");
    fs::write(
        &lock,
        lock_body(dead_pid(), "dead-owner", now_ms() - 120_000),
    )
    .unwrap();
    let ours = with_file_lock(&lock, quick(2000), || Ok(fs::read(&lock).unwrap())).expect("taken");
    let ours: Value = serde_json::from_slice(&ours).unwrap();
    assert_eq!(ours["pid"], json!(std::process::id()));
    assert_eq!(names(&s.0), ["secrets.lock.takeover"]);
}

#[test]
fn ts_engine_vault_a_dead_owners_fresh_lock_is_waited_for() {
    let s = Scratch::new("lock");
    let lock = s.0.join("secrets.lock");
    fs::write(&lock, lock_body(dead_pid(), "just-died", now_ms())).unwrap();
    let r = with_file_lock(&lock, quick(150), || Ok(()));
    assert!(r.unwrap_err().to_string().contains("is held by"));
    assert!(lock.exists());
}

#[test]
fn ts_engine_vault_release_never_deletes_a_lock_without_our_token() {
    let s = Scratch::new("lock");
    let lock = s.0.join("secrets.lock");
    let theirs = lock_body(std::process::id(), "taken-over-by-another", now_ms());
    with_file_lock(&lock, quick(150), || {
        fs::write(&lock, &theirs).unwrap();
        Ok(())
    })
    .unwrap();
    assert_eq!(fs::read_to_string(&lock).unwrap(), theirs);
}

// ---- real OS backend ----

#[cfg(windows)]
#[test]
fn ts_engine_vault_dpapi_protects_and_unprotects() {
    let secret = random_key();
    let blob = dpapi::protect(secret.expose()).expect("protected");
    assert!(blob.len() > 32);
    assert!(!blob.windows(32).any(|w| w == secret.expose()));
    assert_eq!(
        dpapi::unprotect(&blob).as_deref(),
        Some(&secret.expose()[..])
    );
    let mut bad = blob;
    *bad.last_mut().unwrap() ^= 0xff;
    assert_eq!(dpapi::unprotect(&bad), None);
}

#[cfg(windows)]
#[test]
fn ts_engine_vault_the_dpapi_vault_round_trips_and_keeps_only_ciphertext() {
    let s = Scratch::new("dpapi");
    let v = EngineVault::system(&s.vault());
    put(&v, &MAP);
    assert!(s.vault().join("master.dpapi").exists());
    assert_eq!(values(&v.read().entries), MAP);
    status(DPAPI, VaultState::Ok, &v);
    for name in names(&s.vault()) {
        let bytes = fs::read(s.vault().join(name)).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("ROUNDTRIP"));
    }
}

// ---- beyond the TypeScript tests: formats and damage ----

/// A vault holding [`MAP`] whose file was then replaced by `text`.
fn replaced(text: &str) -> (Scratch, FakeStore) {
    let s = Scratch::new("vault");
    let store = FakeStore::with(&random_key());
    put(&vault(&s.vault(), store.clone()), &MAP);
    fs::write(secrets(&s.vault()), text).unwrap();
    (s, store)
}

#[test]
fn char_engine_vault_an_unknown_format_is_never_touched() {
    let formats = [
        json!({"v": 3}),
        json!({"v": 1_000_000}),
        json!({"v": 0}),
        json!({"v": -1}),
        json!({"v": 2.5}),
        json!({"v": "2"}),
        json!({"v": 2, "alg": "A256GCM-SIV"}),
    ];
    for f in formats {
        let (s, store) = replaced(&f.to_string());
        let v = vault(&s.vault(), store);
        assert!(v.read().problem.unwrap().contains("left untouched"), "{f}");
        let e = v.update(delta(&[("a", "b")], &[])).expect_err("refused");
        assert!(e.to_string().contains("left untouched"), "{f}");
        assert_eq!(names(&s.vault()), [SECRETS_FILE]);
        assert_eq!(
            fs::read_to_string(secrets(&s.vault())).unwrap(),
            f.to_string()
        );
    }
}

#[test]
fn char_engine_vault_a_cut_file_does_not_open_and_a_write_keeps_its_bytes() {
    let s = Scratch::new("vault");
    let store = FakeStore::with(&random_key());
    put(&vault(&s.vault(), store.clone()), &MAP);
    let whole = fs::read(secrets(&s.vault())).unwrap();
    for len in [0, 1, whole.len() / 2, whole.len() - 1] {
        fs::write(secrets(&s.vault()), &whole[..len]).unwrap();
        let v = vault(&s.vault(), store.clone());
        assert!(v.read().problem.unwrap().contains("could not be decrypted"));
        assert_eq!(fs::read(secrets(&s.vault())).unwrap(), whole[..len]);
        let aside = put(&v, &[("a", "b")]).set_aside.expect("set aside");
        assert_eq!(fs::read(aside).unwrap(), whole[..len]);
    }
    assert_eq!(names(&s.vault()).len(), 5, "every copy has its own name");
}

#[test]
fn char_engine_vault_a_v2_record_relabeled_v1_does_not_open() {
    let (c, key) = (crypto(), random_key());
    let mut sealed = seal_entries(&c, &key, &VaultEntries::new()).unwrap();
    sealed["v"] = json!(1);
    assert!(matches!(
        open_vault(&c, &key, &sealed, 0.0),
        Err(VaultError::Tampered)
    ));
}

/// A record whose authentic v2 or v1 plaintext is `text`.
fn sealed_text(key: &VaultKey, version: u32, text: &str) -> Value {
    let c = crypto();
    let mut iv = [0; 12];
    c.random(&mut iv).unwrap();
    let aad = if version == 2 {
        VAULT_AAD_V2
    } else {
        VAULT_AAD
    };
    let sealed = c
        .aes_gcm_encrypt(key.expose(), &iv, text.as_bytes(), aad.as_bytes())
        .unwrap();
    let b64 = |b: &[u8]| {
        use base64::Engine as _;
        json!(base64::engine::general_purpose::STANDARD.encode(b))
    };
    let mut record = seal_secrets(&c, key, &map()).unwrap();
    record["v"] = json!(version);
    record["iv"] = b64(&iv);
    record["tag"] = b64(&sealed.tag);
    record["ct"] = b64(&sealed.ct);
    record
}

#[test]
fn char_engine_vault_authentic_content_that_is_not_understood_is_never_set_aside() {
    let cases = [
        (2, "not json"),
        (2, "[]"),
        (2, "{}"),
        (2, r#"{"entries":[]}"#),
        (2, r#"{"entries":{"a":"b"}}"#),
        (2, r#"{"entries":{"a":{"value":5}}}"#),
        (2, r#"{"entries":{"a":{"value":"x\ud800y"}}}"#),
        (1, r#"{"a":5}"#),
        (1, r#"{"a":"\udc00"}"#),
    ];
    for (version, text) in cases {
        let s = Scratch::new("vault");
        let store = FakeStore::with(&random_key());
        put(&vault(&s.vault(), store.clone()), &MAP);
        let key = store.held.lock().unwrap().clone().unwrap();
        let record = sealed_text(&key, version, text).to_string();
        fs::write(secrets(&s.vault()), &record).unwrap();
        let v = vault(&s.vault(), store);
        assert!(v.read().problem.is_some(), "{text}");
        let e = v.update(delta(&[("a", "b")], &[])).expect_err("refused");
        assert!(matches!(e, VaultError::NotUnderstood(_)), "{text}: {e}");
        assert_eq!(fs::read_to_string(secrets(&s.vault())).unwrap(), record);
        assert_eq!(names(&s.vault()), [SECRETS_FILE]);
    }
}

#[test]
fn char_engine_vault_a_lone_surrogate_in_a_label_does_not_cost_the_secret() {
    let key = random_key();
    let text = r#"{"entries":{"a":{"label":"x\ud83d","value":"secret"}}}"#;
    let opened = open_vault(&crypto(), &key, &sealed_text(&key, 2, text), 1.0).unwrap();
    assert_eq!(opened.entries["a"].value.expose(), "secret");
    assert_eq!(opened.entries["a"].meta.label, "x\u{fffd}");
}

#[test]
fn char_engine_vault_a_refused_policy_never_sets_the_file_aside_and_is_not_passed_by_from_memory() {
    let s = Scratch::new("vault");
    let policy = s.0.join("policy.json");
    let strict = std::sync::Arc::new(FipsCrypto::without_native_module(FipsPolicy::new(
        None,
        Some(policy.clone()),
        None,
    )));
    let store = FakeStore::with(&random_key());
    let v = EngineVault::with_store(&s.vault(), strict, Some(Box::new(store)));
    put(&v, &MAP);
    assert_eq!(v.read().entries.len(), 2);
    let before = fs::read(secrets(&s.vault())).unwrap();
    fs::write(&policy, r#"{"security":{"crypto":{"requireFips":true}}}"#).unwrap();
    let r = v.read();
    assert!(r.entries.is_empty());
    assert!(r.problem.unwrap().contains("FIPS mode refused"));
    let e = v.update(delta(&[("a", "b")], &[])).expect_err("refused");
    assert!(matches!(e, VaultError::Crypto(_)));
    assert_eq!(names(&s.vault()), [SECRETS_FILE]);
    assert_eq!(fs::read(secrets(&s.vault())).unwrap(), before);
    fs::write(&policy, "{}").unwrap();
    assert_eq!(v.read().entries.len(), 2);
}

#[test]
fn char_engine_vault_a_folder_or_an_oversized_file_in_its_place_is_refused() {
    let s = Scratch::new("vault");
    let store = FakeStore::with(&random_key());
    fs::create_dir_all(secrets(&s.vault())).unwrap();
    let v = vault(&s.vault(), store);
    assert!(v.read().problem.unwrap().contains("cannot be read"));
    assert!(v.update(delta(&MAP, &[])).is_err());
    fs::remove_dir(secrets(&s.vault())).unwrap();
    let big = fs::File::create(secrets(&s.vault())).unwrap();
    big.set_len(65 * 1024 * 1024).unwrap();
    assert!(v.read().problem.unwrap().contains("cannot be read"));
    assert!(v.update(delta(&MAP, &[])).is_err());
    assert_eq!(names(&s.vault()), [SECRETS_FILE]);
}

// ---- beyond the TypeScript tests: writes ----

#[test]
fn char_engine_vault_a_write_that_changes_nothing_leaves_the_file() {
    let s = Scratch::new("vault");
    let v = vault(&s.vault(), FakeStore::default());
    v.update(VaultDelta::default()).expect("nothing to do");
    assert_eq!(names(&s.vault()), Vec::<String>::new());
    put(&v, &MAP);
    let before = fs::read(secrets(&s.vault())).unwrap();
    // A later time must not count as a change.
    std::thread::sleep(Duration::from_millis(5));
    let again = put(&v, &MAP);
    assert_eq!(*again.entries, *v.read().entries);
    v.update(delta(&[], &["not there"])).unwrap();
    assert_eq!(fs::read(secrets(&s.vault())).unwrap(), before);
}

#[test]
fn char_engine_vault_an_empty_value_is_refused_and_changes_nothing() {
    let s = Scratch::new("vault");
    let v = vault(&s.vault(), FakeStore::default());
    put(&v, &MAP);
    let before = fs::read(secrets(&s.vault())).unwrap();
    let e = v
        .update(delta(&[("a", "b"), ("c", "")], &["mcp:docs"]))
        .expect_err("refused");
    assert_eq!(e.to_string(), "refusing to store an empty value for c");
    assert_eq!(fs::read(secrets(&s.vault())).unwrap(), before);
    assert_eq!(names(&s.vault()), [SECRETS_FILE], "the lock is released");
}

#[test]
fn char_engine_vault_a_panicking_plan_releases_the_lock() {
    let s = Scratch::new("vault");
    let v = vault(&s.vault(), FakeStore::default());
    let planned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        v.mutate(|_| panic!("a bug in a caller"))
    }));
    assert!(planned.is_err());
    put(&v, &MAP);
}

#[test]
fn char_engine_vault_a_store_that_refuses_the_key_stores_nothing() {
    struct Refusing;
    impl OsKeyStore for Refusing {
        fn kind(&self) -> VaultBackendKind {
            VaultBackendKind::Libsecret
        }
        fn read(&self) -> MasterRead {
            Err(MasterMiss::Absent)
        }
        fn create(&self, _: &VaultKey) -> bool {
            false
        }
    }
    let s = Scratch::new("vault");
    let e = vault(&s.vault(), Refusing)
        .update(delta(&MAP, &[]))
        .expect_err("refused");
    assert!(e.to_string().contains("libsecret refused to store"));
    assert_eq!(names(&s.vault()), Vec::<String>::new());
}

#[test]
fn char_engine_vault_another_engines_new_key_and_file_are_seen() {
    let s = Scratch::new("vault");
    let store = FakeStore::default();
    let (a, b) = (
        vault(&s.vault(), store.clone()),
        vault(&s.vault(), store.clone()),
    );
    // `a` learns there is no key, then `b` makes one: the old miss must not hide it.
    status(DPAPI, VaultState::Ok, &a);
    put(&b, &MAP);
    assert_eq!(a.read().entries.len(), 2);
    // The vault is moved out and started again under a new key, which `a` has the old one of.
    fs::remove_file(secrets(&s.vault())).unwrap();
    *store.held.lock().unwrap() = None;
    put(&b, &[("new", "value")]);
    assert_eq!(values(&a.read().entries), [("new", "value")]);
}

#[cfg(unix)]
#[test]
fn char_engine_vault_files_and_folder_are_the_users_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let s = Scratch::new("vault");
    put(&vault(&s.vault(), FakeStore::default()), &MAP);
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&s.vault()), 0o700);
    assert_eq!(mode(&secrets(&s.vault())), 0o600);
}

#[cfg(unix)]
#[test]
fn char_engine_vault_a_folder_that_cannot_be_written_is_an_error_at_once() {
    use std::os::unix::fs::PermissionsExt as _;
    let s = Scratch::new("vault");
    let v = vault(&s.vault(), FakeStore::default());
    put(&v, &MAP);
    fs::set_permissions(s.vault(), fs::Permissions::from_mode(0o500)).unwrap();
    // The superuser may write anywhere.
    let writable = fs::write(s.vault().join("probe"), b"").is_ok();
    let start = std::time::Instant::now();
    let r = v.update(delta(&[("a", "b")], &[]));
    fs::set_permissions(s.vault(), fs::Permissions::from_mode(0o700)).unwrap();
    if !writable {
        assert!(matches!(r, Err(VaultError::Lock(_))));
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!(v.read().entries.len(), 2);
    }
}

#[test]
fn char_engine_vault_threads_do_not_lose_each_others_writes() {
    let s = Scratch::new("vault");
    let v = vault(&s.vault(), FakeStore::default());
    std::thread::scope(|scope| {
        for t in 0..4 {
            let v = &v;
            scope.spawn(move || {
                for i in 0..5 {
                    put(v, &[(&format!("t{t}:{i}"), "value")]);
                }
            });
        }
    });
    assert_eq!(v.read().entries.len(), 20);
}

// ---- beyond the TypeScript tests: the lock ----

#[test]
fn char_engine_vault_an_empty_or_odd_lock_is_judged_by_its_file_time() {
    let s = Scratch::new("lock");
    let old = SystemTime::now() - Duration::from_secs(120);
    for (i, body) in ["", "{", r#"{"pid":-1,"token":"x"}"#, "[]"]
        .iter()
        .enumerate()
    {
        let lock = s.0.join(format!("{i}.lock"));
        fs::write(&lock, body).unwrap();
        let fresh = with_file_lock(&lock, quick(50), || Ok(()));
        assert!(
            fresh
                .unwrap_err()
                .to_string()
                .contains("an unknown process")
        );
        let file = fs::File::options().write(true).open(&lock).unwrap();
        file.set_modified(old).unwrap();
        with_file_lock(&lock, quick(2000), || Ok(())).expect("stale");
    }
}

#[test]
fn char_engine_vault_a_dead_owners_lock_from_the_future_is_stale() {
    let s = Scratch::new("lock");
    let lock = s.0.join("secrets.lock");
    fs::write(&lock, lock_body(dead_pid(), "clock", now_ms() + 86_400_000)).unwrap();
    with_file_lock(&lock, quick(2000), || Ok(())).expect("taken over");
}

#[test]
fn char_engine_vault_a_dead_owners_lock_is_taken_over_after_30_seconds() {
    let s = Scratch::new("lock");
    let lock = s.0.join("secrets.lock");
    let pid = dead_pid();
    fs::write(&lock, lock_body(pid, "dead", now_ms() - 20_000)).unwrap();
    with_file_lock(&lock, quick(150), || Ok(())).expect_err("too young");
    fs::write(&lock, lock_body(pid, "dead", now_ms() - 31_000)).unwrap();
    with_file_lock(&lock, quick(150), || Ok(())).expect("taken over");
    // A writer that meets the lock of a writer that just died still gets its turn.
    let o = LockOptions::default();
    assert!(o.wait > o.stale);
}

#[test]
fn char_engine_vault_many_waiters_on_one_stale_lock_never_run_together() {
    let s = Scratch::new("lock");
    let lock = s.0.join("secrets.lock");
    let inside = std::sync::atomic::AtomicU32::new(0);
    let order = std::sync::atomic::Ordering::SeqCst;
    let pid = dead_pid();
    for _ in 0..10 {
        fs::write(&lock, lock_body(pid, "dead", now_ms() - 120_000)).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    with_file_lock(&lock, quick(30_000), || {
                        assert_eq!(inside.fetch_add(1, order), 0, "two holders");
                        std::thread::sleep(Duration::from_millis(1));
                        inside.fetch_sub(1, order);
                        Ok(())
                    })
                    .expect("had the lock");
                });
            }
        });
        assert!(!lock.exists());
    }
}

// ---- beyond the TypeScript tests: metadata ----

#[test]
fn char_engine_vault_last4_needs_twelve_characters() {
    assert_eq!(vault_last4("12345678901", VaultKind::Token), None);
    assert_eq!(
        vault_last4("123456789012", VaultKind::Token).as_deref(),
        Some("9012")
    );
    assert_eq!(
        vault_last4(
            "\u{1f600}\u{1f600}\u{1f600}\u{1f600}\u{1f600}\u{1f600}",
            VaultKind::Token
        )
        .map(|l| l.chars().count()),
        Some(2)
    );
    let pem = "-----BEGIN KEY-----\nABCDEFGH\n-----END KEY-----\n";
    assert_eq!(vault_last4(pem, VaultKind::Pem).as_deref(), Some("EFGH"));
}

#[test]
fn char_engine_vault_metadata_that_would_not_read_back_takes_the_default() {
    let s = Scratch::new("vault");
    let v = vault(&s.vault(), FakeStore::default());
    let mut change = delta(&[("key:A_KEY", "value")], &[]);
    let patch = VaultMetaPatch {
        env_name: Some("not a name".into()),
        label: Some(format!("{}x", " ".repeat(200))),
        added_at: Some(f64::NAN),
        expires_at: Some(f64::INFINITY),
        ..VaultMetaPatch::default()
    };
    change.meta.insert("key:A_KEY".into(), patch);
    v.update(change).expect("stored");
    let read = v.read();
    let meta = &read.entries["key:A_KEY"].meta;
    assert_eq!(meta.env_name.as_deref(), Some("A_KEY"));
    assert_eq!(meta.label, "A_KEY");
    assert!(meta.added_at > 1.7e12 && meta.expires_at.is_none());
}

#[test]
fn char_engine_vault_debug_prints_no_secret() {
    let s = Scratch::new("vault");
    let v = vault(&s.vault(), FakeStore::with(&VaultKey::from([0xAB; 32])));
    // No digits: the output also holds a time and the process id.
    let change = delta(
        &[
            ("key:OPENAI_API_KEY", "ROUNDTRIP-first-tail"),
            ("mcp:docs", "ROUNDTRIP-second-tail"),
        ],
        &[],
    );
    let shown = format!("{change:?}");
    let written = v.update(change).unwrap();
    let shown = format!(
        "{shown}{written:?}{:?}{v:?}{:?}{:?}",
        v.read(),
        VaultKey::from([0xAB; 32]),
        Secret::from("ROUNDTRIP"),
    );
    // `171, 171` is the key as bytes; `tail` is what `last4` would show.
    for secret in ["ROUNDTRIP", "tail", "171, 171"] {
        assert!(!shown.contains(secret), "{secret} in {shown}");
    }
}

#[test]
fn char_engine_vault_dir_is_beside_the_settings_file_or_where_the_environment_says() {
    let s = Scratch::new("dir");
    let settings = s.0.join("x").join("..").join("lucid-gui.json");
    assert_eq!(engine_vault_dir(&settings, None), s.vault());
    assert_eq!(engine_vault_dir(&settings, Some("".as_ref())), s.vault());
    let other = s.0.join("elsewhere");
    assert_eq!(engine_vault_dir(&settings, Some(other.as_os_str())), other);
}

#[test]
fn char_engine_vault_derived_keys_differ_by_purpose_and_need_a_key_store() {
    let s = Scratch::new("vault");
    let v = vault(&s.vault(), FakeStore::default());
    let a = v
        .derived_key("a")
        .unwrap()
        .expect("made with the first use");
    assert_eq!(v.derived_key("a").unwrap(), Some(a.clone()));
    assert_ne!(v.derived_key("b").unwrap(), Some(a));
    let none = EngineVault::with_store(&s.vault(), crypto(), None);
    assert_eq!(none.derived_key("a").unwrap(), None);
    let locked = FakeStore::failing(MasterMiss::Unavailable("no bus".into()));
    assert_eq!(vault(&s.vault(), locked).derived_key("a").unwrap(), None);
    // Sealed data without its key: none is made here either.
    fs::write(secrets(&s.vault()), "{}").unwrap();
    let empty = FakeStore::default();
    assert_eq!(
        vault(&s.vault(), empty.clone()).derived_key("a").unwrap(),
        None
    );
    assert_eq!(empty.creates(), 0);
}

// ---- the command-line key stores, over stand-ins for `security` and `secret-tool` ----

#[cfg(unix)]
mod tools {
    use super::*;

    /// A tool that runs `script`, with `$HERE` as its folder.
    fn tool(s: &Scratch, script: &str) -> PathBuf {
        fs::write(s.0.join("script"), script).unwrap();
        let path = s.0.join("tool");
        let _ = fs::remove_file(&path);
        let real = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tool.sh");
        std::os::unix::fs::symlink(real, &path).unwrap();
        path
    }

    const KEYCHAIN: &str = r#"
echo "$*" >> "$HERE/args"
case "$1" in
  find-generic-password) [ -f "$HERE/item" ] || exit 44; cat "$HERE/item";;
  -i) read -r line; echo "$line" > "$HERE/line"; echo "$line" | sed 's/.*-w "\([^"]*\)".*/\1/' > "$HERE/item";;
esac"#;

    const SECRET_TOOL: &str = r#"
echo "$*" >> "$HERE/args"
case "$1" in
  lookup) [ -f "$HERE/item" ] || exit 1; cat "$HERE/item";;
  search) [ -f "$HERE/item" ] && echo "[/item]"; exit 0;;
  store) cat > "$HERE/item";;
esac"#;

    #[expect(clippy::missing_assert_message, reason = "part of two tests")]
    fn round_trip(s: &Scratch, store: &dyn OsKeyStore) {
        assert_eq!(store.read(), Err(MasterMiss::Absent));
        let key = random_key();
        assert!(store.create(&key));
        assert_eq!(store.read(), Ok(key));
        let args = fs::read_to_string(s.0.join("args")).unwrap();
        let item = fs::read_to_string(s.0.join("item")).unwrap();
        assert!(!args.contains(item.trim()), "the key is never an argument");
        fs::write(s.0.join("item"), "c2hvcnQ=\n").unwrap();
        assert!(matches!(store.read(), Err(MasterMiss::Unreadable(_))));
    }

    #[test]
    fn char_engine_vault_keychain_record() {
        let s = Scratch::new("keychain");
        let store = KeychainStore::new(tool(&s, KEYCHAIN), "master-v1-abc".into());
        round_trip(&s, &store);
        let line = fs::read_to_string(s.0.join("line")).unwrap();
        let start = r#"add-generic-password -s "LUCID Engine Vault" -a "master-v1-abc" -l "LUCID Engine Vault" -w ""#;
        assert!(line.starts_with(start), "the record the TypeScript makes");
    }

    #[test]
    fn char_engine_vault_secret_service_record() {
        let s = Scratch::new("libsecret");
        let store = LibsecretStore::new(tool(&s, SECRET_TOOL), "master-v1-abc".into());
        round_trip(&s, &store);
        let args = fs::read_to_string(s.0.join("args")).unwrap();
        assert!(args.contains(
            "store --label=LUCID engine vault service lucid-engine-vault account master-v1-abc"
        ));
    }

    #[test]
    fn char_engine_vault_only_a_certain_answer_is_absent() {
        let s = Scratch::new("tools");
        let secret = |script: &str| LibsecretStore::new(tool(&s, script), "a".into()).read();
        // A locked collection: `lookup` fails without a word, `search` lists the item.
        let locked = r#"[ "$1" = search ] && { echo "[/item]"; exit 0; }; exit 1"#;
        assert!(matches!(secret(locked), Err(MasterMiss::Unreadable(_))));
        let unavailable = |r: MasterRead| matches!(r, Err(MasterMiss::Unavailable(_)));
        // Nothing on this machine keeps secrets.
        for said in [
            "Cannot autolaunch D-Bus without X11 $DISPLAY",
            "Could not connect: No such file or directory",
            "The name org.freedesktop.secrets was not provided by any .service files",
        ] {
            let script = format!("[ \"$LC_ALL\" = C ] && echo 'secret-tool: {said}' >&2; exit 1");
            assert!(unavailable(secret(&script)), "{said}");
        }
        // A keyring that refuses.
        let refuses = |r: MasterRead| matches!(r, Err(MasterMiss::Unreadable(_)));
        assert!(refuses(secret(
            "echo 'Cannot create an item in a locked collection' >&2; exit 1"
        )));
        assert!(refuses(secret(
            "echo 'Could not connect: Connection refused' >&2; exit 1"
        )));
        assert!(refuses(secret("exit 0")));
        assert!(refuses(secret(r#"[ "$1" = search ] && exit 3; exit 1"#)));
        assert!(refuses(secret("kill -9 $$")));
        let missing = LibsecretStore::new(s.0.join("not-there"), "a".into());
        assert!(unavailable(missing.read()) && !missing.create(&random_key()));
        let not_installed = LibsecretStore::new(PathBuf::new(), "a".into());
        assert!(unavailable(not_installed.read()));
        let keychain = |script: &str| KeychainStore::new(tool(&s, script), "a".into()).read();
        assert!(matches!(
            keychain("echo locked >&2; exit 51"),
            Err(MasterMiss::Unreadable(why)) if why == "security exited 51: locked"
        ));
        assert!(matches!(keychain("exit 0"), Err(MasterMiss::Unreadable(_))));
    }

    #[test]
    fn char_engine_vault_a_vault_over_a_tool_store() {
        let s = Scratch::new("libsecret");
        let store = || LibsecretStore::new(tool(&s, SECRET_TOOL), "a".into());
        put(&vault(&s.vault(), store()), &MAP);
        let v = vault(&s.vault(), store());
        assert_eq!(values(&v.read().entries), MAP);
        let custody = VaultCustody::Backend(VaultBackendKind::Libsecret);
        status(custody, VaultState::Ok, &v);
    }
}

// ---- a write that stores nothing moves nothing ----

/// A vault whose file was sealed under another key than `keys` holds.
fn sealed_elsewhere(s: &Scratch) -> (EngineVault, Vec<u8>) {
    put(
        &vault(&s.vault(), FakeStore::with(&random_key())),
        &[("key:OLD", "old")],
    );
    let before = fs::read(secrets(&s.vault())).unwrap();
    (vault(&s.vault(), FakeStore::with(&random_key())), before)
}

fn assert_in_place(s: &Scratch, before: &[u8], v: &EngineVault) {
    assert_eq!(names(&s.vault()), [SECRETS_FILE], "nothing set aside");
    assert_eq!(
        fs::read(secrets(&s.vault())).unwrap(),
        before,
        "the old file"
    );
    assert_eq!(v.status().state, VaultState::Unreadable, "still reported");
}

#[test]
fn char_engine_vault_a_refused_change_leaves_an_unopenable_file_in_place() {
    let s = Scratch::new("vault");
    let (v, before) = sealed_elsewhere(&s);
    let e = v.update(delta(&[("x", "")], &[])).expect_err("refused");
    assert!(matches!(e, VaultError::EmptyValue(_)), "{e}");
    assert_in_place(&s, &before, &v);
}

#[test]
fn char_engine_vault_a_change_that_is_too_large_leaves_an_unopenable_file_in_place() {
    let s = Scratch::new("vault");
    let (v, before) = sealed_elsewhere(&s);
    let big = "x".repeat(50 << 20);
    let e = v.update(delta(&[("x", &big)], &[])).expect_err("refused");
    assert!(matches!(e, VaultError::TooLarge), "{e}");
    assert_in_place(&s, &before, &v);
}

#[test]
fn char_engine_vault_a_change_that_stores_nothing_leaves_an_unopenable_file_in_place() {
    let s = Scratch::new("vault");
    let (v, before) = sealed_elsewhere(&s);
    let written = v.update(delta(&[], &["key:OLD"])).expect("nothing to do");
    assert_eq!(written.set_aside, None);
    assert_in_place(&s, &before, &v);
}

#[test]
fn char_engine_vault_a_refused_policy_leaves_a_cut_file_in_place() {
    let s = Scratch::new("vault");
    let policy = s.0.join("policy.json");
    fs::write(&policy, r#"{"security":{"crypto":{"requireFips":true}}}"#).unwrap();
    let strict = std::sync::Arc::new(FipsCrypto::without_native_module(FipsPolicy::new(
        None,
        Some(policy),
        None,
    )));
    let store = FakeStore::with(&random_key());
    let v = EngineVault::with_store(&s.vault(), strict, Some(Box::new(store)));
    fs::create_dir_all(s.vault()).unwrap();
    fs::write(secrets(&s.vault()), r#"{"v":2,"alg":"A2"#).unwrap();
    let e = v.update(delta(&[("a", "b")], &[])).expect_err("refused");
    assert!(matches!(e, VaultError::Crypto(_)), "{e}");
    assert_eq!(names(&s.vault()), [SECRETS_FILE]);
    assert_eq!(
        fs::read_to_string(secrets(&s.vault())).unwrap(),
        r#"{"v":2,"alg":"A2"#
    );
}

#[test]
fn char_engine_vault_a_field_that_is_not_base64_refuses_and_is_never_set_aside() {
    let s = Scratch::new("vault");
    let (dir, store) = (s.vault(), FakeStore::with(&random_key()));
    let v = vault(&dir, store);
    put(&v, &MAP);
    let record: Value = serde_json::from_slice(&fs::read(secrets(&dir)).unwrap()).unwrap();
    for field in ["iv", "tag", "ct"] {
        let mut changed = record.clone();
        let text = record[field].as_str().unwrap();
        changed[field] = json!(format!("{}\n{}", &text[..4], &text[4..]));
        fs::write(secrets(&dir), changed.to_string()).unwrap();
        let e = v.update(delta(&[("a", "b")], &[])).expect_err(field);
        assert!(matches!(e, VaultError::NotUnderstood(_)), "{field}: {e}");
        assert_eq!(names(&dir), [SECRETS_FILE]);
        assert_eq!(
            fs::read_to_string(secrets(&dir)).unwrap(),
            changed.to_string()
        );
    }
}

// ---- the files that were set aside ----

#[test]
fn char_engine_vault_status_names_every_file_that_was_set_aside() {
    let s = Scratch::new("vault");
    let dir = s.vault();
    put(&vault(&dir, FakeStore::with(&random_key())), &MAP);
    let v = vault(&dir, FakeStore::with(&random_key()));
    assert_eq!(
        status(DPAPI, VaultState::Unreadable, &v).set_aside_files,
        Vec::<String>::new()
    );
    let kept = put(&v, &[("a", "1")]).set_aside.expect("set aside");
    let kept = kept.file_name().unwrap().to_str().unwrap().to_owned();
    // Told on every later look, also by an engine that did not make the write.
    let older = format!("{SECRETS_FILE}.unreadable-1");
    fs::write(dir.join(&older), "x").unwrap();
    fs::write(dir.join(format!("{SECRETS_FILE}.1.abc.tmp")), "x").unwrap();
    let both = [older, kept];
    assert_eq!(status(DPAPI, VaultState::Ok, &v).set_aside_files, both);
    fs::remove_file(secrets(&dir)).unwrap();
    assert_eq!(status(DPAPI, VaultState::Ok, &v).set_aside_files, both);
    // No key for them, and no key store at all.
    let none = vault(&dir, FakeStore::default());
    let told = status(DPAPI, VaultState::Unreadable, &none);
    assert_eq!(told.set_aside_files, both);
    let without = EngineVault::with_store(&dir, crypto(), None);
    assert_eq!(without.status().set_aside_files, both);
}

// ---- a first start that lost a lock, or is no longer first ----

/// A store with no record that runs `then` when it is asked again, which is inside the locks.
struct Meanwhile<F> {
    asked: AtomicU32,
    creates: Arc<AtomicU32>,
    then: F,
}

impl<F: Fn() + Send + Sync> OsKeyStore for Meanwhile<F> {
    fn kind(&self) -> VaultBackendKind {
        VaultBackendKind::Dpapi
    }
    fn read(&self) -> MasterRead {
        if self.asked.fetch_add(1, Ordering::SeqCst) == 1 {
            (self.then)();
        }
        Err(MasterMiss::Absent)
    }
    fn create(&self, _: &VaultKey) -> bool {
        self.creates.fetch_add(1, Ordering::SeqCst);
        false
    }
}

fn meanwhile(
    dir: &Path,
    creates: &Arc<AtomicU32>,
    then: impl Fn() + Send + Sync + 'static,
) -> EngineVault {
    let store = Meanwhile {
        asked: AtomicU32::new(0),
        creates: Arc::clone(creates),
        then,
    };
    EngineVault::with_store(dir, crypto(), Some(Box::new(store)))
}

#[test]
fn char_engine_vault_no_master_key_is_made_by_a_writer_that_lost_a_lock() {
    for lock in ["master.lock", "secrets.lock"] {
        for derived in [false, true] {
            let s = Scratch::new("vault");
            let dir = s.vault();
            let creates = Arc::default();
            let gone = dir.join(lock);
            let v = meanwhile(&dir, &creates, move || fs::remove_file(&gone).unwrap());
            let e = if derived {
                v.derived_key("a").expect_err("no lock")
            } else {
                v.update(delta(&[("a", "1")], &[])).expect_err("no lock")
            };
            assert!(matches!(e, VaultError::Lock(_)), "{lock} {derived}: {e}");
            assert_eq!(creates.load(Ordering::SeqCst), 0, "{lock} {derived}");
            assert_eq!(names(&dir), Vec::<String>::new());
        }
    }
}

#[test]
fn char_engine_vault_no_master_key_is_made_over_sealed_data_that_appeared_meanwhile() {
    for name in [SECRETS_FILE, "secrets.v1.json.unreadable-1"] {
        let s = Scratch::new("vault");
        let dir = s.vault();
        let creates = Arc::default();
        let file = dir.join(name);
        let v = meanwhile(&dir, &creates, move || fs::write(&file, "theirs").unwrap());
        let e = v.update(delta(&[("a", "1")], &[])).expect_err("not first");
        assert!(e.to_string().contains(name), "{e}");
        assert_eq!(creates.load(Ordering::SeqCst), 0);
        assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), "theirs");
        assert_eq!(names(&dir), [name]);
    }
}

// ---- a writer that lost its lock ----

#[test]
fn char_engine_vault_a_write_whose_lock_file_was_replaced_writes_nothing() {
    let s = Scratch::new("vault");
    let (dir, store) = (s.vault(), FakeStore::with(&random_key()));
    let v = vault(&dir, store.clone());
    put(&v, &[("a", "1")]);
    let lock = dir.join("secrets.lock");

    // Removed, and another writer stores something meanwhile.
    let e = v
        .mutate(|_| {
            fs::remove_file(&lock).unwrap();
            put(&vault(&dir, store.clone()), &[("theirs", "t")]);
            delta(&[("ours", "o")], &[])
        })
        .expect_err("the lock was lost");
    assert!(matches!(e, VaultError::Lock(_)), "{e}");
    assert_eq!(values(&v.read().entries), [("a", "1"), ("theirs", "t")]);
    assert_eq!(names(&dir), [SECRETS_FILE]);

    // Held by someone else now: their lock stays.
    let other = r#"{"pid":1,"token":"other","ts":0}"#;
    let e = v
        .mutate(|_| {
            fs::write(&lock, other).unwrap();
            delta(&[("ours", "o")], &[])
        })
        .expect_err("the lock was lost");
    assert!(matches!(e, VaultError::Lock(_)), "{e}");
    assert_eq!(values(&v.read().entries), [("a", "1"), ("theirs", "t")]);
    assert_eq!(fs::read_to_string(&lock).unwrap(), other);
}

#[cfg(unix)]
#[test]
fn char_engine_vault_missing_folders_are_made_user_only() {
    use std::os::unix::fs::PermissionsExt as _;
    let s = Scratch::new("vault");
    let dir = s.0.join("a").join("b").join("vault");
    put(&vault(&dir, FakeStore::default()), &[("a", "1")]);
    for d in [s.0.join("a"), s.0.join("a").join("b"), dir] {
        let mode = fs::metadata(&d).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "{}", d.display());
    }
}
