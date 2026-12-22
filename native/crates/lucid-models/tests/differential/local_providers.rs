// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential runner for `local_providers`. Input encoding: `diff/cases_local_providers.ts` header.
use lucid_models::local_providers::*;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn s(v: &Value) -> String {
    v.as_str().expect("string").to_string()
}

fn opt_s(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

fn opt_f(v: &Value) -> Option<f64> {
    v.as_f64()
}

/// JS number as JSON: integral values serialize without a fraction (matches JSON.stringify).
fn num(f: f64) -> Value {
    if f.is_finite() && f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::as_conversions,
            reason = "guarded: finite, integral, within 2^53"
        )]
        let i = f as i64;
        Value::from(i)
    } else {
        serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number)
    }
}

fn auth_from(v: &Value) -> LocalAuthKind {
    match v.as_str() {
        Some("none") => LocalAuthKind::None,
        Some("bearer") => LocalAuthKind::Bearer,
        Some("apikey") => LocalAuthKind::Apikey,
        Some("basic") => LocalAuthKind::Basic,
        other => panic!("authKind {other:?}"),
    }
}

fn auth_str(a: LocalAuthKind) -> &'static str {
    match a {
        LocalAuthKind::None => "none",
        LocalAuthKind::Bearer => "bearer",
        LocalAuthKind::Apikey => "apikey",
        LocalAuthKind::Basic => "basic",
    }
}

fn zone_str(z: Zone) -> &'static str {
    match z {
        Zone::Internal => "internal",
        Zone::External => "external",
    }
}

fn compat_from(v: &Value) -> Option<LocalModelCompat> {
    v.as_object().map(|o| LocalModelCompat {
        thinking_format: o.get("thinkingFormat").and_then(opt_s),
        reasoning_content_field: o.get("reasoningContentField").and_then(opt_s),
        supports_reasoning_effort: o.get("supportsReasoningEffort").and_then(Value::as_bool),
    })
}

fn compat_json(c: &LocalModelCompat) -> Value {
    let mut o = Map::new();
    if let Some(t) = &c.thinking_format {
        o.insert("thinkingFormat".into(), json!(t));
    }
    if let Some(r) = &c.reasoning_content_field {
        o.insert("reasoningContentField".into(), json!(r));
    }
    if let Some(b) = c.supports_reasoning_effort {
        o.insert("supportsReasoningEffort".into(), json!(b));
    }
    Value::Object(o)
}

fn model_from(v: &Value) -> LocalModelDef {
    LocalModelDef {
        id: s(&v["id"]),
        name: opt_s(&v["name"]),
        context_window: opt_f(&v["contextWindow"]),
        max_tokens: opt_f(&v["maxTokens"]),
        reasoning: v["reasoning"].as_bool(),
        vision: v["vision"].as_bool(),
        supports_tools: v["supportsTools"].as_bool(),
        compat: compat_from(&v["compat"]),
    }
}

fn model_json(m: &LocalModelDef) -> Value {
    let mut o = Map::new();
    o.insert("id".into(), json!(m.id));
    if let Some(n) = &m.name {
        o.insert("name".into(), json!(n));
    }
    if let Some(c) = m.context_window {
        o.insert("contextWindow".into(), num(c));
    }
    if let Some(c) = m.max_tokens {
        o.insert("maxTokens".into(), num(c));
    }
    for (k, b) in [
        ("reasoning", m.reasoning),
        ("vision", m.vision),
        ("supportsTools", m.supports_tools),
    ] {
        if let Some(b) = b {
            o.insert(k.into(), json!(b));
        }
    }
    if let Some(c) = &m.compat {
        o.insert("compat".into(), compat_json(c));
    }
    Value::Object(o)
}

fn def_from(v: &Value) -> LocalProviderDef {
    assert_eq!(v["api"], "openai-completions", "api");
    LocalProviderDef {
        id: s(&v["id"]),
        name: s(&v["name"]),
        omp_provider: s(&v["ompProvider"]),
        base_url: s(&v["baseUrl"]),
        api: LocalProviderApi::OpenaiCompletions,
        auth_kind: auth_from(&v["authKind"]),
        vault_ref: opt_s(&v["vaultRef"]),
        header_name: opt_s(&v["headerName"]),
        zone: match v["zone"].as_str() {
            Some("internal") => Zone::Internal,
            Some("external") => Zone::External,
            other => panic!("zone {other:?}"),
        },
        enclave: v["enclave"].as_bool(),
        models: v["models"]
            .as_array()
            .expect("models")
            .iter()
            .map(model_from)
            .collect(),
        enabled: v["enabled"].as_bool().expect("enabled"),
        created_at: v["createdAt"].as_f64().expect("createdAt"),
        updated_at: v["updatedAt"].as_f64().expect("updatedAt"),
    }
}

fn defs_from(v: &Value) -> Vec<LocalProviderDef> {
    v.as_array().expect("defs").iter().map(def_from).collect()
}

fn entry_json(e: &OmpProviderEntry) -> Value {
    let mut o = Map::new();
    o.insert("baseUrl".into(), json!(e.base_url));
    let LocalProviderApi::OpenaiCompletions = e.api;
    o.insert("api".into(), json!("openai-completions"));
    if let Some(a) = e.auth {
        o.insert("auth".into(), json!(a));
    }
    if let Some(k) = &e.api_key {
        o.insert("apiKey".into(), json!(k));
    }
    if let Some(h) = &e.headers {
        o.insert("headers".into(), json!(h));
    }
    let models: Vec<Value> = e
        .models
        .iter()
        .map(|m| {
            let mut mo = Map::new();
            mo.insert("id".into(), json!(m.id));
            mo.insert("name".into(), json!(m.name));
            mo.insert("reasoning".into(), json!(m.reasoning));
            mo.insert("input".into(), json!(m.input));
            mo.insert("supportsTools".into(), json!(m.supports_tools));
            mo.insert(
                "cost".into(),
                json!({ "input": num(m.cost.input), "output": num(m.cost.output), "cacheRead": num(m.cost.cache_read), "cacheWrite": num(m.cost.cache_write) }),
            );
            mo.insert("contextWindow".into(), num(m.context_window));
            mo.insert("maxTokens".into(), num(m.max_tokens));
            if let Some(c) = &m.compat {
                mo.insert("compat".into(), compat_json(c));
            }
            Value::Object(mo)
        })
        .collect();
    o.insert("models".into(), Value::Array(models));
    Value::Object(o)
}

fn overlay_json(ov: &OmpConfigOverlay) -> Value {
    let p: Map<String, Value> = ov
        .providers
        .iter()
        .map(|(k, e)| (k.clone(), entry_json(e)))
        .collect();
    json!({ "providers": p })
}

fn skipped_json(sk: &[Skipped]) -> Value {
    Value::Array(
        sk.iter()
            .map(|x| json!({ "id": x.id, "reason": x.reason }))
            .collect(),
    )
}

fn opt_json(o: Option<String>) -> Value {
    o.map_or(Value::Null, Value::String)
}

fn check(name: &str, cases: &Value, f: impl Fn(&Value) -> Value) {
    let arr = cases
        .as_array()
        .unwrap_or_else(|| panic!("missing cases for {name}"));
    assert!(!arr.is_empty(), "no cases for {name}");
    for (i, c) in arr.iter().enumerate() {
        let got = f(&c["in"]);
        assert_eq!(got, c["out"], "{name} case {i}: in={}", c["in"]);
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "flat list of differential cases, one block per function"
)]
pub(crate) fn run(fx: &Value) {
    check("sanitizeModelCompat", &fx["sanitizeModelCompat"], |v| {
        sanitize_model_compat(compat_from(v).as_ref()).map_or(Value::Null, |c| compat_json(&c))
    });
    check("slugify", &fx["slugify"], |v| json!(slugify(&s(v))));
    check("newLocalProviderId", &fx["newLocalProviderId"], |v| {
        let now = match &v["now"] {
            Value::String(t) => match t.as_str() {
                "NaN" => f64::NAN,
                "Infinity" => f64::INFINITY,
                "-Infinity" => f64::NEG_INFINITY,
                other => panic!("now {other}"),
            },
            n => n.as_f64().expect("now"),
        };
        json!(new_local_provider_id(&s(&v["name"]), now))
    });
    check("providerModelsUrl", &fx["providerModelsUrl"], |v| {
        opt_json(provider_models_url(&s(v)))
    });
    check("parseDiscoveredModels", &fx["parseDiscoveredModels"], |v| {
        let r = parse_discovered_models(v);
        json!({ "models": r.models.iter().map(model_json).collect::<Vec<_>>(), "dropped": r.dropped })
    });
    check("hostFromBaseUrl", &fx["hostFromBaseUrl"], |v| {
        host_from_base_url(&s(v)).map_or(
            Value::Null,
            |h| json!({ "host": h.host, "port": h.port, "isIp": h.is_ip }),
        )
    });
    check("scanForInlineSecret", &fx["scanForInlineSecret"], |v| {
        json!(scan_for_inline_secret(&def_from(v)))
    });
    check("validateLocalProvider", &fx["validateLocalProvider"], |v| {
        json!(validate_local_provider(&def_from(v)))
    });
    check("baseUrlOrigin", &fx["baseUrlOrigin"], |v| {
        opt_json(base_url_origin(&s(v)))
    });
    check(
        "localProviderOwnVaultRef",
        &fx["localProviderOwnVaultRef"],
        |v| json!(local_provider_own_vault_ref(&s(v))),
    );
    check("vaultBindingReasons", &fx["vaultBindingReasons"], |v| {
        let table = v["vault"].as_object().expect("vault").clone();
        let has = move |r: &str| match table.get(r) {
            None => Some(false),
            Some(Value::Null) => None,
            Some(b) => Some(b.as_bool().expect("bool")),
        };
        json!(vault_binding_reasons(
            &def_from(&v["def"]),
            &defs_from(&v["providers"]),
            &has
        ))
    });
    check("HostConfirmRequired", &fx["HostConfirmRequired"], |v| {
        let reasons: Vec<String> = v["reasons"]
            .as_array()
            .expect("reasons")
            .iter()
            .map(s)
            .collect();
        let e = HostConfirmRequired::new(&s(&v["origin"]), &s(&v["vaultRef"]), reasons);
        json!({ "message": e.to_string(), "origin": e.origin, "vaultRef": e.vault_ref, "reasons": e.reasons })
    });
    check("providerRunnable", &fx["providerRunnable"], |v| {
        let r = provider_runnable(
            &def_from(&v["def"]),
            v["hasSecret"].as_bool().expect("hasSecret"),
        );
        let mut o = Map::new();
        o.insert("ok".into(), json!(r.ok));
        if let Some(reason) = r.reason {
            o.insert("reason".into(), json!(reason));
        }
        Value::Object(o)
    });
    check("toOmpProviderEntry", &fx["toOmpProviderEntry"], |v| {
        let secret = opt_s(&v["secret"]);
        entry_json(&to_omp_provider_entry(
            &def_from(&v["def"]),
            secret.as_deref(),
        ))
    });
    check("toOmpConfigOverlay", &fx["toOmpConfigOverlay"], |v| {
        let table = v["secrets"].as_object().expect("secrets").clone();
        let secret_for = move |r: &str| table.get(r).map(s);
        let r = to_omp_config_overlay(&defs_from(&v["defs"]), &secret_for);
        json!({ "overlay": overlay_json(&r.overlay), "included": r.included, "skipped": skipped_json(&r.skipped) })
    });
    check("providerEnvVar", &fx["providerEnvVar"], |v| {
        json!(provider_env_var(&s(&v["ompProvider"]), &s(&v["id"])))
    });
    check("discoveryHeaders", &fx["discoveryHeaders"], |v| {
        let header = opt_s(&v["headerName"]);
        let secret = opt_s(&v["secret"]);
        let h: BTreeMap<String, String> = discovery_headers(
            auth_from(&v["authKind"]),
            header.as_deref(),
            secret.as_deref(),
        );
        json!(h)
    });
    check("toOmpRuntimeOverlay", &fx["toOmpRuntimeOverlay"], |v| {
        let refs: BTreeSet<String> = v["refs"].as_array().expect("refs").iter().map(s).collect();
        let r = to_omp_runtime_overlay(&defs_from(&v["defs"]), &refs);
        json!({ "overlay": overlay_json(&r.overlay), "env": r.env, "included": r.included, "skipped": skipped_json(&r.skipped) })
    });
    check("egressProposal", &fx["egressProposal"], |v| {
        egress_proposal(&def_from(v)).map_or(Value::Null, |p| {
            let mut o = Map::new();
            o.insert(
                "kind".into(),
                json!(match p.kind {
                    EgressKind::Domain => "domain",
                    EgressKind::Ip => "ip",
                }),
            );
            o.insert("pattern".into(), json!(p.pattern));
            o.insert("zone".into(), json!(zone_str(p.zone)));
            if let Some(r) = p.vault_ref {
                o.insert("vaultRef".into(), json!(r));
            }
            o.insert("authKind".into(), json!(auth_str(p.auth_kind)));
            Value::Object(o)
        })
    });
}
