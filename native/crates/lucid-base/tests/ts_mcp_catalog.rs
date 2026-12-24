// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/mcp_catalog.test.ts`.

use std::collections::HashSet;

use lucid_base::mcp_catalog::{
    MCP_OAUTH_HINT, McpCatalogAuth, McpCatalogCategory, McpCatalogEntry, McpCatalogSource,
    McpTransport, catalog_entry_is_official, community_catalog, configured_for,
    normalize_org_catalog,
};
use serde_json::{Value, json};
use url::Url;

fn base() -> McpCatalogEntry {
    McpCatalogEntry {
        id: "github".to_owned(),
        name: "GitHub".to_owned(),
        vendor: "GitHub, Inc.".to_owned(),
        category: McpCatalogCategory::Developer,
        url: "https://api.github.com/mcp".to_owned(),
        transport: McpTransport::Http,
        auth: McpCatalogAuth::Token,
        docs_url: "https://docs.github.com/mcp".to_owned(),
        official_domains: vec!["github.com".to_owned()],
        verified_on: "2026-11-20".to_owned(),
        note: None,
        source: McpCatalogSource::Community,
    }
}

fn with_url(e: &McpCatalogEntry, url: &str) -> McpCatalogEntry {
    McpCatalogEntry {
        url: url.to_owned(),
        ..e.clone()
    }
}

fn with_docs(e: &McpCatalogEntry, docs: &str) -> McpCatalogEntry {
    McpCatalogEntry {
        docs_url: docs.to_owned(),
        ..e.clone()
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "call sites build the value inline"
)]
fn org(v: Value) -> Vec<McpCatalogEntry> {
    normalize_org_catalog(&v)
}

fn iso_date(s: &str) -> bool {
    s.len() == 10
        && s.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

#[test]
fn ts_mcp_catalog_every_entry_is_official_https_on_a_known_category_with_an_official_docs_page() {
    assert_ne!(community_catalog().len(), 0);
    for e in community_catalog() {
        assert!(catalog_entry_is_official(e), "{}", e.id);
        assert_eq!(Url::parse(&e.url).unwrap().scheme(), "https");
        let docs = Url::parse(&e.docs_url).unwrap();
        assert_eq!(docs.scheme(), "https");
        let host = docs.host_str().unwrap();
        assert!(
            e.official_domains
                .iter()
                .any(|d| host == d || host.ends_with(&format!(".{d}"))),
            "{}",
            e.id
        );
        assert_eq!(
            McpCatalogCategory::parse(e.category.as_str()),
            Some(e.category)
        );
        assert_eq!(e.source, McpCatalogSource::Community);
        assert!(iso_date(&e.verified_on));
    }
}

#[test]
fn ts_mcp_catalog_ids_are_unique_slugs() {
    let ids: Vec<&str> = community_catalog().iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
    for id in ids {
        assert!(
            id.split('-').all(|part| !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())),
            "{id}"
        );
    }
}

#[test]
fn ts_mcp_catalog_no_em_dash_in_any_catalog_text_or_the_oauth_hint() {
    let mut text = MCP_OAUTH_HINT.to_owned();
    for e in community_catalog() {
        for s in [
            &e.id,
            &e.name,
            &e.vendor,
            &e.url,
            &e.docs_url,
            &e.verified_on,
        ] {
            text.push_str(s);
        }
        text.extend(e.official_domains.iter().map(String::as_str));
        text.push_str(e.note.as_deref().unwrap_or_default());
    }
    for c in McpCatalogCategory::ALL {
        text.push_str(c.label());
    }
    assert!(!text.contains('\u{2014}'));
}

#[test]
fn ts_mcp_catalog_the_oauth_hint_names_the_omp_slash_command() {
    assert!(MCP_OAUTH_HINT.contains("/mcp reauth"));
}

fn email() -> Vec<&'static McpCatalogEntry> {
    community_catalog()
        .iter()
        .filter(|e| e.category == McpCatalogCategory::Email)
        .collect()
}

fn email_entry(id: &str) -> McpCatalogEntry {
    email()
        .into_iter()
        .find(|e| e.id == id)
        .expect("email entry")
        .clone()
}

#[test]
fn ts_mcp_catalog_has_its_own_label_and_lists_the_verified_vendor_servers() {
    assert_eq!(McpCatalogCategory::Email.label(), "Email and calendar");
    let mut ids: Vec<&str> = email().iter().map(|e| e.id.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(
        ids,
        [
            "cal-com",
            "calendly",
            "fastmail",
            "gmail",
            "google-calendar",
            "microsoft-365",
            "nylas",
            "superhuman-mail"
        ]
    );
}

#[test]
fn ts_mcp_catalog_every_endpoint_sits_on_the_vendor_s_own_domain() {
    for (id, host) in [
        ("gmail", "gmailmcp.googleapis.com"),
        ("google-calendar", "calendarmcp.googleapis.com"),
        ("microsoft-365", "workiq.svc.cloud.microsoft"),
        ("fastmail", "api.fastmail.com"),
        ("superhuman-mail", "mcp.mail.superhuman.com"),
        ("nylas", "mcp.us.nylas.com"),
        ("calendly", "mcp.calendly.com"),
        ("cal-com", "mcp.cal.com"),
    ] {
        let url = Url::parse(&email_entry(id).url).unwrap();
        assert_eq!(url.host_str(), Some(host), "{id}");
    }
    for e in email() {
        assert!(catalog_entry_is_official(e), "{}", e.id);
    }
}

#[test]
fn ts_mcp_catalog_look_alikes_of_the_email_vendors_are_rejected() {
    let gmail = email_entry("gmail");
    let ms = email_entry("microsoft-365");
    let fm = email_entry("fastmail");
    for e in [
        with_url(&gmail, "https://gmailmcp.googleapis.com.evil.io/mcp/v1"),
        with_url(&gmail, "https://gmail-mcp.com/mcp"),
        with_url(&ms, "https://workiq.svc.cloud.microsoft.evil.io/mcp"),
        with_url(&ms, "https://workiq.svc.evilcloud.microsoft/mcp"),
        with_docs(&fm, "https://fastmail-help.com/mcp"),
    ] {
        assert!(!catalog_entry_is_official(&e), "{} {}", e.url, e.docs_url);
    }
}

#[test]
fn ts_mcp_catalog_the_base_entry_passes_subdomains_of_an_official_domain() {
    assert!(catalog_entry_is_official(&base()));
}

fn assert_url_rejected(url: &str) {
    assert!(!catalog_entry_is_official(&with_url(&base(), url)), "{url}");
}

#[test]
fn ts_mcp_catalog_a_different_registrable_domain_that_only_contains_the_brand() {
    assert_url_rejected("https://github-mcp.com/mcp");
    assert_url_rejected("https://mygithub.com/mcp");
}

#[test]
fn ts_mcp_catalog_the_official_domain_used_as_a_subdomain_of_another_domain() {
    assert_url_rejected("https://mcp.github.com.evil.io/mcp");
    let docs = with_docs(&base(), "https://docs.github.com.evil.io/mcp");
    assert!(!catalog_entry_is_official(&docs));
}

#[test]
fn ts_mcp_catalog_http_scheme_credentials_in_the_url_garbage() {
    assert_url_rejected("http://api.github.com/mcp");
    let docs = with_docs(&base(), "http://docs.github.com/mcp");
    assert!(!catalog_entry_is_official(&docs));
    assert_url_rejected("https://github.com@evil.io/mcp");
    assert_url_rejected("https://user:pw@api.github.com/mcp");
    assert_url_rejected("not a url");
}

#[test]
fn ts_mcp_catalog_punycode_and_homoglyph_hosts_are_not_the_official_domain() {
    assert_url_rejected("https://xn--gthub-n4a.com/mcp");
    assert_url_rejected("https://mcp.xn--gthub-n4a.com/mcp");
    assert_url_rejected("https://g\u{456}thub.com/mcp");
}

#[test]
fn ts_mcp_catalog_a_bare_tld_in_officialdomains_never_vouches_for_a_host() {
    let e = McpCatalogEntry {
        url: "https://evil.com/mcp".to_owned(),
        docs_url: "https://evil.com/docs".to_owned(),
        official_domains: vec!["com".to_owned()],
        ..base()
    };
    assert!(!catalog_entry_is_official(&e));
}

#[test]
fn ts_mcp_catalog_non_array_input_is_empty() {
    for v in [
        Value::Null,
        json!({"name": "x", "url": "https://x.example.com"}),
        json!("https://x.example.com"),
    ] {
        assert_eq!(org(v).len(), 0);
    }
}

#[test]
fn ts_mcp_catalog_drops_non_objects_missing_name_or_url_non_https_and_credential_urls() {
    let out = org(json!([
        null, 7, "str", ["https://a.example.com"],
        {"url": "https://no-name.example.com"},
        {"name": "No url"},
        {"name": "Plain http", "url": "http://intranet.example.com/mcp"},
        {"name": "Creds", "url": "https://user:pw@mcp.example.com/mcp"},
        {"name": "Bad", "url": "::::"},
        {"name": "Good", "url": "https://mcp.corp.example.com/mcp"},
    ]));
    let names: Vec<&str> = out.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["Good"]);
}

#[test]
fn ts_mcp_catalog_fills_defaults_and_marks_source_org() {
    let out = org(json!([{"name": "Corp Tools", "url": "https://mcp.corp.example.com/mcp"}]));
    assert_eq!(
        out,
        [McpCatalogEntry {
            id: "corp-tools".to_owned(),
            name: "Corp Tools".to_owned(),
            vendor: "Corp Tools".to_owned(),
            category: McpCatalogCategory::Saas,
            url: "https://mcp.corp.example.com/mcp".to_owned(),
            transport: McpTransport::Http,
            auth: McpCatalogAuth::Oauth,
            docs_url: String::new(),
            official_domains: vec!["mcp.corp.example.com".to_owned()],
            verified_on: String::new(),
            note: None,
            source: McpCatalogSource::Org,
        }]
    );
}

#[test]
fn ts_mcp_catalog_keeps_valid_optional_fields_and_rejects_invalid_ones() {
    let ok = org(json!([{
        "id": "Corp Wiki", "name": "Wiki", "url": "https://wiki.example.com/sse",
        "transport": "sse", "auth": "token", "category": "productivity",
        "docsUrl": "https://wiki.example.com/docs", "note": "Internal wiki.",
        "verifiedOn": "2026-11-01",
    }]));
    let e = &ok[0];
    assert_eq!(e.id, "corp-wiki");
    assert_eq!(e.transport, McpTransport::Sse);
    assert_eq!(e.auth, McpCatalogAuth::Token);
    assert_eq!(e.category, McpCatalogCategory::Productivity);
    assert_eq!(e.docs_url, "https://wiki.example.com/docs");
    assert_eq!(e.note.as_deref(), Some("Internal wiki."));
    assert_eq!(e.verified_on, "2026-11-01");

    let bad = org(json!([{
        "name": "Wiki", "url": "https://wiki.example.com", "transport": "stdio", "auth": "magic",
        "category": "weird", "docsUrl": "http://wiki.example.com/docs", "verifiedOn": "yesterday",
    }]));
    let e = &bad[0];
    assert_eq!(e.transport, McpTransport::Http);
    assert_eq!(e.auth, McpCatalogAuth::Oauth);
    assert_eq!(e.category, McpCatalogCategory::Saas);
    assert_eq!((e.docs_url.as_str(), e.verified_on.as_str()), ("", ""));
    assert_eq!(e.note, None);

    let proto = org(json!([{
        "name": "P", "url": "https://p.example.com", "category": "toString", "auth": "constructor",
    }]));
    assert_eq!(proto[0].category, McpCatalogCategory::Saas);
    assert_eq!(proto[0].auth, McpCatalogAuth::Oauth);
}

#[test]
fn ts_mcp_catalog_caps_string_lengths_and_rejects_an_over_long_url() {
    let out = org(json!([{
        "name": "n".repeat(500), "vendor": "v".repeat(500), "note": "x".repeat(1000),
        "url": "https://ok.example.com",
    }]));
    let e = &out[0];
    assert_eq!(e.name.len(), 80);
    assert_eq!(e.vendor.len(), 120);
    assert_eq!(e.note.as_deref().map(str::len), Some(200));
    assert!(e.id.len() <= 64);
    let long = format!("https://ok.example.com/{}", "a".repeat(3000));
    assert_eq!(org(json!([{"name": "Long", "url": long}])).len(), 0);
}

#[test]
fn ts_mcp_catalog_duplicate_ids_keep_the_first_entry_the_list_is_capped() {
    let out = org(json!([
        {"name": "A", "id": "same", "url": "https://a.example.com"},
        {"name": "B", "id": "same", "url": "https://b.example.com"},
    ]));
    let names: Vec<&str> = out.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["A"]);
    let many: Vec<Value> = (0..500)
        .map(|i| json!({"name": format!("S{i}"), "url": format!("https://s{i}.example.com")}))
        .collect();
    assert_eq!(org(Value::Array(many)).len(), 200);
}

fn configured<'a>(e: &McpCatalogEntry, servers: &'a [(&str, &str)]) -> Option<&'a str> {
    configured_for(e, servers, |s| Some(s.1)).map(|s| s.0)
}

#[test]
fn ts_mcp_catalog_matches_across_trailing_slash_and_scheme_host_case() {
    let entry = with_url(&base(), "https://mcp.Example.com/mcp/");
    let servers = [
        ("1", "https://other.example.com/mcp"),
        ("2", "HTTPS://MCP.EXAMPLE.COM/mcp"),
    ];
    assert_eq!(configured(&entry, &servers), Some("2"));
    let stripe = with_url(&base(), "https://mcp.stripe.com");
    assert_eq!(
        configured(&stripe, &[("s", "https://mcp.stripe.com/")]),
        Some("s")
    );
}

#[test]
fn ts_mcp_catalog_a_different_path_or_host_does_not_match() {
    let entry = with_url(&base(), "https://mcp.Example.com/mcp/");
    assert_eq!(
        configured(&entry, &[("a", "https://mcp.example.com/sse")]),
        None
    );
    assert_eq!(
        configured(&entry, &[("a", "https://mcp.example.org/mcp")]),
        None
    );
    assert_eq!(configured(&entry, &[]), None);
}
