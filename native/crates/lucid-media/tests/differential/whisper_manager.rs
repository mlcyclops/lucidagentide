// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for whisper_manager (see tests/differential.rs): resolveWhisperBin with a fake env,
// filesystem and PATH per case.
use std::collections::{HashMap, HashSet};

use lucid_media::whisper_manager::{BinResolveIo, resolve_whisper_bin};
use serde_json::{Value, from_value, to_value};

fn cases<'a>(fx: &'a Value, f: &str) -> &'a Vec<Value> {
    fx["whisper_manager"][f]
        .as_array()
        .unwrap_or_else(|| panic!("no cases for {f}"))
}

pub(crate) fn run(fixture: &Value) {
    for c in cases(fixture, "resolveWhisperBin") {
        let i = &c["in"];
        let env: HashMap<String, String> = from_value(i["env"].clone()).expect("env");
        let existing: HashSet<String> = from_value(i["existing"].clone()).expect("existing");
        let which_map: HashMap<String, String> = from_value(i["which"].clone()).expect("which");
        let exists = |p: &str| existing.contains(p);
        let which = |n: &str| which_map.get(n).cloned();
        let io = BinResolveIo {
            env: &env,
            exists: &exists,
            which: &which,
            resources_path: i["resourcesPath"].as_str(),
            staged_dir: i["stagedDir"].as_str(),
            platform: i["platform"].as_str().expect("platform"),
        };
        let got = to_value(resolve_whisper_bin(&io)).expect("serialize ResolvedBin");
        assert_eq!(got, c["out"], "resolveWhisperBin({i})");
    }
}
