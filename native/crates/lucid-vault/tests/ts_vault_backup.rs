// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of the first half of `vault_backup.test.ts` (its four route tests belong to `vault_backup_routes.ts`).
//! Tests about a changed file use a backup of the fewest rounds a file may have: they derive many keys.

#![expect(clippy::unwrap_used, reason = "helpers of tests")]

mod common;

use std::fs;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use common::*;
use lucid_vault::engine_vault::*;
use lucid_vault::vault_backup::*;
use lucid_vault::vault_store::*;
use serde_json::{Value, json};

const PASS: &str = "correct horse battery staple";
const SECRETS: [(&str, &str); 3] = [
    ("figma_pat", "figd-BACKUP-SECRET-VALUE-0002"),
    ("key:VB_RESTORE_TEST_KEY", "sk-BACKUP-SECRET-VALUE-0001"),
    ("secret:prod_jwt", "eyJ-BACKUP-SECRET-VALUE-0003"),
];

/// A fresh vault with a key of its own.
fn fresh() -> (Scratch, VaultStore) {
    let s = Scratch::new("backup");
    let v = VaultStore::new(vault(&s.vault(), FakeStore::with(&random_key())));
    (s, v)
}

fn seed(v: &VaultStore) {
    let [figma, key, jwt] = SECRETS;
    let put = |p: VaultPut<'_>| v.put(&p).unwrap();
    put(VaultPut {
        env_name: Some("VB_RESTORE_TEST_KEY"),
        label: Some("Test key"),
        ..VaultPut::new(key.0, key.1, VaultKind::Apikey, VaultSource::Typed)
    });
    put(VaultPut {
        label: Some("Figma"),
        ..VaultPut::new(
            figma.0,
            figma.1,
            VaultKind::Pat,
            VaultSource::MigratedSafestorage,
        )
    });
    put(VaultPut {
        label: Some("Prod JWT"),
        rotation_interval_days: Some(30.0),
        ..VaultPut::new(jwt.0, jwt.1, VaultKind::Jwt, VaultSource::AgentRequest)
    });
}

/// A backup file of the fewest rounds accepted, holding `content`.
fn quick_backup(content: &str) -> Value {
    let c = crypto();
    let (salt, iv, mut key) = ([3u8; 16], [4u8; 12], [0u8; 32]);
    c.pbkdf2_sha256(PASS.as_bytes(), &salt, 100_000, &mut key)
        .unwrap();
    let salt = B64.encode(salt);
    let header = format!(
        r#"{{"v":1,"kdf":{{"algo":"PBKDF2-HMAC-SHA256","iter":100000,"salt":"{salt}"}},"alg":"A256GCM"}}"#
    );
    let sealed = c
        .aes_gcm_encrypt(&key, &iv, content.as_bytes(), header.as_bytes())
        .unwrap();
    let mut file: Value = serde_json::from_str(&header).unwrap();
    file["iv"] = json!(B64.encode(iv));
    file["tag"] = json!(B64.encode(sealed.tag));
    file["ct"] = json!(B64.encode(sealed.ct));
    file
}

fn restore(v: &VaultStore, file: &Value, pass: &str) -> Result<Restored, VaultBackupError> {
    restore_vault_backup(v, &VaultBackupEnvelope::from_json(file)?, pass)
}

fn code(r: Result<Restored, VaultBackupError>) -> &'static str {
    r.unwrap_err().code().unwrap_or("other")
}

fn counts(r: &Restored) -> (usize, usize, usize) {
    (r.counts.added, r.counts.updated, r.counts.skipped)
}

#[test]
fn ts_vault_backup_round_trip_into_a_different_vault_with_every_value_and_metadata() {
    let (_a, from) = fresh();
    seed(&from);
    let before = from.export_entries().unwrap();
    let (envelope, count) = create_vault_backup(&from, PASS).unwrap();
    assert_eq!(
        (count, envelope.rounds(), BACKUP_KDF_ITER),
        (3, 600_000, 600_000)
    );
    let text = envelope.to_json().to_string();
    for hidden in ["BACKUP-SECRET", "prod_jwt", PASS] {
        assert!(!text.contains(hidden));
    }

    let (b, to) = fresh();
    assert_eq!(to.list(), []);
    let file = VaultBackupEnvelope::parse(&text).unwrap();
    let r = restore_vault_backup(&to, &file, PASS).unwrap();
    assert_eq!((counts(&r), r.refs.len()), ((3, 0, 0), 3));
    assert_eq!(
        to.export_entries().unwrap(),
        before,
        "values, dates, labels, sources"
    );
    let raw = fs::read(b.vault().join(SECRETS_FILE)).unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains("BACKUP-SECRET"));
    // Again: every entry is as new as the vault's.
    let r = restore_vault_backup(&to, &file, PASS).unwrap();
    assert_eq!(counts(&r), (0, 0, 3));
}

#[test]
fn ts_vault_backup_a_wrong_passphrase_refuses_and_writes_nothing() {
    let file = quick_backup(r#"{"entries":[{"ref":"a","value":"v","kind":"token"}]}"#);
    let (s, v) = fresh();
    v.put(&VaultPut::new(
        "other_ref",
        "value",
        VaultKind::Token,
        VaultSource::Typed,
    ))
    .unwrap();
    let bytes = fs::read(s.vault().join(SECRETS_FILE)).unwrap();
    assert_eq!(
        code(restore(&v, &file, "correct horse battery stapler")),
        "auth"
    );
    assert_eq!(code(restore(&v, &file, "")), "auth");
    assert_eq!(fs::read(s.vault().join(SECRETS_FILE)).unwrap(), bytes);
    assert_eq!(v.list().len(), 1);
    assert_eq!(
        counts(&restore(&v, &file, PASS).unwrap()),
        (1, 0, 0),
        "the right one"
    );
}

#[test]
fn ts_vault_backup_a_tampered_file_refuses_and_writes_nothing() {
    let file = quick_backup(r#"{"entries":[{"ref":"a","value":"v","kind":"token"}]}"#);
    let (s, v) = fresh();
    let flip = |text: &Value| {
        let mut bytes = B64.decode(text.as_str().unwrap()).unwrap();
        bytes[0] ^= 1;
        json!(B64.encode(bytes))
    };
    let with = |edit: &dyn Fn(&mut Value)| {
        let mut changed = file.clone();
        edit(&mut changed);
        code(restore(&v, &changed, PASS))
    };
    for field in ["ct", "tag", "iv"] {
        assert_eq!(with(&|f| f[field] = flip(&f[field])), "auth", "{field}");
    }
    assert_eq!(
        with(&|f| f["kdf"]["salt"] = flip(&f["kdf"]["salt"])),
        "auth"
    );
    assert_eq!(with(&|f| f["kdf"]["iter"] = json!(100_001)), "auth");
    // Refused before any key derivation. Every other shape: diff_parse_backup.
    for iter in [1000, 2_000_000_000] {
        assert_eq!(with(&|f| f["kdf"]["iter"] = json!(iter)), "not-a-backup");
    }
    assert_eq!(with(&|f| f["v"] = json!(2)), "not-a-backup");
    let text = file.to_string();
    let cut = VaultBackupEnvelope::parse(&text[..text.len() - 5]);
    assert_eq!(cut.unwrap_err().code(), Some("not-a-backup"));
    assert!(!s.vault().exists(), "nothing was written");
}

#[test]
fn ts_vault_backup_restore_is_newer_wins() {
    let (_s, v) = fresh();
    let day = 86_400_000.0;
    let put = |r, value| {
        let label = Some("vault");
        let put = VaultPut {
            label,
            ..VaultPut::new(r, value, VaultKind::Token, VaultSource::Typed)
        };
        v.put(&put).unwrap().value.updated_at
    };
    let (a, b) = (
        put("ref_a", "vault-A-is-newer"),
        put("ref_b", "vault-B-is-older"),
    );
    let entry = |r: &str, value: &str, at: f64| json!({"ref": r, "value": value, "kind": "token", "source": "typed", "label": "backup", "addedAt": at - day, "updatedAt": at});
    let entries = [
        entry("ref_a", "backup-A", a - day),
        entry("ref_b", "backup-B", b + day),
        entry("ref_c", "backup-C", b),
    ];
    let file = quick_backup(&json!({ "entries": entries }).to_string());
    assert_eq!(counts(&restore(&v, &file, PASS).unwrap()), (1, 1, 1));
    let value = |r: &str| v.get(r).unwrap().expose().to_owned();
    assert_eq!(
        (value("ref_a"), value("ref_b"), value("ref_c")),
        (
            "vault-A-is-newer".into(),
            "backup-B".into(),
            "backup-C".into()
        )
    );
    let list = v.list();
    assert_eq!(
        (list[0].label.as_str(), list[1].label.as_str()),
        ("vault", "backup")
    );
    assert_eq!(list[1].updated_at.to_bits(), (b + day).to_bits());
    // The same time is not newer.
    let tie = quick_backup(&json!({"entries": [entry("ref_a", "tie", a)]}).to_string());
    assert_eq!(counts(&restore(&v, &tie, PASS).unwrap()), (0, 0, 1));
}

#[test]
fn ts_vault_backup_a_short_passphrase_is_refused_an_empty_export_opens() {
    let (_s, v) = fresh();
    seed(&v);
    let e = create_vault_backup(&v, "short").unwrap_err();
    assert_eq!(e.code(), Some("weak-passphrase"));
    // Characters, not UTF-16 units: nine emoji are nine.
    let nine = "\u{1f600}".repeat(9);
    assert!(seal_vault_backup(&crypto(), &[], &nine).is_err());
    let empty = seal_vault_backup(&crypto(), &[], PASS).unwrap();
    assert_eq!(open_vault_backup(&crypto(), &empty, PASS).unwrap(), []);
}

// ---- beyond the TypeScript tests ----

#[test]
fn char_vault_backup_authentic_content_that_is_no_export_is_malformed() {
    let (s, v) = fresh();
    for content in [
        "not json",
        "[]",
        "{}",
        r#"{"entries":{}}"#,
        r#"{"entries":[5]}"#,
        r#"{"entries":[{"ref":"a"}]}"#,
        r#"{"entries":[{"ref":5,"value":"v"}]}"#,
        r#"{"entries":[{"ref":"a","value":"\ud800","kind":"token"}]}"#,
    ] {
        assert_eq!(
            code(restore(&v, &quick_backup(content), PASS)),
            "malformed",
            "{content}"
        );
    }
    // Refused by the vault: no such kind, no such ref.
    for entry in [
        r#"{"ref":"a","value":"v","kind":"x"}"#,
        r#"{"ref":"a b","value":"v","kind":"token"}"#,
    ] {
        let r = restore(
            &v,
            &quick_backup(&format!(r#"{{"entries":[{entry}]}}"#)),
            PASS,
        );
        assert!(matches!(r, Err(VaultBackupError::Vault(_))), "{entry}");
    }
    assert!(!s.vault().exists());
}

#[test]
fn char_vault_backup_an_unreadable_vault_has_no_backup() {
    let (s, v) = fresh();
    fs::create_dir_all(s.vault()).unwrap();
    fs::write(s.vault().join(SECRETS_FILE), "{").unwrap();
    let e = create_vault_backup(&v, PASS).unwrap_err();
    assert!(e.to_string().contains("the vault is unreadable"));
}

#[test]
fn char_vault_backup_file_name() {
    let at = LocalMinute {
        year: 2026,
        month: 1,
        day: 2,
        hour: 3,
        minute: 45,
    };
    assert_eq!(backup_file_name(at), "lucid-vault-20260102-0345.lucidvault");
}
