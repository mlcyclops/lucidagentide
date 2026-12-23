// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_design::agent_view::build_agent_manifest;
use lucid_design::doc::validate_doc;
use serde_json::Value;

pub(crate) fn run(f: &Value) {
    for (i, case) in f.as_array().unwrap().iter().enumerate() {
        let doc = validate_doc(&case["raw"]).unwrap();
        let got = serde_json::to_string(&build_agent_manifest(&doc)).unwrap();
        // Byte equality after the fixture's own re-serialization: key order and number spellings.
        assert_eq!(got, case["manifest"].to_string(), "variant {i}");
    }
}
