// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_base::version::APP_VERSION;

#[test]
fn diff_version() {
    let fx = super::common::fixture();
    let cases = fx["version"].as_array().expect("version cases");
    assert_eq!(cases.len(), 1);
    assert_eq!(cases[0]["fn"], "APP_VERSION");
    assert_eq!(cases[0]["output"].as_str(), Some(APP_VERSION));
}
