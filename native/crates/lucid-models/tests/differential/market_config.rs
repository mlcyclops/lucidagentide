// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential cases from `diff/cases_market_config.ts`. in = env map; out = config with absent fields omitted.
use std::collections::HashMap;

use lucid_models::market_config::*;
use serde_json::{Map, Value};

fn to_json(c: &MarketBootConfig) -> Value {
    let mut m = Map::new();
    if let Some(mode) = c.mode {
        let name = match mode {
            MarketMode::Firebase => "firebase",
            MarketMode::Stub => "stub",
            MarketMode::Off => "off",
        };
        m.insert("mode".into(), name.into());
    }
    for (k, v) in [
        ("functionsBaseUrl", &c.functions_base_url),
        ("signInUrl", &c.sign_in_url),
        ("firebaseApiKey", &c.firebase_api_key),
    ] {
        if let Some(v) = v {
            m.insert(k.into(), v.as_str().into());
        }
    }
    Value::Object(m)
}

pub(crate) fn run(fx: &Value) {
    for (i, c) in fx["market_boot_config"]
        .as_array()
        .expect("market_boot_config cases")
        .iter()
        .enumerate()
    {
        let env: HashMap<String, String> = c["in"]
            .as_object()
            .expect("env object")
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().expect("env value").to_string()))
            .collect();
        assert_eq!(
            to_json(&market_boot_config(&env)),
            c["out"],
            "market_boot_config case {i}: in {}",
            c["in"]
        );
    }
}
