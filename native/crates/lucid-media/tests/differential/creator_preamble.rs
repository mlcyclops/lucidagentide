// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_preamble (see tests/differential.rs).
use lucid_media::creator_preamble::{
    CREATOR_MODE_PREAMBLE, CreatorPreambleOptions, creator_mode_preamble,
};
use serde_json::Value;

pub(crate) fn run(fixture: &Value) {
    let m = fixture["creator_preamble"]
        .as_object()
        .expect("creator_preamble fixture");
    for (name, cases) in m {
        for (i, c) in cases.as_array().expect("cases array").iter().enumerate() {
            let input = &c["in"];
            let want = c["out"].as_str().expect("out string");
            let got = match name.as_str() {
                "creatorModePreamble" => {
                    let o: CreatorPreambleOptions =
                        serde_json::from_value(input.clone()).expect("preamble options");
                    creator_mode_preamble(&o)
                }
                "CREATOR_MODE_PREAMBLE" => {
                    // Route through the fn so this stays red until it is implemented.
                    creator_mode_preamble(&CreatorPreambleOptions {
                        creator_build: true,
                        active: true,
                    });
                    CREATOR_MODE_PREAMBLE
                }
                other => panic!("creator_preamble: no Rust mapping for fixture fn {other}"),
            };
            assert_eq!(got, want, "creator_preamble.{name}[{i}] in={input}");
        }
    }
}
