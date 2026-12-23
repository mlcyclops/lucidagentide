// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `path.rs` equals the TypeScript output in `fixtures/geom_path.json` to 1e-9
//! (regenerate with `bun native/crates/lucid-design/diff/gen_geom.ts`).

#[path = "diff_geom/common.rs"]
mod common;

use lucid_design::geom::path::{
    format_path_number, parse_path_data, path_bbox, serialize_path, transform_path,
};
use lucid_design::types::PathCmd;
use serde_json::{Value, json};

use common::{each, list, num};

fn text(v: &Value) -> &str {
    v.as_str().expect("string")
}

fn cmds(v: &Value) -> Vec<PathCmd> {
    list(v)
        .iter()
        .map(|c| {
            let n = |k: &str| num(&c[k]);
            match text(&c["c"]) {
                "M" => PathCmd::M {
                    x: n("x"),
                    y: n("y"),
                },
                "L" => PathCmd::L {
                    x: n("x"),
                    y: n("y"),
                },
                "C" => PathCmd::C {
                    x1: n("x1"),
                    y1: n("y1"),
                    x2: n("x2"),
                    y2: n("y2"),
                    x: n("x"),
                    y: n("y"),
                },
                "Q" => PathCmd::Q {
                    x1: n("x1"),
                    y1: n("y1"),
                    x: n("x"),
                    y: n("y"),
                },
                "Z" => PathCmd::Z,
                other => panic!("unknown command {other}"),
            }
        })
        .collect()
}

fn precision(v: &Value) -> usize {
    usize::try_from(v.as_u64().expect("precision")).expect("small")
}

#[test]
fn path_matches_typescript() {
    let m = &common::module(include_str!("fixtures/geom_path.json"));
    each(m, "parse", |input| match parse_path_data(text(input)) {
        Ok(cmds) => json!({ "ok": true, "cmds": cmds }),
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
    });
    each(m, "serialize", |input| {
        json!(serialize_path(&cmds(&input[0]), precision(&input[1])))
    });
    each(m, "bbox", |input| json!(path_bbox(&cmds(input))));
    each(m, "transform", |input| {
        let matrix: Vec<f64> = list(&input[1]).iter().map(num).collect();
        let matrix = matrix.try_into().expect("six numbers");
        json!(transform_path(&cmds(&input[0]), &matrix))
    });
    each(m, "format", |input| {
        // The value travels as text: serde_json can misread a 17 digit number by one ulp.
        let v: f64 = text(&input[0]).parse().expect("number");
        json!(format_path_number(v, precision(&input[1])))
    });
}
