// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for mix (see tests/differential.rs).
use std::collections::HashMap;

use lucid_media::mix::*;
use lucid_media::timeline::SourceAudio;
use lucid_media::tts_backend::WavFormat;
use serde_json::{Value, json};

use super::timeline::{check, unhex};

fn cases<'a>(f: &'a Value, name: &str) -> &'a Vec<Value> {
    f["mix"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"))
}

fn from<T: serde::de::DeserializeOwned>(v: &Value) -> T {
    serde_json::from_value(v.clone()).expect("case input")
}

pub(crate) fn run(fixture: &Value) {
    let sources: HashMap<String, SourceAudio> = cases(fixture, "sources")
        .iter()
        .map(|s| {
            let fmt = WavFormat {
                channels: from(&s["channels"]),
                sample_rate: 1000,
                bits_per_sample: 16,
            };
            let data = unhex(&s["data"]);
            (from(&s["id"]), SourceAudio { fmt, data })
        })
        .collect();
    for c in cases(fixture, "renderMix") {
        let graph: MixGraph = from(&c["in"]);
        check(&json!(validate_mix(&graph)), &c["problems"], &c["in"]);
        check(&json!(mix_source_ids(&graph)), &c["ids"], &c["in"]);
        let got = match render_mix(&graph, &sources) {
            Ok(r) => json!({
                "ok": true,
                "wav": r.wav.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().concat(),
                "bytes": r.wav.len(),
                "durationMs": r.duration_ms,
                "peak": r.peak,
                "clipped": r.clipped,
                "silentTracks": r.silent_tracks,
                "panIgnored": r.pan_ignored,
            }),
            Err(error) => json!({ "ok": false, "error": error }),
        };
        check(&got, &c["out"], &c["in"]);
    }
    for c in cases(fixture, "validateMix") {
        let graph: MixGraph = from(&c["in"]);
        check(&json!(validate_mix(&graph)), &c["out"], &c["in"]);
    }
    for c in cases(fixture, "envelope") {
        let norm = normalize_envelope(&from::<Vec<EnvelopePoint>>(&c["in"]));
        let at: Vec<f64> = [-5.0, 0.0, 3.5, 11.0, 40.0]
            .iter()
            .map(|&ms| envelope_gain_at(&norm, ms))
            .collect();
        check(&json!({ "norm": norm, "at": at }), &c["out"], &c["in"]);
    }
}
