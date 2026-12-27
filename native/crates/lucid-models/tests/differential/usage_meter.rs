// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential cases from `diff/cases_usage_meter.ts`.
use lucid_models::usage_meter::*;
use serde_json::{Value, json};

const T0: f64 = 1_796_482_800_000.0;

fn each<'a>(fx: &'a Value, f: &str) -> impl Iterator<Item = &'a Value> {
    fx[f].as_array().expect("cases").iter()
}

fn number(v: &Value) -> f64 {
    v.as_f64().expect("number")
}

/// TS writes integral numbers without a fraction; compare every number as f64.
fn normal(v: Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64().expect("finite")),
        Value::Array(a) => a.into_iter().map(normal).collect(),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, normal(v))).collect()),
        other => other,
    }
}

fn window_json(w: &UsageWindow) -> Value {
    json!({
        "id": w.id, "label": w.label, "usedFraction": w.used_fraction, "resetsAt": w.resets_at,
        "limit": w.limit, "remaining": w.remaining, "status": w.status,
    })
}

fn parsed_json(p: &ParsedUsage) -> Value {
    json!({
        "auth": p.auth.as_str(), "windows": p.windows.iter().map(window_json).collect::<Vec<_>>(),
        "status": p.status, "statusResetsAt": p.status_resets_at,
    })
}

fn window_view_json(w: &UsageWindowView) -> Value {
    json!({
        "id": w.id, "label": w.label, "percent": w.percent, "resetsAt": w.resets_at,
        "expired": w.expired, "level": w.level.as_str(), "limit": w.limit, "remaining": w.remaining,
    })
}

fn view_json(v: &UsageMeterView) -> Value {
    let providers: Vec<Value> = v
        .providers
        .iter()
        .map(|p| {
            json!({
                "key": p.key, "provider": p.provider, "name": p.name, "auth": p.auth.as_str(),
                "model": p.model, "observedAt": p.observed_at, "ageMs": p.age_ms, "stale": p.stale,
                "level": p.level.as_str(), "peak": p.peak.as_ref().map(window_view_json),
                "windows": p.windows.iter().map(window_view_json).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({ "providers": providers, "level": v.level.as_str() })
}

pub(crate) fn run(fx: &Value) {
    for c in each(fx, "parse_usage_headers") {
        let got = parse_usage_headers(&c["in"], T0).map(|p| parsed_json(&p));
        assert_eq!(normal(json!(got)), normal(c["out"].clone()), "{}", c["in"]);
    }
    for c in each(fx, "parse_duration") {
        let got = parse_duration(c["in"].as_str().expect("duration"), T0);
        assert_eq!(got, c["out"].as_f64(), "{c}");
    }
    for c in each(fx, "used_percent") {
        assert_eq!(
            Some(used_percent(number(&c["in"]))),
            c["out"].as_f64(),
            "{c}"
        );
    }
    for c in each(fx, "usage_level") {
        let got = usage_level(c["in"]["f"].as_f64(), c["in"]["s"].as_str());
        assert_eq!(json!(got.as_str()), c["out"], "{c}");
    }
    for c in each(fx, "reset_in") {
        assert_eq!(json!(reset_in(c["in"].as_f64(), T0)), c["out"], "{c}");
    }
    for c in each(fx, "seen_ago") {
        assert_eq!(json!(seen_ago(number(&c["in"]))), c["out"], "{c}");
    }
    for c in each(fx, "provider_name") {
        let got = provider_name(c["in"].as_str().expect("id"));
        assert_eq!(json!(got), c["out"], "{c}");
    }
    let mut store = UsageMeterStore::default();
    for c in each(fx, "record") {
        let got = store.record(&c["in"]["report"], number(&c["in"]["now"]));
        assert_eq!(json!(got), c["out"], "{c}");
    }
    for c in each(fx, "view") {
        let view = store.view(number(&c["in"]));
        let got = json!({ "view": view_json(&view), "bar": bar_text(&view) });
        assert_eq!(normal(got), normal(c["out"].clone()), "view at {}", c["in"]);
    }
}
