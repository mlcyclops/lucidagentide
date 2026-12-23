// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which relay a share may be hosted through: the shared cases of `desktop/collab/hosting_relay_cases.json`, the
//! address tests of `desktop/collab/hosting_relay_lifecycle.test.ts`, and the answers of the original over more
//! policies and addresses (`diff/hosting_relay.ts`).

use lucid_policy::json::Value as Config;
use lucid_relay_client::relay_policy::{
    ApprovedRelay, HostingPolicy, RelayTarget, authorize_relay_host, is_hosted_relay,
    is_relay_ws_url, token_transport_ok,
};
use serde_json::Value;

const CASES: &str = include_str!("fixtures/hosting_relay/hosting_relay_cases.json");
const SHAPE_CASES: &str = include_str!("fixtures/hosting_relay/policy_shape_cases.json");
const DIFFERENTIAL: &str = include_str!("fixtures/hosting_relay/hosting_differential.json");

fn json(text: &str) -> Value {
    serde_json::from_str(text).expect("fixture is JSON")
}

/// A `null` policy is an unmanaged device.
fn policy(config: &Value) -> HostingPolicy {
    if config.is_null() {
        HostingPolicy::unmanaged()
    } else {
        HostingPolicy::from_config(&Config::parse(&config.to_string()).expect("config"))
    }
}

fn acme() -> HostingPolicy {
    policy(&json(
        r#"{ "orgName": "Acme", "collab": { "allowedRelays": ["relay.corp.example"] } }"#,
    ))
}

fn listing(host: &str) -> HostingPolicy {
    policy(&serde_json::json!({ "orgName": "Acme", "collab": { "allowedRelays": [host] } }))
}

const OWN: &str = "ws://127.0.0.1:8790";

#[test]
fn the_shared_cases_hold() {
    let all = json(CASES);
    let cases = all["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 11);
    for case in cases {
        let ws_base = case["relay"]["wsBase"].as_str().expect("wsBase");
        let serving = (case["relay"]["source"] == "embedded").then_some(ws_base);
        let got = authorize_relay_host(ws_base, serving, &policy(&case["policy"]));
        assert_eq!(got.is_ok(), case["ok"] == true, "{case}");
        if let Some(reason) = case["reason"].as_str() {
            assert_eq!(got.as_ref().expect_err("refused"), reason, "{case}");
        }
        assert!(got.is_ok() || !got.expect_err("refused").is_empty());
    }
}

#[test]
fn the_policy_shape_cases_hold() {
    let all = json(SHAPE_CASES);
    let cases = all.as_array().expect("cases");
    assert_eq!(cases.len(), 17);
    for case in cases {
        let ws_base = case["relay"]["wsBase"].as_str().expect("wsBase");
        let serving = (case["relay"]["source"] == "embedded").then_some(ws_base);
        let policy = if case["damaged"] == true {
            HostingPolicy::unreadable()
        } else {
            policy(&case["policy"])
        };
        let got = authorize_relay_host(ws_base, serving, &policy);
        assert_eq!(got.is_ok(), case["ok"] == true, "{case}");
        if let Some(part) = case["reasonContains"].as_str() {
            assert!(got.expect_err("refused").contains(part), "{case}");
        }
    }
}

#[test]
fn the_original_and_the_port_agree() {
    let all = json(DIFFERENTIAL);
    let policies: Vec<HostingPolicy> = all["policies"]
        .as_array()
        .expect("policies")
        .iter()
        .map(policy)
        .collect();
    let index = |v: &Value| usize::try_from(v.as_u64().expect("index")).expect("small");
    let checks = all["check"].as_array().expect("check");
    assert_eq!(checks.len(), 795);
    for case in checks {
        let pair = &all["pairs"][index(&case["pair"])];
        let ws_base = pair[0].as_str().expect("wsBase");
        let got =
            authorize_relay_host(ws_base, pair[1].as_str(), &policies[index(&case["policy"])]);
        let about = format!("{case} {:.80}", pair[0]);
        assert_eq!(got.is_ok(), case["ok"] == true, "{about}");
        assert_eq!(got.err().as_deref(), case["reason"].as_str(), "{about}");
    }
    for case in all["address"].as_array().expect("address") {
        let url = case["url"].as_str().expect("url");
        assert_eq!(is_hosted_relay(url), case["hosted"] == true, "{url:.80}");
        assert_eq!(token_transport_ok(url), case["token"] == true, "{url:.80}");
        assert_eq!(is_relay_ws_url(url), case["ws"] == true, "{url:.80}");
    }
}

#[test]
fn only_the_relay_this_device_serves_now_is_its_own() {
    let ok = |url, serving| authorize_relay_host(url, serving, &acme()).is_ok();
    assert!(ok(OWN, Some(OWN)));
    assert_eq!(
        authorize_relay_host(OWN, None, &acme()).expect_err("it stopped serving"),
        "relay 127.0.0.1 is not in the approved relay list (Acme)"
    );
    assert!(!ok("ws://127.0.0.1:8791", Some(OWN)), "another port");
    assert!(ok("wss://relay.corp.example", None), "a listed relay");
}

#[test]
fn an_unreadable_or_damaged_policy_approves_nothing() {
    let unreadable = HostingPolicy::unreadable();
    assert!(unreadable.is_managed());
    assert!(authorize_relay_host(OWN, Some(OWN), &unreadable).is_err());
    assert!(authorize_relay_host("wss://relay.corp.example", None, &unreadable).is_err());
    for (config, part) in [
        (r#""text""#, "not a set of settings"),
        ("7", "not a set of settings"),
        ("null", "not a set of settings"),
        ("[]", "not a set of settings"),
        (r#"{ "collab": 7 }"#, "the collab setting"),
        (r#"{ "collab": [] }"#, "the collab setting"),
    ] {
        let policy = HostingPolicy::from_config(&Config::parse(config).expect("json"));
        assert!(policy.is_managed());
        for (url, serving) in [(OWN, Some(OWN)), ("wss://relay.corp.example", None)] {
            let why = authorize_relay_host(url, serving, &policy).expect_err("refused");
            assert!(why.contains(part), "{config}: {why}");
        }
    }
    let damaged = |collab: &str| {
        let text = format!(r#"{{ "orgName": "Acme", "collab": {collab} }}"#);
        HostingPolicy::from_config(&Config::parse(&text).expect("json"))
    };
    for list in [
        r#""relay.corp.example""#,
        r#"["relay.corp.example", 7]"#,
        "[null]",
        "{}",
        "true",
    ] {
        let policy = damaged(&format!(
            r#"{{ "allowedRelays": {list}, "allowedBinds": {list} }}"#
        ));
        let got = authorize_relay_host("wss://relay.corp.example", None, &policy);
        assert!(got.is_err(), "{list}");
        let own = "ws://relay.corp.example";
        assert!(
            authorize_relay_host(own, Some(own), &policy).is_err(),
            "{list}"
        );
        assert!(
            authorize_relay_host(OWN, Some(OWN), &policy).is_err(),
            "loopback: {list}"
        );
    }
    for value in [r#""false""#, "0", "[]"] {
        let policy = damaged(&format!(r#"{{ "allowServe": {value} }}"#));
        for (url, serving) in [(OWN, Some(OWN)), ("wss://relay.corp.example", None)] {
            assert_eq!(
                authorize_relay_host(url, serving, &policy).expect_err("refused"),
                "the allowServe setting of Acme's policy is not true or false, so sharing is turned off"
            );
        }
    }
    assert!(!HostingPolicy::unmanaged().is_managed());
    assert!(damaged("{}").is_managed());
}

#[test]
fn the_hosted_relay_is_recognised_by_its_host_name() {
    for (url, want) in [
        ("wss://relay.aiworkshopapps.com", true),
        ("wss://RELAY.aiworkshopapps.com:443/", true),
        ("ws://relay.aiworkshopapps.com:x@127.0.0.1:9000", false),
        ("wss://relay.aiworkshopapps.com.example.org", false),
        ("https://relay.aiworkshopapps.com", false),
        ("ws://relay.aiworkshopapps.com", false),
    ] {
        assert_eq!(is_hosted_relay(url), want, "{url}");
    }
}

#[test]
fn a_saved_relay_address_is_ws_or_wss() {
    for (url, want) in [
        ("wss://relay.corp.example", true),
        (OWN, true),
        ("relay.corp.example", false),
        ("https://relay.corp.example", false),
        ("", false),
    ] {
        assert_eq!(is_relay_ws_url(url), want, "{url}");
    }
}

#[test]
fn the_sign_in_token_travels_over_wss_or_plain_ws_to_this_machine() {
    let target = |url: &str| RelayTarget {
        ws_base: url.to_owned(),
        http_base: String::new(),
        label: String::new(),
        source: String::new(),
        pwa_base: None,
        gated: true,
    };
    for (url, want) in [
        ("wss://relay.corp.example", true),
        (OWN, true),
        ("ws://[::1]:8790", true),
        ("ws://localhost:8790", true),
        ("ws://relay.corp.example:8790", false),
        ("ws://10.0.0.5:8790", false),
    ] {
        assert_eq!(token_transport_ok(url), want, "{url}");
        let relay = ApprovedRelay::check(target(url), None, &HostingPolicy::unmanaged());
        assert_eq!(relay.expect("unmanaged").sends_token(), want, "{url}");
    }
    assert!(!token_transport_ok("not a url"));
    let bare = "a relay address is a scheme, a host and a port, without a user name, password, query or fragment";
    let scheme = "a relay address starts with ws:// or wss://";
    for (url, why) in [
        ("not a url", bare),
        ("relay.corp.example", bare),
        ("wss://user:secret@relay.corp.example", bare),
        ("wss://relay.corp.example/?a=b", bare),
        ("https://relay.corp.example", scheme),
        // Spelled in a way that two readers could take for two hosts.
        ("wss:\\\\relay.corp.example", scheme),
        ("wss:/relay.corp.example", scheme),
        ("w\tss://relay.corp.example", scheme),
    ] {
        let relay = ApprovedRelay::check(target(url), None, &HostingPolicy::unmanaged());
        assert_eq!(relay.expect_err("no socket dials it"), why, "{url}");
        assert!(ApprovedRelay::check(target(url), None, &listing("wss")).is_err());
    }
}
