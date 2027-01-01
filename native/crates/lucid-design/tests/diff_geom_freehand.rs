// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `freehand.rs` equals the TypeScript output in `fixtures/geom_freehand.json` to 1e-9
//! (regenerate with `bun native/crates/lucid-design/diff/gen_geom.ts`).

#[path = "diff_geom/common.rs"]
mod common;

use lucid_design::geom::freehand::{
    CapOptions, InputPoint, StrokeOptions, Taper, get_stroke, get_stroke_points, stroke_to_path,
};
use serde_json::{Value, json};

use common::{each, list, num};

/// The `[x, y, p?]` and `{x, y, pressure?}` forms of the TypeScript.
fn point(v: &Value) -> InputPoint {
    if v.is_array() {
        InputPoint {
            x: num(&v[0]),
            y: num(&v[1]),
            pressure: v[2].as_f64(),
        }
    } else {
        InputPoint {
            x: num(&v["x"]),
            y: num(&v["y"]),
            pressure: Some(v["pressure"].as_f64().unwrap_or(0.5)),
        }
    }
}

fn cap(v: &Value) -> CapOptions {
    CapOptions {
        cap: v["cap"].as_bool().unwrap_or(true),
        taper: match &v["taper"] {
            Value::Bool(true) => Taper::Full,
            Value::Number(n) => Taper::Length(n.as_f64().expect("number")),
            _ => Taper::Off,
        },
        easing: None,
    }
}

fn options(v: &Value) -> StrokeOptions {
    StrokeOptions {
        size: num(&v["size"]),
        thinning: num(&v["thinning"]),
        smoothing: num(&v["smoothing"]),
        streamline: num(&v["streamline"]),
        simulate_pressure: v["simulatePressure"].as_bool().expect("bool"),
        start: cap(&v["start"]),
        end: cap(&v["end"]),
        last: v["last"].as_bool().expect("bool"),
        ..StrokeOptions::default()
    }
}

fn input(v: &Value) -> (Vec<InputPoint>, StrokeOptions) {
    (list(&v[0]).iter().map(point).collect(), options(&v[1]))
}

#[test]
fn freehand_matches_typescript() {
    let m = &common::module(include_str!("fixtures/geom_freehand.json"));
    each(m, "stroke", |v| {
        let (points, options) = input(v);
        let out = get_stroke_points(&points, &options).expect("valid stroke");
        out.iter()
            .map(|p| {
                json!({
                    "point": p.point,
                    "pressure": p.pressure,
                    "distance": p.distance,
                    "vector": p.vector,
                    "runningLength": p.running_length,
                })
            })
            .collect()
    });
    each(m, "outline", |v| {
        let (points, options) = input(v);
        json!(get_stroke(&points, &options).expect("valid stroke"))
    });
    each(m, "toPath", |v| {
        let outline: Vec<[f64; 2]> = list(v).iter().map(|p| [num(&p[0]), num(&p[1])]).collect();
        json!(stroke_to_path(&outline).expect("fits"))
    });
}
