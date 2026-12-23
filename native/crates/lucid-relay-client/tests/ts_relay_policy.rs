// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of the `authorizeRelayConnect` test of `desktop/managed_config.test.ts` (1 test), plus the refusals
//! around it.

use lucid_relay_client::relay_policy::{RelayPolicy, RelayUrl, authorize_relay_connect};

fn acme() -> RelayPolicy {
    RelayPolicy::allowlist(
        Some("Acme".into()),
        Some(vec!["relay.corp.internal:443".into(), "my.omp.sh".into()]),
    )
}

#[test]
fn unrestricted_unless_allowed_relays_is_set_then_whitelisted() {
    let ok = |url: &str, p: &RelayPolicy| authorize_relay_connect(url, p).is_ok();
    assert!(ok("wss://anything.example", &RelayPolicy::Open));
    let mc = acme();
    assert!(ok("wss://relay.corp.internal/r/abc", &mc));
    assert!(ok("wss://my.omp.sh/r/x", &mc));
    assert!(!ok("wss://evil.example/r/x", &mc));
    assert!(!ok("ws://relay.corp.internal:8790/r/x", &mc));
    assert!(!ok("not a url", &mc));
}

#[test]
fn refusals_name_the_organization_and_never_the_room() {
    let err =
        authorize_relay_connect("wss://evil.example/r/room-secret", &acme()).expect_err("refused");
    assert_eq!(
        err,
        "relay evil.example is not in the approved relay list (Acme)"
    );
    let err = authorize_relay_connect("wss://[", &acme()).expect_err("refused");
    assert_eq!(err, "malformed relay endpoint");
    let anonymous = RelayPolicy::allowlist(None, Some(vec!["a.example".into()]));
    let err = authorize_relay_connect("b.example:9", &anonymous).expect_err("refused");
    assert!(err.ends_with("(your organization)"), "{err}");
}

#[test]
fn an_unreadable_policy_refuses_everything_and_an_empty_list_restricts_nothing() {
    assert!(authorize_relay_connect("wss://relay.example/r/x", &RelayPolicy::Unreadable).is_err());
    assert!(RelayUrl::authorize("ws://127.0.0.1:1/r/x", &RelayPolicy::Unreadable).is_err());
    assert_eq!(
        RelayPolicy::allowlist(Some("Acme".into()), Some(vec![])),
        RelayPolicy::Open
    );
    assert_eq!(
        RelayPolicy::allowlist(Some("Acme".into()), None),
        RelayPolicy::Open
    );
}

#[test]
fn entries_match_host_and_optional_port() {
    let mc = RelayPolicy::allowlist(
        None,
        Some(vec![
            "[::1]:8790".into(),
            "FE80::1".into(),
            "10.0.0.5:80".into(),
            "bad.example:port".into(),
            "  ".into(),
        ]),
    );
    let ok = |url: &str| authorize_relay_connect(url, &mc).is_ok();
    assert!(ok("ws://[::1]:8790/r/x"));
    assert!(!ok("ws://[::1]:8791/r/x"));
    assert!(ok("wss://[fe80::1]/r/x"));
    assert!(ok("ws://10.0.0.5/r/x"), "ws default port 80");
    assert!(!ok("wss://10.0.0.5/r/x"), "wss default port 443");
    assert!(
        !ok("wss://bad.example/r/x"),
        "an unreadable port matches nothing"
    );
    assert!(ok("10.0.0.5:80"), "a bare host:port is read as ws");
}

#[test]
fn a_relay_url_dials_exactly_what_was_checked_and_never_prints_it() {
    let mc = acme();
    let url = RelayUrl::authorize("WSS://My.Omp.Sh/r/room9", &mc).expect("allowed");
    assert_eq!(url.as_str(), "wss://my.omp.sh/r/room9");
    assert!(!format!("{url:?}").contains("room9"));
    // The host a browser-grade parser reads is what is checked, whatever the spelling looks like.
    assert!(RelayUrl::authorize("wss://my.omp.sh@evil.example/r/x", &mc).is_err());
    assert!(RelayUrl::authorize("wss://evil.example\\@my.omp.sh/r/x", &mc).is_err());
    assert_eq!(
        RelayUrl::authorize("ws://Relay.Test/r/x", &RelayPolicy::Open)
            .expect("open")
            .as_str(),
        "ws://Relay.Test/r/x"
    );
}
