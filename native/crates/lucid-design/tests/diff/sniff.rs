// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_design::sniff::{check_decode_budget, sniff_image};
use serde_json::{Value, json};

pub(crate) fn run(f: &Value) {
    for case in f.as_array().unwrap() {
        let bytes: Vec<u8> = serde_json::from_value(case["bytes"].clone()).unwrap();
        let info = sniff_image(&bytes);
        let mut got = json!({"format": info.format.as_str()});
        for (key, value) in [
            ("width", info.width),
            ("height", info.height),
            ("frames", info.frames.map(i64::from)),
        ] {
            if let Some(value) = value {
                got[key] = value.into();
            }
        }
        assert_eq!(got, case["info"], "{bytes:?}");
        let refused = check_decode_budget(&info, case["max"].as_u64().unwrap())
            .err()
            .map(|e| e.to_string());
        assert_eq!(json!(refused), case["refused"], "{bytes:?}");
    }
}
