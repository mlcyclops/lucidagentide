// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential cases from `diff/cases_model_pricing.ts`. Numbers are compared as f64 within 4 ULP-ish relative error:
//! `serde_json` (without `float_roundtrip`) may parse a 17-digit JS float 1 ULP off.
use lucid_models::model_pricing::*;
use serde_json::Value;

fn close(got: f64, want: &Value, what: &str) {
    let want = want
        .as_f64()
        .unwrap_or_else(|| panic!("{what}: expected a number, fixture has {want}"));
    let tol = 4.0 * f64::EPSILON * got.abs().max(want.abs());
    assert!((got - want).abs() <= tol, "{what}: got {got}, want {want}");
}

fn price(p: Price, want: &Value, what: &str) {
    close(p.in_per_m, &want["inPerM"], &format!("{what} inPerM"));
    close(p.out_per_m, &want["outPerM"], &format!("{what} outPerM"));
}

fn counts(v: &Value) -> Option<TokenCounts> {
    v.as_object().map(|_| TokenCounts {
        input: v["input"].as_f64(),
        output: v["output"].as_f64(),
    })
}

fn ledger(v: &Value) -> Option<LedgerLike> {
    v.as_object()?;
    Some(LedgerLike {
        models: v["models"].as_array().map(|ms| {
            ms.iter()
                .map(|m| LedgerModel {
                    model: m["model"].as_str().expect("ledger model id").to_string(),
                    tokens: counts(&m["tokens"]),
                    cost: counts(&m["cost"]),
                })
                .collect()
        }),
        totals: v["totals"].as_object().map(|_| LedgerTotals {
            cache_hit_rate: v["totals"]["cacheHitRate"].as_f64(),
        }),
    })
}

pub(crate) fn run(fx: &Value) {
    for (i, c) in fx["list_price"]
        .as_array()
        .expect("list_price cases")
        .iter()
        .enumerate()
    {
        let id = c["in"].as_str().expect("model id");
        price(
            list_price(id),
            &c["out"],
            &format!("list_price case {i} ({id:?})"),
        );
    }
    for (i, c) in fx["price_for"]
        .as_array()
        .expect("price_for cases")
        .iter()
        .enumerate()
    {
        let model = c["in"]["model"].as_str().expect("model");
        let l = ledger(&c["in"]["ledger"]);
        let (p, src) = price_for(model, l.as_ref());
        let what = format!("price_for case {i} ({model:?})");
        price(p, &c["out"]["price"], &what);
        let src = match src {
            PriceSource::Actual => "actual",
            PriceSource::List => "list",
        };
        assert_eq!(src, c["out"]["source"], "{what} source");
    }
    for (i, c) in fx["assumed_cache_rate"]
        .as_array()
        .expect("assumed_cache_rate cases")
        .iter()
        .enumerate()
    {
        let l = ledger(&c["in"]);
        close(
            assumed_cache_rate(l.as_ref()),
            &c["out"],
            &format!("assumed_cache_rate case {i}: in {}", c["in"]),
        );
    }
}
