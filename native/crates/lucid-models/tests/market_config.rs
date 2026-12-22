// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/market_config.test.ts` plus characterization tests (expected values taken from running the TS).
use std::collections::HashMap;

use lucid_models::market_config::*;

const FN_URL: &str = "https://us-central1-lucid-agent.cloudfunctions.net";
const SIGNIN_URL: &str = "https://lucid-agent.web.app/signin";
const API_KEY: &str = "AIzaSyC0YWHhH0BXGQawz7kZxLqUdBbfvGwubYE";

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn only(mode: MarketMode) -> MarketBootConfig {
    MarketBootConfig {
        mode: Some(mode),
        ..Default::default()
    }
}

fn firebase(functions: &str, sign_in: &str, key: &str) -> MarketBootConfig {
    MarketBootConfig {
        mode: Some(MarketMode::Firebase),
        functions_base_url: Some(functions.to_string()),
        sign_in_url: Some(sign_in.to_string()),
        firebase_api_key: Some(key.to_string()),
    }
}

#[test]
fn ts_market_config_default_firebase_mode_at_the_official_lucid_agent_endpoints() {
    let c = market_boot_config(&env(&[]));
    assert_eq!(c.mode, Some(MarketMode::Firebase));
    assert_eq!(c.functions_base_url.as_deref(), Some(FN_URL));
    assert_eq!(c.sign_in_url.as_deref(), Some(SIGNIN_URL));
    // /^AIza[0-9A-Za-z_-]{35}$/
    let key = c.firebase_api_key.expect("api key");
    assert!(key.starts_with("AIza"), "{key}");
    assert_eq!(key.len(), 39, "{key}");
    assert!(
        key.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
        "{key}"
    );
    assert_eq!(
        market_boot_config(&env(&[("LUCID_FIREBASE_API_KEY", "AIzaOther")]))
            .firebase_api_key
            .as_deref(),
        Some("AIzaOther")
    );
}

#[test]
fn ts_market_config_lucid_market_mode_off_disabled_storefront_hint_fallback() {
    assert_eq!(
        market_boot_config(&env(&[("LUCID_MARKET_MODE", "off")])),
        only(MarketMode::Off)
    );
    assert_eq!(
        market_boot_config(&env(&[("LUCID_MARKET_MODE", "OFF")])),
        only(MarketMode::Off)
    );
}

#[test]
fn ts_market_config_lucid_market_mode_stub_the_local_dev_stub() {
    assert_eq!(
        market_boot_config(&env(&[("LUCID_MARKET_MODE", "stub")])),
        only(MarketMode::Stub)
    );
}

#[test]
fn ts_market_config_url_overrides_win_with_a_trailing_slash_trimmed_off_the() {
    let c = market_boot_config(&env(&[
        ("LUCID_MARKET_FUNCTIONS_URL", "https://fn.example.com/"),
        ("LUCID_MARKET_SIGNIN_URL", "https://s.example.com/signin"),
    ]));
    assert_eq!(
        c.functions_base_url.as_deref(),
        Some("https://fn.example.com")
    );
    assert_eq!(
        c.sign_in_url.as_deref(),
        Some("https://s.example.com/signin")
    );
}

#[test]
fn characterization_default_config_is_exact() {
    assert_eq!(
        market_boot_config(&env(&[])),
        firebase(FN_URL, SIGNIN_URL, API_KEY)
    );
}

#[test]
fn characterization_mode_is_trimmed_with_js_trim_semantics() {
    // JS String.prototype.trim strips U+FEFF, NBSP, U+3000, U+2028/2029 (all trimmed here) but NOT U+0085 (NEL) or
    // U+200B; Rust str::trim differs on U+FEFF and U+0085.
    for m in [" Off\t\n", "\u{a0}off\u{3000}", "\u{feff}off"] {
        assert_eq!(
            market_boot_config(&env(&[("LUCID_MARKET_MODE", m)])),
            only(MarketMode::Off),
            "{m:?}"
        );
    }
    assert_eq!(
        market_boot_config(&env(&[("LUCID_MARKET_MODE", "\u{2028}stub\u{2029}")])),
        only(MarketMode::Stub)
    );
    assert_eq!(
        market_boot_config(&env(&[("LUCID_MARKET_MODE", "  STUB  ")])),
        only(MarketMode::Stub)
    );
    for m in [
        "\u{85}off",
        "\u{200b}off",
        "o ff",
        "disabled",
        "firebase",
        "",
        "\u{ff2f}\u{ff26}\u{ff26}",
    ] {
        assert_eq!(
            market_boot_config(&env(&[("LUCID_MARKET_MODE", m)])),
            firebase(FN_URL, SIGNIN_URL, API_KEY),
            "{m:?}"
        );
    }
}

#[test]
fn characterization_off_and_stub_ignore_url_overrides() {
    let e = env(&[
        ("LUCID_MARKET_MODE", "off"),
        ("LUCID_MARKET_FUNCTIONS_URL", "https://fn.example.com"),
    ]);
    assert_eq!(market_boot_config(&e), only(MarketMode::Off));
}

#[test]
fn characterization_functions_url_strips_every_trailing_slash_and_nothing_else() {
    let cases = [
        ("https://fn.example.com///", "https://fn.example.com"),
        ("/", ""),
        ("///", ""),
        ("https://fn.example.com/ ", "https://fn.example.com/ "),
        ("https://fn.example.com\\", "https://fn.example.com\\"),
        (
            "https://fn.example.com/a//b/",
            "https://fn.example.com/a//b",
        ),
        ("https://dé.example/ünï/🦀/", "https://dé.example/ünï/🦀"),
        ("", FN_URL),
    ];
    for (input, want) in cases {
        let c = market_boot_config(&env(&[("LUCID_MARKET_FUNCTIONS_URL", input)]));
        assert_eq!(c.functions_base_url.as_deref(), Some(want), "{input:?}");
    }
}

#[test]
fn characterization_empty_overrides_fall_back_but_whitespace_is_kept() {
    let c = market_boot_config(&env(&[
        ("LUCID_MARKET_SIGNIN_URL", ""),
        ("LUCID_FIREBASE_API_KEY", ""),
    ]));
    assert_eq!(c, firebase(FN_URL, SIGNIN_URL, API_KEY));
    let c = market_boot_config(&env(&[("LUCID_FIREBASE_API_KEY", " ")]));
    assert_eq!(c.firebase_api_key.as_deref(), Some(" "));
    let c = market_boot_config(&env(&[(
        "LUCID_MARKET_SIGNIN_URL",
        "https://s.example.com/signin/",
    )]));
    assert_eq!(
        c.sign_in_url.as_deref(),
        Some("https://s.example.com/signin/")
    );
}

#[test]
fn characterization_env_keys_are_case_sensitive() {
    let c = market_boot_config(&env(&[("lucid_market_mode", "off"), ("OTHER", "x")]));
    assert_eq!(c, firebase(FN_URL, SIGNIN_URL, API_KEY));
}
