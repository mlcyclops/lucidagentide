// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/asksage`, `/api/embeddings-config` and the switch of `/api/ratelimits`: endpoints the TypeScript engine
//! calls. What asks one of them is lent to that engine.

use lucid_models::local_providers::{
    HostConfirmRequired, LocalAuthKind, LocalProviderApi, LocalProviderDef, Zone, base_url_origin,
    vault_binding_reasons,
};
use lucid_policy::judgment_policy::{JudgmentProvider, resolve_judgment_provider};
use lucid_policy::lockdown_route::{EnclaveProviderRef, enclave_host_set, lockdown_egress_exempt};
use lucid_policy::managed_config::managed_asksage_only;
use lucid_session::util::{js_number, js_string, js_trim, truthy};
use lucid_settings::change::Object;
use serde_json::{Value, json};

use super::providers::{Confirmed, all, asks, confirm, vault_has};
use super::{Answer, Asked, Routed, SettingsGroup, Stop, done, list, on, or, text};
use crate::usage::js;

const DEFAULT_BASE: &str = "https://api.civ.asksage.ai/server";
const DEFAULT_MODEL: &str = "gpt-5.6-luna";
const DEFAULT_LIMIT: u32 = 200_000;
const BASE: &str = "asksageBaseUrl";
const DATASETS: &str = "asksageDatasets";
const LIMIT: &str = "asksageLimit";
const MODEL: &str = "asksageQueryModel";
const PERSONA: &str = "asksagePersona";
const EMBEDDINGS: &str = "embeddings";

/// `asksageConfig()` without the key.
fn asksage_view(group: &SettingsGroup, values: &Object) -> Value {
    let key = values.get("keys").and_then(|k| k.get("ASKSAGE_API_KEY"));
    let key = key.filter(|key| !key.is_null());
    let from_env = group.env("ASKSAGE_BASE_URL").unwrap_or(DEFAULT_BASE);
    let base = js_string(&or(values, BASE, from_env.into()));
    json!({
        "configured": key.map_or_else(|| group.env("ASKSAGE_API_KEY").is_some(), truthy),
        "base": base.trim_end_matches('/'),
        "only": on(values, "asksageOnly"),
        "limit": or(values, LIMIT, DEFAULT_LIMIT.into()),
        "datasets": or(values, DATASETS, json!([])),
        "queryModel": or(values, MODEL, DEFAULT_MODEL.into()),
        "persona": or(values, PERSONA, "".into()),
    })
}

fn judge(group: &SettingsGroup, values: &Object) -> JudgmentProvider {
    let stored = values.get("judgmentProvider").and_then(Value::as_str);
    let locked = SettingsGroup::asksage_locked(values, &group.policy());
    resolve_judgment_provider(stored, locked).effective
}

/// Sets `key`, or removes it when there is nothing to set.
fn put(values: &mut Object, key: &str, value: Option<Value>) {
    match value {
        Some(value) => _ = values.insert(key.to_owned(), value),
        None => _ = values.shift_remove(key),
    }
}

pub(super) fn asksage(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let before = group.values()?;
    let view = asksage_view(group, &before);
    if !asked.post() {
        return Ok(done(view));
    }
    let body = asked.members()?;
    // For each what is to be stored, `None` for a field without a usable value; the inner `None` removes the setting.
    let given = |field| match body.get(field) {
        Some(Value::String(given)) => Some((!given.is_empty()).then(|| given.as_str().into())),
        _ => None,
    };
    let only = body.get("only").filter(|only| only.is_boolean());
    let limit = body.get("limit").and_then(Value::as_f64);
    let limit = limit.map(|limit| (limit + 0.5).floor().max(0.0));
    let datasets = body.get("datasets").and_then(Value::as_array);
    let datasets = datasets.map(|names| names.iter().map(js_string).collect::<Vec<_>>());
    let changes = [
        (BASE, given("baseUrl")),
        ("asksageOnly", only.cloned().map(Some)),
        (LIMIT, limit.map(|n| (n > 0.0).then(|| whole(n)))),
        (
            DATASETS,
            datasets.map(|d| (!d.is_empty()).then(|| d.into())),
        ),
        (MODEL, given("queryModel")),
        (PERSONA, given("persona")),
    ];
    group.update(|values| {
        for (key, next) in changes {
            if let Some(next) = next {
                put(values, key, next);
            }
        }
    })?;
    let after = group.values()?;
    let now = asksage_view(group, &after);
    // The agent program is given these at its start.
    let given = ["base", "datasets", "queryModel", "persona"];
    let given = given.iter().any(|key| now[key] != view[key]);
    if given {
        group.agent.reload_credentials();
    }
    if given || judge(group, &after) != judge(group, &before) {
        group.agent.restart();
    }
    Ok(done(now))
}

/// A whole number as JavaScript writes it.
fn whole(number: f64) -> Value {
    serde_json::from_str(&format!("{number}")).unwrap_or_else(|_| json!(number))
}

/// `!!desktopEmbedder()`: whether the endpoint is complete, has its key, and may be asked.
fn active(group: &SettingsGroup, values: &Object) -> bool {
    let Some(config) = values.get(EMBEDDINGS) else {
        return false;
    };
    let filled = |key| text(config, key).filter(|v| !js_trim(v).is_empty());
    let (Some(base), Some(_)) = (filled("baseUrl"), filled("model")) else {
        return false;
    };
    let dim = config.get("dim").map_or(f64::NAN, js_number);
    if !config.get("enabled").is_some_and(truthy) || dim.is_nan() || dim <= 0.0 {
        return false;
    }
    let policy = group.policy();
    if SettingsGroup::asksage_locked(values, &policy) {
        let enclaves: Vec<_> = list(values, "localProviders")
            .iter()
            .map(|p| EnclaveProviderRef {
                enabled: p.get("enabled") == Some(&true.into()),
                enclave: p.get("enclave").and_then(Value::as_bool),
                base_url: text(p, "baseUrl").map(str::to_owned),
                omp_provider: String::new(),
            })
            .collect();
        let hosts = enclave_host_set(
            Some(&enclaves),
            managed_asksage_only(policy.policy.config()),
        );
        if !lockdown_egress_exempt(Some(base), &hosts) {
            return false;
        }
    }
    if !matches!(text(config, "authKind"), Some("bearer" | "apikey")) {
        return true;
    }
    let stored = text(config, "vaultRef").filter(|name| !name.is_empty());
    stored.is_some_and(|name| group.vault.get(name).is_some())
        || group.env("LUCID_EMBEDDINGS_KEY").is_some()
}

/// The endpoint as a provider without an id, which no stored one is, for [`vault_binding_reasons`].
fn as_provider(config: &Value) -> LocalProviderDef {
    let kind = text(config, "authKind");
    let sends = matches!(kind, Some("bearer" | "apikey"));
    LocalProviderDef {
        id: String::new(),
        name: "Semantic search".to_owned(),
        omp_provider: String::new(),
        base_url: text(config, "baseUrl").unwrap_or_default().to_owned(),
        api: LocalProviderApi::OpenaiCompletions,
        auth_kind: LocalAuthKind::None,
        vault_ref: text(config, "vaultRef")
            .filter(|_| sends)
            .map(str::to_owned),
        header_name: None,
        zone: Zone::External,
        enclave: None,
        models: Vec::new(),
        enabled: true,
        created_at: 0.0,
        updated_at: 0.0,
    }
}

/// What the user has to say yes to before `next` is stored: a key that is there goes to a host it does not go to yet.
fn to_confirm(
    group: &SettingsGroup,
    values: &Object,
    next: &Value,
    confirmed: &Confirmed<'_>,
) -> Option<HostConfirmRequired> {
    let next = as_provider(next);
    let stored = values.get(EMBEDDINGS).filter(|v| v.is_object());
    let others = stored.map(as_provider).into_iter().chain(all(values));
    let others: Vec<_> = others.collect();
    let reasons = vault_binding_reasons(&next, &others, &|r| vault_has(group, r));
    let origin = base_url_origin(&next.base_url).unwrap_or(next.base_url);
    let ask = HostConfirmRequired::new(&origin, &next.vault_ref.unwrap_or_default(), reasons);
    (!ask.reasons.is_empty() && !confirmed.is_for(&ask)).then_some(ask)
}

fn embeddings_view(group: &SettingsGroup, error: Option<&str>) -> Routed {
    let values = group.values()?;
    let mut out = json!({
        "config": or(&values, EMBEDDINGS, Value::Null),
        "active": active(group, &values),
    });
    if let Some(error) = error {
        out["error"] = error.into();
    }
    Ok(done(out))
}

pub(super) fn embeddings(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    if !asked.post() {
        return embeddings_view(group, None);
    }
    let body = asked.members()?;
    let given = body.get("config").unwrap_or(&Value::Bool(false));
    let next = if given.is_null() {
        None
    } else {
        let field = |key| text(given, key).map(js_trim).filter(|v| !v.is_empty());
        let (Some(base), Some(model)) = (field("baseUrl"), field("model")) else {
            return embeddings_view(group, Some("Base URL and model are required."));
        };
        let kind = text(given, "authKind").filter(|k| matches!(*k, "bearer" | "apikey"));
        let dim = given.get("dim").map_or(f64::NAN, js_number);
        let mut config = json!({
            "enabled": given.get("enabled") != Some(&false.into()),
            "baseUrl": base,
            "model": model,
            // `max` takes the other number for a NaN.
            "dim": whole(dim.floor().max(1.0)),
            "authKind": kind.unwrap_or("none"),
        });
        for key in ["headerName", "vaultRef"] {
            if let Some(text) = text(given, key) {
                config[key] = text.into();
            }
        }
        Some(config)
    };
    let confirmed = Confirmed::of(&body);
    let ask = group.update(|values| {
        let ask = next
            .as_ref()
            .and_then(|next| to_confirm(group, values, next, &confirmed));
        if ask.is_none() {
            put(values, EMBEDDINGS, next);
        }
        ask
    })?;
    if let Some(ask) = ask {
        let mut view = embeddings_view(group, Some(&asks(&ask)))?;
        if let Answer::Json(body) = &mut view {
            let mut answer: Value = serde_json::from_slice(body).map_err(|_| Stop::Unusable)?;
            answer["data"]["confirm"] = confirm(&ask);
            *body = js::stringify(&answer);
        }
        return Ok(view);
    }
    // The key of an endpoint is one of the credentials.
    group.agent.reload_credentials();
    embeddings_view(group, None)
}

/// The switch alone: the limits themselves come from the providers.
pub(super) fn rate_limits(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    if !asked.post() {
        return Err(Stop::Unusable);
    }
    let enabled = on(&asked.members()?, "enabled");
    group.update(|values| put(values, "rateLimitProbe", Some(enabled.into())))?;
    Ok(done(json!({ "enabled": enabled })))
}
