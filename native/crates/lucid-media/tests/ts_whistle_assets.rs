// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/whistle_assets.test.ts` (7 tests) plus `char_` tests.
use std::collections::{HashMap, HashSet};

use lucid_media::whistle_assets::*;

fn is_hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn all() -> Vec<&'static str> {
    WHISTLE_ASSETS.iter().map(|s| s.name.as_str()).collect()
}
/// An `exists` that answers true only for the given dirs, each holding the listed names.
fn dirs_with(contents: &[(String, Vec<&str>)]) -> impl Fn(&str) -> bool + use<> {
    let present: HashSet<String> = contents
        .iter()
        .flat_map(|(d, ns)| ns.iter().map(move |n| join_path(d, n)))
        .collect();
    move |p: &str| present.contains(p)
}
fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}
#[expect(
    clippy::unnecessary_wraps,
    reason = "compared against resolve_whistle_dir, which returns Option"
)]
fn wd(dir: &str, source: WhistleDirSource) -> Option<WhistleDir> {
    Some(WhistleDir {
        dir: dir.into(),
        source,
    })
}
const SPEC_SHA: &str = "abababababababababababababababababababababababababababababababab";
fn spec() -> WhistleAssetSpec {
    WhistleAssetSpec {
        name: WhistleAssetName::NeedleJs,
        url: "https://x/needle.js",
        sha256: SPEC_SHA,
        bytes: 4,
    }
}

#[test]
fn ts_whistle_assets_three_assets_in_order_with_the_committed_sizes_and_hashes() {
    assert_eq!(all(), ["needle.js", "needle.wasm", "whistle.cact"]);
    assert_eq!(
        WHISTLE_ASSETS.iter().map(|s| s.bytes).collect::<Vec<_>>(),
        [62_823, 903_655, 16_919_407]
    );
    for s in &WHISTLE_ASSETS {
        assert!(is_hex64(s.sha256));
        assert!(s.url.starts_with("https://huggingface.co/Cactus-Compute/"));
        let after = s.url.split("/resolve/").nth(1).expect("resolve segment");
        let rev = after.split('/').next().unwrap();
        assert!(
            rev.len() == 40
                && rev
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        assert!(s.url.ends_with(&format!("/{}", s.name.as_str())));
    }
    assert_eq!(
        WHISTLE_ASSETS[2].sha256,
        "b6e02f048568ac5d01a2042556c658061e699acbc0aa2a1439f52f3d461dffeb"
    );
    assert_eq!(WHISTLE_MODEL_SHA256, WHISTLE_ASSETS[2].sha256);
}

#[test]
fn ts_whistle_assets_env_wins_over_bundled_over_staged_when_each_holds_all_three() {
    let exists = dirs_with(&[
        ("/env".into(), all()),
        (join_path("/res", "whistle"), all()),
        ("/staged".into(), all()),
    ]);
    let e = env(&[("LUCID_WHISTLE_DIR", "/env")]);
    let none = HashMap::new();
    assert_eq!(
        resolve_whistle_dir(&WhistleDirIo {
            env: &e,
            resources_path: Some("/res"),
            staged_dir: Some("/staged"),
            exists: &exists
        }),
        wd("/env", WhistleDirSource::Env)
    );
    assert_eq!(
        resolve_whistle_dir(&WhistleDirIo {
            env: &none,
            resources_path: Some("/res"),
            staged_dir: Some("/staged"),
            exists: &exists
        }),
        wd(&join_path("/res", "whistle"), WhistleDirSource::Bundled)
    );
    assert_eq!(
        resolve_whistle_dir(&WhistleDirIo {
            env: &none,
            resources_path: None,
            staged_dir: Some("/staged"),
            exists: &exists
        }),
        wd("/staged", WhistleDirSource::Staged)
    );
}

#[test]
fn ts_whistle_assets_a_dir_missing_one_file_is_skipped_and_the_next_candidate_wins() {
    let exists = dirs_with(&[
        ("/env".into(), vec!["needle.js", "needle.wasm"]),
        ("/staged".into(), all()),
    ]);
    let e = env(&[("LUCID_WHISTLE_DIR", "/env")]);
    assert_eq!(
        resolve_whistle_dir(&WhistleDirIo {
            env: &e,
            resources_path: None,
            staged_dir: Some("/staged"),
            exists: &exists
        }),
        wd("/staged", WhistleDirSource::Staged)
    );
}

#[test]
fn ts_whistle_assets_no_complete_dir_anywhere_resolves_to_null() {
    let exists = dirs_with(&[(join_path("/res", "whistle"), vec!["whistle.cact"])]);
    let e = env(&[("LUCID_WHISTLE_DIR", "")]);
    assert_eq!(
        resolve_whistle_dir(&WhistleDirIo {
            env: &e,
            resources_path: Some("/res"),
            staged_dir: Some("/staged"),
            exists: &exists
        }),
        None
    );
    let none = HashMap::new();
    assert_eq!(
        resolve_whistle_dir(&WhistleDirIo {
            env: &none,
            resources_path: None,
            staged_dir: None,
            exists: &|_| true
        }),
        None
    );
}

#[test]
fn ts_whistle_assets_size_mismatch_refuses_first_naming_the_file_and_both_sizes_before_the_hash_is_consulted()
 {
    let s = spec();
    let v = verify_whistle_asset(&s, &[0u8; 3], s.sha256);
    let reason = v.expect_err("must refuse");
    assert!(reason.contains("needle.js"));
    assert!(reason.contains("got 3"));
    assert!(reason.contains("pinned 4"));
    assert!(!reason.contains("sha256"));
}

#[test]
fn ts_whistle_assets_hash_mismatch_names_the_file_and_the_first_12_hex_of_both_hashes() {
    let s = spec();
    let got = "cd".repeat(32);
    let reason = verify_whistle_asset(&s, &[0u8; 4], &got).expect_err("must refuse");
    assert!(reason.contains("needle.js"));
    assert!(reason.contains(&got[..12]));
    assert!(reason.contains(&s.sha256[..12]));
    assert!(!reason.contains(&got[..20]));
}

#[test]
fn ts_whistle_assets_right_size_and_hash_passes_the_hash_comparison_is_case_insensitive() {
    let s = spec();
    assert_eq!(verify_whistle_asset(&s, &[0u8; 4], s.sha256), Ok(()));
    assert_eq!(
        verify_whistle_asset(&s, &[0u8; 4], &s.sha256.to_uppercase()),
        Ok(())
    );
}

#[test]
fn char_whistle_assets_exact_reason_strings() {
    let s = spec();
    assert_eq!(
        verify_whistle_asset(&s, &[0u8; 5], "zz"),
        Err("needle.js: size mismatch (got 5 bytes, pinned 4)".to_string())
    );
    assert_eq!(
        verify_whistle_asset(&s, &[0u8; 4], "ABC"),
        Err("needle.js: sha256 mismatch (got abc, pinned abababababab)".to_string())
    );
}

#[test]
fn char_whistle_assets_join_path_normalizes_like_node() {
    assert_eq!(join_path("/res", "whistle"), "/res/whistle");
    assert_eq!(join_path("/res/", "whistle"), "/res/whistle");
    assert_eq!(join_path("res/./a/..", "whistle"), "res/whistle");
    assert_eq!(join_path("", "x"), "x");
}

#[test]
fn char_whistle_assets_resolver_probes_normalized_paths() {
    let seen = std::cell::RefCell::new(Vec::<String>::new());
    let exists = |p: &str| {
        seen.borrow_mut().push(p.to_string());
        false
    };
    let e = env(&[("LUCID_WHISTLE_DIR", "/e/")]);
    assert_eq!(
        resolve_whistle_dir(&WhistleDirIo {
            env: &e,
            resources_path: Some("/r/"),
            staged_dir: None,
            exists: &exists
        }),
        None
    );
    // every() stops at the first missing file per candidate
    assert_eq!(
        *seen.borrow(),
        vec![
            "/e/needle.js".to_string(),
            "/r/whistle/needle.js".to_string()
        ]
    );
}
