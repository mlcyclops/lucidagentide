// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_features::ask_lucid_features::{
    ASK_FEATURES, ASK_FEATURES_BRIEF, FeatureOffer, FeatureSignals, add_seen, feature_question,
    features_from_surfaces, parse_seen, unused_features, unused_features_context,
};
use serde_json::{Value, json};

use crate::check;

fn strings(v: &Value) -> Vec<String> {
    let all = v.as_array().expect("an array of strings");
    all.iter()
        .map(|s| s.as_str().expect("a string").to_owned())
        .collect()
}

fn signals(i: &Value) -> FeatureSignals {
    let flag = |k: &str| i[k].as_bool().expect(k);
    FeatureSignals {
        seen: strings(&i["seen"]),
        lanes: usize::try_from(i["lanes"].as_u64().expect("lanes")).expect("small"),
        orbit_goal: flag("orbitGoal"),
        knowledge: flag("knowledge"),
        season_on: flag("seasonOn"),
        auto_archive: flag("autoArchive"),
        local_models: flag("localModels"),
    }
}

fn catalog() -> Vec<Value> {
    ASK_FEATURES
        .iter()
        .map(|f| {
            let (view, setting) = match f.offer {
                FeatureOffer::View(v) => (json!(v.as_str()), Value::Null),
                FeatureOffer::Setting(k, v) => (Value::Null, json!([k.as_str(), v])),
                _ => (Value::Null, Value::Null),
            };
            json!([
                f.id,
                f.title,
                f.pitch,
                f.surfaces,
                view,
                setting,
                feature_question(f)
            ])
        })
        .collect()
}

pub(crate) fn run(m: &Value) {
    check(m, "parse_seen", |i| json!(parse_seen(i.as_str())));
    check(m, "add_seen", |i| {
        let (seen, changed) = add_seen(&strings(&i["seen"]), &strings(&i["ids"]));
        json!({ "seen": seen, "changed": changed })
    });
    check(m, "surfaces", |i| {
        json!(features_from_surfaces(&strings(i)))
    });
    check(m, "unused", |i| {
        let left: Vec<&str> = unused_features(&signals(i)).iter().map(|f| f.id).collect();
        json!(left)
    });
    check(m, "context", |i| {
        let c = unused_features_context(i);
        json!({ "text": c.text, "features": c.features })
    });
    check(
        m,
        "constants",
        |_| json!({ "brief": ASK_FEATURES_BRIEF, "catalog": catalog() }),
    );
}
