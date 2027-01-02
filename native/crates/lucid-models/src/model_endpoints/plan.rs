// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What adding an endpoint to the Local Providers does, and what the user has to say yes to first.

use serde_json::{Map, Value, json};
use url::Url;

use super::{compat, host_class};
use crate::js::trim;
use crate::local_presets::{LocalModelDef, enrich_model_from_catalog};
use crate::local_providers::{
    LocalProviderDef, base_url_origin, new_local_provider_id, slugify, vault_binding_reasons,
};

fn text<'a>(of: &'a Value, key: &str) -> &'a str {
    of.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn flag(of: &Value, key: &str) -> Option<bool> {
    of.get(key).and_then(Value::as_bool)
}

/// A model of the endpoint. What the file says of it counts before what the catalog says.
fn model(declared: &Value) -> Value {
    let known: Map<_, _> = ["id", "name", "contextWindow", "supportsTools"]
        .into_iter()
        .filter_map(|key| Some((key.to_owned(), declared.get(key)?.clone())))
        .collect();
    let known = LocalModelDef::from_json(&known.into());
    let mut out = enrich_model_from_catalog(&known);
    match flag(declared, "reasoning") {
        Some(true) => out.reasoning = Some(true),
        Some(false) => out.reasoning = None,
        None => {}
    }
    let mut out = out.to_json();
    if let Some(compat) = declared.get("compat") {
        out["compat"] = compat.clone();
    }
    out
}

/// The Local Provider an endpoint becomes (`providerFromModelEndpoint`).
fn provider(config: &Value, now: f64) -> Value {
    let auth = &config["auth"];
    let mut out = json!({
        "id": new_local_provider_id(text(config, "id"), now),
        "name": config["label"],
        "ompProvider": slugify(text(config, "id")),
        "baseUrl": config["baseUrl"],
        "api": "openai-completions",
        "authKind": auth["kind"],
    });
    for (key, from) in [("vaultRef", "credentialName"), ("headerName", "headerName")] {
        if let Some(value) = auth.get(from) {
            out[key] = value.clone();
        }
    }
    let models = config["models"].as_array().into_iter().flatten();
    out["zone"] = config["zone"].clone();
    out["models"] = models.map(model).collect();
    out["enabled"] = true.into();
    out["createdAt"] = json!(now);
    out["updatedAt"] = json!(now);
    out
}

fn same_url(a: &str, b: &str) -> bool {
    let plain = |u: &str| trim(u).trim_end_matches('/').to_lowercase();
    plain(a) == plain(b)
}

/// Whether saving `fresh` over `stored` would change nothing.
fn same_facts(stored: &Value, fresh: &Value) -> bool {
    let model = |m: &Value| {
        let number = |key| m.get(key).and_then(Value::as_f64);
        let on = |key| flag(m, key).unwrap_or(false);
        (
            [text(m, "id"), trim(text(m, "name"))].map(str::to_owned),
            [number("contextWindow"), number("maxTokens")],
            [on("reasoning"), on("vision")],
            flag(m, "supportsTools"),
            compat(m),
        )
    };
    let facts = |p: &Value| {
        let models = p.get("models").and_then(Value::as_array);
        let models: Vec<_> = models.into_iter().flatten().map(model).collect();
        let words = ["zone", "authKind", "vaultRef", "headerName"];
        let words = words.map(|key| text(p, key).to_owned());
        (trim(text(p, "name")).to_owned(), words, models)
    };
    same_url(text(stored, "baseUrl"), text(fresh, "baseUrl")) && facts(stored) == facts(fresh)
}

/// What adding an endpoint would do.
#[derive(Debug)]
#[non_exhaustive]
pub struct Plan {
    /// The provider to save.
    pub provider: Value,
    /// What the user is shown of it.
    pub review: Value,
}

/// What adding the endpoint `config` to `providers` would do (`planModelEndpointAdd`). One that was added before is
/// changed in place, never added twice. `vault_has` says whether the vault holds an entry, `None` when it cannot be
/// read.
pub fn plan_model_endpoint(
    config: &Value,
    providers: &[Value],
    vault_has: &dyn Fn(&str) -> Option<bool>,
    now: f64,
) -> Plan {
    let mut fresh = provider(config, now);
    let base_url = text(config, "baseUrl");
    let url = Url::parse(base_url).ok();
    let name = url.as_ref().and_then(Url::host_str).unwrap_or_default();
    let port = url.as_ref().and_then(Url::port);
    let host = port.map_or_else(|| name.to_owned(), |port| format!("{name}:{port}"));
    let class = host_class(name);
    let origin = base_url_origin(base_url).unwrap_or_default();
    let review = |vault_ref: &str, confirm: &[String], action: &str, matched: Option<&Value>| {
        let mut review = json!({
            "id": config["id"],
            "origin": origin,
            "host": host,
            "hostClass": class,
            "vaultRef": vault_ref,
            "confirm": confirm,
            "action": action,
        });
        if let Some(matched) = matched {
            review["provider"] = json!({ "id": matched["id"], "name": matched["name"] });
        }
        review
    };
    let same = providers
        .iter()
        .find(|p| p.get("ompProvider") == fresh.get("ompProvider"));
    let there = match same {
        Some(same) => Some(same).filter(|same| same_facts(same, &fresh)),
        None => providers
            .iter()
            .find(|p| same_url(text(p, "baseUrl"), base_url)),
    };
    if let Some(there) = there {
        return Plan {
            provider: there.clone(),
            review: review(text(there, "vaultRef"), &[], "added", Some(there)),
        };
    }
    let old_origin = same.and_then(|same| base_url_origin(text(same, "baseUrl")));
    let same_origin = old_origin.as_ref() == Some(&origin);
    if let Some(same) = same {
        for key in ["id", "createdAt", "enabled"] {
            fresh[key] = same.get(key).cloned().unwrap_or_default();
        }
        if flag(same, "enclave") == Some(true) && same_origin && fresh["zone"] == "internal" {
            fresh["enclave"] = true.into();
        }
    }
    let vault_ref = text(&fresh, "vaultRef");
    let mut confirm = Vec::new();
    if class == "public" && !same_origin {
        confirm.push(format!(
            "{host} is not this machine or a private-network address"
        ));
    }
    if !vault_ref.is_empty() {
        // Also when nothing holds that name yet: it is not bound to a host unseen.
        confirm.push(format!(
            "it sends the key in vault entry {vault_ref} to {host}"
        ));
    }
    // One with a key that moves and drops it.
    if let Some(same) = same.filter(|same| !text(same, "vaultRef").is_empty())
        && vault_ref.is_empty()
        && !same_origin
    {
        confirm.push(format!(
            "{} sent vault entry {} to {}; this update sends no key to {origin}",
            text(same, "name"),
            text(same, "vaultRef"),
            old_origin.as_deref().unwrap_or("its host"),
        ));
    }
    let typed: Vec<_> = providers
        .iter()
        .filter_map(LocalProviderDef::from_json)
        .collect();
    if let Some(def) = LocalProviderDef::from_json(&fresh) {
        confirm.extend(vault_binding_reasons(&def, &typed, vault_has));
    }
    let action = if same.is_some() { "update" } else { "add" };
    let review = review(vault_ref, &confirm, action, same);
    Plan {
        provider: fresh,
        review,
    }
}
