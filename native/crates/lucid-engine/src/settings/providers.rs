// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/result-window`: how much of a tool's result the model sees, by the Local Provider that serves the chat.

use lucid_models::local_providers::{
    LocalAuthKind, LocalModelDef, LocalProviderApi, LocalProviderDef, Zone,
};
use lucid_models::result_window::{
    ResultWindowSetting, chat_model_context_window, parse_result_window_setting,
    resolve_result_window,
};
use lucid_session::util::truthy;
use lucid_settings::change::Object;
use serde_json::{Value, json};

use super::{Asked, Routed, SettingsGroup, done, list, or, text};

/// A stored provider. What does not fit reads as if it were not there; `None` without an id.
pub(super) fn stored(from: &Value) -> Option<LocalProviderDef> {
    let words = |key| text(from, key).map(str::to_owned);
    let number = |of: &Value, key: &str| of.get(key).and_then(Value::as_f64);
    let model = |m: &Value| {
        let flag = |key: &str| m.get(key).and_then(Value::as_bool);
        Some(LocalModelDef {
            id: text(m, "id")?.to_owned(),
            name: text(m, "name").map(str::to_owned),
            context_window: number(m, "contextWindow"),
            max_tokens: number(m, "maxTokens"),
            reasoning: flag("reasoning"),
            vision: flag("vision"),
            supports_tools: flag("supportsTools"),
            compat: None,
        })
    };
    let models = from.get("models").and_then(Value::as_array);
    Some(LocalProviderDef {
        id: words("id")?,
        name: words("name").unwrap_or_default(),
        omp_provider: words("ompProvider").unwrap_or_default(),
        base_url: words("baseUrl").unwrap_or_default(),
        api: LocalProviderApi::OpenaiCompletions,
        auth_kind: match text(from, "authKind") {
            Some("bearer") => LocalAuthKind::Bearer,
            Some("apikey") => LocalAuthKind::Apikey,
            Some("basic") => LocalAuthKind::Basic,
            _ => LocalAuthKind::None,
        },
        vault_ref: words("vaultRef"),
        header_name: words("headerName"),
        zone: match text(from, "zone") {
            Some("internal") => Zone::Internal,
            _ => Zone::External,
        },
        enclave: from.get("enclave").and_then(Value::as_bool),
        models: models.into_iter().flatten().filter_map(model).collect(),
        enabled: from.get("enabled").is_some_and(truthy),
        created_at: number(from, "createdAt").unwrap_or_default(),
        updated_at: number(from, "updatedAt").unwrap_or_default(),
    })
}

/// `listLocalProviders()`.
pub(super) fn all(values: &Object) -> Vec<LocalProviderDef> {
    let listed = list(values, "localProviders").iter();
    listed.filter_map(stored).collect()
}

fn window_setting(setting: ResultWindowSetting) -> Value {
    match setting {
        ResultWindowSetting::Auto => json!("auto"),
        ResultWindowSetting::Omp => json!("omp"),
        ResultWindowSetting::Kb(kb) => json!(kb),
    }
}

pub(super) fn result_window(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    const KEY: &str = "resultWindow";
    if asked.post {
        let body = asked.members()?;
        let setting = body.get("setting").unwrap_or(&Value::Null);
        // A number is stored as it was sent.
        let next = match parse_result_window_setting(setting) {
            ResultWindowSetting::Auto => None,
            _ => Some(setting.clone()),
        };
        group.update(|values| match next {
            None => _ = values.shift_remove(KEY),
            Some(next) => _ = values.insert(KEY.to_owned(), next),
        })?;
    }
    let values = group.values()?;
    let setting = parse_result_window_setting(values.get(KEY).unwrap_or(&Value::Null));
    let model = or(&values, "lastModel", json!(""));
    let tokens = chat_model_context_window(model.as_str().unwrap_or_default(), &all(&values));
    let window = resolve_result_window(setting, tokens).map(|w| {
        json!({
            "thresholdKb": w.threshold_kb,
            "headKb": w.head_kb,
            "tailKb": w.tail_kb,
            "tailLines": w.tail_lines,
        })
    });
    Ok(done(json!({
        "setting": window_setting(setting),
        "model": model,
        "contextTokens": tokens,
        "window": window,
    })))
}
