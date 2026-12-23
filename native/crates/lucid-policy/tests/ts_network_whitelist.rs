// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Port of `desktop/network_whitelist.test.ts`.

use lucid_policy::json::Value;
use lucid_policy::network_whitelist::*;

fn entry(id: &str, pattern: &str) -> WhitelistEntry {
    WhitelistEntry {
        id: id.to_string(),
        kind: EntryKind::Domain,
        pattern: pattern.to_string(),
        zone: NetZone::External,
        scope: TrustScope::Always,
        project: None,
        call_budget: None,
        auth: None,
        added_at: None,
        local_address: None,
        loopback_address: None,
        no_lookup: None,
    }
}

fn store(es: Vec<WhitelistEntry>) -> WhitelistStore {
    WhitelistStore {
        version: 1,
        entries: es,
        posture: DEFAULT_POSTURE,
        unreadable: false,
        dropped: Vec::new(),
    }
}

fn ctx(project: Option<&str>, lp: Option<bool>) -> WhitelistContext {
    WhitelistContext {
        project: project.map(String::from),
        r#loop: lp,
    }
}

fn none_ctx() -> WhitelistContext {
    ctx(None, None)
}

fn v(s: &str) -> Value {
    Value::parse(s).expect("valid test json")
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "test builder mirrors the TS fixture fields positionally"
)]
fn posture(all: bool, web: bool) -> EgressPosture {
    EgressPosture {
        allow_all: all,
        allow_web_search: web,
    }
}

#[test]
fn ts_network_whitelist_missing_partial_non_bool_posture_defaults_to_both_on_pre_checked() {
    assert_eq!(sanitize_posture(&Value::Null), posture(true, true));
    assert_eq!(
        sanitize_posture(&v(r#"{"allowAll":false}"#)),
        posture(false, true)
    );
    assert_eq!(
        sanitize_posture(&v(r#"{"allowWebSearch":false,"junk":1}"#)),
        posture(true, false)
    );
    assert_eq!(
        sanitize_posture(&v(r#"{"allowAll":"yes"}"#)),
        posture(true, true)
    );
}

#[test]
fn ts_network_whitelist_a_posture_less_store_loads_with_the_permissive_default_upgrade_path() {
    assert_eq!(
        sanitize_store(&v(r#"{"entries":[]}"#)).posture,
        posture(true, true)
    );
}

#[test]
fn ts_network_whitelist_setposture_patches_preserves_entries() {
    let s = upsert_entry(&empty_store(), &entry("1", "x.com"));
    let s = set_posture(
        &s,
        &PartialEgressPosture {
            allow_all: Some(false),
            allow_web_search: None,
        },
    );
    assert_eq!(s.posture, posture(false, true));
    assert_eq!(s.entries.len(), 1);
}

#[test]
fn ts_network_whitelist_pulls_the_host_from_a_url_a_bare_host_and_a_scheme_less_url_strips_port_case()
 {
    assert_eq!(
        normalize_host("https://API.Example.com:8443/x?y=1").as_deref(),
        Some("api.example.com")
    );
    assert_eq!(
        normalize_host("example.com/path").as_deref(),
        Some("example.com")
    );
    assert_eq!(
        normalize_host("HTTP://10.0.0.5").as_deref(),
        Some("10.0.0.5")
    );
    assert_eq!(normalize_host("bing.com").as_deref(), Some("bing.com"));
}

#[test]
fn ts_network_whitelist_empty_junk_null() {
    assert_eq!(normalize_host(""), None);
    assert_eq!(normalize_host("   "), None);
}

#[test]
fn ts_network_whitelist_exact_match_only_itself() {
    assert!(match_domain("api.example.com", "api.example.com"));
    assert!(!match_domain("api.example.com", "www.example.com"));
    assert!(!match_domain("api.example.com", "example.com"));
}

#[test]
fn ts_network_whitelist_wildcard_matches_the_base_and_any_subdomain() {
    assert!(match_domain("*.example.com", "example.com"));
    assert!(match_domain("*.example.com", "api.example.com"));
    assert!(match_domain("*.example.com", "a.b.example.com"));
    assert!(!match_domain("*.example.com", "notexample.com"));
    assert!(!match_domain("*.example.com", "example.com.evil.com"));
}

#[test]
fn ts_network_whitelist_tld_level_wildcard_com_matches_any_com_host_but_not_a_look_alike() {
    assert!(match_domain("*.com", "bing.com"));
    assert!(match_domain("*.com", "a.bing.com"));
    assert!(!match_domain("*.com", "bing.net"));
    assert!(!match_domain("*.com", "notcom"));
}

#[test]
fn ts_network_whitelist_case_insensitive_leading_dot_tolerated_empty_guards() {
    assert!(match_domain("Example.COM", "example.com"));
    assert!(match_domain(".example.com", "example.com"));
    assert!(!match_domain("", "example.com"));
    assert!(!match_domain("*.", "x.com"));
}

#[test]
fn ts_network_whitelist_valid_invalid_dotted_quads() {
    assert_eq!(ipv4_to_int("0.0.0.0"), Some(0));
    assert_eq!(ipv4_to_int("255.255.255.255"), Some(4_294_967_295));
    assert_eq!(ipv4_to_int("10.0.0.5"), Some(167_772_165));
    assert_eq!(ipv4_to_int("256.0.0.1"), None);
    assert_eq!(ipv4_to_int("10.0.0"), None);
    assert_eq!(ipv4_to_int("example.com"), None);
    assert!(is_ipv4("192.168.1.1"));
    assert!(!is_ipv4("nope"));
}

#[test]
fn ts_network_whitelist_single_ip_match() {
    assert!(match_ip("10.0.0.5", "10.0.0.5"));
    assert!(!match_ip("10.0.0.5", "10.0.0.6"));
}

#[test]
fn ts_network_whitelist_cidr_membership() {
    assert!(match_ip("10.0.0.0/8", "10.255.3.9"));
    assert!(!match_ip("10.0.0.0/8", "11.0.0.1"));
    assert!(match_ip("192.168.1.0/24", "192.168.1.200"));
    assert!(!match_ip("192.168.1.0/24", "192.168.2.1"));
    assert!(match_ip("0.0.0.0/0", "8.8.8.8"));
}

#[test]
fn ts_network_whitelist_malformed_cidr_non_ip_host_false_fail_closed() {
    assert!(!match_ip("10.0.0.0/33", "10.0.0.1"));
    assert!(!match_ip("10.0.0.0/x", "10.0.0.1"));
    assert!(!match_ip("10.0.0.0/8", "example.com"));
}

#[test]
fn ts_network_whitelist_an_always_scoped_domain_wildcard_grants_an_otherwise_unknown_host_in_any_context()
 {
    let s = store(vec![entry("1", "*.example.com")]);
    assert_eq!(
        whitelist_match(Some(&s), "https://api.example.com/x", &none_ctx())
            .map(|e| e.id.clone())
            .as_deref(),
        Some("1")
    );
    assert_eq!(
        whitelist_verdict(Some(&s), "https://api.example.com/x", &none_ctx()),
        WhitelistVerdict::Allow
    );
    assert_eq!(
        whitelist_verdict(
            Some(&s),
            "https://api.example.com/x",
            &ctx(Some("/anything"), Some(true))
        ),
        WhitelistVerdict::Allow
    );
}

#[test]
fn ts_network_whitelist_an_always_scoped_ip_cidr_grants_a_literal_ip_host() {
    let mut e = entry("ip", "10.0.0.0/8");
    e.kind = EntryKind::Ip;
    e.zone = NetZone::Internal;
    let s = store(vec![e]);
    assert_eq!(
        whitelist_verdict(Some(&s), "http://10.1.2.3:9000", &none_ctx()),
        WhitelistVerdict::Allow
    );
    assert_eq!(
        whitelist_verdict(Some(&s), "http://11.1.2.3", &none_ctx()),
        WhitelistVerdict::None
    );
}

#[test]
fn ts_network_whitelist_a_project_scoped_entry_grants_only_within_its_own_workspace_path_normalized()
 {
    let mut e = entry("p", "*.example.com");
    e.scope = TrustScope::Project;
    e.project = Some("C:/work/app".into());
    let s = store(vec![e]);
    let u = "https://api.example.com";
    assert_eq!(
        whitelist_verdict(Some(&s), u, &ctx(Some("C:/work/app"), None)),
        WhitelistVerdict::Allow
    );
    assert_eq!(
        whitelist_verdict(Some(&s), u, &ctx(Some("C:/WORK/app/"), None)),
        WhitelistVerdict::Allow
    );
    assert_eq!(
        whitelist_verdict(Some(&s), u, &ctx(Some("C:/work/other"), None)),
        WhitelistVerdict::None
    );
    assert_eq!(
        whitelist_verdict(Some(&s), u, &none_ctx()),
        WhitelistVerdict::None
    );
}

#[test]
fn ts_network_whitelist_a_loop_scoped_entry_grants_only_inside_a_goal_loop() {
    let mut e = entry("l", "*.example.com");
    e.scope = TrustScope::Loop;
    let s = store(vec![e]);
    let u = "https://api.example.com";
    assert_eq!(
        whitelist_verdict(Some(&s), u, &ctx(None, Some(true))),
        WhitelistVerdict::Allow
    );
    assert_eq!(
        whitelist_verdict(Some(&s), u, &ctx(None, Some(false))),
        WhitelistVerdict::None
    );
    assert_eq!(
        whitelist_verdict(Some(&s), u, &none_ctx()),
        WhitelistVerdict::None
    );
}

#[test]
fn ts_network_whitelist_no_match_empty_store_null_store_none_fail_closed() {
    let s = store(vec![entry("1", "example.com")]);
    assert_eq!(
        whitelist_verdict(Some(&s), "https://other.com", &none_ctx()),
        WhitelistVerdict::None
    );
    assert_eq!(
        whitelist_verdict(Some(&empty_store()), "https://example.com", &none_ctx()),
        WhitelistVerdict::None
    );
    assert_eq!(
        whitelist_verdict(None, "https://example.com", &none_ctx()),
        WhitelistVerdict::None
    );
}

#[test]
fn ts_network_whitelist_a_malformed_entry_is_skipped_never_granted() {
    // TS: entry with no pattern. Rust: pattern is a String, the literal equivalent is an empty pattern.
    let bad = entry("x", "");
    let s = store(vec![bad.clone(), entry("ok", "example.com")]);
    assert_eq!(
        whitelist_verdict(Some(&s), "https://example.com", &none_ctx()),
        WhitelistVerdict::Allow
    );
    assert_eq!(
        whitelist_verdict(Some(&store(vec![bad])), "https://example.com", &none_ctx()),
        WhitelistVerdict::None
    );
}

#[test]
fn ts_network_whitelist_null_undefined_budget_is_unlimited_otherwise_used_budget() {
    assert!(within_call_budget(0.0, None));
    assert!(within_call_budget(999.0, None));
    assert!(within_call_budget(0.0, Some(3.0)));
    assert!(within_call_budget(2.0, Some(3.0)));
    assert!(!within_call_budget(3.0, Some(3.0)));
    assert!(!within_call_budget(4.0, Some(3.0)));
    assert!(!within_call_budget(0.0, Some(0.0)));
}

#[test]
fn ts_network_whitelist_normproject_trims_trailing_separators_lowercases() {
    assert_eq!(norm_project("C:/Work/App/"), "c:/work/app");
    assert_eq!(norm_project("C:\\Work\\App\\"), "c:\\work\\app");
    assert_eq!(norm_project("  /home/x  "), "/home/x");
}

#[test]
fn ts_network_whitelist_sanitize_drops_entries_missing_id_or_pattern_and_normalizes_enums() {
    let s = sanitize_store(&v(
        r#"{"entries":[{"id":"a","pattern":"example.com","kind":"weird","zone":"nope"},{"id":"c","pattern":"example.org","scope":"bogus"},{"pattern":"no-id.com"},{"id":"b"},"junk"]}"#,
    ));
    assert_eq!(s.version, 1);
    assert_eq!(s.entries.len(), 1);
    assert_eq!(
        s.dropped,
        ["example.org", "no-id.com", "(no name)", "(no name)"]
    );
    let e = &s.entries[0];
    assert_eq!(e.id, "a");
    assert_eq!(e.kind, EntryKind::Domain);
    assert_eq!(e.zone, NetZone::External);
    assert_eq!(e.scope, TrustScope::Always);
}

#[test]
fn ts_network_whitelist_sanitize_keeps_a_valid_auth_ref_but_drops_a_secret_less_bad_kind_one() {
    let s = sanitize_store(&v(
        r#"{"entries":[{"id":"a","pattern":"x.com","auth":{"kind":"jwt","vaultRef":"cred_1","username":"u"}},{"id":"b","pattern":"y.com","auth":{"kind":"jwt"}},{"id":"c","pattern":"z.com","auth":{"kind":"nope","vaultRef":"r"}}]}"#,
    ));
    let by = |id: &str| s.entries.iter().find(|e| e.id == id).unwrap();
    let a = by("a").auth.as_ref().unwrap();
    assert_eq!(a.kind, AuthKind::Jwt);
    assert_eq!(a.vault_ref, "cred_1");
    assert_eq!(a.username.as_deref(), Some("u"));
    assert!(by("b").auth.is_none());
    assert!(by("c").auth.is_none());
}

#[test]
fn ts_network_whitelist_sanitize_never_stores_a_raw_secret_field_even_if_present_in_input() {
    let s = sanitize_store(&v(
        r#"{"entries":[{"id":"a","pattern":"x.com","auth":{"kind":"jwt","vaultRef":"r","secret":"TOPSECRET"}}]}"#,
    ));
    assert!(!format!("{s:?}").contains("TOPSECRET"));
}

#[test]
fn ts_network_whitelist_upsert_replaces_by_id_remove_deletes_by_id_both_pure() {
    let s = empty_store();
    let s = upsert_entry(&s, &entry("1", "a.com"));
    let s = upsert_entry(&s, &entry("1", "b.com"));
    assert_eq!(s.entries.len(), 1);
    assert_eq!(s.entries[0].pattern, "b.com");
    let s = upsert_entry(&s, &entry("2", "c.com"));
    assert_eq!(s.entries.len(), 2);
    let s = remove_entry(&s, "1");
    assert_eq!(
        s.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
        vec!["2"]
    );
}
