// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_design::anim::{LayerState, ease_fn, frame_times, layer_matrix, layer_state_at};
use lucid_design::doc::validate_doc;
use lucid_design::types::{Ease, Timeline};
use serde_json::Value;

/// `Math.cos` and `Math.sin` may differ from libm in the last bit.
fn close(got: f64, want: &Value, label: &str) {
    let want = want.as_f64().unwrap();
    assert!((got - want).abs() <= 1e-9, "{label}: {got} is not {want}");
}

fn close_state(s: LayerState, want: &Value, label: &str) {
    for (key, got) in [
        ("x", s.x),
        ("y", s.y),
        ("scale", s.scale),
        ("rotation", s.rotation),
        ("opacity", s.opacity),
    ] {
        close(got, &want[key], &format!("{label} {key}"));
    }
}

fn close_matrix(got: [f64; 6], want: &Value, label: &str) {
    for (i, got) in got.into_iter().enumerate() {
        close(got, &want[i], &format!("{label} [{i}]"));
    }
}

pub(crate) fn run(f: &Value) {
    for case in f["ease"].as_array().unwrap() {
        let curve = ease_fn(Ease::from_json(&case["ease"]).unwrap());
        for pair in case["out"].as_array().unwrap() {
            let t = pair[0].as_f64().unwrap();
            close(curve(t), &pair[1], &format!("{} at {t}", case["ease"]));
        }
    }
    let doc = validate_doc(&f["raw"]).unwrap();
    let mut still = doc.clone();
    still.timeline.looping = false;
    for case in f["states"].as_array().unwrap() {
        let t = case["t"].as_f64().unwrap();
        let state = layer_state_at(&doc, "a", t);
        close_state(state, &case["looping"], &format!("t {t}"));
        close_state(
            layer_state_at(&still, "a", t),
            &case["still"],
            &format!("still t {t}"),
        );
        let matrix = layer_matrix(&doc.layers["a"], Some(&state));
        close_matrix(matrix, &case["matrix"], &format!("matrix at {t}"));
    }
    close_matrix(layer_matrix(&doc.layers["a"], None), &f["matrix"], "base");
    for case in f["frames"].as_array().unwrap() {
        let out = frame_times(&Timeline {
            fps: case["fps"].as_f64().unwrap(),
            duration_ms: case["durationMs"].as_f64().unwrap(),
            looping: false,
            tracks: Vec::new(),
        });
        assert_eq!(case["count"], out.len(), "{case}");
        close(*out.last().unwrap(), &case["last"], &case.to_string());
    }
}
