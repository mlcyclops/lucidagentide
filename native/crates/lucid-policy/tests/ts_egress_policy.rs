// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Port of `desktop/egress_policy.test.ts`, one test per TS test, then `char_` tests for the branches the TS does
//! not cover (whitelist grant, the layered decision, malformed policy, the store file, known gaps).

use lucid_policy::egress_policy::*;
use lucid_policy::managed_config::{ManagedEgressPolicy, PolicyList};
use lucid_policy::network_whitelist::{
    EgressPosture, EntryKind, NetZone, TrustScope, WhitelistContext, WhitelistEntry,
    WhitelistStore, empty_store, load_whitelist, upsert_entry,
};

use EgressVerdict::{Allow, Prompt};

fn hosts(list: &[&str]) -> Vec<String> {
    list.iter().map(|h| (*h).to_owned()).collect()
}

fn listed(list: &[&str]) -> PolicyList {
    PolicyList::Strings(hosts(list))
}

fn all_url(url: &str) -> EgressVerdict {
    egress_allow_all_verdict(url)
}

// ---- P-NETWL.5 allow-all classifier + posture clamp --------------------------------------------

#[test]
fn ts_egress_policy_lan_private_loopback_intranet_hosts_auto_allow() {
    for u in [
        "http://10.1.2.3",
        "http://192.168.0.5:8080",
        "http://172.16.9.9",
        "http://127.0.0.1",
        "http://localhost:3000",
        "http://printer.local",
        "http://build01",
    ] {
        assert_eq!(all_url(u), Allow, "{u}");
    }
    assert!(is_private_or_lan_host("10.0.0.1"));
    assert!(!is_private_or_lan_host("8.8.8.8"));
}

#[test]
fn ts_egress_policy_a_public_ip_literal_still_prompts() {
    assert_eq!(all_url("http://8.8.8.8"), Prompt);
    assert_eq!(all_url("https://1.1.1.1/x"), Prompt);
}

#[test]
fn ts_egress_policy_a_foreign_cctld_still_prompts_us_and_generic_domains_auto_allow() {
    for u in [
        "https://baidu.cn",
        "https://example.ru",
        "https://site.de",
        "https://shop.co.uk",
        "https://x.jp",
    ] {
        assert_eq!(all_url(u), Prompt, "{u}");
    }
    for u in [
        "https://github.com",
        "https://openai.com",
        "https://claude.ai",
        "https://vercel.app",
        "https://a.dev",
        "https://x.io",
        "https://y.co",
        "https://z.us",
    ] {
        assert_eq!(all_url(u), Allow, "{u}");
    }
    assert!(is_foreign_tld("news.bbc.co.uk"));
    assert!(!is_foreign_tld("github.com"));
    assert!(!is_foreign_tld("claude.ai"));
}

#[test]
fn ts_egress_policy_an_unparseable_target_prompts() {
    assert_eq!(all_url(""), Prompt);
    assert_eq!(all_url("   "), Prompt);
}

fn denies_danger() -> ManagedEgressPolicy {
    ManagedEgressPolicy {
        disable_danger_mode: true,
        ..ManagedEgressPolicy::default()
    }
}

fn denying(list: &[&str]) -> ManagedEgressPolicy {
    ManagedEgressPolicy {
        denied_hosts: listed(list),
        ..ManagedEgressPolicy::default()
    }
}

fn allowing(list: &[&str]) -> ManagedEgressPolicy {
    ManagedEgressPolicy {
        allowed_hosts: listed(list),
        ..ManagedEgressPolicy::default()
    }
}

const OPEN: EgressPosture = EgressPosture {
    allow_all: true,
    allow_web_search: true,
};
const CLOSED: EgressPosture = EgressPosture {
    allow_all: false,
    allow_web_search: true,
};

#[test]
fn ts_egress_policy_clampposture_a_managed_restrictive_policy_forces_allowall_off() {
    assert_eq!(clamp_posture(OPEN, None), OPEN);
    assert_eq!(clamp_posture(OPEN, Some(&denies_danger())), CLOSED);
    assert_eq!(
        clamp_posture(OPEN, Some(&allowing(&["corp.example.com"]))),
        CLOSED
    );
    assert_eq!(clamp_posture(OPEN, Some(&denying(&["evil.com"]))), OPEN);
}

// ---- isLocalFileTarget -------------------------------------------------------------------------

#[test]
fn ts_egress_policy_file_urls_are_local() {
    assert!(is_local_file_target("file:///C:/Users/n/game.html"));
    assert!(is_local_file_target("FILE://localhost/tmp/x.html"));
}

#[test]
fn ts_egress_policy_absolute_local_paths_are_local() {
    for t in [
        r"C:\Users\n\game.html",
        "C:/Users/n/game.html",
        r"\\server\share\x.html",
        "/home/n/game.html",
        "~/game.html",
    ] {
        assert!(is_local_file_target(t), "{t}");
    }
}

#[test]
fn ts_egress_policy_http_and_other_schemes_are_not_local() {
    for t in [
        "https://example.com/game.html",
        "http://localhost:3000/",
        "ftp://host/x",
    ] {
        assert!(!is_local_file_target(t), "{t}");
    }
}

#[test]
fn ts_egress_policy_ambiguous_targets_are_not_local() {
    for t in ["example.com/path", "game.html", "", "   "] {
        assert!(!is_local_file_target(t), "{t:?}");
    }
}

// ---- extractHost -------------------------------------------------------------------------------

#[test]
fn ts_egress_policy_extracthost_pulls_the_lowercased_hostname() {
    assert_eq!(
        extract_host("https://Example.com/path?q=1").as_deref(),
        Some("example.com")
    );
    assert_eq!(
        extract_host("http://sub.host.io:8080/x").as_deref(),
        Some("sub.host.io")
    );
}

#[test]
fn ts_egress_policy_extracthost_tolerates_a_scheme_less_or_bare_host() {
    assert_eq!(
        extract_host("example.com/a").as_deref(),
        Some("example.com")
    );
    assert_eq!(extract_host("EXAMPLE.COM").as_deref(), Some("example.com"));
}

#[test]
fn ts_egress_policy_extracthost_returns_none_for_junk() {
    assert_eq!(extract_host(""), None);
    assert_eq!(extract_host("   "), None);
}

// ---- egressVerdict -----------------------------------------------------------------------------

fn danger() -> EgressStore {
    EgressStore {
        danger_mode: true,
        ..EgressStore::default()
    }
}

fn allows(list: &[&str]) -> EgressStore {
    EgressStore {
        allow_hosts: hosts(list),
        ..EgressStore::default()
    }
}

#[test]
fn ts_egress_policy_unknown_host_prompts() {
    let empty = EgressStore::default();
    assert_eq!(egress_verdict(&empty, "https://evil.test/x"), Prompt);
}

#[test]
fn ts_egress_policy_an_allow_listed_host_is_auto_allowed() {
    let s = allows(&["docs.python.org"]);
    assert_eq!(
        egress_verdict(&s, "https://docs.python.org/3/library"),
        Allow
    );
    assert_eq!(egress_verdict(&s, "https://other.com"), Prompt);
}

#[test]
fn ts_egress_policy_danger_mode_allows_everything() {
    assert_eq!(egress_verdict(&danger(), "https://anything.test"), Allow);
}

#[test]
fn ts_egress_policy_except_hosts_pinned_to_always_ask() {
    let s = EgressStore {
        always_ask_hosts: hosts(&["bank.example"]),
        ..danger()
    };
    assert_eq!(egress_verdict(&s, "https://bank.example/login"), Prompt);
    assert_eq!(egress_verdict(&s, "https://elsewhere.test"), Allow);
}

#[test]
fn ts_egress_policy_an_unparseable_url_prompts() {
    assert_eq!(egress_verdict(&danger(), ""), Prompt);
}

// ---- applyEgressChoice -------------------------------------------------------------------------

#[test]
fn ts_egress_policy_allow_site_adds_the_host_and_clears_any_ask_pin() {
    let before = EgressStore {
        always_ask_hosts: hosts(&["a.com"]),
        ..EgressStore::default()
    };
    let s = apply_egress_choice(&before, "https://a.com/x", EgressChoice::AllowSite);
    assert_eq!(s.allow_hosts, ["a.com"]);
    assert_eq!(s.always_ask_hosts, [""; 0]);
    assert_eq!(before.always_ask_hosts, ["a.com"], "never mutates");
}

#[test]
fn ts_egress_policy_ask_site_pins_the_host_and_clears_any_allow() {
    let s = apply_egress_choice(
        &allows(&["a.com"]),
        "https://a.com/x",
        EgressChoice::AskSite,
    );
    assert_eq!(s.always_ask_hosts, ["a.com"]);
    assert_eq!(s.allow_hosts, [""; 0]);
    assert_eq!(egress_verdict(&s, "https://a.com"), Prompt);
}

#[test]
fn ts_egress_policy_danger_flips_global_allow_all() {
    let empty = EgressStore::default();
    assert!(apply_egress_choice(&empty, "https://a.com", EgressChoice::Danger).danger_mode);
}

#[test]
fn ts_egress_policy_allow_once_and_deny_persist_nothing() {
    let empty = EgressStore::default();
    for choice in [EgressChoice::AllowOnce, EgressChoice::Deny] {
        assert_eq!(apply_egress_choice(&empty, "https://a.com", choice), empty);
    }
}

#[test]
fn ts_egress_policy_a_full_round_trip_allow_site_then_the_same_host_auto_allows() {
    let s = apply_egress_choice(
        &EgressStore::default(),
        "https://grant.ed/path",
        EgressChoice::AllowSite,
    );
    assert_eq!(egress_verdict(&s, "https://grant.ed/other"), Allow);
}

// ---- clampEgress -------------------------------------------------------------------------------

#[test]
fn ts_egress_policy_no_managed_policy_the_store_is_returned_unchanged() {
    let s = EgressStore {
        allow_hosts: hosts(&["A.test"]),
        ..danger()
    };
    assert_eq!(clamp_egress(&s, None), s);
}

#[test]
fn ts_egress_policy_deniedhosts_can_never_be_auto_allowed() {
    let s = allows(&["bank.example", "ok.test"]);
    let c = clamp_egress(&s, Some(&denying(&["bank.example"])));
    assert_eq!(egress_verdict(&c, "https://bank.example/login"), Prompt);
    assert_eq!(egress_verdict(&c, "https://ok.test"), Allow);
}

#[test]
fn ts_egress_policy_a_denied_host_prompts_even_under_user_danger_mode() {
    let c = clamp_egress(&danger(), Some(&denying(&["bank.example"])));
    assert_eq!(egress_verdict(&c, "https://bank.example/x"), Prompt);
}

#[test]
fn ts_egress_policy_disabledangermode_forces_allow_all_off() {
    let c = clamp_egress(&danger(), Some(&denies_danger()));
    assert!(!c.danger_mode);
    assert_eq!(egress_verdict(&c, "https://anything.test"), Prompt);
}

#[test]
fn ts_egress_policy_a_restrictive_allowedhosts_list_intersects_and_kills_danger_mode() {
    let s = EgressStore {
        allow_hosts: hosts(&["in.test", "out.test"]),
        ..danger()
    };
    let c = clamp_egress(&s, Some(&allowing(&["in.test"])));
    assert_eq!(egress_verdict(&c, "https://in.test"), Allow);
    assert_eq!(egress_verdict(&c, "https://out.test"), Prompt);
    assert_eq!(egress_verdict(&c, "https://other.test"), Prompt);
    assert!(!c.danger_mode);
}

#[test]
fn ts_egress_policy_hosts_on_the_org_list_the_user_never_approved_still_prompt() {
    let c = clamp_egress(&EgressStore::default(), Some(&allowing(&["org.test"])));
    assert_eq!(egress_verdict(&c, "https://org.test"), Prompt);
}

// ---- whitelist grant and layered decision ------------------------------------------------------

fn whitelist(pattern: &str, scope: TrustScope, posture: EgressPosture) -> WhitelistStore {
    let entry = WhitelistEntry::new("e1", EntryKind::Domain, pattern, NetZone::External, scope);
    let mut store = upsert_entry(&empty_store(), &entry);
    store.posture = posture;
    store
}

fn decide(
    url: &str,
    managed: Option<&ManagedEgressPolicy>,
    wl: &WhitelistStore,
    store: &EgressStore,
) -> (EgressVerdict, EgressVia) {
    let d = decide_egress(url, &WhitelistContext::default(), managed, wl, store);
    (d.verdict, d.via)
}

#[test]
fn char_egress_policy_a_whitelist_entry_grants_under_the_managed_ceiling_only() {
    let wl = whitelist("api.corp.test", TrustScope::Always, CLOSED);
    let ctx = WhitelistContext::default();
    let url = "https://api.corp.test/v1";
    let grants = |m: Option<&ManagedEgressPolicy>| egress_whitelist_allows(Some(&wl), url, m, &ctx);
    assert!(grants(None));
    assert!(grants(Some(&allowing(&[" API.CORP.TEST "]))));
    assert!(!grants(Some(&allowing(&["other.test"]))));
    assert!(!grants(Some(&denying(&["api.corp.test"]))));
    assert!(!egress_whitelist_allows(None, url, None, &ctx));
    assert!(!egress_whitelist_allows(
        Some(&wl),
        "https://x.test",
        None,
        &ctx
    ));
    let loop_only = whitelist("api.corp.test", TrustScope::Loop, CLOSED);
    assert!(!egress_whitelist_allows(Some(&loop_only), url, None, &ctx));
}

#[test]
fn char_egress_policy_decision_layers_whitelist_then_allow_all_then_the_store() {
    let wl = whitelist("cdn.example.ru", TrustScope::Always, OPEN);
    let none = EgressStore::default();
    assert_eq!(
        decide("https://cdn.example.ru/x", None, &wl, &none),
        (Allow, EgressVia::Whitelist)
    );
    assert_eq!(
        decide("https://github.com", None, &wl, &none),
        (Allow, EgressVia::AllowAll)
    );
    assert_eq!(
        decide("https://other.ru", None, &wl, &none),
        (Prompt, EgressVia::Host)
    );
    assert_eq!(
        decide("https://other.ru", None, &wl, &allows(&["other.ru"])),
        (Allow, EgressVia::Host)
    );
    assert_eq!(
        decide("https://github.com", Some(&denies_danger()), &wl, &danger()),
        (Prompt, EgressVia::Host)
    );
    let d = decide_egress(
        "https://cdn.example.ru",
        &WhitelistContext::default(),
        None,
        &wl,
        &none,
    );
    assert_eq!(d.entry.map(|e| e.id).as_deref(), Some("e1"));
}

#[test]
fn char_egress_policy_a_malformed_host_list_prompts_on_every_path() {
    let wl = whitelist("api.corp.test", TrustScope::Always, OPEN);
    let store = EgressStore {
        allow_hosts: hosts(&["github.com"]),
        ..danger()
    };
    for bad in [
        ManagedEgressPolicy {
            denied_hosts: PolicyList::Malformed,
            ..ManagedEgressPolicy::default()
        },
        ManagedEgressPolicy {
            allowed_hosts: PolicyList::Malformed,
            ..ManagedEgressPolicy::default()
        },
    ] {
        for url in [
            "https://api.corp.test",
            "https://github.com",
            "http://10.0.0.1",
        ] {
            assert_eq!(
                decide(url, Some(&bad), &wl, &store),
                (Prompt, EgressVia::Host),
                "{url}"
            );
        }
        assert_eq!(clamp_posture(OPEN, Some(&bad)), CLOSED);
        assert_eq!(
            egress_verdict(&clamp_egress(&store, Some(&bad)), "https://github.com"),
            Prompt
        );
        assert!(egress_allow_all_managed(Some(&bad)));
    }
}

#[test]
fn char_egress_policy_allow_all_is_managed_by_a_disable_or_an_allow_list() {
    assert!(!egress_allow_all_managed(None));
    assert!(!egress_allow_all_managed(Some(&denying(&["x.test"]))));
    assert!(!egress_allow_all_managed(Some(&allowing(&[]))));
    assert!(egress_allow_all_managed(Some(&allowing(&["x.test"]))));
    // Blank entries grant nothing to the store clamp, yet still end allow-all.
    assert!(egress_allow_all_managed(Some(&allowing(&["", " "]))));
    assert!(egress_allow_all_managed(Some(&denies_danger())));
}

/// Gaps of the TS kept for parity (see `PORTING.md`): each of these auto-allows there too.
#[test]
fn char_egress_policy_known_ts_gaps_are_reproduced() {
    let wl = whitelist("unused.test", TrustScope::Always, OPEN);
    let none = EgressStore::default();
    let deny = denying(&["bank.example"]);
    let pinned = EgressStore {
        always_ask_hosts: hosts(&["pinned.example"]),
        ..EgressStore::default()
    };
    // Allow-all never consults the managed deny list or the user's ask pins.
    let via_all = (Allow, EgressVia::AllowAll);
    assert_eq!(
        decide("https://bank.example", Some(&deny), &wl, &none),
        via_all
    );
    assert_eq!(
        decide("https://pinned.example", None, &wl, &pinned),
        via_all
    );
    // A public IPv6 literal has no dot, so it counts as an intranet name; a trailing dot hides a ccTLD.
    assert_eq!(all_url("http://[2606:4700::1111]/"), Allow);
    assert_eq!(all_url("https://evil.ru./"), Allow);
    // The rest of items 3 and 4.
    let closed = whitelist("unused.test", TrustScope::Always, CLOSED);
    let via_store = (Allow, EgressVia::Host);
    assert_eq!(
        decide("https://bank.example./", Some(&deny), &closed, &danger()),
        via_store
    );
    let open_store = EgressStore {
        danger_mode: true,
        ..pinned
    };
    assert_eq!(
        decide("https://pinned.example./", None, &closed, &open_store),
        via_store
    );
    let dir = std::env::temp_dir().join(format!("lucid-egress-wl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("lucid-netwl.json");
    std::fs::write(&path, r#"{"posture":{"allowAll":false"#).expect("write");
    assert!(load_whitelist(&path).posture.allow_all);
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn char_egress_policy_the_store_file_round_trips_and_an_unusable_one_prompts() {
    let dir = std::env::temp_dir().join(format!("lucid-egress-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("lucid-egress.json");
    assert_eq!(load_egress(&path), EgressStore::default(), "absent");
    let store = EgressStore {
        allow_hosts: hosts(&["a.com"]),
        ..danger()
    };
    save_egress(&path, &store);
    assert_eq!(
        std::fs::read_to_string(&path).expect("saved"),
        "{\n  \"dangerMode\": true,\n  \"allowHosts\": [\n    \"a.com\"\n  ],\n  \"alwaysAskHosts\": []\n}"
    );
    assert_eq!(load_egress(&path), store);
    for bad in [
        "{ nope",
        "null",
        "[]",
        r#"{"dangerMode":true,"alwaysAskHosts":"bank.example"}"#,
        r#"{"dangerMode":true,"allowHosts":["a.com",7]}"#,
    ] {
        std::fs::write(&path, bad).expect("write");
        assert_eq!(load_egress(&path), EgressStore::default(), "{bad}");
    }
    std::fs::write(&path, r#"{"dangerMode":"yes"}"#).expect("write");
    assert!(load_egress(&path).danger_mode, "truthiness, as the TS");
    std::fs::remove_dir_all(&dir).expect("cleanup");
}
