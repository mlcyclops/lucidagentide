// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `harness/crypto/fips_crypto.test.ts`. The byte-for-byte comparison with `node:crypto` runs over
//! recorded outputs in `tests/differential.rs`; here the same shapes are opened, changed and refused.

use std::fs;
use std::path::PathBuf;

use lucid_vault::fips_crypto::*;

/// No policy at all, whatever this machine has.
fn free() -> FipsPolicy {
    FipsPolicy::new(None, None, None)
}

fn required() -> FipsPolicy {
    FipsPolicy::new(Some("1".into()), None, None)
}

fn det(label: &str, n: usize) -> Vec<u8> {
    let c = FipsCrypto::without_native_module(free());
    (0..n.div_ceil(32))
        .flat_map(|i| c.sha256(format!("{label}:{i}").as_bytes()).expect("sha256"))
        .take(n)
        .collect()
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("lucid-fips-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch");
        Scratch(dir)
    }
    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, text).expect("write");
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn is_refused<T>(r: &Result<T, CryptoError>) -> bool {
    matches!(r, Err(CryptoError::FipsRequired(_)))
}

// ---- module selection and self-test ----

#[test]
fn ts_fips_crypto_the_known_answer_tests_pass_on_the_active_module() {
    for c in [
        FipsCrypto::probe(free()),
        FipsCrypto::without_native_module(free()),
    ] {
        let kats = c.self_test().expect("not refused");
        assert!(kats.len() >= 7);
        assert!(kats.iter().all(|k| k.ok), "{kats:?}");
    }
}

#[test]
#[cfg_attr(not(windows), ignore = "Windows CNG only")]
fn ts_fips_crypto_on_windows_operations_run_in_cng_and_the_claim_follows_the_rule() {
    let info = FipsCrypto::probe(free()).info();
    assert_eq!(info.module, CryptoModule::WindowsCng);
    assert!(!info.required);
    assert!(info.os_fips_policy.is_some(), "the registry answered");
    if info.detail.contains("is not a Microsoft-listed") {
        assert!(!info.fips);
    }
}

#[test]
fn ts_fips_crypto_windows_cng_claim() {
    let claim = |policy, build, ubr| windows_cng_claim(policy, build, ubr);
    assert!(!claim(Some(true), 19045, Some(6456)).fips);
    assert!(!claim(Some(true), 19044, Some(6456)).fips);
    assert!(claim(Some(true), 19041, Some(1415)).fips);
    assert!(claim(Some(true), 19043, Some(2364)).basis.contains("#4825"));
    assert!(!claim(Some(true), 26100, Some(7171)).fips);
    assert!(!claim(Some(false), 19045, Some(6456)).fips);
    assert!(!claim(None, 19045, Some(6456)).fips);
    assert!(!claim(Some(false), 19043, Some(2364)).fips);
    assert!(claim(Some(false), 22621, Some(3447)).fips);
    assert!(!claim(Some(false), 22621, Some(3446)).fips);
    assert!(!claim(Some(false), 22621, None).fips);
    assert!(claim(Some(false), 20348, Some(2402)).fips);
    assert!(!claim(Some(false), 26100, Some(7171)).fips);
    let basis = |policy| claim(policy, 26100, Some(7171)).basis;
    assert!(basis(Some(false)).contains("not claimed"));
    assert!(basis(Some(true)).contains("not a Microsoft-listed"));
}

#[test]
fn ts_fips_crypto_corecrypto_claim() {
    assert!(corecrypto_claim("23.6.0", "arm64").fips);
    assert!(corecrypto_claim("23.6.0", "arm64").basis.contains("#5216"));
    assert!(corecrypto_claim("24.1.0", "x64").basis.contains("#5217"));
    assert!(corecrypto_claim("21.6.0", "x64").fips);
    for (release, arch) in [
        ("21.6.0", "arm64"),
        ("25.0.0", "arm64"),
        ("19.6.0", "x64"),
        ("garbage", "arm64"),
    ] {
        assert!(!corecrypto_claim(release, arch).fips, "{release} {arch}");
    }
    assert!(
        corecrypto_claim("25.0.0", "arm64")
            .basis
            .contains("not claimed")
    );
}

// ---- byte-identical to node:crypto ----

#[test]
fn ts_fips_crypto_aes_gcm_round_trips_across_lengths() {
    // The bytes themselves: diff_aes_gcm_encrypt and diff_legacy_blob.
    let native = FipsCrypto::probe(free());
    let compiled = FipsCrypto::without_native_module(free());
    let (key, iv) = (det("gcm-key", 32), det("gcm-iv", 12));
    for n in [0, 1, 15, 16, 17, 33, 4101, 65_539] {
        let plain = det(&format!("pt-{n}"), n);
        for a in [0, 1, 13, 16, 20, 71] {
            let aad = det("aad", a);
            let mine = native
                .aes_gcm_encrypt(&key, &iv, &plain, &aad)
                .expect("seal");
            assert_eq!(mine.ct.len(), n);
            assert_eq!(
                Ok(mine.clone()),
                compiled.aes_gcm_encrypt(&key, &iv, &plain, &aad)
            );
            for c in [&native, &compiled] {
                let open = c.aes_gcm_decrypt(&key, &iv, &mine.ct, &mine.tag, &aad);
                assert_eq!(open.expect("open"), plain);
            }
        }
    }
}

#[test]
fn ts_fips_crypto_pbkdf2_across_lengths() {
    // The bytes themselves: diff_pbkdf2_sha256.
    let (native, compiled) = (
        FipsCrypto::probe(free()),
        FipsCrypto::without_native_module(free()),
    );
    for (pw, salt, rounds, len) in [(0, 16, 1, 32), (8, 16, 1000, 32), (200, 64, 2, 1)] {
        let (pw, salt) = (det("pw", pw), det("salt", salt));
        let (mut a, mut b) = (vec![0; len], vec![0; len]);
        native
            .pbkdf2_sha256(&pw, &salt, rounds, &mut a)
            .expect("derive");
        compiled
            .pbkdf2_sha256(&pw, &salt, rounds, &mut b)
            .expect("derive");
        assert_eq!(a, b);
    }
}

#[test]
fn ts_fips_crypto_sha256_around_the_block_and_a_mebibyte() {
    let (native, compiled) = (
        FipsCrypto::probe(free()),
        FipsCrypto::without_native_module(free()),
    );
    for n in [0, 1, 55, 56, 63, 64, 65, 1000, 1 << 20] {
        let data = vec![7; n];
        assert_eq!(native.sha256(&data), compiled.sha256(&data));
    }
}

#[test]
fn ts_fips_crypto_hmac_across_key_lengths() {
    let (native, compiled) = (
        FipsCrypto::probe(free()),
        FipsCrypto::without_native_module(free()),
    );
    for k in [0, 1, 32, 64, 65, 200] {
        for d in [0, 1, 100] {
            let (key, data) = (det("hk", k), det("hd", d));
            assert_eq!(
                native.hmac_sha256(&key, &data),
                compiled.hmac_sha256(&key, &data)
            );
        }
    }
}

#[test]
fn ts_fips_crypto_random_fills_with_distinct_draws() {
    let c = FipsCrypto::probe(free());
    c.random(&mut []).expect("nothing to fill");
    let (mut a, mut b) = ([0u8; 1000], [0u8; 1000]);
    c.random(&mut a).expect("random");
    c.random(&mut b).expect("random");
    assert_ne!(a, b);
    assert!(a[900..].iter().any(|x| *x != 0), "filled to the end");
}

// ---- authentication failures ----

#[test]
fn ts_fips_crypto_a_flipped_bit_in_any_tag_byte_is_rejected() {
    for c in [
        FipsCrypto::probe(free()),
        FipsCrypto::without_native_module(free()),
    ] {
        let (key, iv, aad) = (det("k", 32), det("i", 12), det("a", 9));
        let sealed = c
            .aes_gcm_encrypt(&key, &iv, &det("p", 77), &aad)
            .expect("seal");
        for i in 0..TAG_LEN {
            let mut tag = sealed.tag;
            tag[i] ^= 0x80;
            assert_eq!(
                c.aes_gcm_decrypt(&key, &iv, &sealed.ct, &tag, &aad),
                Err(CryptoError::Auth)
            );
        }
    }
}

#[test]
fn ts_fips_crypto_tampering_wrong_aad_and_a_wrong_key_are_rejected() {
    for c in [
        FipsCrypto::probe(free()),
        FipsCrypto::without_native_module(free()),
    ] {
        let (key, iv, aad) = (det("k", 32), det("i", 12), det("a", 9));
        let sealed = c
            .aes_gcm_encrypt(&key, &iv, &det("p", 77), &aad)
            .expect("seal");
        let mut ct = sealed.ct.clone();
        ct[40] ^= 1;
        let open =
            |key: &[u8], ct: &[u8], aad: &[u8]| c.aes_gcm_decrypt(key, &iv, ct, &sealed.tag, aad);
        assert_eq!(open(&key, &ct, &aad), Err(CryptoError::Auth));
        assert_eq!(
            open(&key, &sealed.ct, &det("other", 9)),
            Err(CryptoError::Auth)
        );
        assert_eq!(open(&key, &sealed.ct, b""), Err(CryptoError::Auth));
        assert_eq!(
            open(&det("wrong", 32), &sealed.ct, &aad),
            Err(CryptoError::Auth)
        );
        assert_eq!(open(&key, &sealed.ct[..76], &aad), Err(CryptoError::Auth));
        let mut empty = c.aes_gcm_encrypt(&key, &iv, b"", b"").expect("seal");
        empty.tag[15] ^= 1;
        assert_eq!(
            c.aes_gcm_decrypt(&key, &iv, b"", &empty.tag, b""),
            Err(CryptoError::Auth)
        );
    }
}

#[test]
fn ts_fips_crypto_bad_lengths_are_refused_before_any_module_call() {
    let bad = |r: Result<(), CryptoError>| matches!(r, Err(CryptoError::BadInput(_)));
    // Refused for their length even where every operation is refused for the policy.
    let c = FipsCrypto::without_native_module(required());
    let (key, iv) = ([0u8; 32], [0u8; 12]);
    assert!(bad(c.aes_gcm_encrypt(&[0; 16], &iv, b"x", b"").map(drop)));
    assert!(bad(c.aes_gcm_encrypt(&key, &[0; 16], b"x", b"").map(drop)));
    assert!(bad(c
        .aes_gcm_decrypt(&key, &iv, b"x", &[0; 12], b"")
        .map(drop)));
    assert!(bad(c.pbkdf2_sha256(b"x", &[0; 16], 0, &mut [0; 32])));
    assert!(bad(c.pbkdf2_sha256(
        b"x",
        &[0; 16],
        0x8000_0000,
        &mut [0; 32]
    )));
    assert!(bad(c.pbkdf2_sha256(b"x", &[0; 16], 1, &mut [])));
}

// ---- fail closed when FIPS is required ----

#[test]
fn ts_fips_crypto_required_without_a_validated_module_refuses_every_operation() {
    let c = FipsCrypto::without_native_module(required());
    assert!(c.required());
    let info = c.info();
    assert_eq!(info.module, CryptoModule::RustCrypto);
    assert!(!info.fips && info.required);
    let (key, iv) = ([0u8; 32], [0u8; 12]);
    assert!(is_refused(&c.random(&mut [0; 16])));
    assert!(is_refused(&c.random(&mut [])));
    assert!(is_refused(&c.aes_gcm_encrypt(&key, &iv, b"x", b"")));
    assert!(is_refused(
        &c.aes_gcm_decrypt(&key, &iv, b"x", &[0; 16], b"")
    ));
    assert!(is_refused(&c.pbkdf2_sha256(
        b"pw",
        &[0; 16],
        1,
        &mut [0; 32]
    )));
    assert!(is_refused(&c.sha256(b"abc")));
    assert!(is_refused(&c.hmac_sha256(b"k", b"d")));
    assert!(is_refused(&c.self_test()));
}

#[test]
fn ts_fips_crypto_not_required_without_a_native_module_works_and_claims_nothing() {
    let c = FipsCrypto::without_native_module(free());
    let info = c.info();
    assert_eq!(info.module.as_str(), "rust-crypto");
    assert!(!info.fips && !info.required);
    assert!(c.sha256(b"abc").is_ok());
}

#[test]
fn ts_fips_crypto_required_with_the_real_module_proceeds_only_when_its_claim_holds() {
    let c = FipsCrypto::probe(required());
    let info = c.info();
    assert!(info.required);
    if info.fips {
        let digest = c.sha256(b"abc").expect("allowed");
        assert_eq!(digest[..4], [0xba, 0x78, 0x16, 0xbf]);
    } else {
        assert!(is_refused(&c.sha256(b"abc")));
    }
}

// ---- managed policy ----

#[test]
fn ts_fips_crypto_only_a_literal_true_or_a_set_dword_requires() {
    let registry = |n| RegistryValues {
        require_fips: Ok(n),
        json: Ok(None),
    };
    assert!(registry_requires_fips(&registry(Some(1))));
    assert!(!registry_requires_fips(&registry(Some(0))));
    assert!(!registry_requires_fips(&RegistryValues::absent()));
    // The documents: diff_requires_fips.
    let json = |text: &str| RegistryValues {
        require_fips: Ok(None),
        json: Ok(Some(text.to_owned())),
    };
    let on = r#"{"security":{"crypto":{"requireFips":true}}}"#;
    assert!(registry_requires_fips(&json(on)));
    assert!(!registry_requires_fips(&json("{}")));
    assert!(!registry_requires_fips(&json("  ")));
    assert!(!registry_requires_fips(&RegistryValues {
        require_fips: Ok(Some(0)),
        ..json(on)
    }));
}

#[test]
fn ts_fips_crypto_another_knob_in_one_file_keeps_the_requirement_of_another() {
    let dir = Scratch::new("merge");
    let on = dir.file("on.json", r#"{"security":{"crypto":{"requireFips":true}}}"#);
    let other = dir.file("other.json", r#"{"security":{"exec":{"lock":true}}}"#);
    assert!(
        FipsCrypto::without_native_module(FipsPolicy::new(None, Some(on), Some(other))).required()
    );
}

#[test]
fn ts_fips_crypto_monotonic_no_source_relaxes_another() {
    let dir = Scratch::new("mono");
    let on = dir.file("on.json", r#"{"security":{"crypto":{"requireFips":true}}}"#);
    let off = dir.file(
        "off.json",
        r#"{"security":{"crypto":{"requireFips":false}}}"#,
    );
    let c = FipsCrypto::without_native_module(FipsPolicy::new(None, None, Some(on.clone())));
    let why = c.sha256(b"abc").expect_err("refused").to_string();
    assert!(why.contains("LUCID_MANAGED_CONFIG"), "{why}");
    let c = FipsCrypto::without_native_module(FipsPolicy::new(
        Some("1".into()),
        None,
        Some(off.clone()),
    ));
    assert!(is_refused(&c.sha256(b"abc")));
    let c = FipsCrypto::without_native_module(FipsPolicy::new(None, Some(on), Some(off)));
    assert!(is_refused(&c.sha256(b"abc")));
}

// ---- personal-kg.v1 ----

#[test]
#[cfg_attr(not(windows), ignore = "Windows CNG only")]
fn ts_fips_crypto_the_provider_under_test_is_the_native_module() {
    assert_eq!(
        FipsCrypto::probe(free()).info().module,
        CryptoModule::WindowsCng
    );
}

#[test]
fn ts_fips_crypto_an_older_blob_opens_and_a_changed_one_does_not() {
    // Blobs sealed by node:crypto itself: diff_legacy_blob.
    let c = FipsCrypto::probe(free());
    let (key, iv) = (det("kg-dek", 32), det("kg-iv-t", 12));
    let mut sealed = c
        .aes_gcm_encrypt(&key, &iv, b"secret graph", b"")
        .expect("seal");
    sealed.tag[0] ^= 1;
    assert_eq!(
        c.aes_gcm_decrypt(&key, &iv, &sealed.ct, &sealed.tag, b""),
        Err(CryptoError::Auth)
    );
}

#[test]
fn ts_fips_crypto_the_production_work_factor_derives_the_same_key() {
    // node:crypto: pbkdf2Sync("passphrase", "fixed-kg-salt-16", 600000, 32, "sha256").
    let expected = "6975f920a27026c67f13482e3a50f664b12d5852d1a041a543411bfa67467303";
    let mut key = [0u8; 32];
    FipsCrypto::probe(free())
        .pbkdf2_sha256(b"passphrase", b"fixed-kg-salt-16", 600_000, &mut key)
        .expect("derive");
    let hex = key
        .iter()
        .fold(String::new(), |text, b| format!("{text}{b:02x}"));
    assert_eq!(hex, expected);
}

// ---- beyond the TypeScript tests ----

#[cfg(target_os = "macos")]
#[test]
fn char_fips_crypto_on_macos_the_operations_run_in_corecrypto() {
    let info = FipsCrypto::probe(free()).info();
    assert_eq!(
        info.module,
        CryptoModule::MacosCorecrypto,
        "{}",
        info.detail
    );
}

#[test]
fn char_fips_crypto_a_policy_file_change_applies_at_once() {
    let dir = Scratch::new("live");
    let file = dir.0.join("policy.json");
    let c = FipsCrypto::without_native_module(FipsPolicy::new(None, Some(file.clone()), None));
    assert!(c.sha256(b"abc").is_ok(), "no file, no requirement");
    fs::write(&file, r#"{"security":{"crypto":{"requireFips":true}}}"#).expect("write");
    assert!(is_refused(&c.sha256(b"abc")));
    fs::write(&file, "\u{feff}{}").expect("write");
    assert!(c.sha256(b"abc").is_ok(), "a byte order mark is not damage");
}

#[test]
fn char_fips_crypto_a_source_that_cannot_be_understood_requires() {
    let dir = Scratch::new("damaged");
    for (name, text) in [("cut", "{\"security\":"), ("list", "[]"), ("empty", "")] {
        let file = dir.file(name, text);
        let policy = FipsPolicy::new(None, Some(file), None);
        assert_eq!(policy.required_by().len(), 1, "{name}");
    }
    // A folder where the file belongs.
    let policy = FipsPolicy::new(None, None, Some(dir.0.clone()));
    assert_eq!(policy.required_by().len(), 1);
    let damaged =
        |require_fips, json| registry_requires_fips(&RegistryValues { require_fips, json });
    assert!(damaged(Err(()), Ok(None)));
    assert!(damaged(Ok(None), Err(())));
    assert!(damaged(Ok(None), Ok(Some("{".to_owned()))));
}

#[test]
fn char_fips_crypto_the_environment_flag_is_off_only_when_it_says_so() {
    let flag = |v: &str| {
        !FipsPolicy::new(Some(v.into()), None, None)
            .required_by()
            .is_empty()
    };
    for on in ["1", "true", " yes ", "2", "ON"] {
        assert!(flag(on), "{on}");
    }
    for off in ["", "0", "false", "Off", "no"] {
        assert!(!flag(off), "{off}");
    }
}

#[test]
fn char_fips_crypto_shared_between_threads() {
    let c = FipsCrypto::probe(free());
    let expected = c.sha256(&det("t", 1000)).expect("sha256");
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..200 {
                    assert_eq!(c.sha256(&det("t", 1000)).expect("sha256"), expected);
                }
            });
        }
    });
}
