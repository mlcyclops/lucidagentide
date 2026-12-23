// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `fit.rs` equals the TypeScript output in `fixtures/geom_fit.json` to 1e-9
//! (regenerate with `bun native/crates/lucid-design/diff/gen_geom.ts`).

#[path = "diff_geom/common.rs"]
mod common;

use lucid_design::geom::fit::fit_bezier;
use serde_json::json;

use common::{each, list, num};

#[test]
fn fit_matches_typescript() {
    let m = &common::module(include_str!("fixtures/geom_fit.json"));
    each(m, "fit", |input| {
        let points: Vec<[f64; 2]> = list(&input[0])
            .iter()
            .map(|p| [num(&p[0]), num(&p[1])])
            .collect();
        json!(fit_bezier(&points, num(&input[1])).expect("fits"))
    });
}
