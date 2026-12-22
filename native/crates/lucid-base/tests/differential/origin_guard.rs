// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]

use std::collections::HashSet;

use lucid_base::origin_guard::{
    ApiAuthInput, ReqShape, api_authorized, host_allowed, is_allowed_request, is_engine_document,
    token_valid,
};
use serde_json::{Value, json};

fn set(v: &[&str]) -> HashSet<String> {
    v.iter().map(ToString::to_string).collect()
}

fn port(v: &Value) -> u16 {
    u16::try_from(v.as_u64().unwrap()).unwrap()
}

#[test]
fn diff_origin_guard() {
    let all = super::common::fixture();
    let fx = &all["origin_guard"];
    let cases = |f: &str| {
        let list = fx[f].as_array().unwrap().clone();
        assert!(list.len() >= 10, "{f}");
        list
    };

    for c in cases("hostAllowed") {
        let i = &c["input"];
        let got = host_allowed(i["host"].as_str(), port(&i["port"]));
        assert_eq!(json!(got), c["output"], "hostAllowed {i}");
    }
    for c in cases("isAllowedRequest") {
        let i = &c["input"];
        let r = ReqShape {
            method: i["method"].as_str().unwrap().into(),
            host: i["host"].as_str().map(Into::into),
            origin: i["origin"].as_str().map(Into::into),
            content_type: i["contentType"].as_str().map(Into::into),
        };
        let got = is_allowed_request(&r, port(&i["port"]));
        assert_eq!(json!(got), c["output"], "isAllowedRequest {i}");
    }
    for c in cases("tokenValid") {
        let i = &c["input"];
        let got = token_valid(i["provided"].as_str(), i["expected"].as_str().unwrap());
        assert_eq!(json!(got), c["output"], "tokenValid {i}");
    }

    let (ui, agent) = ("u".repeat(64), "a".repeat(64));
    let query_routes = set(&[
        "/api/preview/serve",
        "/api/sandbox/grant",
        "/api/kb/retrieve",
    ]);
    let agent_routes = set(&["/api/sandbox/grant", "/api/kb/retrieve", "/api/lane/say"]);
    let controller_routes = set(&["/api/ctrl/status", "/api/sandbox/grant"]);
    let channel_routes = set(&["/api/lane/say"]);
    for c in cases("apiAuthorized") {
        let i = &c["input"];
        let got = api_authorized(&ApiAuthInput {
            path: i["path"].as_str().unwrap(),
            header_token: i["headerToken"].as_str(),
            query_token: i["queryToken"].as_str(),
            ui_token: &ui,
            agent_token: i["agentToken"].as_str().unwrap_or(&agent),
            query_routes: &query_routes,
            agent_routes: &agent_routes,
            controller_routes: (i["ctrl"] == true).then_some(&controller_routes),
            controller_authorized: i["controllerAuthorized"] == true,
            channel_authorized: i["channelAuthorized"] == true,
            channel_routes: (i["chan"] == true).then_some(&channel_routes),
        });
        assert_eq!(json!(got), c["output"], "apiAuthorized {i}");
    }
    for c in cases("isEngineDocument") {
        let i = &c["input"];
        let got = is_engine_document(i["url"].as_str(), port(&i["port"]));
        assert_eq!(json!(got), c["output"], "isEngineDocument {i}");
    }
}
