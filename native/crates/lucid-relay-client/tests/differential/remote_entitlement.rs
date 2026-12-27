// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::cell::RefCell;

use lucid_policy::json::Value as Js;
use lucid_relay_client::relay_client::RELAY_NOT_ENTITLED_REASON;
use lucid_relay_client::remote_entitlement::{
    Account, Admission, REMOTE_ACCESS_ID, RemoteClaims, RemoteGate, create_remote_checkout,
    decode_claims, entitlement_active, is_entitlement_denied, remote_gate,
};
use lucid_relay_client::support::{Fetch, HttpRequest, HttpResponse};
use serde_json::{Map, Value, json};

struct Script {
    status: u16,
    body: Option<String>,
    calls: RefCell<Vec<Value>>,
}

impl Fetch for Script {
    fn fetch(&self, req: &HttpRequest) -> Result<HttpResponse, String> {
        let headers: Map<String, Value> = req
            .headers
            .iter()
            .map(|(k, v)| (k.clone(), Value::from(v.as_str())))
            .collect();
        self.calls.borrow_mut().push(
            json!({ "url": req.url, "method": req.method, "headers": headers, "body": req.body }),
        );
        self.body
            .clone()
            .map(|body| HttpResponse {
                status: self.status,
                body,
                ..HttpResponse::default()
            })
            .ok_or_else(|| "network down".to_owned())
    }
}

fn claim_json(v: &Js) -> Value {
    match v {
        Js::Bool(b) => json!(b),
        Js::String(s) => json!(s),
        Js::Number(n) => serde_json::from_str(&n.to_string()).expect("a finite claim"),
        other => panic!("claim kind not in the cases: {other:?}"),
    }
}

/// The claims as the TS generator prints them.
fn printed(c: &RemoteClaims) -> String {
    let fields = [
        ("premium", &c.premium),
        ("admin", &c.admin),
        ("email", &c.email),
        ("exp", &c.exp),
    ];
    let map: Map<String, Value> = fields
        .iter()
        .filter_map(|(k, v)| v.as_ref().map(|v| ((*k).to_owned(), claim_json(v))))
        .collect();
    Value::Object(map).to_string()
}

#[test]
fn remote_entitlement_matches_ts() {
    let cases = super::cases("remote_entitlement");
    assert!(cases.len() > 100);
    for (n, case) in cases.iter().enumerate() {
        match case["fn"].as_str().expect("fn") {
            "reason" => assert_eq!(case["output"], RELAY_NOT_ENTITLED_REASON),
            "decode" => {
                let token = case["token"].as_str();
                let got = decode_claims(token).map(|c| printed(&c));
                assert_eq!(json!(got), case["output"], "case {n}: {token:?}");
                assert_eq!(json!(entitlement_active(token)), case["active"], "case {n}");
            }
            "denied" => {
                let got = is_entitlement_denied(
                    case["phase"].as_str().expect("phase"),
                    case["note"].as_str(),
                );
                assert_eq!(json!(got), case["output"], "case {n}");
            }
            "gate" => {
                let account = if case["signedIn"] == true {
                    Account::SignedIn
                } else {
                    Account::SignedOut
                };
                let admission = if case["denied"] == true {
                    Admission::Denied
                } else {
                    Admission::NotDenied
                };
                let got = match remote_gate(account, admission) {
                    RemoteGate::Signin => "signin",
                    RemoteGate::Connect => "connect",
                    RemoteGate::Subscribe => "subscribe",
                };
                assert_eq!(case["output"], got, "case {n}");
            }
            "checkout" => {
                let fetch = Script {
                    status: u16::try_from(case["status"].as_u64().expect("status")).expect("u16"),
                    body: case["body"].as_str().map(str::to_owned),
                    calls: RefCell::new(Vec::new()),
                };
                let got = create_remote_checkout(
                    &fetch,
                    case["base"].as_str().expect("base"),
                    case["token"].as_str(),
                    case["packId"].as_str().unwrap_or(REMOTE_ACCESS_ID),
                );
                assert_eq!(json!(got), case["output"], "case {n}: {}", case["body"]);
                assert_eq!(json!(*fetch.calls.borrow()), case["calls"], "case {n}");
            }
            other => panic!("unknown fn {other}"),
        }
    }
}
