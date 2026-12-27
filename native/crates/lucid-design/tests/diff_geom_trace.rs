// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `trace.rs` equals the TypeScript output in `fixtures/geom_trace.json` to 1e-9
//! (regenerate with `bun native/crates/lucid-design/diff/gen_geom.ts`).

#[path = "diff_geom/common.rs"]
mod common;

use lucid_design::geom::trace::{TraceOptions, trace_raster};
use lucid_design::types::RasterData;
use serde_json::{Value, json};

use common::{each, list, num};

fn byte(v: &Value) -> u8 {
    u8::try_from(v.as_u64().expect("integer")).expect("a byte")
}

fn raster(v: &Value) -> RasterData {
    let side = |k: &str| u32::try_from(v[k].as_u64().expect("integer")).expect("small");
    let palette = list(&v["palette"]);
    let rgba = list(&v["px"])
        .iter()
        .flat_map(|i| list(&palette[usize::from(byte(i))]).iter().map(byte))
        .collect();
    RasterData {
        width: side("width"),
        height: side("height"),
        rgba,
    }
}

#[test]
fn trace_matches_typescript() {
    let m = &common::module(include_str!("fixtures/geom_trace.json"));
    each(m, "trace", |input| {
        let options = TraceOptions {
            colors: num(&input[1]["colors"]),
            min_area: num(&input[1]["minArea"]),
            tolerance: num(&input[1]["tolerance"]),
        };
        json!(trace_raster(&raster(&input[0]), &options).expect("traces"))
    });
}
