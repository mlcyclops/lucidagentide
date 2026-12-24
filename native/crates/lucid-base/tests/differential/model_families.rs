// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::cmp::Ordering;
use std::collections::HashSet;

use lucid_base::model_families as m;
use lucid_base::model_families::{LocalProviderRef, ModelOption};
use serde_json::{Value, json};

/// The fixture keeps one JSON document per line.
fn parsed<'a>(fx: &'a Value, key: &str) -> impl Iterator<Item = Value> + 'a {
    let rows = fx[key].as_array().expect("fixture rows");
    assert!(!rows.is_empty(), "no {key} rows");
    rows.iter()
        .map(|r| serde_json::from_str(text(r)).expect("fixture row is JSON"))
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn sign(o: Ordering) -> i8 {
    match o {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

fn values(models: &[&ModelOption]) -> Vec<String> {
    models.iter().map(|m| m.value.clone()).collect()
}

#[test]
fn diff_model_families_constants() {
    let fx = super::common::fixture();
    let want: Value =
        serde_json::from_str(fx["model_families"]["constants"].as_str().unwrap()).unwrap();
    let families: Vec<Value> = m::MODEL_FAMILIES
        .iter()
        .chain([&m::OTHER_FAMILY])
        .map(|f| json!([f.id, f.label, f.icon]))
        .collect();
    let got = json!({
        "families": families,
        "asksage": m::ASKSAGE_FAMILY_ORDER,
        "implicit": m::IMPLICIT_LOCAL_PROVIDERS,
        "preferences": m::DEFAULT_MODEL_PREFERENCE.len(),
        "geminiDefault": m::DEFAULT_MODEL_PREFERENCE.iter().position(|p| *p == m::GEMINI_DEFAULT),
    });
    assert_eq!(got, want);
}

#[test]
fn diff_model_families_classification() {
    let fx = super::common::fixture();
    let local: HashSet<&str> = ["dgx-spark", "My Box"].into();
    for row in parsed(&fx["model_families"], "rows") {
        let v = text(&row[0]);
        let bare = v.split_once('/').map_or(v, |(_, t)| t).to_lowercase();
        let mask: u32 = m::DEFAULT_MODEL_PREFERENCE
            .iter()
            .enumerate()
            .filter(|(_, p)| p.matches(&bare))
            .map(|(i, _)| 1 << i)
            .sum();
        let want_gpt = row[7].as_f64();
        assert_eq!(m::gpt_version(v), want_gpt, "gptVersion({v:?})");
        let got = json!([
            v,
            m::family_of(v).id,
            m::provider_prefix_of(v),
            m::is_gov_model(v),
            m::is_embedding_model(v),
            m::is_auxiliary_model(v),
            m::is_china_model(v),
            row[7],
            m::is_rejected_by_provider(v),
            m::is_deprecated_model(v),
            m::capability_tier(v),
            m::is_api_only_model(v),
            m::provider_label_of(v),
            m::is_local_model(v, &local),
            m::is_unconfigured_ambient_model(v, &HashSet::<&str>::new()),
            mask,
        ]);
        assert_eq!(got, row, "{v:?}");
    }
}

#[test]
fn diff_model_families_special_variants() {
    let fx = super::common::fixture();
    for row in parsed(&fx["model_families"], "special") {
        let option = ModelOption::new(text(&row[0]), text(&row[1]));
        assert_eq!(
            Value::from(m::is_special_variant_model(&option)),
            row[2],
            "{option:?}"
        );
    }
}

#[test]
fn diff_model_families_comparators() {
    let fx = super::common::fixture();
    for row in parsed(&fx["model_families"], "pairs") {
        let (a, b) = (text(&row[0]), text(&row[1]));
        let got = json!([
            a,
            b,
            sign(m::cmp_models_newest_first(a, b)),
            sign(m::cmp_models_by_level(a, b))
        ]);
        assert_eq!(got, row, "{a:?} vs {b:?}");
    }
}

#[test]
fn diff_model_families_lists() {
    let fx = super::common::fixture();
    for row in parsed(&fx["model_families"], "lists") {
        let models: Vec<ModelOption> = row["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| ModelOption::new(text(&o["value"]), text(&o["name"])))
            .collect();
        let usage = m::usage_from_sessions(
            row["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| (text(&s["model"]), s["updatedAt"].as_f64().unwrap())),
        );
        let order: Option<Vec<&str>> = row["order"]
            .as_array()
            .map(|o| o.iter().map(text).collect());
        let failed = text(&row["failed"]);
        let rec = m::recommend_fallbacks(failed, &models);
        let providers = [
            LocalProviderRef {
                omp_provider: "dgx-spark".into(),
                enabled: row["enabled"].as_bool().unwrap(),
                models: vec!["glm5".into(), "claude-opus-5".into()],
            },
            LocalProviderRef {
                omp_provider: String::new(),
                enabled: true,
                models: vec!["x".into()],
            },
        ];
        let groups: Vec<Value> = m::group_by_family(&models, order.as_deref())
            .iter()
            .map(|(f, members)| json!([f.id, values(members)]))
            .collect();
        let pending: Vec<String> = m::pending_local_models(&providers, &models)
            .into_iter()
            .map(|p| p.value)
            .collect();
        let got = json!({
            "preferred": m::preferred_default_model(&models, |_| true).map(|o| &o.value),
            "top": m::top_model(&models, |_| true).map(|o| &o.value),
            "sorted": values(&m::sort_gov_first_by_level(&models)),
            "usage": values(&m::order_by_usage(&models, &usage)),
            "groups": groups,
            "same": rec.same_family.map(|o| &o.value),
            "other": rec.other_provider.map(|o| &o.value),
            "filtered": values(&m::filter_models(&models, text(&row["q"]))),
            "local": values(&m::split_local_models(&models, &m::local_prefix_set(&providers)).0),
            "pending": pending,
        });
        for (key, got) in got.as_object().unwrap() {
            assert_eq!(got, &row[key], "{key} for {}", row["models"]);
        }
    }
}

#[test]
fn diff_model_families_restart_hints() {
    let fx = super::common::fixture();
    for row in parsed(&fx["model_families"], "hints") {
        let input = &row[0];
        let hint = m::no_response_restart_hint(m::RestartInput {
            cloud_connected: input["cloudConnected"].as_bool().unwrap(),
            cloud_models_listed: input["cloudModelsListed"].as_bool().unwrap(),
            failed_is_local: input["failedIsLocal"].as_bool().unwrap(),
        });
        assert_eq!(
            json!({"strong": hint.strong, "text": hint.text}),
            row[1],
            "{input}"
        );
    }
}
