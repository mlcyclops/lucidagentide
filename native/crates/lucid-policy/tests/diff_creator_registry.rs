// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `creator_registry` against the TS output in `fixtures/creator_registry.json`
//! (regenerate with `bun native/crates/lucid-policy/diff/gen.ts`).

use std::collections::BTreeMap;

use lucid_policy::creator_registry::{
    CREATOR_INTEGRATIONS, CreatorCapabilityId, CreatorEndpointDef, CreatorIntegrationSpec,
    CreatorProviderContext, CreatorProviderId, creator_registry_status, cui_provider_verdict,
    is_cui_loopback_host, scan_for_inline_secret, validate_creator_endpoint,
};
use serde::Deserialize;
use serde_json::{Value, json};

fn fixture(name: &str) -> Vec<Value> {
    let all: Value = serde_json::from_str(include_str!("fixtures/creator_registry.json"))
        .expect("fixture parses");
    let cases = all[name].as_array().expect("an array of cases").clone();
    assert!(!cases.is_empty(), "{name}");
    cases
}

fn parse<T: for<'de> Deserialize<'de>>(value: &Value) -> T {
    T::deserialize(value).expect("case input deserializes")
}

fn to_value(value: impl serde::Serialize) -> Value {
    serde_json::to_value(value).expect("serializes")
}

fn spec(id: &str) -> &'static CreatorIntegrationSpec {
    CREATOR_INTEGRATIONS
        .iter()
        .find(|s| s.id.as_str() == id)
        .expect("a catalog entry")
}

#[test]
fn catalog() {
    let expected = fixture("catalog");
    assert_eq!(expected.len(), CREATOR_INTEGRATIONS.len());
    for (s, want) in CREATOR_INTEGRATIONS.iter().zip(&expected) {
        assert_eq!(&to_value(s), want, "{:?}", s.id);
    }
}

#[test]
fn validate() {
    for case in fixture("validate") {
        let def: CreatorEndpointDef = parse(&case["input"]);
        let result = validate_creator_endpoint(&def);
        let got = json!({ "ok": result.ok, "errors": result.errors, "leak": scan_for_inline_secret(&def) });
        let input = case["input"].to_string();
        let shown: String = input.chars().take(200).collect();
        assert_eq!(got, case["output"], "{shown}");
    }
}

#[test]
fn loopback() {
    for case in fixture("loopback") {
        let host: String = parse(&case["input"]);
        assert_eq!(
            json!(is_cui_loopback_host(&host)),
            case["output"],
            "{host:?}"
        );
    }
}

/// The reason of a locked refusal where this is stricter than the original: the declaration is another
/// provider's, or its address has another scheme, or an attested one does not parse. A cloud service without
/// an authorization is refused before any of these.
fn stricter(case: &Value) -> Option<&'static str> {
    let (input, expected) = (&case["input"], &case["output"]);
    let endpoint = input["endpoint"].as_object()?;
    if expected["posture"] == "cloud" && expected["allowed"] == false {
        return None;
    }
    if endpoint["providerId"] != input["provider"] {
        return Some(
            "That declaration belongs to another provider, so it is refused under CUI lockdown.",
        );
    }
    match endpoint.get("baseUrl")?.as_str()? {
        "localhost:8188" | "foo://127.0.0.1" => Some(
            "That endpoint URL is not http, https, ws or wss, so it is refused under CUI lockdown.",
        ),
        "not a url" if endpoint.get("enclave") == Some(&json!(true)) => {
            Some("That endpoint URL does not parse, so it is refused under CUI lockdown.")
        }
        _ => None,
    }
}

#[test]
fn verdict() {
    for case in fixture("verdict") {
        let input = &case["input"];
        let endpoint: Option<CreatorEndpointDef> = parse(&input["endpoint"]);
        let id = input["provider"].as_str().expect("a provider");
        let got = to_value(cui_provider_verdict(true, spec(id), endpoint.as_ref()));
        match stricter(&case) {
            Some(reason) => assert_eq!(
                (&got["allowed"], &got["reason"]),
                (&json!(false), &json!(reason)),
                "{input}"
            ),
            None => assert_eq!(got, case["output"], "{input}"),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Ctx {
    endpoints: Vec<CreatorEndpointDef>,
    secret_present: bool,
    #[serde(default)]
    discovered: Vec<CreatorCapabilityId>,
}

#[test]
fn status() {
    for case in fixture("status") {
        let input = &case["input"];
        let owned: BTreeMap<CreatorProviderId, Ctx> = parse(&input["ctx"]);
        let by_provider = owned
            .iter()
            .map(|(id, c)| {
                let ctx = CreatorProviderContext {
                    endpoints: &c.endpoints,
                    secret_present: c.secret_present,
                    discovered: &c.discovered,
                    locked: false,
                };
                (*id, ctx)
            })
            .collect();
        let locked: bool = parse(&input["locked"]);
        let got = to_value(creator_registry_status(&by_provider, locked));
        assert_eq!(got, case["output"], "{input}");
    }
}
