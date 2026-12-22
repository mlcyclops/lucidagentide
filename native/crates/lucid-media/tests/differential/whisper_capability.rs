// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for whisper_capability (see tests/differential.rs).
use lucid_media::whisper_capability::{MachineSpecs, WHISPER_TIERS, whisper_capability};
use serde_json::{Value, to_value};

fn cases<'a>(fx: &'a Value, f: &str) -> &'a Vec<Value> {
    fx["whisper_capability"][f]
        .as_array()
        .unwrap_or_else(|| panic!("no cases for {f}"))
}

pub(crate) fn run(fixture: &Value) {
    for c in cases(fixture, "whisperCapability") {
        let specs: MachineSpecs = serde_json::from_value(c["in"].clone()).expect("specs");
        let got = to_value(whisper_capability(&specs)).expect("serializes");
        assert_eq!(got, c["out"], "whisperCapability({})", c["in"]);
    }
    for c in cases(fixture, "WHISPER_TIERS") {
        assert_eq!(
            to_value(WHISPER_TIERS).expect("serializes"),
            c["out"],
            "WHISPER_TIERS"
        );
    }
}
