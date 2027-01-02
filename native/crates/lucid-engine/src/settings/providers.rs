// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/local-providers*` and `/api/model-endpoints*`, the models the user serves, and `/api/result-window`, how much
//! of a tool's result such a model sees.
//!
//! The settings say where a provider is and which vault entry holds its key, never the key. An entry goes to a new host
//! only when the request names that host and that entry, which the user saw and said yes to.

use lucid_models::local_providers::{
    HostConfirmRequired, LocalModelCompat, LocalProviderDef, base_url_origin,
    local_provider_own_vault_ref, sanitize_model_compat, validate_local_provider,
    vault_binding_reasons,
};
use lucid_models::model_endpoints::{MAILBOX, Plan, plan_model_endpoint, scan_model_endpoints};
use lucid_models::result_window::{
    ResultWindowSetting, chat_model_context_window, parse_result_window_setting,
    resolve_result_window,
};
use lucid_session::util::{js_number, js_trim};
use lucid_settings::change::Object;
use serde_json::{Map, Value, json};

use super::{Answer, Asked, Routed, SettingsGroup, Stop, done, json_answer, list, on, or, text};
use crate::log::log;
use crate::usage::js;

const PROVIDERS: &str = "localProviders";

/// `listLocalProviders()`.
pub(super) fn all(values: &Object) -> Vec<LocalProviderDef> {
    let listed = list(values, PROVIDERS).iter();
    listed.filter_map(LocalProviderDef::from_json).collect()
}

/// Whether the vault holds `reference`; `None` when it cannot be read.
pub(super) fn vault_has(group: &SettingsGroup, reference: &str) -> Option<bool> {
    let read = group.vault.vault().read();
    let there = read.entries.contains_key(reference);
    read.problem.is_none().then_some(there)
}

/// What a request says yes to: a host and a vault entry.
pub(super) struct Confirmed<'a> {
    origin: Option<&'a str>,
    vault_ref: Option<&'a str>,
}

impl<'a> Confirmed<'a> {
    pub(super) fn of(body: &'a Object) -> Self {
        let word = |key| body.get(key).and_then(Value::as_str);
        Self {
            origin: word("confirmOrigin"),
            vault_ref: word("confirmVaultRef"),
        }
    }

    pub(super) fn is_for(&self, ask: &HostConfirmRequired) -> bool {
        self.origin == Some(&ask.origin) && self.vault_ref == Some(&ask.vault_ref)
    }
}

/// The question as the error of an answer.
pub(super) fn asks(ask: &HostConfirmRequired) -> String {
    format!("confirm {} first: {}", ask.origin, ask.reasons.join("; "))
}

/// The question as data, for a client that asks the user.
pub(super) fn confirm(ask: &HostConfirmRequired) -> Value {
    json!({ "origin": ask.origin, "vaultRef": ask.vault_ref, "reasons": ask.reasons })
}

/// How saving a provider went.
enum Saved {
    /// It is stored like this.
    Yes(Value),
    /// The user has to say yes to the host first.
    Ask(HostConfirmRequired),
    /// It is no provider.
    Invalid,
}

/// A member that is `T` or not there, which `null` counts as; `Err` for anything else.
fn member<'a, T>(
    of: &'a Value,
    key: &str,
    read: impl FnOnce(&'a Value) -> Option<T>,
) -> Result<Option<T>, ()> {
    match of.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => read(value).map(Some).ok_or(()),
    }
}

/// The part of `given` that is stored: known members only, so nothing else comes along. `None` for what has the wrong
/// type, which the original throws at or stores as it is.
fn clean(given: &Value) -> Option<Value> {
    fn trimmed(of: &Value, key: &str) -> Result<Option<String>, ()> {
        let text = member(of, key, Value::as_str)?.map(js_trim);
        Ok(text.filter(|t| !t.is_empty()).map(str::to_owned))
    }
    fn one_of(of: &Value, key: &str, known: &[&str]) -> Result<Value, ()> {
        let word = member(of, key, Value::as_str)?.filter(|w| known.contains(w));
        word.map(Value::from).ok_or(())
    }
    fn number(of: &Value, key: &str) -> Result<Option<Value>, ()> {
        match of.get(key) {
            None => Ok(None),
            Some(n @ Value::Number(_)) => Ok(Some(n.clone())),
            Some(_) => Err(()),
        }
    }
    fn model(given: &Value) -> Result<Value, ()> {
        let mut out = Map::new();
        let mut put = |key: &str, value: Option<Value>| {
            if let Some(value) = value {
                out.insert(key.to_owned(), value);
            }
        };
        let flag = |key: &str| member(given, key, Value::as_bool);
        put("id", member(given, "id", Value::as_str)?.map(Value::from));
        put("name", trimmed(given, "name")?.map(Value::from));
        put("contextWindow", number(given, "contextWindow")?);
        put("maxTokens", number(given, "maxTokens")?);
        for key in ["reasoning", "vision"] {
            put(key, flag(key)?.filter(|on| *on).map(Value::from));
        }
        put("supportsTools", flag("supportsTools")?.map(Value::from));
        let compat = given.get("compat").map(LocalModelCompat::from_json);
        put(
            "compat",
            sanitize_model_compat(compat.as_ref()).map(|c| c.to_json()),
        );
        Ok(out.into())
    }
    fn provider(given: &Value) -> Result<Value, ()> {
        let mut out = Map::new();
        let mut put = |key: &str, value: Option<Value>| {
            if let Some(value) = value {
                out.insert(key.to_owned(), value);
            }
        };
        let word = |key: &str| member(given, key, Value::as_str);
        put("id", Some(word("id")?.ok_or(())?.into()));
        put("name", trimmed(given, "name")?.map(Value::from));
        put("ompProvider", word("ompProvider")?.map(Value::from));
        put("baseUrl", trimmed(given, "baseUrl")?.map(Value::from));
        put("api", Some(one_of(given, "api", &["openai-completions"])?));
        let kinds = ["none", "bearer", "apikey", "basic"];
        put("authKind", Some(one_of(given, "authKind", &kinds)?));
        let vault_ref = word("vaultRef")?.filter(|r| !r.is_empty());
        put("vaultRef", vault_ref.map(Value::from));
        put("headerName", trimmed(given, "headerName")?.map(Value::from));
        let zones = ["internal", "external"];
        put("zone", Some(one_of(given, "zone", &zones)?));
        let enabled = given.get("enabled") != Some(&Value::Bool(false));
        put("enabled", Some(enabled.into()));
        let enclave = member(given, "enclave", Value::as_bool)?;
        put("enclave", enclave.filter(|on| *on).map(Value::from));
        let models = member(given, "models", Value::as_array)?;
        let models: Result<Vec<_>, ()> = models.into_iter().flatten().map(model).collect();
        put("models", Some(models?.into()));
        put("createdAt", number(given, "createdAt")?);
        put("updatedAt", number(given, "updatedAt")?);
        Ok(out.into())
    }
    provider(given).ok()
}

/// `upsertLocalProvider(def, confirmed)`.
fn save(group: &SettingsGroup, given: &Value, confirmed: &Confirmed<'_>) -> Result<Saved, Stop> {
    let Some(entry) = clean(given) else {
        return Ok(Saved::Invalid);
    };
    let Some(def) = LocalProviderDef::from_json(&entry) else {
        return Ok(Saved::Invalid);
    };
    if !validate_local_provider(&def).is_empty() {
        return Ok(Saved::Invalid);
    }
    let own = local_provider_own_vault_ref(&def.id);
    let result = group.update(|values| {
        let reasons = vault_binding_reasons(&def, &all(values), &|r| vault_has(group, r));
        if !reasons.is_empty() {
            let origin = base_url_origin(&def.base_url).unwrap_or_else(|| def.base_url.clone());
            let vault_ref = def.vault_ref.as_deref().unwrap_or_default();
            let ask = HostConfirmRequired::new(&origin, vault_ref, reasons);
            if !confirmed.is_for(&ask) {
                return Err(ask);
            }
        }
        let mut stored = list(values, PROVIDERS).to_vec();
        let old = stored.iter_mut().find(|p| text(p, "id") == Some(&def.id));
        let unnamed = old.as_ref().is_some_and(|old| {
            text(old, "vaultRef") == Some(&own) && def.vault_ref.as_ref() != Some(&own)
        });
        match old {
            Some(old) => *old = entry.clone(),
            None => stored.push(entry.clone()),
        }
        values.insert(PROVIDERS.to_owned(), stored.into());
        Ok(unnamed)
    })?;
    Ok(match result {
        Err(ask) => Saved::Ask(ask),
        Ok(unnamed) => {
            if unnamed {
                drop_own_key(group, &def.id);
            }
            Saved::Yes(entry)
        }
    })
}

/// Deletes the key that was stored for the provider `id` alone, when that is gone or does not name it any more: a later
/// provider of the same id must not take it along to another host.
fn drop_own_key(group: &SettingsGroup, id: &str) {
    let own = local_provider_own_vault_ref(id);
    let named = |values: &Object| {
        let mut stored = list(values, PROVIDERS).iter();
        stored.any(|p| text(p, "id") == Some(id) && text(p, "vaultRef") == Some(&own))
    };
    match group.values() {
        Ok(values) if named(&values) => {}
        Ok(_) => {
            if let Err(e) = group.vault.delete(&own) {
                log(format_args!(
                    "settings: the key of a provider was not deleted: {e}"
                ));
            }
        }
        Err(_) => log(format_args!(
            "settings: the key of a provider was not deleted: the settings cannot be read"
        )),
    }
}

/// `{ ok: false, error, data: { errors: [error] } }`.
fn failed(error: &str) -> Answer {
    json_answer(&json!({ "ok": false, "error": error, "data": { "errors": [error] } }))
}

pub(super) fn local_providers(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    if !asked.post() {
        let values = group.values()?;
        return Ok(done(json!({ "providers": list(&values, PROVIDERS) })));
    }
    let body = asked.members()?;
    let given = body.get("provider").unwrap_or(&Value::Null);
    let turn = group.in_turn();
    let saved = save(group, given, &Confirmed::of(&body));
    drop(turn);
    Ok(match saved {
        Ok(Saved::Yes(saved)) => {
            // The provider's variable never keeps a key of a host it no longer has.
            group.agent.reload_credentials();
            done(json!({ "saved": true, "id": saved["id"] }))
        }
        Ok(Saved::Ask(ask)) => {
            let error = asks(&ask);
            json_answer(&json!({
                "ok": false,
                "error": error,
                "data": {
                    "errors": [error],
                    "confirm": confirm(&ask),
                },
            }))
        }
        Ok(Saved::Invalid) => failed("could not save the provider"),
        Err(stop) => failed(stop.text()),
    })
}

/// The id a request names, when it is text.
fn id(body: &Object) -> Option<&str> {
    body.get("id").and_then(Value::as_str)
}

pub(super) fn local_providers_delete(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let body = asked.members()?;
    if let Some(id) = id(&body) {
        let _turn = group.in_turn();
        group.update(|values| {
            let mut left = list(values, PROVIDERS).to_vec();
            left.retain(|p| text(p, "id") != Some(id));
            values.insert(PROVIDERS.to_owned(), left.into());
        })?;
        drop_own_key(group, id);
    }
    Ok(done(json!({ "deleted": true })))
}

pub(super) fn local_providers_enable(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let body = asked.members()?;
    if let Some(id) = id(&body) {
        group.update(|values| {
            let stored = values.get_mut(PROVIDERS).and_then(Value::as_array_mut);
            let mut stored = stored.into_iter().flatten();
            if let Some(provider) = stored.find(|p| text(p, "id") == Some(id)) {
                provider["enabled"] = on(&body, "enabled").into();
            }
        })?;
    }
    Ok(done(json!({ "ok": true })))
}

fn plan(group: &SettingsGroup, config: &Value, values: &Object) -> Plan {
    let now = js_number(&json!(js::now_ms()));
    let has = |reference: &str| vault_has(group, reference);
    plan_model_endpoint(config, list(values, PROVIDERS), &has, now)
}

pub(super) fn model_endpoints(group: &SettingsGroup, _asked: &Asked<'_>) -> Routed {
    let scan = scan_model_endpoints(&MAILBOX.iter().fold(group.home.clone(), |p, n| p.join(n)));
    let values = group.values()?;
    let reviews = scan.endpoints.iter();
    let reviews = reviews.map(|config| plan(group, config, &values).review);
    let mut data = scan.to_json();
    data["reviews"] = reviews.collect();
    Ok(done(data))
}

pub(super) fn model_endpoints_add(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let body = asked.members()?;
    let scan = scan_model_endpoints(&MAILBOX.iter().fold(group.home.clone(), |p, n| p.join(n)));
    let wanted = id(&body);
    let mut endpoints = scan.endpoints.iter();
    let Some(config) = endpoints.find(|e| wanted.is_some() && text(e, "id") == wanted) else {
        return Ok(failed("that endpoint file is no longer in the mailbox"));
    };
    let turn = group.in_turn();
    let Plan {
        ref provider,
        ref review,
        ..
    } = plan(group, config, &group.values()?);
    let confirmed = Confirmed::of(&body);
    let action = text(review, "action");
    if action == Some("added") {
        return Ok(done(json!({ "status": "added", "review": review })));
    }
    let asks = !review["confirm"].as_array().is_none_or(Vec::is_empty);
    let covered = text(review, "origin") == confirmed.origin
        && text(review, "vaultRef") == confirmed.vault_ref;
    if asks && !covered {
        return Ok(done(json!({ "status": "confirm", "review": review })));
    }
    let saved = save(group, provider, &confirmed);
    drop(turn);
    Ok(match saved {
        Ok(Saved::Yes(saved)) => {
            group.agent.reload_credentials();
            let status = if action == Some("update") {
                "updated"
            } else {
                "saved"
            };
            done(json!({
                "status": status,
                "review": review,
                "provider": {
                    "id": saved["id"],
                    "name": saved["name"],
                    "vaultRef": saved.get("vaultRef"),
                },
            }))
        }
        Ok(Saved::Ask(_) | Saved::Invalid) => failed("could not add the endpoint"),
        Err(stop) => failed(stop.text()),
    })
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
    if asked.post() {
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
