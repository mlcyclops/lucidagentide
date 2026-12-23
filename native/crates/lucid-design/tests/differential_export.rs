// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! The export modules equal the TypeScript output captured in `fixtures/export.json`
//! (regenerate with `bun native/crates/lucid-design/diff/gen_export.ts`).

use std::sync::LazyLock;

use lucid_design::export::{ResizeRequest, box_blur3, plan_resize, resample_lanczos3, unsharp};
use lucid_design::types::RasterData;
use serde_json::Value;

static FIXTURE: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("fixtures/export.json")).expect("fixture parses")
});

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    let l = v[key].as_array().expect("fixture list");
    assert!(!l.is_empty(), "no cases under {key}");
    l
}

fn num(v: &Value) -> f64 {
    v.as_f64().expect("fixture number")
}

fn size(v: &Value) -> u32 {
    u32::try_from(v.as_u64().expect("fixture integer")).expect("fixture size")
}

fn unhex(v: &Value) -> Vec<u8> {
    let s = v.as_str().expect("fixture hex").as_bytes();
    s.as_chunks::<2>()
        .0
        .iter()
        .map(|p| {
            let pair = std::str::from_utf8(p).expect("ascii");
            u8::from_str_radix(pair, 16).expect("hex pair")
        })
        .collect()
}

fn raster(v: &Value) -> RasterData {
    RasterData {
        width: size(&v["width"]),
        height: size(&v["height"]),
        rgba: unhex(&v["rgba"]),
    }
}

#[test]
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "the fixture floats are f32 values written as JSON numbers"
)]
fn resample() {
    let f = &FIXTURE["resample"];
    for (i, c) in list(f, "resize").iter().enumerate() {
        let out = resample_lanczos3(&raster(&c["src"]), size(&c["w"]), size(&c["h"]));
        assert_eq!(out.expect("resize").rgba, unhex(&c["out"]), "resize {i}");
    }
    for (i, c) in list(f, "sharpen").iter().enumerate() {
        let out = unsharp(&raster(&c["src"]), num(&c["amount"]), num(&c["radius"]));
        assert_eq!(out.expect("unsharp").rgba, unhex(&c["out"]), "unsharp {i}");
    }
    for (i, c) in list(f, "blur").iter().enumerate() {
        let floats = |key| {
            list(c, key)
                .iter()
                .map(|v| num(v) as f32)
                .collect::<Vec<_>>()
        };
        let mut plane = floats("input");
        box_blur3(
            &mut plane,
            size(&c["w"]) as usize,
            size(&c["h"]) as usize,
            num(&c["radius"]),
        );
        assert_eq!(plane, floats("out"), "blur {i}");
    }
    for c in list(f, "plan") {
        let req = ResizeRequest {
            width: c[2].as_f64(),
            height: c[3].as_f64(),
            scale: c[4].as_f64(),
            keep_aspect: c[5].as_bool().expect("flag"),
        };
        let got = plan_resize(size(&c[0]), size(&c[1]), req);
        match c[6].as_str() {
            Some(error) => assert_eq!(got.map_err(|e| e.to_string()), Err(error.to_owned()), "{c}"),
            None => assert_eq!(got, Ok((size(&c[6][0]), size(&c[6][1]))), "{c}"),
        }
    }
}
