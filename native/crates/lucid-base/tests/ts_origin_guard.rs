// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/origin_guard.test.ts` (17 tests).

use std::collections::HashSet;

use lucid_base::origin_guard::{
    ApiAuthInput, ReqShape, api_authorized, host_allowed, is_allowed_request, is_engine_document,
    req_shape, token_valid,
};

const PORT: u16 = 5319;

fn req(method: &str, host: &str, origin: Option<&str>, content_type: Option<&str>) -> ReqShape {
    ReqShape {
        method: method.into(),
        host: Some(host.into()),
        origin: origin.map(Into::into),
        content_type: content_type.map(Into::into),
    }
}

fn base() -> ReqShape {
    req("GET", &format!("localhost:{PORT}"), None, None)
}

#[test]
fn ts_origin_guard_accepts_loopback_authorities_on_the_right_port() {
    for h in [
        format!("localhost:{PORT}"),
        format!("127.0.0.1:{PORT}"),
        format!("[::1]:{PORT}"),
        format!("LOCALHOST:{PORT}"),
    ] {
        assert!(host_allowed(Some(&h), PORT), "{h}");
    }
}

#[test]
fn ts_origin_guard_rejects_a_foreign_host_rebound_attacker_domain_and_wrong_port() {
    assert!(!host_allowed(Some(&format!("evil.example:{PORT}")), PORT));
    assert!(!host_allowed(
        Some(&format!("localhost:{}", PORT + 1)),
        PORT
    ));
    assert!(!host_allowed(None, PORT));
}

#[test]
fn ts_origin_guard_same_origin_get_passes() {
    assert!(is_allowed_request(&base(), PORT));
}

#[test]
fn ts_origin_guard_get_with_a_foreign_host_is_rejected_rebinding() {
    let r = ReqShape {
        host: Some(format!("evil.example:{PORT}")),
        ..base()
    };
    assert!(!is_allowed_request(&r, PORT));
}

#[test]
fn ts_origin_guard_same_origin_json_post_passes() {
    let r = req(
        "POST",
        &format!("localhost:{PORT}"),
        Some(&format!("http://localhost:{PORT}")),
        Some("application/json"),
    );
    assert!(is_allowed_request(&r, PORT));
}

#[test]
fn ts_origin_guard_cross_site_post_is_rejected_even_with_a_json_body_drive_by_csrf() {
    let r = req(
        "POST",
        &format!("localhost:{PORT}"),
        Some("https://evil.example"),
        Some("application/json"),
    );
    assert!(!is_allowed_request(&r, PORT));
}

#[test]
fn ts_origin_guard_same_origin_post_without_a_json_content_type_is_rejected_form_csrf() {
    let r = req(
        "POST",
        &format!("localhost:{PORT}"),
        Some(&format!("http://localhost:{PORT}")),
        Some("application/x-www-form-urlencoded"),
    );
    assert!(!is_allowed_request(&r, PORT));
}

#[test]
fn ts_origin_guard_local_non_browser_post_no_origin_with_json_passes() {
    let r = req(
        "POST",
        &format!("127.0.0.1:{PORT}"),
        None,
        Some("application/json; charset=utf-8"),
    );
    assert!(is_allowed_request(&r, PORT));
}

#[test]
fn ts_origin_guard_a_malformed_origin_is_rejected() {
    let r = req(
        "POST",
        &format!("localhost:{PORT}"),
        Some("::not a url::"),
        Some("application/json"),
    );
    assert!(!is_allowed_request(&r, PORT));
}

fn token() -> String {
    "a".repeat(64)
}

#[test]
fn ts_origin_guard_accepts_the_exact_token() {
    assert!(token_valid(Some(&token()), &token()));
}

#[test]
fn ts_origin_guard_rejects_a_wrong_short_or_missing_token() {
    assert!(!token_valid(Some(&"b".repeat(64)), &token()));
    assert!(!token_valid(Some(&"a".repeat(63)), &token()));
    assert!(!token_valid(None, &token()));
    assert!(!token_valid(Some(""), &token()));
}

#[test]
fn ts_origin_guard_fails_closed_when_no_token_is_configured() {
    assert!(!token_valid(Some("anything"), ""));
    assert!(!token_valid(Some(""), ""));
}

#[test]
fn ts_origin_guard_extracts_the_guard_relevant_headers_from_a_request() {
    let host = format!("localhost:{PORT}");
    let origin = format!("http://localhost:{PORT}");
    let s = req_shape(
        "POST",
        &[
            ("host", &host),
            ("origin", &origin),
            ("content-type", "application/json"),
        ],
    );
    assert_eq!(s.method, "POST");
    assert_eq!(s.origin.as_deref(), Some(origin.as_str()));
    assert!(
        s.content_type
            .as_deref()
            .unwrap()
            .contains("application/json")
    );
    assert!(is_allowed_request(&s, PORT));
}

const UI_CH: &str = "u";
const AGENT_CH: &str = "a";

struct Routes {
    query: HashSet<String>,
    agent: HashSet<String>,
}

fn routes() -> Routes {
    let set = |v: &[&str]| {
        v.iter()
            .map(std::string::ToString::to_string)
            .collect::<HashSet<_>>()
    };
    Routes {
        query: set(&[
            "/api/preview/serve",
            "/api/sandbox/grant",
            "/api/kb/retrieve",
        ]),
        agent: set(&["/api/sandbox/grant", "/api/kb/retrieve"]),
    }
}

fn ask(path: &str, header_token: Option<&str>, query_token: Option<&str>) -> bool {
    let r = routes();
    let (ui, agent) = (UI_CH.repeat(64), AGENT_CH.repeat(64));
    api_authorized(&ApiAuthInput {
        path,
        header_token,
        query_token,
        ui_token: &ui,
        agent_token: &agent,
        query_routes: &r.query,
        agent_routes: &r.agent,
        controller_routes: None,
        controller_authorized: false,
        channel_authorized: false,
        channel_routes: None,
    })
}

#[test]
fn debug_text_of_the_input_gives_the_lengths_of_the_tokens() {
    let r = routes();
    let (ui, agent) = (UI_CH.repeat(64), AGENT_CH.repeat(64));
    let shown = format!(
        "{:?}",
        ApiAuthInput {
            path: "/api/preview/serve",
            header_token: Some(&ui),
            query_token: Some(&agent),
            ui_token: &ui,
            agent_token: &agent,
            query_routes: &r.query,
            agent_routes: &r.agent,
            controller_routes: None,
            controller_authorized: false,
            channel_authorized: false,
            channel_routes: None,
        }
    );
    assert!(!shown.contains(&UI_CH.repeat(4)), "{shown}");
    assert!(!shown.contains(&AGENT_CH.repeat(4)), "{shown}");
    assert!(shown.contains("header_token_len: Some(64)"), "{shown}");
}

#[test]
fn ts_origin_guard_the_ui_token_keeps_its_reach_header_anywhere_t_on_query_routes_only() {
    let ui = UI_CH.repeat(64);
    assert!(ask("/api/security/approve", Some(&ui), None));
    assert!(ask("/api/preview/serve", None, Some(&ui)));
    assert!(!ask("/api/security/approve", None, Some(&ui))); // header-only route
}

#[test]
fn ts_origin_guard_the_agent_token_opens_only_the_agent_routes_by_header_or_t() {
    let agent = AGENT_CH.repeat(64);
    assert!(ask("/api/sandbox/grant", None, Some(&agent)));
    assert!(ask("/api/kb/retrieve", Some(&agent), None));
    for human in [
        "/api/security/approve",
        "/api/security/sandbox/mode",
        "/api/security/sandbox-grant/add",
        "/api/settings",
        "/api/chat",
    ] {
        assert!(!ask(human, Some(&agent), None), "{human}");
        assert!(!ask(human, None, Some(&agent)), "{human}");
    }
    // a query route that is NOT an agent route
    assert!(!ask("/api/preview/serve", None, Some(&agent)));
}

#[test]
fn ts_origin_guard_fail_closed_no_token_a_wrong_token_or_an_unset_agent_token() {
    assert!(!ask("/api/sandbox/grant", None, None));
    assert!(!ask("/api/sandbox/grant", Some(&"x".repeat(64)), None));
    let r = routes();
    let ui = UI_CH.repeat(64);
    assert!(!api_authorized(&ApiAuthInput {
        path: "/api/sandbox/grant",
        header_token: Some(""),
        query_token: Some(""),
        ui_token: &ui,
        agent_token: "",
        query_routes: &r.query,
        agent_routes: &r.agent,
        controller_routes: None,
        controller_authorized: false,
        channel_authorized: false,
        channel_routes: None,
    }));
}

#[test]
fn ts_origin_guard_only_this_engine_s_loopback_origin() {
    assert!(is_engine_document(Some("http://localhost:5319/"), 5319));
    assert!(is_engine_document(
        Some("http://127.0.0.1:5319/index.html"),
        5319
    ));
    assert!(!is_engine_document(Some("http://localhost:5320/"), 5319));
    assert!(!is_engine_document(Some("https://localhost:5319/"), 5319));
    assert!(!is_engine_document(Some("http://evil.example/"), 5319));
    assert!(!is_engine_document(Some(""), 5319));
    assert!(!is_engine_document(None, 5319));
    assert!(!is_engine_document(Some("not a url"), 5319));
}

#[test]
fn origin_guard_refuses_ipv6_spellings_the_url_parser_rejects() {
    for o in ["http://[ ::1 ]:5319", "http://[::+0.0.0.1]:5319"] {
        let r = req(
            "POST",
            &format!("localhost:{PORT}"),
            Some(o),
            Some("application/json"),
        );
        assert!(!is_allowed_request(&r, PORT), "{o}");
    }
}
