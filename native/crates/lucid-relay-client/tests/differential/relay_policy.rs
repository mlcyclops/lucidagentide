// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_policy::json::Value as Config;
use lucid_relay_client::relay_policy::{RelayPolicy, authorize_relay_connect};
use serde_json::{Value, json};

pub(super) fn run(cases: &[Value]) {
    for case in cases {
        let text = |v: &Value| v.as_str().map(str::to_owned);
        let config = json!({
            "orgName": case["orgName"],
            "collab": { "allowedRelays": case["allowed"] },
        });
        let config = Config::parse(&config.to_string()).expect("json");
        let policy = RelayPolicy::from_config(&config);
        let endpoint = case["endpoint"].as_str().expect("endpoint");
        let got = authorize_relay_connect(endpoint, &policy);
        assert_eq!(got.is_ok(), case["ok"] == true, "{case}");
        assert_eq!(got.err(), text(&case["reason"]), "{case}");
    }
}
