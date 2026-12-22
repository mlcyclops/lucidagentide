// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for whisper_install (see tests/differential.rs).
use std::collections::HashSet;

use lucid_media::whisper_capability::{MachineSpecs, WHISPER_TIERS, WhisperCapability};
use lucid_media::whisper_install::{
    DEFAULT_WHISPER_TIER, InstallBlocked, InstallOpts, InstallPlan, OFFERED_TIERS, WhisperTier,
    is_offered_tier, looks_like_whisper_model, offered_recommendation, plan_from_specs,
    plan_whisper_install, whisper_model, whisper_model_file_names, whisper_serve_url,
    whisper_server_args,
};
use serde_json::{Value, from_value, json, to_value};

fn cases<'a>(fx: &'a Value, f: &str) -> &'a Vec<Value> {
    fx["whisper_install"][f]
        .as_array()
        .unwrap_or_else(|| panic!("no cases for {f}"))
}

/// TS `InstallPlan | InstallBlocked` JSON: `{ ok: true, ...plan }` / `{ ok: false, reason }`.
fn plan_json(r: Result<InstallPlan, InstallBlocked>) -> Value {
    let (ok, body) = match r {
        Ok(p) => (true, to_value(p).expect("serializes")),
        Err(b) => (false, to_value(b).expect("serializes")),
    };
    let mut m = body.as_object().expect("fixture shape").clone();
    m.insert("ok".into(), json!(ok));
    Value::Object(m)
}

fn opts_parts(i: &Value) -> (Option<WhisperTier>, Option<HashSet<String>>) {
    let tier = from_value(i["tier"].clone()).expect("tier");
    let present = from_value::<Option<Vec<String>>>(i["presentModels"].clone())
        .expect("presentModels")
        .map(|v| v.into_iter().collect());
    (tier, present)
}

pub(crate) fn run(fixture: &Value) {
    for c in cases(fixture, "isOfferedTier") {
        let t: WhisperTier = from_value(c["in"].clone()).expect("fixture shape");
        assert_eq!(
            json!(is_offered_tier(t)),
            c["out"],
            "isOfferedTier({})",
            c["in"]
        );
    }
    for c in cases(fixture, "offeredRecommendation") {
        let caps: WhisperCapability = from_value(c["in"].clone()).expect("fixture shape");
        let got = to_value(offered_recommendation(&caps)).expect("serializes");
        assert_eq!(got, c["out"], "offeredRecommendation({})", c["in"]);
    }
    for c in cases(fixture, "planWhisperInstall") {
        let i = &c["in"];
        let caps: WhisperCapability = from_value(i["caps"].clone()).expect("fixture shape");
        let (tier, present) = opts_parts(i);
        let opts = InstallOpts {
            tier,
            present_models: present.as_ref(),
        };
        let got = plan_json(plan_whisper_install(&caps, &opts));
        assert_eq!(got, c["out"], "planWhisperInstall({i})");
    }
    for c in cases(fixture, "planFromSpecs") {
        let i = &c["in"];
        let specs: MachineSpecs = from_value(i["specs"].clone()).expect("fixture shape");
        let (tier, present) = opts_parts(i);
        let opts = InstallOpts {
            tier,
            present_models: present.as_ref(),
        };
        let got = plan_json(plan_from_specs(&specs, &opts));
        assert_eq!(got, c["out"], "planFromSpecs({i})");
    }
    for c in cases(fixture, "whisperServeUrl") {
        let port: u16 = from_value(c["in"].clone()).expect("fixture shape");
        assert_eq!(
            json!(whisper_serve_url(port)),
            c["out"],
            "whisperServeUrl({port})"
        );
    }
    for c in cases(fixture, "whisperServerArgs") {
        let i = &c["in"];
        let port: u16 = from_value(i["port"].clone()).expect("fixture shape");
        let got = whisper_server_args(i["modelPath"].as_str().expect("fixture shape"), port);
        assert_eq!(json!(got), c["out"], "whisperServerArgs({i})");
    }
    for c in cases(fixture, "looksLikeWhisperModel") {
        let i = &c["in"];
        let head: Vec<u8> = from_value(i["head"].clone()).expect("fixture shape");
        let size = i["sizeBytes"].as_u64().expect("fixture shape");
        let mb = i["expectedMB"].as_f64().expect("fixture shape");
        let got = to_value(looks_like_whisper_model(&head, size, mb)).expect("serializes");
        assert_eq!(got, c["out"], "looksLikeWhisperModel({i})");
    }
    for c in cases(fixture, "whisperModelFileNames") {
        assert_eq!(
            json!(whisper_model_file_names()),
            c["out"],
            "whisperModelFileNames"
        );
    }
    for c in cases(fixture, "WHISPER_MODELS") {
        let got: Vec<Value> = WHISPER_TIERS
            .iter()
            .map(|t| to_value(whisper_model(*t)).expect("serializes"))
            .collect();
        assert_eq!(json!(got), c["out"], "WHISPER_MODELS");
    }
    for c in cases(fixture, "OFFERED_TIERS") {
        assert_eq!(
            to_value(OFFERED_TIERS).expect("serializes"),
            c["out"],
            "OFFERED_TIERS"
        );
    }
    for c in cases(fixture, "DEFAULT_WHISPER_TIER") {
        assert_eq!(
            to_value(DEFAULT_WHISPER_TIER).expect("serializes"),
            c["out"],
            "DEFAULT_WHISPER_TIER"
        );
    }
}
