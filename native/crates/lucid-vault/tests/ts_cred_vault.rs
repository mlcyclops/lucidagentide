// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ports of `desktop/cred_vault.test.ts` (fake secrets only), plus the Rust port's own edge cases (`char_*`).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;

use lucid_vault::cred_vault::*;

/// Reversible but obscuring, like the TS fake: the blob never contains the plaintext.
struct FakeSafe(bool);

impl SafeStorage for FakeSafe {
    fn is_encryption_available(&self) -> bool {
        self.0
    }
    fn encrypt_string(&self, plain: &str) -> Result<Vec<u8>, SafeStorageError> {
        let mut out = b"v1:".to_vec();
        out.extend(plain.bytes().map(|b| b ^ 0x5a));
        Ok(out)
    }
    fn decrypt_string(&self, encrypted: &[u8]) -> Result<String, SafeStorageError> {
        let body = encrypted.strip_prefix(b"v1:").ok_or(SafeStorageError)?;
        String::from_utf8(body.iter().map(|b| b ^ 0x5a).collect()).map_err(|_| SafeStorageError)
    }
}

#[derive(Default)]
struct MemIo {
    files: RefCell<BTreeMap<String, Vec<u8>>>,
}

impl MemIo {
    fn bytes(&self, path: &str) -> Option<Vec<u8>> {
        self.files.borrow().get(path).cloned()
    }
    fn text(&self, path: &str) -> String {
        String::from_utf8_lossy(&self.bytes(path).expect("file exists")).into_owned()
    }
}

impl VaultIo for MemIo {
    fn ensure_dir(&self, _dir: &str) -> io::Result<()> {
        Ok(())
    }
    fn write_file(&self, path: &str, data: &[u8]) -> io::Result<()> {
        self.files
            .borrow_mut()
            .insert(path.to_owned(), data.to_vec());
        Ok(())
    }
    fn read_file(&self, path: &str) -> io::Result<Vec<u8>> {
        self.bytes(path)
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }
    fn remove(&self, path: &str) -> io::Result<()> {
        match self.files.borrow_mut().remove(path) {
            Some(_) => Ok(()),
            None => Err(io::ErrorKind::NotFound.into()),
        }
    }
    fn list(&self, dir: &str) -> Vec<String> {
        let prefix = format!("{dir}/");
        self.files
            .borrow()
            .keys()
            .filter_map(|k| k.strip_prefix(&prefix).map(str::to_owned))
            .collect()
    }
}

const DIR: &str = "/vault";
const DAY: f64 = 86_400_000.0;

fn input<'a>(r: &'a str, kind: AuthKind, secret: &'a str) -> StoreCredentialInput<'a> {
    StoreCredentialInput {
        reference: Some(r),
        ..StoreCredentialInput::new(kind, secret)
    }
}

#[test]
fn ts_cred_vault_derive_last4_returns_at_most_the_last_4_chars_trailing_whitespace_ignored_short_secret_as_is()
 {
    assert_eq!(derive_last4("sk-live-abcdEF99", None), "EF99");
    assert_eq!(derive_last4("abcdef", None), "cdef");
    assert_eq!(derive_last4("token-value\n\n", None), "alue");
    assert_eq!(derive_last4("ab", None), "ab");
    assert_eq!(derive_last4("", None), "");
    assert!(derive_last4("wxyz", None).len() <= 4);
}

#[test]
fn ts_cred_vault_derive_last4_pem_uses_the_base64_bodys_last_4_armor_and_whitespace_stripped() {
    let pem = "-----BEGIN PRIVATE KEY-----\nMIIBVAIBADANBg==\n-----END PRIVATE KEY-----\n";
    assert_eq!(derive_last4(pem, Some(AuthKind::Pem)), "Bg==");
}

#[test]
fn ts_cred_vault_is_valid_ref_accepts_safe_handles_rejects_traversal_bad_chars_empty() {
    assert!(is_valid_ref("cred_jwt_abc-123"));
    assert!(!is_valid_ref("../escape"));
    assert!(!is_valid_ref("a/b"));
    assert!(!is_valid_ref("has space"));
    assert!(!is_valid_ref(""));
}

#[test]
fn ts_cred_vault_store_credential_fail_closed_throws_and_writes_nothing_no_plaintext_fallback() {
    let io = MemIo::default();
    let err = store_credential(
        &FakeSafe(false),
        &io,
        DIR,
        &input("r1", AuthKind::Jwt, "S3CRET"),
    )
    .expect_err("refused");
    assert_eq!(err.to_string(), "os-encryption-unavailable");
    assert!(io.files.borrow().is_empty());
}

#[test]
fn ts_cred_vault_store_read_the_on_disk_blob_is_opaque_and_decrypt_roundtrips() {
    let io = MemIo::default();
    let ss = FakeSafe(true);
    let meta = store_credential(
        &ss,
        &io,
        DIR,
        &StoreCredentialInput {
            label: Some("prod"),
            ..input("r1", AuthKind::Jwt, "S3CRET")
        },
    )
    .expect("stored");
    assert_eq!(meta.reference, "r1");
    assert_eq!(meta.kind, Some(AuthKind::Jwt));
    assert_eq!(meta.label.as_deref(), Some("prod"));
    assert!(!io.text("/vault/r1.bin").contains("S3CRET"));
    assert_eq!(
        read_credential(&ss, &io, DIR, "r1").as_deref(),
        Some("S3CRET")
    );
}

#[test]
fn ts_cred_vault_store_mints_a_valid_ref_when_none_is_supplied() {
    let io = MemIo::default();
    let meta = store_credential(
        &FakeSafe(true),
        &io,
        DIR,
        &StoreCredentialInput::new(AuthKind::Apikey, "k"),
    )
    .expect("stored");
    assert!(is_valid_ref(&meta.reference));
    assert!(meta.reference.starts_with("cred_apikey_"));
}

#[test]
fn ts_cred_vault_store_rejects_an_invalid_ref_and_an_empty_secret() {
    let io = MemIo::default();
    let ss = FakeSafe(true);
    let bad_ref = store_credential(&ss, &io, DIR, &input("../x", AuthKind::Jwt, "s"));
    assert_eq!(bad_ref.expect_err("ref").to_string(), "invalid-ref");
    let empty = store_credential(&ss, &io, DIR, &input("ok", AuthKind::Jwt, ""));
    assert_eq!(empty.expect_err("secret").to_string(), "empty-secret");
}

#[test]
fn ts_cred_vault_read_credential_unknown_ref_invalid_ref_and_unavailable_encryption_all_null() {
    let io = MemIo::default();
    store_credential(&FakeSafe(true), &io, DIR, &input("r1", AuthKind::Jwt, "s")).expect("stored");
    assert_eq!(read_credential(&FakeSafe(true), &io, DIR, "nope"), None);
    assert_eq!(
        read_credential(&FakeSafe(true), &io, DIR, "../escape"),
        None
    );
    assert_eq!(read_credential(&FakeSafe(false), &io, DIR, "r1"), None);
}

#[test]
fn ts_cred_vault_rotate_re_encrypts_under_the_same_ref_and_preserves_created_at_label_kind_interval()
 {
    let io = MemIo::default();
    let ss = FakeSafe(true);
    store_credential(
        &ss,
        &io,
        DIR,
        &StoreCredentialInput {
            label: Some("prod"),
            created_at: Some(1000.0),
            rotation_interval_days: Some(30.0),
            ..input("k1", AuthKind::Jwt, "old-secret-AAAA")
        },
    )
    .expect("stored");
    let m = rotate_credential(
        &ss,
        &io,
        DIR,
        &RotateCredentialInput {
            reference: "k1",
            secret: "new-secret-BBBB",
            rotated_at: Some(5000.0),
            expires_at: None,
        },
    )
    .expect("rotates")
    .expect("known ref");
    assert_eq!(m.reference, "k1");
    assert_eq!(m.kind, Some(AuthKind::Jwt));
    assert_eq!(m.label.as_deref(), Some("prod"));
    assert_eq!(m.created_at, Some(1000.0));
    assert_eq!(m.rotated_at, Some(5000.0));
    assert_eq!(m.last4.as_deref(), Some("BBBB"));
    assert_eq!(m.rotation_interval_days, Some(30.0));
    assert_eq!(
        read_credential(&ss, &io, DIR, "k1").as_deref(),
        Some("new-secret-BBBB")
    );
    assert!(!io.text("/vault/k1.bin").contains("old-secret"));
}

#[test]
fn ts_cred_vault_rotate_unknown_ref_null_nothing_written() {
    let io = MemIo::default();
    let r = rotate_credential(
        &FakeSafe(true),
        &io,
        DIR,
        &RotateCredentialInput::new("nope", "x"),
    );
    assert_eq!(r.expect("no error"), None);
    assert!(io.files.borrow().is_empty());
}

#[test]
fn ts_cred_vault_rotate_fail_closed_encryption_unavailable_throws_and_the_old_secret_is_left_intact()
 {
    let io = MemIo::default();
    store_credential(
        &FakeSafe(true),
        &io,
        DIR,
        &input("k1", AuthKind::Apikey, "keep-me-OLD"),
    )
    .expect("stored");
    let err = rotate_credential(
        &FakeSafe(false),
        &io,
        DIR,
        &RotateCredentialInput::new("k1", "new"),
    )
    .expect_err("refused");
    assert_eq!(err.to_string(), "os-encryption-unavailable");
    assert_eq!(
        read_credential(&FakeSafe(true), &io, DIR, "k1").as_deref(),
        Some("keep-me-OLD")
    );
}

#[test]
fn ts_cred_vault_rotate_empty_new_secret_throws() {
    let io = MemIo::default();
    store_credential(
        &FakeSafe(true),
        &io,
        DIR,
        &input("k1", AuthKind::Jwt, "old"),
    )
    .expect("stored");
    let err = rotate_credential(
        &FakeSafe(true),
        &io,
        DIR,
        &RotateCredentialInput::new("k1", ""),
    )
    .expect_err("refused");
    assert_eq!(err.to_string(), "empty-secret");
}

#[test]
fn ts_cred_vault_rotation_status_age_overdue_due_expiry_math() {
    let now = 100.0 * DAY;
    let times = |rotated: f64, interval: f64| RotationTimes {
        rotated_at: Some(rotated),
        rotation_interval_days: Some(interval),
        ..RotationTimes::default()
    };
    let a = rotation_status(&times(60.0 * DAY, 30.0), now);
    assert_eq!((a.age_days, a.overdue), (Some(40.0), true));
    let b = rotation_status(&times(95.0 * DAY, 30.0), now);
    assert_eq!(
        (b.age_days, b.overdue, b.due_in_days),
        (Some(5.0), false, Some(25.0))
    );
    let c = rotation_status(
        &RotationTimes {
            rotated_at: Some(99.0 * DAY),
            expires_at: Some(90.0 * DAY),
            ..RotationTimes::default()
        },
        now,
    );
    assert!(c.expired);
    let d = rotation_status(
        &RotationTimes {
            created_at: Some(98.0 * DAY),
            ..RotationTimes::default()
        },
        now,
    );
    assert_eq!((d.age_days, d.overdue), (Some(2.0), false));
}

#[test]
fn ts_cred_vault_rotation_label_worst_state_wins() {
    let base = RotationStatus::default();
    let expired = rotation_label(&RotationStatus {
        expired: true,
        ..base
    });
    assert_eq!(
        (expired.text.as_str(), expired.tone),
        ("expired", RotationTone::Danger)
    );
    let due = rotation_label(&RotationStatus {
        overdue: true,
        ..base
    });
    assert_eq!(
        (due.text.as_str(), due.tone),
        ("rotation due", RotationTone::Danger)
    );
    let soon = RotationStatus {
        expires_in_days: Some(3.0),
        ..base
    };
    assert_eq!(rotation_label(&soon).tone, RotationTone::Warn);
    let rot = RotationStatus {
        due_in_days: Some(2.0),
        ..base
    };
    assert_eq!(rotation_label(&rot).tone, RotationTone::Warn);
    let aged = rotation_label(&RotationStatus {
        age_days: Some(12.0),
        ..base
    });
    assert_eq!(
        (aged.text.as_str(), aged.tone),
        ("rotated 12d ago", RotationTone::Ok)
    );
}

#[test]
fn ts_cred_vault_list_returns_metadata_only_and_delete_removes_blob_and_meta() {
    let io = MemIo::default();
    let ss = FakeSafe(true);
    store_credential(
        &ss,
        &io,
        DIR,
        &StoreCredentialInput {
            label: Some("one"),
            ..input("a", AuthKind::Jwt, "jwt-body-AAAA")
        },
    )
    .expect("a");
    store_credential(&ss, &io, DIR, &input("b", AuthKind::Pem, "pem-body-BBBB")).expect("b");
    let mut list = list_credentials(&io, DIR);
    list.sort_by(|x, y| x.reference.cmp(&y.reference));
    let refs: Vec<&str> = list.iter().map(|m| m.reference.as_str()).collect();
    assert_eq!(refs, ["a", "b"]);
    assert_eq!(list[0].kind, Some(AuthKind::Jwt));
    assert_eq!(list[0].label.as_deref(), Some("one"));
    assert_eq!(list[0].last4.as_deref(), Some("AAAA"));
    assert!(!format!("{list:?}").contains("jwt-body"));
    assert!(delete_credential(&io, DIR, "a"));
    assert!(io.bytes("/vault/a.bin").is_none());
    assert!(io.bytes("/vault/a.meta.json").is_none());
    assert!(!delete_credential(&io, DIR, "a"));
    let left: Vec<String> = list_credentials(&io, DIR)
        .into_iter()
        .map(|m| m.reference)
        .collect();
    assert_eq!(left, ["b"]);
}

#[test]
fn ts_cred_vault_list_on_an_empty_or_absent_dir_is_empty() {
    assert_eq!(list_credentials(&MemIo::default(), DIR).len(), 0);
}

#[test]
fn char_cred_vault_debug_never_prints_a_secret_or_its_tail() {
    let store = StoreCredentialInput::new(AuthKind::Jwt, "sk-fake-PRINTME");
    let rotate = RotateCredentialInput::new("k1", "sk-fake-PRINTME");
    let io = MemIo::default();
    let meta = store_credential(&FakeSafe(true), &io, DIR, &store).expect("stored");
    let shown = format!("{store:?} {rotate:?} {meta:?}");
    assert!(!shown.contains("PRINTME"), "{shown}");
    assert!(!shown.contains("NTME"), "{shown}");
}

#[test]
fn char_cred_vault_last4_counts_utf16_units_and_never_keeps_half_a_pair() {
    // "ab😀cd" is 6 UTF-16 units, so the last four are the whole emoji and "cd".
    assert_eq!(derive_last4("ab\u{1f600}cd", None), "\u{1f600}cd");
    // The cut falls inside the pair: JS keeps a lone low surrogate, this port drops it.
    assert_eq!(derive_last4("ab\u{1f600}cde", None), "cde");
    assert_eq!(
        derive_last4("\u{1f600}\u{1f600}", None),
        "\u{1f600}\u{1f600}"
    );
}

#[test]
fn char_cred_vault_rotate_keeps_unknown_metadata_fields_and_survives_a_lone_surrogate() {
    let io = MemIo::default();
    io.write_file(
        "/vault/k1.meta.json",
        br#"{"ref":"k1","kind":"jwt","last4":"ab\udc00","extra":{"n":1}}"#,
    )
    .expect("seed");
    assert_eq!(list_credentials(&io, DIR).len(), 1);
    rotate_credential(
        &FakeSafe(true),
        &io,
        DIR,
        &RotateCredentialInput::new("k1", "new-ZZZZ"),
    )
    .expect("rotates")
    .expect("known");
    assert_eq!(
        io.text("/vault/k1.meta.json"),
        r#"{"ref":"k1","kind":"jwt","last4":"ZZZZ","extra":{"n":1}}"#
    );
}

#[test]
fn char_cred_vault_unreadable_or_non_object_metadata_is_skipped_and_never_rotated() {
    let io = MemIo::default();
    io.write_file("/vault/bad.meta.json", b"not json")
        .expect("seed");
    io.write_file("/vault/num.meta.json", br#"{"ref":5}"#)
        .expect("seed");
    io.write_file("/vault/arr.meta.json", b"[1]").expect("seed");
    assert_eq!(list_credentials(&io, DIR).len(), 0);
    let r = rotate_credential(
        &FakeSafe(true),
        &io,
        DIR,
        &RotateCredentialInput::new("bad", "s"),
    );
    assert_eq!(r.expect("no error"), None);
    assert!(io.bytes("/vault/bad.bin").is_none());
}
