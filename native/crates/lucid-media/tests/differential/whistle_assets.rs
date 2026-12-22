// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for whistle_assets (see tests/differential.rs). `exists` comes from the case's
// `present` path list; the byte buffer is zeros of length `len`.
use std::collections::{HashMap, HashSet};

use lucid_media::whistle_assets::*;
use serde_json::{Value, json};

fn cases<'a>(f: &'a Value, name: &str) -> &'a Vec<Value> {
    f["whistle_assets"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"))
}

pub(crate) fn run(fixture: &Value) {
    for c in cases(fixture, "resolveWhistleDir") {
        let i = &c["in"];
        let env: HashMap<String, String> =
            serde_json::from_value(i["env"].clone()).expect("fixture shape");
        let present: HashSet<String> =
            serde_json::from_value(i["present"].clone()).expect("fixture shape");
        let exists = |p: &str| present.contains(p);
        let io = WhistleDirIo {
            env: &env,
            resources_path: i["resourcesPath"].as_str(),
            staged_dir: i["stagedDir"].as_str(),
            exists: &exists,
        };
        assert_eq!(json!(resolve_whistle_dir(&io)), c["out"], "{c}");
    }
    for c in cases(fixture, "verifyWhistleAsset") {
        let i = &c["in"];
        let name = i["spec"]["name"].as_str().expect("fixture shape");
        let base = WHISTLE_ASSETS
            .iter()
            .find(|a| a.name.as_str() == name)
            .expect("known asset name")
            .clone();
        let spec = WhistleAssetSpec {
            url: i["spec"]["url"]
                .as_str()
                .expect("fixture shape")
                .to_string()
                .leak(),
            sha256: i["spec"]["sha256"]
                .as_str()
                .expect("fixture shape")
                .to_string()
                .leak(),
            bytes: i["spec"]["bytes"].as_u64().expect("fixture shape"),
            ..base
        };
        let buf = vec![
            0u8;
            usize::try_from(i["len"].as_u64().expect("fixture shape"))
                .expect("len fits usize")
        ];
        let got =
            match verify_whistle_asset(&spec, &buf, i["sha256"].as_str().expect("fixture shape")) {
                Ok(()) => json!({ "ok": true }),
                Err(reason) => json!({ "ok": false, "reason": reason }),
            };
        assert_eq!(got, c["out"], "{c}");
    }
}
