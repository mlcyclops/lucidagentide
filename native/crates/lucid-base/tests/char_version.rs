// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Characterization of desktop/version.ts, which has no TS tests. Its only export is the
//! `APP_VERSION` constant (the rest of the file is a release-notes comment).
#![expect(
    clippy::assert_is_empty,
    reason = "the TS asserts emptiness directly (toEqual([]) / toBe(0)); kept 1:1 in the port test"
)]

use lucid_base::version::APP_VERSION;

#[test]
fn char_version_app_version_is_the_ts_value() {
    let ts = include_str!("../../../../desktop/version.ts");
    let line = format!("export const APP_VERSION = \"{APP_VERSION}\";");
    assert!(
        ts.contains(&line),
        "desktop/version.ts has another version than {APP_VERSION}"
    );
}

#[test]
fn char_version_app_version_is_semver_core_plus_optional_prerelease() {
    let (core, pre) = match APP_VERSION.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (APP_VERSION, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    assert_eq!(parts.len(), 3, "{APP_VERSION}");
    for p in parts {
        assert!(
            !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()),
            "{APP_VERSION}"
        );
    }
    if let Some(pre) = pre {
        assert!(!pre.is_empty());
        assert!(
            pre.split('.')
                .all(|id| !id.is_empty()
                    && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        );
    }
}

#[test]
fn char_version_app_version_has_no_surrounding_whitespace_or_v_prefix() {
    assert_eq!(APP_VERSION.trim(), APP_VERSION);
    assert!(!APP_VERSION.starts_with('v'));
}
