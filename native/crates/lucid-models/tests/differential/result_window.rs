// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential cases from `diff/cases_result_window.ts`.
use lucid_models::local_providers::{
    LocalAuthKind, LocalModelDef, LocalProviderApi, LocalProviderDef, Zone,
};
use lucid_models::result_window::*;
use serde_json::{Value, json};

fn each<'a>(fx: &'a Value, f: &str) -> impl Iterator<Item = &'a Value> {
    fx[f].as_array().expect("cases").iter()
}

fn number(v: &Value) -> f64 {
    v.as_f64().expect("number")
}

/// JSON numbers compare by value: TS writes `2`, Rust holds `2.0`.
fn same_window(got: Option<ResultWindow>, want: &Value, case: &Value) {
    let got = got.map(|w| [w.threshold_kb, w.head_kb, w.tail_kb, w.tail_lines]);
    let want = want
        .is_object()
        .then(|| ["thresholdKb", "headKb", "tailKb", "tailLines"].map(|k| number(&want[k])));
    assert_eq!(got, want, "{case}");
}

fn provider(v: &Value) -> LocalProviderDef {
    let name = v["ompProvider"].as_str().expect("ompProvider").to_owned();
    LocalProviderDef {
        id: name.clone(),
        name: name.clone(),
        omp_provider: name,
        base_url: String::new(),
        api: LocalProviderApi::OpenaiCompletions,
        auth_kind: LocalAuthKind::None,
        vault_ref: None,
        header_name: None,
        zone: Zone::Internal,
        enclave: None,
        models: each(v, "models")
            .map(|m| LocalModelDef {
                id: m["id"].as_str().expect("id").to_owned(),
                name: None,
                context_window: m["contextWindow"].as_f64(),
                max_tokens: None,
                reasoning: None,
                vision: None,
                supports_tools: None,
                compat: None,
            })
            .collect(),
        enabled: v["enabled"].as_bool().expect("enabled"),
        created_at: 0.0,
        updated_at: 0.0,
    }
}

fn setting_json(s: ResultWindowSetting) -> Value {
    match s {
        ResultWindowSetting::Auto => json!("auto"),
        ResultWindowSetting::Omp => json!("omp"),
        ResultWindowSetting::Kb(kb) => json!(kb),
    }
}

pub(crate) fn run(fx: &Value) {
    for c in each(fx, "threshold_kb_for_context") {
        let got = threshold_kb_for_context(number(&c["in"]));
        assert_eq!(Some(got), c["out"].as_f64(), "{c}");
    }
    for c in each(fx, "window_for_threshold") {
        let w = window_for_threshold(number(&c["in"]));
        same_window(Some(w), &c["out"], c);
        assert_eq!(
            json!(result_window_overlay_yaml(Some(&w))),
            c["out"]["yaml"],
            "{c}"
        );
    }
    for c in each(fx, "resolve_result_window") {
        let setting = parse_result_window_setting(&c["in"]["setting"]);
        let got = resolve_result_window(setting, c["in"]["tokens"].as_f64());
        same_window(got, &c["out"], c);
    }
    for c in each(fx, "parse_result_window_setting") {
        let got = setting_json(parse_result_window_setting(&c["in"]));
        match c["out"].as_f64() {
            Some(kb) => assert_eq!(got.as_f64(), Some(kb), "{c}"),
            None => assert_eq!(got, c["out"], "{c}"),
        }
    }
    for c in each(fx, "human_bytes") {
        assert_eq!(json!(human_bytes(number(&c["in"]))), c["out"], "{c}");
    }
    let providers: Vec<LocalProviderDef> = each(&fx["providers"][0], "out").map(provider).collect();
    for c in each(fx, "chat_model_context_window") {
        let got = chat_model_context_window(c["in"].as_str().expect("model"), &providers);
        assert_eq!(got, c["out"].as_f64(), "{c}");
    }
    for c in each(fx, "spill_from_raw_output") {
        let want = c["out"].is_object().then(|| ResultSpill {
            stored_bytes: number(&c["out"]["storedBytes"]),
            shown_bytes: number(&c["out"]["shownBytes"]),
            artifact_id: c["out"]["artifactId"].as_str().map(str::to_owned),
        });
        assert_eq!(spill_from_raw_output(&c["in"]), want, "{c}");
    }
}
