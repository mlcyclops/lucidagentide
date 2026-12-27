// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for resample (see tests/differential.rs).
use lucid_media::resample::*;
use serde_json::Value;

fn cases<'a>(f: &'a Value, name: &str) -> &'a Vec<Value> {
    f["resample"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"))
}

fn floats(v: &Value) -> Vec<f32> {
    serde_json::from_value(v.clone()).expect("floats")
}

/// V8's `cos`/`sin` and libm may differ in the last bit.
fn close(got: &[f32], want: &[f32], what: &Value) {
    assert_eq!(got.len(), want.len(), "{what}");
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() < 1e-6, "{g} != {w}: {what}");
    }
}

pub(crate) fn run(fixture: &Value) {
    for c in cases(fixture, "resampleLinearPcm") {
        let got = resample_linear_pcm(
            &floats(&c["in"]["input"]),
            c["in"]["from"].as_f64().expect("from"),
            c["in"]["to"].as_f64().expect("to"),
        )
        .expect("resample");
        close(&got, &floats(&c["out"]), &c["in"]);
    }
    for c in cases(fixture, "pcm16ToMonoFloat") {
        let data: Vec<u8> = serde_json::from_value(c["in"]["data"].clone()).expect("data");
        let channels = u16::try_from(c["in"]["channels"].as_u64().expect("channels")).expect("u16");
        let got = pcm16_to_mono_float(&data, channels).expect("mono");
        close(&got, &floats(&c["out"]), &c["in"]);
    }
}
