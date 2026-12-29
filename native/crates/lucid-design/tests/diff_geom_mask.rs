// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `mask.rs` equals the TypeScript output in `fixtures/geom_mask.json` to 1e-9
//! (regenerate with `bun native/crates/lucid-design/diff/gen_geom.ts`).

#[path = "diff_geom/common.rs"]
mod common;

use lucid_design::geom::mask::{
    MaskOp, apply_mask, combine_masks, feather_mask, grow_shrink_mask, invert_mask, mask_area,
    mask_bbox, rasterize_stroke, simplify_polyline, strokes_to_prompts, trace_contours,
};
use lucid_design::types::{BrushStroke, MaskData, RasterData, StrokeMode, StrokePoint};
use serde_json::{Value, json};

use common::{each, list, num};

fn int<T: TryFrom<u64>>(v: &Value) -> T {
    let n = v.as_u64().expect("integer");
    T::try_from(n).ok().expect("in range")
}

fn bytes(v: &Value) -> Vec<u8> {
    list(v).iter().map(int).collect()
}

fn mask(v: &Value) -> MaskData {
    MaskData {
        width: int(&v["width"]),
        height: int(&v["height"]),
        alpha: bytes(&v["alpha"]),
    }
}

fn points(v: &Value) -> Vec<[f64; 2]> {
    list(v)
        .iter()
        .map(|p| [num(&p["x"]), num(&p["y"])])
        .collect()
}

fn xy(points: &[[f64; 2]]) -> Value {
    points
        .iter()
        .map(|[x, y]| json!({ "x": x, "y": y }))
        .collect()
}

fn stroke(v: &Value) -> BrushStroke {
    BrushStroke {
        points: list(&v["points"])
            .iter()
            .map(|p| StrokePoint {
                x: num(&p["x"]),
                y: num(&p["y"]),
                p: p["p"].as_f64(),
            })
            .collect(),
        radius: num(&v["radius"]),
        hardness: num(&v["hardness"]),
        mode: match v["mode"].as_str() {
            Some("add") => StrokeMode::Add,
            _ => StrokeMode::Subtract,
        },
    }
}

#[test]
fn mask_matches_typescript() {
    let m = &common::module(include_str!("fixtures/geom_mask.json"));
    each(m, "stamp", |v| {
        let mut target = mask(&v[0]);
        rasterize_stroke(&mut target, &stroke(&v[1]), num(&v[2]), num(&v[3])).expect("valid");
        json!(target.alpha)
    });
    each(m, "morph", |v| {
        let source = mask(&v[0]);
        let feathered = feather_mask(&source, num(&v[1])).expect("ok");
        let grown = grow_shrink_mask(&source, num(&v[2])).expect("ok");
        json!([feathered.alpha, grown.alpha])
    });
    each(m, "measure", |v| {
        let (source, threshold) = (mask(&v[0]), int(&v[1]));
        let contours: Vec<Value> = trace_contours(&source, threshold)
            .expect("ok")
            .iter()
            .map(|c| xy(c))
            .collect();
        json!([
            mask_bbox(&source, threshold).expect("ok"),
            mask_area(&source, threshold).expect("ok"),
            contours,
        ])
    });
    each(m, "simplify", |v| {
        xy(&simplify_polyline(&points(&v[0]), num(&v[1])).expect("ok"))
    });
    each(m, "prompts", |v| {
        let strokes: Vec<BrushStroke> = list(&v[0]).iter().map(stroke).collect();
        let p = strokes_to_prompts(&strokes, int(&v[1]));
        json!({ "positive": p.positive, "negative": p.negative, "box": p.bbox })
    });
    each(m, "pixels", |v| {
        let (a, b) = (mask(&v[0]), mask(&v[1]));
        let raster = RasterData {
            width: int(&v[2]["width"]),
            height: int(&v[2]["height"]),
            rgba: bytes(&v[2]["rgba"]),
        };
        let shift = |v: &Value| v.as_i64().expect("integer");
        let applied = apply_mask(&raster, &a, shift(&v[3]), shift(&v[4])).expect("ok");
        let combined = |op| combine_masks(&a, &b, op).expect("ok").alpha;
        json!([
            applied.rgba,
            invert_mask(&a).expect("ok").alpha,
            combined(MaskOp::Add),
            combined(MaskOp::Subtract),
            combined(MaskOp::Intersect),
        ])
    });
}
