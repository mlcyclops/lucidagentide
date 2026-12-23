// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_design::blend::{CompositeOptions, PlacedMask, composite_into};
use lucid_design::types::{BlendMode, MaskData, RasterData};
use serde_json::Value;

fn bytes(v: &Value) -> Vec<u8> {
    serde_json::from_value(v.clone()).unwrap()
}

fn offset(v: &Value) -> i32 {
    i32::try_from(v.as_i64().unwrap()).unwrap()
}

pub(crate) fn run(f: &Value) {
    let cases = f.as_array().unwrap();
    assert_eq!(cases.len(), BlendMode::ALL.len(), "one case a mode");
    for (case, &blend) in cases.iter().zip(BlendMode::ALL) {
        assert_eq!(case["blend"], blend.as_str(), "mode order");
        let src = RasterData {
            width: 5,
            height: 4,
            rgba: bytes(&case["src"]),
        };
        let mask = MaskData {
            width: 4,
            height: 4,
            alpha: bytes(&case["mask"]),
        };
        let placed = PlacedMask {
            data: &mask,
            dx: offset(&case["maskDx"]),
            dy: offset(&case["maskDy"]),
        };
        for (want, mask) in [("plain", None), ("masked", Some(placed))] {
            let mut dst = RasterData {
                width: 6,
                height: 5,
                rgba: bytes(&case["dst"]),
            };
            let opts = CompositeOptions {
                blend,
                opacity: case["opacity"].as_f64().unwrap(),
                dx: offset(&case["dx"]),
                dy: offset(&case["dy"]),
                mask,
            };
            composite_into(&mut dst, &src, &opts).unwrap();
            assert_eq!(dst.rgba, bytes(&case[want]), "{blend:?} {want}");
        }
    }
}
