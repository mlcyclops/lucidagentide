// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `harness/creator/design/anim.test.ts`.
#![expect(clippy::unwrap_used, reason = "test helpers on small fixed inputs")]

use lucid_design::anim::{
    LayerState, cubic_bezier_ease, ease_fn, frame_times, layer_matrix, layer_state_at, sample_track,
};
use lucid_design::doc::{create_doc, validate_doc};
use lucid_design::types::{AnimProp, Doc, Ease, Keyframe, Timeline, Track};
use serde_json::json;

fn close(a: f64, b: f64, digits: i32) {
    assert!(
        (a - b).abs() < 0.5 / (0..digits).fold(1.0, |p, _| p * 10.0),
        "{a} is not {b} to {digits} digits"
    );
}

#[test]
fn cubic_bezier_hits_its_endpoints_and_the_identity_curve_is_linear() {
    let f = cubic_bezier_ease(0.25, 0.1, 0.25, 1.0);
    assert_eq!(f(0.0), 0.0);
    assert_eq!(f(1.0), 1.0);
    let lin = cubic_bezier_ease(0.0, 0.0, 1.0, 1.0);
    for t in [0.1, 0.33, 0.5, 0.9] {
        close(lin(t), t, 6);
    }
}

#[test]
fn ease_in_out_is_point_symmetric() {
    let f = ease_fn(Ease::EaseInOut);
    close(f(0.5), 0.5, 5);
    for t in [0.1, 0.25, 0.4] {
        close(f(t) + f(1.0 - t), 1.0, 5);
    }
}

#[test]
fn the_solved_curve_matches_the_parametric_definition() {
    let (x1, y1, x2, y2) = (0.42, 0.0, 0.58, 1.0);
    let f = cubic_bezier_ease(x1, y1, x2, y2);
    for s in [0.1_f64, 0.3, 0.6, 0.85] {
        let at = |p1: f64, p2: f64| {
            3.0 * (1.0 - s) * (1.0 - s) * s * p1 + 3.0 * (1.0 - s) * s * s * p2 + s * s * s
        };
        close(f(at(x1, x2)), at(y1, y2), 5);
    }
}

#[test]
fn named_curves_are_monotonic_and_overshoot_curves_leave_the_unit_range() {
    for e in [Ease::Ease, Ease::EaseIn, Ease::EaseOut] {
        let f = ease_fn(e);
        let mut previous = 0.0;
        for i in 1..=100 {
            let v = f(f64::from(i) / 100.0);
            assert!(v >= previous - 1e-9, "{e:?} at {i}");
            previous = v;
        }
    }
    let back = ease_fn(Ease::Cubic([0.3, -0.6, 0.7, 1.6]));
    let values: Vec<f64> = (1..100).map(|i| back(f64::from(i) / 100.0)).collect();
    assert!(values.iter().any(|&v| v < 0.0), "undershoots");
    assert!(values.iter().any(|&v| v > 1.0), "overshoots");
}

#[test]
fn a_malformed_cubic_falls_back_to_linear() {
    for cubic in [
        [f64::NAN, 0.0, 1.0, 1.0],
        [2.0, 0.0, 1.0, 1.0],
        [0.1, 11.0, 0.9, 1.0],
    ] {
        close(ease_fn(Ease::Cubic(cubic))(0.3), 0.3, 9);
    }
    close(cubic_bezier_ease(f64::INFINITY, 0.0, 1.0, 1.0)(0.3), 0.3, 9);
}

fn key(t: f64, v: f64, ease: Ease) -> Keyframe {
    Keyframe { t, v, ease }
}

fn track() -> Track {
    Track {
        layer_id: "a".into(),
        prop: AnimProp::X,
        keys: vec![
            key(0.0, 0.0, Ease::Linear),
            key(1000.0, 100.0, Ease::Hold),
            key(2000.0, 300.0, Ease::Linear),
        ],
    }
}

#[test]
fn sampling_clamps_outside_the_keys_and_interpolates_inside() {
    let t = track();
    assert_eq!(sample_track(&t, -50.0), Some(0.0));
    assert_eq!(sample_track(&t, f64::NAN), Some(0.0));
    close(sample_track(&t, 250.0).unwrap(), 25.0, 9);
    assert_eq!(sample_track(&t, 5000.0), Some(300.0));
    let empty = Track {
        keys: Vec::new(),
        ..t
    };
    assert_eq!(sample_track(&empty, 10.0), None);
}

#[test]
fn hold_keeps_the_key_value_until_the_next_key() {
    let t = track();
    assert_eq!(sample_track(&t, 1000.0), Some(100.0));
    assert_eq!(sample_track(&t, 1999.0), Some(100.0));
    assert_eq!(sample_track(&t, 2000.0), Some(300.0));
}

fn doc() -> Doc {
    let mut raw = serde_json::to_value(create_doc("anim", 200, 200, None).unwrap()).unwrap();
    raw["layers"] = json!({"a": {
        "id": "a", "name": "a", "kind": "raster", "width": 10, "height": 10, "visible": true, "locked": false,
        "opacity": 0.5, "blend": "normal", "x": 5, "y": 6, "scale": 1, "rotation": 0, "anchorX": 5, "anchorY": 5,
    }});
    raw["order"] = json!(["a"]);
    raw["timeline"] = json!({"fps": 10, "durationMs": 1000, "loop": true, "tracks": [
        {"layerId": "a", "prop": "x", "keys": [{"t": 0, "v": 0, "ease": "linear"}, {"t": 1000, "v": 100, "ease": "linear"}]},
    ]});
    validate_doc(&raw).unwrap()
}

#[test]
fn tracks_override_base_props_and_a_loop_wraps_time() {
    let doc = doc();
    let state = |x, y, scale, opacity| LayerState {
        x,
        y,
        scale,
        rotation: 0.0,
        opacity,
    };
    assert_eq!(layer_state_at(&doc, "a", 500.0), state(50.0, 6.0, 1.0, 0.5));
    close(layer_state_at(&doc, "a", 1250.0).x, 25.0, 9);
    close(layer_state_at(&doc, "a", -750.0).x, 25.0, 9);
    assert_eq!(
        layer_state_at(&doc, "missing", 0.0),
        state(0.0, 0.0, 1.0, 1.0)
    );
}

#[test]
fn frame_times_cover_the_duration_at_the_timeline_fps() {
    let t = frame_times(&doc().timeline);
    assert_eq!(t.len(), 10);
    assert_eq!(t[0], 0.0);
    close(t[9], 900.0, 9);
    let still = |fps, duration_ms| Timeline {
        fps,
        duration_ms,
        looping: false,
        tracks: Vec::new(),
    };
    assert_eq!(frame_times(&still(30.0, 0.0)), [0.0]);
    assert_eq!(frame_times(&still(120.0, 3_600_000.0)).len(), 1000);
    assert_eq!(frame_times(&still(f64::NAN, 100.0)).len(), 3);
}

#[test]
fn rotation_turns_about_the_anchor_clockwise_on_a_y_down_screen() {
    let mut layer = doc().layers["a"].clone();
    (layer.rotation, layer.x, layer.y) = (90.0, 0.0, 0.0);
    let m = layer_matrix(&layer, None);
    let apply = |px: f64, py: f64| (m[0] * px + m[2] * py + m[4], m[1] * px + m[3] * py + m[5]);
    let anchor = apply(5.0, 5.0);
    close(anchor.0, 5.0, 9);
    close(anchor.1, 5.0, 9);
    let right = apply(10.0, 5.0);
    close(right.0, 5.0, 9);
    close(right.1, 10.0, 9);
    (layer.rotation, layer.scale, layer.anchor_x, layer.anchor_y) = (0.0, 2.0, 0.0, 0.0);
    assert_eq!(layer_matrix(&layer, None), [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
}
