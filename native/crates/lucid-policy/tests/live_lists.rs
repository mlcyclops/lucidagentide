// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! The functions that read and write the user's own files under the home folder. Single test in its own binary: it
//! edits the process environment.
#![cfg(unix)]

use std::fs;

use lucid_policy::egress_policy::{
    EgressChoice, RememberKind, network_list_problems, record_egress, unreadable_network_files,
};
use lucid_policy::network_whitelist::{default_whitelist_path, load_whitelist};
use lucid_policy::resolved::egress_decision_resolved;

#[test]
fn choices_and_list_problems_go_through_the_files_under_home() {
    let home = std::env::temp_dir().join(format!("lucid-live-{}", std::process::id()));
    let omp = home.join(".omp");
    fs::create_dir_all(&omp).expect("home");
    // SAFETY: the only test in this binary, so no other thread reads the environment.
    unsafe { std::env::set_var("HOME", &home) };
    for name in [
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
    ] {
        // SAFETY: as above, single-threaded test binary.
        unsafe { std::env::remove_var(name) };
    }

    record_egress(
        "https://localhost/",
        EgressChoice::AllowSite,
        Some(RememberKind::Loopback),
    )
    .expect("saved");
    let whitelist = default_whitelist_path().expect("path");
    assert!(whitelist.starts_with(&home));
    assert_eq!(
        load_whitelist(&whitelist).entries[0].loopback_address,
        Some(true)
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let ctx = lucid_policy::network_whitelist::WhitelistContext::default();
    let decision = runtime.block_on(egress_decision_resolved("https://localhost/", &ctx));
    assert_eq!(decision.verdict.as_str(), "allow", "{decision:?}");

    fs::write(
        omp.join("lucid-egress.json"),
        r#"{"alwaysAskHosts":["https://*.example.org"]}"#,
    )
    .expect("write");
    fs::write(
        &whitelist,
        r#"{"entries":[{"id":"a","pattern":"example.com","scope":"soon"}]}"#,
    )
    .expect("write");
    assert_eq!(
        network_list_problems(),
        [
            r#"The always-ask entry "https://*.example.org" cannot be read."#,
            r#"The whitelist entry "example.com" cannot be read, so it is not used."#,
        ]
    );
    assert_eq!(unreadable_network_files(), [omp.join("lucid-egress.json")]);
    fs::remove_dir_all(&home).expect("cleanup");
}
