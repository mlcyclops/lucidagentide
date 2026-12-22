// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/local_providers.test.ts` (pure tests only; `settings_store` persistence tests are out of
//! scope, see the porting map) plus characterization tests whose expected values were taken by running the TS.
use lucid_models::local_providers::*;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

fn model(id: &str) -> LocalModelDef {
    LocalModelDef {
        id: id.into(),
        ..Default::default()
    }
}

fn def() -> LocalProviderDef {
    LocalProviderDef {
        id: "lp_dgx_x".into(),
        name: "DGX Spark · Vienna VA".into(),
        omp_provider: "dgx-vienna".into(),
        base_url: "https://10.20.30.40:8000/v1".into(),
        api: LocalProviderApi::OpenaiCompletions,
        auth_kind: LocalAuthKind::Bearer,
        vault_ref: Some("cred_apikey_1_abc".into()),
        header_name: None,
        zone: Zone::Internal,
        enclave: None,
        models: vec![LocalModelDef {
            id: "llama-3.1-70b-instruct".into(),
            name: Some("Llama 3.1 70B".into()),
            context_window: Some(131_072.0),
            max_tokens: Some(8192.0),
            ..Default::default()
        }],
        enabled: true,
        created_at: 1_700_000_000_000.0,
        updated_at: 1_700_000_000_000.0,
    }
}

fn open() -> LocalProviderDef {
    LocalProviderDef {
        auth_kind: LocalAuthKind::None,
        vault_ref: None,
        ..def()
    }
}

fn refs(r: &[&str]) -> BTreeSet<String> {
    r.iter().map(std::string::ToString::to_string).collect()
}

fn joined(d: &LocalProviderDef) -> String {
    validate_local_provider(d).join(",")
}

fn glm_compat() -> LocalModelCompat {
    LocalModelCompat {
        thinking_format: Some("qwen-chat-template".into()),
        reasoning_content_field: Some("reasoning".into()),
        supports_reasoning_effort: Some(false),
    }
}

/// enrichModelFromCatalog({ id: "amazon/ergo-1.0" }) as computed by running `desktop/renderer/local_presets.ts`.
fn ergo() -> LocalProviderDef {
    LocalProviderDef {
        id: "lp_amazon_ergo_x".into(),
        name: "Amazon Ergo".into(),
        omp_provider: "amazon-ergo".into(),
        base_url: "https://openrouter.ai/api/v1".into(),
        zone: Zone::External,
        vault_ref: Some("cred_apikey_ergo".into()),
        models: vec![LocalModelDef {
            id: "amazon/ergo-1.0".into(),
            name: Some("Amazon Ergo 1.0".into()),
            context_window: Some(1_048_576.0),
            max_tokens: Some(131_072.0),
            reasoning: Some(true),
            ..Default::default()
        }],
        ..def()
    }
}

fn hdr(k: &str, v: &str) -> BTreeMap<String, String> {
    BTreeMap::from([(k.to_string(), v.to_string())])
}

// ── validation (fail-closed) ──

#[test]
fn ts_local_providers_a_well_formed_provider_validates_clean() {
    assert_eq!(validate_local_provider(&def()), Vec::<String>::new());
}

#[test]
fn ts_local_providers_rejects_a_non_http_s_base_url_a_bad_slug_and_no_models() {
    assert!(
        joined(&LocalProviderDef {
            base_url: "ftp://x/y".into(),
            ..def()
        })
        .contains("base URL")
    );
    assert!(
        joined(&LocalProviderDef {
            base_url: "not a url".into(),
            ..def()
        })
        .contains("base URL")
    );
    assert!(
        joined(&LocalProviderDef {
            omp_provider: "Bad ID!".into(),
            ..def()
        })
        .contains("slug")
    );
    assert!(
        joined(&LocalProviderDef {
            models: vec![],
            ..def()
        })
        .contains("at least one model")
    );
}

#[test]
fn ts_local_providers_refuses_a_provider_id_that_would_shadow_a_built_in_vendor() {
    for reserved in ["anthropic", "openai", "gemini"] {
        assert!(RESERVED_PROVIDER_IDS.contains(&reserved));
        assert!(
            joined(&LocalProviderDef {
                omp_provider: reserved.into(),
                ..def()
            })
            .contains("reserved")
        );
    }
}

#[test]
fn ts_local_providers_refuses_any_asksage_provider_id_cui_lockdown_treats_that() {
    assert!(
        joined(&LocalProviderDef {
            omp_provider: "asksage-openai".into(),
            ..def()
        })
        .contains("reserved")
    );
}

#[test]
fn ts_local_providers_an_enclave_host_cannot_be_on_the_public_internet() {
    assert_eq!(
        validate_local_provider(&LocalProviderDef {
            enclave: Some(true),
            ..def()
        }),
        Vec::<String>::new()
    );
    assert!(
        joined(&LocalProviderDef {
            enclave: Some(true),
            zone: Zone::External,
            ..def()
        })
        .contains("enclave")
    );
}

#[test]
fn ts_local_providers_duplicate_model_ids_and_non_positive_context_windows_are_caught() {
    assert!(
        joined(&LocalProviderDef {
            models: vec![model("m"), model("m")],
            ..def()
        })
        .contains("duplicate model id")
    );
    let zero = LocalModelDef {
        context_window: Some(0.0),
        ..model("m")
    };
    assert!(
        joined(&LocalProviderDef {
            models: vec![zero],
            ..def()
        })
        .contains("contextWindow")
    );
}

#[test]
fn ts_local_providers_a_pasted_secret_in_a_text_field_is_rejected_guardrail() {
    let hit = scan_for_inline_secret(&LocalProviderDef {
        name: "key sk-abcdefghijklmnopqrstuvwx".into(),
        ..def()
    });
    assert!(hit.expect("hit").contains("OpenAI"));
    let d = LocalProviderDef {
        base_url: "https://h/v1".into(),
        name: "AKIAABCDEFGHIJKLMNOP box".into(),
        ..def()
    };
    assert!(joined(&d).contains("vault"));
    assert_eq!(scan_for_inline_secret(&def()), None);
}

// ── runnability ──

#[test]
fn ts_local_providers_bearer_apikey_providers_need_a_secret_open_providers_don_t() {
    assert!(provider_runnable(&open(), false).ok);
    assert_eq!(
        provider_runnable(&def(), false),
        Runnable {
            ok: false,
            reason: Some("needs a credential in the vault".into())
        }
    );
    assert!(provider_runnable(&def(), true).ok);
}

#[test]
fn ts_local_providers_a_disabled_provider_is_never_runnable() {
    assert_eq!(
        provider_runnable(
            &LocalProviderDef {
                enabled: false,
                ..def()
            },
            true
        ),
        Runnable {
            ok: false,
            reason: Some("disabled".into())
        }
    );
}

// ── omp config overlay emission ──

#[test]
fn ts_local_providers_emits_the_exact_provider_model_shape_omp_loads_with_the() {
    let r = to_omp_config_overlay(&[def()], &|_| Some("SECRET-TOKEN".into()));
    assert_eq!(r.included, vec!["dgx-vienna"]);
    let p = &r.overlay.providers["dgx-vienna"];
    assert_eq!(p.base_url, "https://10.20.30.40:8000/v1");
    assert_eq!(p.api, LocalProviderApi::OpenaiCompletions);
    assert_eq!(p.api_key.as_deref(), Some("SECRET-TOKEN"));
    let m = &p.models[0];
    assert_eq!(m.id, "llama-3.1-70b-instruct");
    assert_eq!(m.name, "Llama 3.1 70B");
    assert!(!m.reasoning);
    assert_eq!(m.input, vec!["text"]);
    assert!(m.supports_tools);
    assert_eq!(m.context_window, 131_072.0);
    assert_eq!(m.max_tokens, 8192.0);
    assert_eq!(
        m.cost,
        OmpCost {
            input: 0.0,
            output: 0.0,
            cache_read: 0.0,
            cache_write: 0.0
        }
    );
}

#[test]
fn ts_local_providers_a_custom_apikey_header_goes_to_headers_not_apikey() {
    let e = to_omp_provider_entry(
        &LocalProviderDef {
            auth_kind: LocalAuthKind::Apikey,
            header_name: Some("X-API-Key".into()),
            ..def()
        },
        Some("K"),
    );
    assert_eq!(e.headers, Some(hdr("X-API-Key", "K")));
    assert_eq!(e.api_key, None);
}

#[test]
fn ts_local_providers_open_no_auth_provider_emits_auth_none_omp_requires_it() {
    let llava = LocalModelDef {
        vision: Some(true),
        ..model("llava")
    };
    let e = to_omp_provider_entry(
        &LocalProviderDef {
            models: vec![llava],
            ..open()
        },
        None,
    );
    assert_eq!(e.auth, Some("none"));
    assert_eq!(e.api_key, None);
    assert_eq!(e.headers, None);
    assert_eq!(e.models[0].input, vec!["text", "image"]);
}

#[test]
fn ts_local_providers_fail_closed_a_secret_requiring_provider_with_no_secret_is() {
    let r = to_omp_config_overlay(&[def()], &|_| None);
    assert_eq!(r.included, Vec::<String>::new());
    assert!(!r.overlay.providers.contains_key("dgx-vienna"));
    assert_eq!(r.skipped[0].id, "dgx-vienna");
}

#[test]
fn ts_local_providers_disabled_providers_are_excluded_from_the_overlay() {
    let r = to_omp_config_overlay(
        &[LocalProviderDef {
            enabled: false,
            ..def()
        }],
        &|_| Some("S".into()),
    );
    assert_eq!(r.included, Vec::<String>::new());
}

// ── runtime overlay (secure env-ref delivery) ──

#[test]
fn ts_local_providers_authed_provider_references_its_secret_by_env_var_name_never() {
    let r = to_omp_runtime_overlay(&[def()], &refs(&["cred_apikey_1_abc"]));
    assert_eq!(r.included, vec!["dgx-vienna"]);
    assert_eq!(
        r.overlay.providers["dgx-vienna"].api_key.as_deref(),
        Some("LUCID_LP_DGX_VIENNA_KEY")
    );
    assert_eq!(r.env, hdr("LUCID_LP_DGX_VIENNA_KEY", "cred_apikey_1_abc"));
    assert_eq!(
        provider_env_var("dgx-vienna", "lp_dgx_x"),
        "LUCID_LP_DGX_VIENNA_KEY"
    );
}

#[test]
fn ts_local_providers_open_provider_needs_no_env_a_custom_apikey_header_references() {
    let o = to_omp_runtime_overlay(&[open()], &refs(&[]));
    assert_eq!(o.overlay.providers["dgx-vienna"].auth, Some("none"));
    assert!(o.env.is_empty());
    let h = to_omp_runtime_overlay(
        &[LocalProviderDef {
            auth_kind: LocalAuthKind::Apikey,
            header_name: Some("X-API-Key".into()),
            ..def()
        }],
        &refs(&["cred_apikey_1_abc"]),
    );
    assert_eq!(
        h.overlay.providers["dgx-vienna"].headers,
        Some(hdr("X-API-Key", "LUCID_LP_DGX_VIENNA_KEY"))
    );
}

#[test]
fn ts_local_providers_fail_closed_an_authed_provider_whose_vault_ref_is_not_available() {
    let r = to_omp_runtime_overlay(&[def()], &refs(&[]));
    assert_eq!(r.included, Vec::<String>::new());
    assert!(r.env.is_empty());
    assert_eq!(r.skipped[0].id, "dgx-vienna");
}

#[test]
fn ts_local_providers_unsupported_basic_auth_is_skipped_never_mis_emitted_as_a() {
    let r = to_omp_runtime_overlay(
        &[LocalProviderDef {
            auth_kind: LocalAuthKind::Basic,
            ..def()
        }],
        &refs(&["cred_apikey_1_abc"]),
    );
    assert_eq!(r.included, Vec::<String>::new());
    assert_eq!(
        r.skipped[0],
        Skipped {
            id: "dgx-vienna".into(),
            reason: "basic auth is not yet supported".into()
        }
    );
}

// ── providerModelsUrl ──

#[test]
fn ts_local_providers_appends_models_to_the_base_trimming_trailing_slashes_null() {
    assert_eq!(
        provider_models_url("http://localhost:11434/v1").as_deref(),
        Some("http://localhost:11434/v1/models")
    );
    assert_eq!(
        provider_models_url("https://10.0.0.1:8000/v1/").as_deref(),
        Some("https://10.0.0.1:8000/v1/models")
    );
    assert_eq!(provider_models_url("not-a-url"), None);
}

// ── egress proposal + url parsing ──

#[test]
fn ts_local_providers_an_internal_ip_endpoint_proposes_an_ip_whitelist_entry_carrying() {
    assert_eq!(
        egress_proposal(&def()),
        Some(EgressProposal {
            kind: EgressKind::Ip,
            pattern: "10.20.30.40".into(),
            zone: Zone::Internal,
            vault_ref: Some("cred_apikey_1_abc".into()),
            auth_kind: LocalAuthKind::Bearer,
        })
    );
}

#[test]
fn ts_local_providers_a_hostname_endpoint_proposes_a_domain_entry_localhost_ollama_with() {
    let p = egress_proposal(&LocalProviderDef {
        base_url: "http://localhost:11434/v1".into(),
        ..open()
    });
    assert_eq!(
        p,
        Some(EgressProposal {
            kind: EgressKind::Domain,
            pattern: "localhost".into(),
            zone: Zone::Internal,
            vault_ref: None,
            auth_kind: LocalAuthKind::None,
        })
    );
}

#[test]
fn ts_local_providers_hostfrombaseurl_rejects_non_http_s_and_detects_ips() {
    assert_eq!(
        host_from_base_url("https://api.corp.internal:8443/v1"),
        Some(HostInfo {
            host: "api.corp.internal".into(),
            port: "8443".into(),
            is_ip: false
        })
    );
    assert!(
        host_from_base_url("http://127.0.0.1:11434/v1")
            .expect("host")
            .is_ip
    );
    assert_eq!(host_from_base_url("file:///etc/passwd"), None);
}

// ── ids ──

#[test]
fn ts_local_providers_slugify_newlocalproviderid_are_deterministic_given_now() {
    assert_eq!(slugify("DGX Spark · Vienna VA"), "dgx_spark_vienna_va");
    let id = new_local_provider_id("Ollama Box", 1_700_000_000_000.0);
    let tail = id.strip_prefix("lp_ollama_box_").expect("prefix");
    assert!(
        !tail.is_empty()
            && tail
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()),
        "{id}"
    );
}

// ── vaultBindingReasons ──

#[test]
fn ts_local_providers_no_ref_the_provider_s_own_lpkey_ref_or_an_unchanged() {
    let yes = |_: &str| Some(true);
    assert_eq!(
        vault_binding_reasons(
            &LocalProviderDef {
                vault_ref: None,
                ..def()
            },
            &[],
            &yes
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        vault_binding_reasons(
            &LocalProviderDef {
                vault_ref: Some("lpkey_lp_dgx_x".into()),
                ..def()
            },
            &[],
            &yes
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        vault_binding_reasons(&def(), &[def()], &yes),
        Vec::<String>::new()
    );
}

#[test]
fn ts_local_providers_a_held_unreadable_or_elsewhere_bound_name_needs_a_confirm() {
    let no = |_: &str| Some(false);
    assert_eq!(
        vault_binding_reasons(&def(), &[], &no),
        Vec::<String>::new()
    );
    assert_eq!(
        vault_binding_reasons(&def(), &[], &|_| Some(true)),
        vec!["the vault already holds cred_apikey_1_abc"]
    );
    assert_eq!(
        vault_binding_reasons(&def(), &[], &|_| None),
        vec!["the vault could not be read to check cred_apikey_1_abc"]
    );
    assert_eq!(
        vault_binding_reasons(
            &LocalProviderDef {
                base_url: "https://10.20.30.41/v1".into(),
                ..def()
            },
            &[def()],
            &no
        ),
        vec![
            "DGX Spark · Vienna VA sent vault entry cred_apikey_1_abc to https://10.20.30.40:8000; this save sends vault entry cred_apikey_1_abc to https://10.20.30.41"
        ]
    );
    let fresh = LocalProviderDef {
        vault_ref: Some("FRESH_NAME_KEY".into()),
        ..def()
    };
    assert_eq!(
        vault_binding_reasons(&fresh, &[def()], &no),
        vec![
            "DGX Spark · Vienna VA sent vault entry cred_apikey_1_abc to https://10.20.30.40:8000; this save sends vault entry FRESH_NAME_KEY to https://10.20.30.40:8000"
        ]
    );
    assert_eq!(
        vault_binding_reasons(&fresh, &[open()], &no),
        Vec::<String>::new()
    );
    let other = LocalProviderDef {
        id: "lp_other".into(),
        name: "Other".into(),
        base_url: "https://10.9.9.9/v1".into(),
        ..def()
    };
    assert_eq!(
        vault_binding_reasons(&def(), &[other], &no),
        vec!["cred_apikey_1_abc is already sent to https://10.9.9.9 by Other"]
    );
    let twin = LocalProviderDef {
        id: "lp_twin".into(),
        ..def()
    };
    assert_eq!(
        vault_binding_reasons(&def(), &[twin], &no),
        Vec::<String>::new()
    );
}

// ── model compat sanitation ──

#[test]
fn ts_local_providers_keeps_the_values_omp_s_openaicompatschema_accepts() {
    assert_eq!(
        sanitize_model_compat(Some(&glm_compat())),
        Some(glm_compat())
    );
}

#[test]
fn ts_local_providers_drops_a_value_outside_the_schema_s_enum_rather_than_letting() {
    // TS also passes supportsReasoningEffort: "yes"; a non-boolean is unrepresentable in Rust (None).
    let dirty = LocalModelCompat {
        thinking_format: Some("glm-native".into()),
        reasoning_content_field: Some("reasoning".into()),
        supports_reasoning_effort: None,
    };
    assert_eq!(
        sanitize_model_compat(Some(&dirty)),
        Some(LocalModelCompat {
            reasoning_content_field: Some("reasoning".into()),
            ..Default::default()
        })
    );
}

#[test]
fn ts_local_providers_collapses_to_undefined_when_nothing_survives_so_no_empty_compat() {
    assert_eq!(
        sanitize_model_compat(Some(&LocalModelCompat::default())),
        None
    );
    assert_eq!(sanitize_model_compat(None), None);
    let nope = LocalModelCompat {
        thinking_format: Some("nope".into()),
        ..Default::default()
    };
    assert_eq!(sanitize_model_compat(Some(&nope)), None);
}

#[test]
fn ts_local_providers_the_overlay_omits_compat_on_models_that_have_none_and() {
    let glm = LocalModelDef {
        reasoning: Some(true),
        compat: Some(glm_compat()),
        ..model("glm-5.3-flash")
    };
    let entry = to_omp_provider_entry(
        &LocalProviderDef {
            models: vec![model("plain"), glm],
            ..open()
        },
        None,
    );
    assert_eq!(entry.models[0].compat, None);
    assert_eq!(entry.models[1].compat, Some(glm_compat()));
}

// ── parseDiscoveredModels ──

fn ids_ctx(r: &DiscoveryResult) -> Vec<(String, Option<f64>)> {
    r.models
        .iter()
        .map(|m| (m.id.clone(), m.context_window))
        .collect()
}

fn pairs(v: &[(&str, Option<f64>)]) -> Vec<(String, Option<f64>)> {
    v.iter().map(|(i, c)| (i.to_string(), *c)).collect()
}

#[test]
fn ts_local_providers_reads_a_real_vllm_payload_taking_the_window_from_max() {
    let body = json!({ "object": "list", "data": [
        { "id": "glm-5.3-flash", "object": "model", "owned_by": "vllm", "root": "zai-org/GLM-5.3-Flash", "parent": null, "max_model_len": 131_072, "permission": [] },
        { "id": "qwen3-coder-30b", "object": "model", "owned_by": "vllm", "max_model_len": 262_144 },
    ] });
    let r = parse_discovered_models(&body);
    assert_eq!(
        r.models,
        vec![
            LocalModelDef {
                context_window: Some(131_072.0),
                ..model("glm-5.3-flash")
            },
            LocalModelDef {
                context_window: Some(262_144.0),
                ..model("qwen3-coder-30b")
            },
        ]
    );
    assert_eq!(r.dropped, 0);
}

#[test]
fn ts_local_providers_falls_back_to_context_length_and_leaves_the_window_unset() {
    let r = parse_discovered_models(&json!({ "data": [
        { "id": "a", "context_length": 8000 },
        { "id": "b", "max_model_len": 4096, "context_length": 999 },
        { "id": "c" },
        { "id": "d", "max_model_len": 0 },
        { "id": "e", "max_model_len": -1 },
        { "id": "f", "max_model_len": 1.5 },
        { "id": "g", "max_model_len": "131072" },
    ] }));
    assert_eq!(
        ids_ctx(&r),
        pairs(&[
            ("a", Some(8000.0)),
            ("b", Some(4096.0)),
            ("c", None),
            ("d", None),
            ("e", None),
            ("f", None),
            ("g", None)
        ])
    );
}

#[test]
fn ts_local_providers_drops_ids_that_would_corrupt_the_form_field_or_the() {
    let r = parse_discovered_models(&json!({ "data": [
        { "id": "good" },
        { "id": "has,comma" },
        { "id": "has\nnewline" },
        { "id": "zero\u{200b}width" },
        { "id": "bidi\u{202e}override" },
        { "id": "x".repeat(201) },
        { "id": "  " },
        { "id": 42 },
        { "id": "good" },
        null,
        "not-an-object",
    ] }));
    assert_eq!(r.models, vec![model("good")]);
    assert_eq!(r.dropped, 10);
}

#[test]
fn ts_local_providers_trims_ids_and_preserves_the_server_s_order() {
    let r = parse_discovered_models(&json!({ "data": [{ "id": " b " }, { "id": "a" }] }));
    assert_eq!(
        r.models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        vec!["b", "a"]
    );
}

#[test]
fn ts_local_providers_caps_a_runaway_list_rather_than_filling_the_form_with() {
    let data: Vec<_> = (0..150).map(|i| json!({ "id": format!("m{i}") })).collect();
    let r = parse_discovered_models(&json!({ "data": data }));
    assert_eq!(r.models.len(), 100);
    assert_eq!(r.dropped, 50);
}

#[test]
fn ts_local_providers_a_body_that_is_not_an_openai_model_list_yields_nothing() {
    // TS also passes `undefined`; JSON has no undefined, null covers it.
    for junk in [
        json!(null),
        json!(0),
        json!(""),
        json!("list"),
        json!([]),
        json!({ "data": null }),
        json!({ "data": {} }),
        json!({ "models": [{ "id": "x" }] }),
    ] {
        assert_eq!(
            parse_discovered_models(&junk),
            DiscoveryResult::default(),
            "{junk}"
        );
    }
}

#[test]
fn ts_local_providers_the_byte_cap_is_a_real_bound_the_route_can_enforce() {
    let cap = MAX_DISCOVERY_BYTES;
    assert!(cap > 10_000);
    assert!(cap <= 5_000_000);
    // Port note: a const passes without the impl; pin a todo!() fn so this fails until Impl lands like the rest.
    assert_eq!(
        parse_discovered_models(&json!({ "data": [] })),
        DiscoveryResult::default()
    );
}

// ── discoveryHeaders ──

#[test]
fn ts_local_providers_authenticates_the_way_omp_will_so_a_200_here_predicts() {
    assert_eq!(
        discovery_headers(LocalAuthKind::Bearer, None, Some("tok")),
        hdr("authorization", "Bearer tok")
    );
    assert_eq!(
        discovery_headers(LocalAuthKind::Apikey, Some("X-Api-Key"), Some("tok")),
        hdr("X-Api-Key", "tok")
    );
    assert_eq!(
        discovery_headers(LocalAuthKind::Apikey, Some("Authorization"), Some("tok")),
        hdr("authorization", "Bearer tok")
    );
    assert_eq!(
        discovery_headers(LocalAuthKind::Apikey, None, Some("tok")),
        hdr("authorization", "Bearer tok")
    );
}

#[test]
fn ts_local_providers_sends_nothing_when_there_is_no_secret_or_the_endpoint() {
    assert!(discovery_headers(LocalAuthKind::Bearer, None, None).is_empty());
    assert!(discovery_headers(LocalAuthKind::Bearer, None, Some("")).is_empty());
    assert!(discovery_headers(LocalAuthKind::None, None, Some("tok")).is_empty());
}

// ── Amazon Ergo 1.0 as its own provider (enrichModelFromCatalog output inlined in ergo()) ──

#[test]
fn ts_local_providers_validates_clean_and_emits_an_overlay_entry_under_its_own() {
    assert_eq!(validate_local_provider(&ergo()), Vec::<String>::new());
    let r = to_omp_config_overlay(&[ergo()], &|_| Some("OR-KEY".into()));
    assert_eq!(r.included, vec!["amazon-ergo"]);
    assert_eq!(
        r.overlay.providers.keys().collect::<Vec<_>>(),
        vec!["amazon-ergo"]
    );
    let p = &r.overlay.providers["amazon-ergo"];
    assert_eq!(p.base_url, "https://openrouter.ai/api/v1");
    assert_eq!(p.api, LocalProviderApi::OpenaiCompletions);
    assert_eq!(p.api_key.as_deref(), Some("OR-KEY"));
    let m = &p.models[0];
    assert_eq!(
        (
            m.id.as_str(),
            m.name.as_str(),
            m.reasoning,
            m.supports_tools
        ),
        ("amazon/ergo-1.0", "Amazon Ergo 1.0", true, true)
    );
    assert_eq!((m.context_window, m.max_tokens), (1_048_576.0, 131_072.0));
}

#[test]
fn ts_local_providers_the_runtime_overlay_references_the_key_by_env_var_name() {
    let r = to_omp_runtime_overlay(&[ergo()], &refs(&["cred_apikey_ergo"]));
    assert_eq!(r.included, vec!["amazon-ergo"]);
    assert_eq!(
        r.overlay.providers.keys().collect::<Vec<_>>(),
        vec!["amazon-ergo"]
    );
    assert_eq!(
        r.overlay.providers["amazon-ergo"].api_key.as_deref(),
        Some("LUCID_LP_AMAZON_ERGO_KEY")
    );
    assert_eq!(r.env, hdr("LUCID_LP_AMAZON_ERGO_KEY", "cred_apikey_ergo"));
}

#[test]
fn ts_local_providers_the_same_endpoint_filed_under_the_built_in_openrouter_id() {
    let d = LocalProviderDef {
        omp_provider: "openrouter".into(),
        ..ergo()
    };
    assert!(joined(&d).contains("reserved"));
    let r = to_omp_runtime_overlay(&[d], &refs(&["cred_apikey_ergo"]));
    assert_eq!(r.included, Vec::<String>::new());
    assert_eq!(r.skipped[0].id, "openrouter");
}

// ── characterization (expected values taken by running the TS with bun) ──

#[test]
fn characterization_host_from_base_url_whatwg_normalization() {
    let h = |u: &str| host_from_base_url(u).map(|h| (h.host, h.port, h.is_ip));
    let t = |a: &str, b: &str, c: bool| Some((a.to_string(), b.to_string(), c));
    assert_eq!(
        h("https://user:pass@host.com:443/x"),
        t("host.com", "", false)
    );
    assert_eq!(h("https://h:80/v1"), t("h", "80", false));
    assert_eq!(h("http://[2001:DB8::1]/"), t("[2001:db8::1]", "", true));
    assert_eq!(
        h("http://[::ffff:1.2.3.4]/"),
        t("[::ffff:102:304]", "", true)
    );
    assert_eq!(h("http://0x7f.1/"), t("127.0.0.1", "", true));
    assert_eq!(h("http://1.2.3/"), t("1.2.0.3", "", true));
    assert_eq!(h("http://münchen.de/v1"), t("xn--mnchen-3ya.de", "", false));
    assert_eq!(h("http://ＥＸＡＭＰＬＥ.com/"), t("example.com", "", false));
    assert_eq!(h("HTTPS://Host.COM.:8443/x"), t("host.com.", "8443", false));
    assert_eq!(h("http:\\\\host\\path"), t("host", "", false));
    assert_eq!(h("http://ho\tst.com/"), t("host.com", "", false));
    assert_eq!(h("https:///x"), t("x", "", false));
    assert_eq!(h("http://999.1.1.1/"), None);
    assert_eq!(h("http://1.2.3.4.5/"), None);
    assert_eq!(h("http://example.com:65536/"), None);
    assert_eq!(h("ws://x.com/"), None);
}

#[test]
fn characterization_base_url_origin_drops_default_port_keeps_brackets() {
    assert_eq!(
        base_url_origin("http://h:80/v1").as_deref(),
        Some("http://h")
    );
    assert_eq!(
        base_url_origin("http://h:443").as_deref(),
        Some("http://h:443")
    );
    assert_eq!(
        base_url_origin("http://[::1]:8080/v1").as_deref(),
        Some("http://[::1]:8080")
    );
    assert_eq!(
        base_url_origin("  http://x.com/v1//  ").as_deref(),
        Some("http://x.com")
    );
    assert_eq!(base_url_origin("ftp://x/y"), None);
}

#[test]
fn characterization_provider_models_url_trims_whitespace_and_keeps_query() {
    assert_eq!(
        provider_models_url("  http://x.com/v1//  ").as_deref(),
        Some("http://x.com/v1/models")
    );
    assert_eq!(
        provider_models_url("http://x.com?q=1").as_deref(),
        Some("http://x.com?q=1/models")
    );
    assert_eq!(
        provider_models_url("HTTP://EXAMPLE.COM/V1").as_deref(),
        Some("HTTP://EXAMPLE.COM/V1/models")
    );
}

#[test]
fn characterization_new_local_provider_id_js_number_to_base36() {
    assert_eq!(
        new_local_provider_id("Ollama Box", 1_700_000_000_000.0),
        "lp_ollama_box_loyw3v28"
    );
    assert_eq!(new_local_provider_id("", 36.0), "lp_provider_10");
    assert_eq!(new_local_provider_id("x", -0.5), "lp_x_-1");
    assert_eq!(new_local_provider_id("x", -0.0), "lp_x_0");
    assert_eq!(new_local_provider_id("x", f64::NAN), "lp_x_NaN");
    assert_eq!(
        new_local_provider_id("x", f64::NEG_INFINITY),
        "lp_x_-Infinity"
    );
    assert_eq!(
        new_local_provider_id("x", 9_007_199_254_740_992.0),
        "lp_x_2gosa7pa2gw"
    );
}

#[test]
fn characterization_slugify_and_env_var_js_case_mapping() {
    assert_eq!(slugify("\u{212A}elvin"), "kelvin");
    assert_eq!(slugify("İstanbul"), "i_stanbul");
    assert_eq!(slugify("ﬁle"), "le");
    assert_eq!(slugify("--x--"), "x");
    assert_eq!(provider_env_var("straße", "x"), "LUCID_LP_STRASSE_KEY");
    assert_eq!(provider_env_var("ﬁle", "x"), "LUCID_LP_FILE_KEY");
    assert_eq!(provider_env_var("", "lp_dgx_x"), "LUCID_LP_LP_DGX_X_KEY");
    assert_eq!(provider_env_var("-lead-", "x"), "LUCID_LP__LEAD__KEY");
}

#[test]
fn characterization_scan_ascii_word_boundary_and_unicode_space() {
    let k = "abcdefghijklmnopqrstuvwx";
    let scan = |name: String| scan_for_inline_secret(&LocalProviderDef { name, ..def() });
    assert_eq!(scan(format!("xsk-{k}")), None);
    assert_eq!(scan(format!("ésk-{k}")), Some("OpenAI-style key"));
    assert_eq!(scan(format!("sk-{k}é")), Some("OpenAI-style key"));
    assert_eq!(
        scan(format!("BEARER\u{a0}{}", "t".repeat(20))),
        Some("bearer token")
    );
    assert_eq!(
        scan(format!("sk-{k} AKIAABCDEFGHIJKLMNOP")),
        Some("AWS access key id")
    );
}

#[test]
fn characterization_parse_discovered_utf16_length_trim_and_categories() {
    let r = parse_discovered_models(&json!({ "data": [
        { "id": "😀".repeat(100) },
        { "id": "😁".repeat(101) },
        { "id": "soft\u{ad}hyphen" },
        { "id": "unassigned\u{378}" },
        { "id": "private\u{e000}use" },
        { "id": "\u{feff}bom" },
        { "id": "\u{3000}ideo" },
        { "id": "h", "max_model_len": 100_000_000 },
        { "id": "i", "max_model_len": 100_000_001, "context_length": 7 },
        { "id": "l", "max_model_len": null, "context_length": 2 },
    ] }));
    assert_eq!(
        ids_ctx(&r),
        pairs(&[
            (&"😀".repeat(100), None),
            ("bom", None),
            ("ideo", None),
            ("h", Some(100_000_000.0)),
            ("i", Some(7.0)),
            ("l", Some(2.0))
        ])
    );
    assert_eq!(r.dropped, 4);
}

#[test]
fn characterization_validate_trims_like_js_and_orders_errors() {
    assert_eq!(
        validate_local_provider(&LocalProviderDef {
            name: "\u{feff}".into(),
            ..def()
        }),
        vec!["name is required"]
    );
    assert_eq!(
        validate_local_provider(&LocalProviderDef {
            omp_provider: "asksage".into(),
            ..def()
        }),
        vec!["provider id \"asksage\" is reserved for a built-in provider"]
    );
    let bad = LocalModelDef {
        context_window: Some(0.0),
        max_tokens: Some(-1.0),
        ..model("m")
    };
    assert_eq!(
        validate_local_provider(&LocalProviderDef {
            models: vec![bad],
            ..def()
        }),
        vec![
            "model \"m\" contextWindow must be a positive integer",
            "model \"m\" maxTokens must be a positive integer"
        ]
    );
    assert_eq!(
        validate_local_provider(&LocalProviderDef {
            models: vec![model("  "), model(""), model("ok")],
            ..def()
        }),
        vec!["every model needs an id", "every model needs an id"]
    );
}

#[test]
fn characterization_host_confirm_required_message() {
    let e = HostConfirmRequired::new("https://h", "", vec![]);
    assert_eq!(
        e.to_string(),
        "confirm https://h before it receives vault entry (none): "
    );
    let e = HostConfirmRequired::new("o", "k", vec!["a".into(), "b".into()]);
    assert_eq!(
        e.to_string(),
        "confirm o before it receives vault entry k: a; b"
    );
    assert_eq!(
        (e.origin.as_str(), e.vault_ref.as_str(), e.reasons.len()),
        ("o", "k", 2)
    );
}

#[test]
fn characterization_overlay_duplicate_and_label_fallback() {
    let r = to_omp_config_overlay(
        &[
            def(),
            LocalProviderDef {
                id: "lp_2".into(),
                ..def()
            },
            LocalProviderDef {
                omp_provider: String::new(),
                auth_kind: LocalAuthKind::Basic,
                ..def()
            },
        ],
        &|_| Some("S".into()),
    );
    assert_eq!(r.included, vec!["dgx-vienna"]);
    assert_eq!(
        r.skipped,
        vec![
            Skipped {
                id: "dgx-vienna".into(),
                reason: "duplicate provider id".into()
            },
            Skipped {
                id: "lp_dgx_x".into(),
                reason: "basic auth is not yet supported".into()
            },
        ]
    );
    let e = to_omp_provider_entry(
        &LocalProviderDef {
            auth_kind: LocalAuthKind::Apikey,
            header_name: Some(" authorization ".into()),
            ..def()
        },
        Some("K"),
    );
    assert_eq!((e.api_key.as_deref(), e.headers), (Some("K"), None));
    let e = to_omp_provider_entry(
        &LocalProviderDef {
            base_url: "  http://x/v1/  ".into(),
            ..def()
        },
        Some(""),
    );
    assert_eq!(
        (e.base_url.as_str(), e.api_key, e.auth),
        ("http://x/v1/", None, None)
    );
}

#[test]
fn debug_output_redacts_the_api_key_and_header_values() {
    let entry = OmpProviderEntry {
        base_url: "http://h/v1".into(),
        api: LocalProviderApi::OpenaiCompletions,
        auth: None,
        api_key: Some("sk-secret-key".into()),
        headers: Some(std::collections::BTreeMap::from([(
            "x-api-key".to_string(),
            "sk-secret-header".to_string(),
        )])),
        models: vec![],
    };
    let out = format!("{entry:?}");
    assert!(!out.contains("sk-secret"), "{out}");
    assert!(out.contains("x-api-key"), "{out}");
}
