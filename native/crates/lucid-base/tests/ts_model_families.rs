// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/model_families.test.ts` (95 tests).

#![expect(
    clippy::assert_is_empty,
    reason = "the TS asserts emptiness directly (toEqual([]) / toBeNull); kept 1:1 in the port test"
)]

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use lucid_base::model_families::{
    ASKSAGE_FAMILY_ORDER, DEFAULT_MODEL_PREFERENCE, LocalProviderRef, MODEL_FAMILIES, ModelOption,
    RestartInput, capability_tier, cmp_models_by_level, cmp_models_newest_first, family_of,
    filter_models, gpt_version, group_by_family, is_api_only_model, is_auxiliary_model,
    is_china_model, is_deprecated_model, is_gov_model, is_local_model, is_rejected_by_provider,
    is_special_variant_model, is_unconfigured_ambient_model, local_prefix_set,
    no_response_restart_hint, order_by_usage, pending_local_models, preferred_default_model,
    provider_allowed_on_platform, provider_label_of, provider_prefix_of, recommend_fallbacks,
    sort_gov_first_by_level, split_local_models, top_model, usage_from_sessions,
};

fn opt(value: &str, name: &str) -> ModelOption {
    ModelOption::new(value, name)
}

fn mk(values: &[&str]) -> Vec<ModelOption> {
    values.iter().map(|v| opt(v, v)).collect()
}

fn ids(models: &[&ModelOption]) -> Vec<String> {
    models.iter().map(|m| m.value.clone()).collect()
}

fn owned_ids(models: &[ModelOption]) -> Vec<String> {
    models.iter().map(|m| m.value.clone()).collect()
}

fn preferred(models: &[ModelOption]) -> Option<&str> {
    preferred_default_model(models, |_| true).map(|m| m.value.as_str())
}

fn top(models: &[ModelOption]) -> Option<&str> {
    top_model(models, |_| true).map(|m| m.value.as_str())
}

fn family(value: &str) -> &'static str {
    family_of(value).id
}

fn group_ids(models: &[ModelOption], order: Option<&[&str]>) -> Vec<&'static str> {
    group_by_family(models, order)
        .iter()
        .map(|(f, _)| f.id)
        .collect()
}

fn set(values: &[&'static str]) -> HashSet<&'static str> {
    values.iter().copied().collect()
}

fn any_preference(id: &str) -> bool {
    DEFAULT_MODEL_PREFERENCE.iter().any(|p| p.matches(id))
}

// ---- familyOf ----

#[test]
fn ts_model_families_classifies_direct_anthropic_models_incl_fable_as_claude() {
    assert_eq!(family("claude-opus-4-8"), "claude");
    assert_eq!(family("claude-fable-5"), "claude");
    assert_eq!(family("claude-haiku-4-5"), "claude");
}

#[test]
fn ts_model_families_o_series_wins_over_the_general_gpt_bucket_order_matters() {
    assert_eq!(family("gpt-o3"), "gpt-o");
    assert_eq!(family("gpt-o4-mini"), "gpt-o");
    assert_eq!(family("gpt-5.2"), "gpt");
    assert_eq!(family("gpt-4.1"), "gpt");
}

#[test]
fn ts_model_families_classifies_gemini_and_rag() {
    assert_eq!(family("google-gemini-3.1-pro-com"), "gemini");
    assert_eq!(family("rag"), "rag");
}

#[test]
fn ts_model_families_is_robust_to_asksage_provider_prefixes() {
    assert_eq!(family("asksage-openai/gpt-5.2"), "gpt");
    assert_eq!(family("asksage-openai/gpt-o3"), "gpt-o");
    assert_eq!(family("asksage-google/google-claude-45-opus"), "claude");
    assert_eq!(family("aws-bedrock-claude-45-sonnet-gov"), "claude");
    assert_eq!(family("asksage-google/google-gemini-2.5-pro"), "gemini");
}

#[test]
fn ts_model_families_falls_back_to_other_for_unknown_providers() {
    assert_eq!(family("mistral-large"), "other");
    assert_eq!(family("llama-3-70b"), "other");
}

// ---- groupByFamily ----

fn grouped() -> Vec<ModelOption> {
    vec![
        opt("claude-opus-4-8", "Claude Opus 4.8"),
        opt("gpt-5.2", "GPT-5.2"),
        opt("gpt-o3", "o3"),
        opt("google-gemini-2.5-pro", "Gemini 2.5 Pro"),
        opt("claude-haiku-4-5", "Claude Haiku 4.5"),
        opt("mistral-large", "Mistral Large"),
    ]
}

#[test]
fn ts_model_families_orders_families_per_model_families_other_last_drops_empties() {
    assert_eq!(
        group_ids(&grouped(), None),
        ["claude", "gpt-o", "gpt", "gemini", "other"]
    );
}

#[test]
fn ts_model_families_buckets_multiple_models_into_the_same_family_preserving_input_order() {
    let models = grouped();
    let groups = group_by_family(&models, None);
    let (_, claude) = groups
        .iter()
        .find(|(f, _)| f.id == "claude")
        .expect("claude group");
    assert_eq!(ids(claude), ["claude-opus-4-8", "claude-haiku-4-5"]);
}

#[test]
fn ts_model_families_an_empty_input_produces_no_groups() {
    assert!(group_by_family(&[], None).is_empty());
}

#[test]
fn ts_model_families_honors_an_explicit_family_order_asksage_gov_first_omitted_families_fall_to_default_position()
 {
    assert_eq!(
        group_ids(&grouped(), Some(&ASKSAGE_FAMILY_ORDER)),
        ["gpt-o", "gpt", "gemini", "claude", "other"]
    );
}

#[test]
fn ts_model_families_a_partial_order_keeps_unlisted_families_after_the_ordered_ones() {
    let got = group_ids(&grouped(), Some(&["gemini"]));
    assert_eq!(got[0], "gemini");
    assert_eq!(got, ["gemini", "claude", "gpt-o", "gpt", "other"]);
}

#[test]
fn ts_model_families_every_family_in_the_fixture_except_none_is_present_no_phantom_empties() {
    assert!(!group_ids(&grouped(), None).contains(&"rag"));
}

// ---- filterModels ----

fn filtered(q: &str) -> Vec<String> {
    let models = vec![
        opt("claude-opus-4-8", "Claude Opus 4.8"),
        opt("gpt-5.2", "GPT-5.2"),
        opt("google-gemini-2.5-pro", "Gemini 2.5 Pro"),
    ];
    ids(&filter_models(&models, q))
}

#[test]
fn ts_model_families_empty_query_returns_all() {
    assert_eq!(filtered("").len(), 3);
}

#[test]
fn ts_model_families_matches_on_display_name_case_insensitive() {
    assert_eq!(filtered("opus"), ["claude-opus-4-8"]);
}

#[test]
fn ts_model_families_matches_on_model_id() {
    assert_eq!(filtered("gemini"), ["google-gemini-2.5-pro"]);
}

#[test]
fn ts_model_families_no_match_returns_empty() {
    assert!(filtered("zzz").is_empty());
}

// ---- curation ----

#[test]
fn ts_model_families_drops_dated_snapshots_and_latest_aliases() {
    assert!(is_deprecated_model("anthropic/claude-3-5-sonnet-20241022"));
    assert!(is_deprecated_model("anthropic/claude-opus-4-1-20250805"));
    assert!(is_deprecated_model("anthropic/claude-3-5-haiku-latest"));
}

#[test]
fn ts_model_families_drops_legacy_claude_3_x_4_0_4_1_but_keeps_4_5() {
    assert!(is_deprecated_model("anthropic/claude-3-opus-20240229"));
    assert!(is_deprecated_model("anthropic/claude-opus-4-0"));
    assert!(is_deprecated_model("anthropic/claude-opus-4-1"));
    for v in [
        "anthropic/claude-opus-4-5",
        "anthropic/claude-opus-4-8",
        "anthropic/claude-sonnet-4-6",
        "anthropic/claude-fable-5",
        "anthropic/claude-opus-5",
    ] {
        assert!(!is_deprecated_model(v), "{v}");
    }
    assert_eq!(family("claude-opus-5"), "claude");
    assert!(!is_china_model("anthropic/claude-opus-5"));
    assert_eq!(
        cmp_models_newest_first("anthropic/claude-opus-5", "anthropic/claude-opus-4-8"),
        Ordering::Less
    );
}

#[test]
fn ts_model_families_drops_gemini_2_0_but_keeps_2_5_3_x() {
    assert!(is_deprecated_model("google-gemini-cli/gemini-2.0-flash"));
    assert!(!is_deprecated_model("google-antigravity/gemini-2.5-pro"));
    assert!(!is_deprecated_model("google-antigravity/gemini-3-pro"));
}

#[test]
fn ts_model_families_issue_722_hides_antigravity_cli_gemini_3_8_flash_agy_answers_unknown_model_id_and_keeps_the_rest_of_that_catalog()
 {
    assert!(is_rejected_by_provider("antigravity-cli/gemini-3.8-flash"));
    assert!(is_rejected_by_provider("antigravity-cli/gemini-3-8-flash"));
    assert!(is_deprecated_model("antigravity-cli/gemini-3.8-flash"));
    for id in [
        "claude-opus-5-5",
        "claude-sonnet-5-5",
        "gemini-4-argon",
        "gemini-4-carbon",
        "gemini-4-hydrogen",
        "gemini-4-neon",
        "gpt-oss-120b-medium",
    ] {
        assert!(
            !is_deprecated_model(&format!("antigravity-cli/{id}")),
            "{id}"
        );
    }
    assert!(!is_deprecated_model("google/gemini-3.8-flash"));
    assert!(!is_deprecated_model("google-vertex/gemini-3.8-flash"));
    assert!(!is_rejected_by_provider(
        "antigravity-cli/gemini-3.8-flash-lite"
    ));
}

#[test]
fn ts_model_families_issue_722_an_antigravity_only_account_defaults_to_a_model_agy_accepts_never_to_the_rejected_flash()
 {
    let models = mk(&[
        "antigravity-cli/gemini-3.8-flash",
        "antigravity-cli/gemini-4-neon",
        "antigravity-cli/gemini-4-argon",
    ]);
    assert_eq!(preferred(&models), Some("antigravity-cli/gemini-4-neon"));
    assert_eq!(preferred(&mk(&["antigravity-cli/gemini-3.8-flash"])), None);
}

#[test]
fn ts_model_families_drops_gpt_below_5_4_everywhere_gov_direct_keeps_5_4_o_series_gpt_oss_exempt() {
    for v in [
        "openai-codex/gpt-5",
        "openai-codex/gpt-5.1-codex-max",
        "asksage-openai/gpt-5.2",
        "asksage-openai/gpt-4.1",
    ] {
        assert!(is_deprecated_model(v), "{v}");
    }
    for v in [
        "openai-codex/gpt-5.4",
        "openai-codex/gpt-5.4-mini",
        "asksage-openai/gpt-5.5",
        "asksage-openai/gpt-o3",
        "google-antigravity/gpt-oss-120b",
    ] {
        assert!(!is_deprecated_model(v), "{v}");
    }
}

#[test]
fn ts_model_families_gptversion_parses_the_numeric_version_null_for_non_versioned() {
    assert_eq!(gpt_version("openai-codex/gpt-5.4"), Some(5.4));
    assert_eq!(gpt_version("asksage-openai/gpt-4.1"), Some(4.1));
    assert_eq!(gpt_version("asksage-openai/gpt-o3"), None);
    assert_eq!(gpt_version("google-antigravity/gpt-oss-120b"), None);
}

#[test]
fn ts_model_families_isgovmodel_matches_asksage() {
    assert!(is_gov_model("asksage-openai/gpt-5.5"));
    assert!(!is_gov_model("openai-codex/gpt-5.5"));
}

#[test]
fn ts_model_families_isauxiliarymodel_matches_omp_s_non_chat_helpers() {
    assert!(is_auxiliary_model(
        "google-antigravity/tab_flash_lite_preview"
    ));
    assert!(is_auxiliary_model(
        "google-antigravity/tab_jump_flash_lite_preview"
    ));
    assert!(is_auxiliary_model("openai-codex/codex-auto-review"));
    assert!(!is_auxiliary_model("openai-codex/gpt-5.4"));
}

#[test]
fn ts_model_families_isauxiliarymodel_treats_embedding_reranker_models_as_non_chat_v2_5_1_nomic_embed_text_default_bug()
 {
    for e in [
        "ollama/nomic-embed-text:latest",
        "ollama/mxbai-embed-large",
        "ollama/bge-m3",
        "ollama/all-minilm:l6-v2",
        "ollama/snowflake-arctic-embed2",
        "ollama/granite-embedding:278m",
        "openai/text-embedding-3-small",
        "ollama/bge-reranker-v2-m3",
    ] {
        assert!(is_auxiliary_model(e), "{e}");
    }
    for c in [
        "ollama/qwen2.5:7b-instruct",
        "ollama/llama3.1:8b",
        "ollama/gemma3:12b",
        "anthropic/claude-opus-5-5",
        "openai-codex/gpt-5.5",
        "openai-codex/gpt-6-astra",
        "google-antigravity/gemini-3.8-flash",
    ] {
        assert!(!is_auxiliary_model(c), "{c}");
    }
}

#[test]
fn ts_model_families_preferreddefaultmodel_never_lands_on_an_embedding_model_even_when_it_is_the_only_local_survivor()
 {
    let mut models = mk(&[
        "ollama/nomic-embed-text:latest",
        "ollama/qwen2.5:7b-instruct",
    ]);
    assert_eq!(preferred(&models), None);
    models.push(opt("anthropic/claude-opus-5-5", "opus"));
    assert_eq!(preferred(&models), Some("anthropic/claude-opus-5-5"));
}

#[test]
fn ts_model_families_islocalmodel_omp_s_implicit_engines_and_configured_local_providers_are_local_cloud_ids_are_not()
 {
    let none = HashSet::<&str>::new();
    for l in [
        "ollama/llama3.1:8b",
        "llama.cpp/qwen3-8b",
        "lm-studio/gemma-3",
        "apple/on-device",
        "local/x",
    ] {
        assert!(is_local_model(l, &none), "{l}");
    }
    assert!(is_local_model(
        "dgx-spark/glm-5.3-flash",
        &set(&["dgx-spark"])
    ));
    assert!(!is_local_model("dgx-spark/glm-5.3-flash", &none));
    for c in [
        "anthropic/claude-opus-5-5",
        "openai-codex/gpt-5.5",
        "ollama-cloud/gpt-oss-120b",
        "asksage-openai/gpt-5.6-luna",
        "openrouter/meta-llama/llama-3.3-70b",
        "bare-id",
    ] {
        assert!(!is_local_model(c, &none), "{c}");
    }
}

#[test]
fn ts_model_families_noresponserestarthint_strong_when_a_cloud_provider_is_connected_but_its_models_are_missing_or_the_failed_model_is_local()
 {
    let hint = |cloud_connected, cloud_models_listed, failed_is_local| {
        no_response_restart_hint(RestartInput {
            cloud_connected,
            cloud_models_listed,
            failed_is_local,
        })
    };
    assert!(hint(true, false, false).strong);
    assert!(hint(true, true, true).strong);
    assert!(!hint(true, true, false).strong);
    assert!(!hint(false, false, true).strong);
    let strong = hint(true, false, false).text;
    assert!(strong.contains("If you just signed in"));
    assert!(strong.contains("restart LUCID"));
    assert!(hint(false, false, false).text.contains("Restart LUCID"));
    for t in [strong, hint(false, true, false).text] {
        assert!(!t.contains('\u{2014}'), "no em dashes in UI copy");
    }
}

#[test]
fn ts_model_families_recommendfallbacks_never_suggests_an_embedding_model() {
    let models = vec![
        opt("ollama/nomic-embed-text:latest", "nomic"),
        opt("ollama/llama3.1:8b", "llama"),
    ];
    let r = recommend_fallbacks("ollama/llama3.2:3b", &models);
    for got in [r.same_family, r.other_provider] {
        assert_ne!(
            got.map(|m| m.value.as_str()),
            Some("ollama/nomic-embed-text:latest")
        );
    }
}

#[test]
fn ts_model_families_ischinamodel_matches_flagged_providers_not_western_ones() {
    for c in [
        "deepseek/deepseek-v3",
        "moonshot/kimi-k2",
        "minimax/abab",
        "zhipu/glm-4.6",
        "openrouter/glm-4",
        "qwen/qwen-max",
    ] {
        assert!(is_china_model(c), "{c}");
    }
    for w in [
        "anthropic/claude-opus-4-8",
        "openai-codex/gpt-5.4",
        "google-antigravity/gemini-3-pro",
        "asksage-google/google-gemini-2.5-pro",
    ] {
        assert!(!is_china_model(w), "{w}");
    }
}

#[test]
fn ts_model_families_p_model_6_stepfun_gates_by_provider_and_by_a_segment_leading_step_digit_id_nothing_else_containing_step()
 {
    for c in [
        "stepfun/step-5-preview",
        "step-3.7-flash",
        "stepfun/step-3.5-flash-2603",
        "openrouter/stepfun/step-3.5-flash",
        "huggingface/stepfun-ai/Step-3.7-Flash",
        "nanogpt/step-r1-v-mini",
        "nanogpt/step-2-16k-exp",
        "zenmux/stepfun/step-3",
    ] {
        assert!(is_china_model(c), "{c}");
    }
    for w in [
        "anthropic/claude-sonnet-5-5",
        "acme/step-by-step-v1",
        "local/multistep-2",
        "dgx/footstep-3",
        "vendor/model-step-2",
        "openai/gpt-6-stepwise",
        "stepper/llama-3.3-70b",
    ] {
        assert!(!is_china_model(w), "{w}");
    }
}

#[test]
fn ts_model_families_p_model_7_helmcode_s_bare_glm5_3_no_hyphen_gates_like_every_other_glm_spelling_gemma4_beside_it_does_not()
 {
    for c in [
        "helmcode/glm5.3",
        "helmcode/deepseek-v4-flash",
        "helmcode/qwen3.6",
        "openrouter/glm5",
    ] {
        assert!(is_china_model(c), "{c}");
    }
    for w in [
        "helmcode/gemma4",
        "helmcode/claude-sonnet-5-5",
        "acme/glmnet-1",
        "vendor/paradigm-7",
    ] {
        assert!(!is_china_model(w), "{w}");
    }
}

// ---- ordering ----

#[test]
fn ts_model_families_gov_models_first_each_group_newest_oldest() {
    let models = mk(&[
        "openai-codex/gpt-5.4",
        "asksage-openai/gpt-5.5",
        "openai-codex/gpt-5.5",
        "asksage-openai/gpt-5.4",
    ]);
    assert_eq!(
        ids(&sort_gov_first_by_level(&models)),
        [
            "asksage-openai/gpt-5.5",
            "asksage-openai/gpt-5.4",
            "openai-codex/gpt-5.5",
            "openai-codex/gpt-5.4",
        ]
    );
}

#[test]
fn ts_model_families_ranks_capability_before_version_an_older_pro_outranks_a_newer_flash() {
    let gem = mk(&[
        "google-antigravity/gemini-3.5-flash",
        "google-antigravity/gemini-3.1-pro",
    ]);
    assert_eq!(
        ids(&sort_gov_first_by_level(&gem)),
        [
            "google-antigravity/gemini-3.1-pro",
            "google-antigravity/gemini-3.5-flash",
        ]
    );
}

#[test]
fn ts_model_families_cmpmodelsnewestfirst_orders_versions_descending() {
    assert_eq!(
        cmp_models_newest_first("x/gpt-5.5", "x/gpt-5.4"),
        Ordering::Less
    );
    assert_eq!(
        cmp_models_newest_first("a/claude-opus-4-6", "a/claude-opus-4-8"),
        Ordering::Greater
    );
}

#[test]
fn ts_model_families_flagship_2_balanced_1_small_0_gemini_is_not_mis_read_as_small() {
    for (v, tier) in [
        ("anthropic/claude-fable-5", 2),
        ("anthropic/claude-opus-4-8", 2),
        ("asksage-openai/gpt-5.6-luna", 2),
        ("google-antigravity/gemini-3.1-pro", 2),
        ("anthropic/claude-haiku-4-5", 0),
        ("google-antigravity/gemini-3.5-flash", 0),
        ("asksage-openai/gpt-5-mini", 0),
    ] {
        assert_eq!(capability_tier(v), tier, "{v}");
    }
}

#[test]
fn ts_model_families_cmpmodelsbylevel_capability_beats_version_then_newest_within_a_tier() {
    for (a, b) in [
        ("x/gemini-3.1-pro", "x/gemini-3.5-flash"),
        ("x/gpt-5.6-luna", "x/gpt-5.5"),
        ("a/claude-fable-5", "a/claude-opus-4-8"),
    ] {
        assert_eq!(cmp_models_by_level(a, b), Ordering::Less, "{a} {b}");
    }
}

#[test]
fn ts_model_families_topmodel_highest_level_within_the_pool_excludes_auxiliary_honors_an_accept_predicate()
 {
    let claude = mk(&[
        "anthropic/claude-opus-4-8",
        "anthropic/claude-fable-5",
        "anthropic/claude-haiku-4-5",
    ]);
    assert_eq!(top(&claude), Some("anthropic/claude-fable-5"));
    let mixed = mk(&[
        "openai-codex/gpt-5.5",
        "asksage-openai/gpt-5.6-luna",
        "openai-codex/codex-auto-review",
    ]);
    assert_eq!(
        top_model(&mixed, is_gov_model).map(|m| m.value.as_str()),
        Some("asksage-openai/gpt-5.6-luna")
    );
    assert_eq!(top(&mk(&["openai-codex/codex-auto-review"])), None);
}

#[test]
fn ts_model_families_every_family_has_a_known_icon_name() {
    let known = [
        "chat", "shield", "brain", "runs", "graph", "sliders", "search", "send", "plus", "chevron",
        "spark", "bolt", "close", "minus", "square", "collapse", "expand", "user", "sidebar",
        "folder", "git", "command", "eye", "check", "info", "layout", "refresh", "copy",
        "download",
    ];
    for f in MODEL_FAMILIES {
        assert!(known.contains(&f.icon), "{}", f.icon);
    }
}

#[test]
fn ts_model_families_family_ids_are_unique() {
    let ids: HashSet<&str> = MODEL_FAMILIES.iter().map(|f| f.id).collect();
    assert_eq!(ids.len(), MODEL_FAMILIES.len());
}

#[test]
fn ts_model_families_names_asksage_for_any_gov_routed_model() {
    assert_eq!(
        provider_label_of("asksage-openai/gpt-5.6-luna"),
        "AskSage (gov gateway)"
    );
    assert_eq!(
        provider_label_of("asksage-anthropic/google-claude-48-opus"),
        "AskSage (gov gateway)"
    );
}

#[test]
fn ts_model_families_names_the_direct_provider_for_non_gov_models() {
    assert_eq!(provider_label_of("claude-opus-4-8"), "Anthropic");
    assert_eq!(provider_label_of("gpt-5.5"), "OpenAI");
    assert_eq!(provider_label_of("gemini-2.5-pro"), "Google");
}

// ---- recommendFallbacks ----

fn gov_picker() -> Vec<ModelOption> {
    vec![
        opt("asksage-openai/gpt-5.6-luna", "GPT-5.6 Luna · Gov"),
        opt("asksage-openai/gpt-5.6-sol", "GPT-5.6 Sol · Gov"),
        opt("asksage-openai/gpt-5.5", "GPT-5.5 · Gov"),
        opt("asksage-openai/gpt-5.4", "GPT-5.4 · Gov"),
        opt(
            "asksage-anthropic/google-claude-48-opus",
            "Claude 4.8 Opus · Gov",
        ),
        opt(
            "asksage-google/google-gemini-3.1-pro-com",
            "Gemini 3.1 Pro · Gov",
        ),
        opt("claude-opus-4-8", "Claude 4.8 Opus (commercial)"),
    ]
}

fn fallbacks(failed: &str, models: &[ModelOption]) -> (Option<String>, Option<String>) {
    let r = recommend_fallbacks(failed, models);
    (
        r.same_family.map(|m| m.value.clone()),
        r.other_provider.map(|m| m.value.clone()),
    )
}

#[test]
fn ts_model_families_recommends_the_highest_level_sibling_another_5_6_tier_not_5_5_a_cross_provider_equivalent_claude()
 {
    let (same, other) = fallbacks("asksage-openai/gpt-5.6-luna", &gov_picker());
    assert_eq!(same.as_deref(), Some("asksage-openai/gpt-5.6-sol"));
    assert_eq!(
        other.as_deref(),
        Some("asksage-anthropic/google-claude-48-opus")
    );
}

#[test]
fn ts_model_families_recommends_claude_4_8_opus_gov_when_fable_5_gov_fails_the_48_id_outranks_the_5_siblings()
 {
    let (same, other) = fallbacks("asksage-anthropic/google-claude-fable-5", &gov_picker());
    assert_eq!(
        same.as_deref(),
        Some("asksage-anthropic/google-claude-48-opus")
    );
    assert_eq!(other.as_deref(), Some("asksage-openai/gpt-5.6-luna"));
}

#[test]
fn ts_model_families_stays_gov_routed_never_crosses_to_a_commercial_model_for_a_gov_failure_lockdown_safe()
 {
    let (same, other) = fallbacks("asksage-openai/gpt-5.6-luna", &gov_picker());
    assert!(is_gov_model(&same.expect("same family")));
    let other = other.expect("other provider");
    assert!(is_gov_model(&other));
    assert_ne!(other, "claude-opus-4-8");
}

#[test]
fn ts_model_families_falls_back_to_a_same_family_sibling_when_no_lower_version_exists() {
    let models = mk(&["asksage-openai/gpt-5.6-luna", "asksage-openai/gpt-5.6-sol"]);
    let (same, other) = fallbacks("asksage-openai/gpt-5.6-luna", &models);
    assert_eq!(same.as_deref(), Some("asksage-openai/gpt-5.6-sol"));
    assert_eq!(other, None);
}

#[test]
fn ts_model_families_returns_nulls_when_nothing_suitable_is_accessible() {
    assert_eq!(fallbacks("gpt-5.6", &mk(&["gpt-5.6"])), (None, None));
}

// ---- tiering and the curated default ----

#[test]
fn ts_model_families_ranks_a_brand_new_gpt_flagship_by_version_not_by_a_hardcoded_gpt_5_substring()
{
    assert_eq!(capability_tier("openai-codex/gpt-6-astra"), 2);
    assert_eq!(capability_tier("openai-codex/gpt-7"), 2);
    assert_eq!(capability_tier("asksage-openai/gpt-5.6-luna"), 2);
    assert_eq!(capability_tier("asksage-openai/gpt-4.1"), 1);
}

#[test]
fn ts_model_families_keeps_the_small_model_test_first_so_the_mini_nano_tier_of_a_new_flagship_is_still_0()
 {
    assert_eq!(capability_tier("openai-codex/gpt-6-mini"), 0);
    assert_eq!(capability_tier("openai-codex/gpt-6-nano"), 0);
    assert_eq!(capability_tier("google-antigravity/gemini-3.1-pro"), 2);
}

#[test]
fn ts_model_families_absorbs_the_tokens_startup_model_s_deleted_private_copy_knew_grok_flagship_spark_small()
 {
    assert_eq!(capability_tier("xai/grok-4"), 2);
    assert_eq!(capability_tier("iflytek/spark-4-ultra"), 0);
}

#[test]
fn ts_model_families_gpt_6_opus_5_fable_5_1_mythos_5_1_are_not_deprecated() {
    for v in [
        "openai-codex/gpt-6-astra",
        "anthropic/claude-opus-5",
        "anthropic/claude-fable-5-1",
        "anthropic/claude-mythos-5-1",
    ] {
        assert!(!is_deprecated_model(v), "{v}");
    }
}

#[test]
fn ts_model_families_fable_5_1_is_not_caught_by_the_legacy_claude_4_01_rule_the_family_names_differ()
 {
    assert!(!is_deprecated_model("anthropic/claude-fable-5-1"));
    assert!(is_deprecated_model("anthropic/claude-opus-4-1"));
}

#[test]
fn ts_model_families_gpt_6_lands_in_the_gpt_family_never_o_series_gpt_o_d_must_not_capture_gpt_6() {
    assert_eq!(family("gpt-6-astra"), "gpt");
    assert_eq!(family("openai-codex/gpt-6-astra"), "gpt");
    assert_eq!(family("gpt-o4-mini"), "gpt-o");
}

#[test]
fn ts_model_families_true_for_the_fable_and_mythos_families() {
    for v in [
        "anthropic/claude-fable-5-1",
        "anthropic/claude-mythos-5-1",
        "claude-fable-5",
        "asksage-anthropic/google-claude-fable-5",
    ] {
        assert!(is_api_only_model(v), "{v}");
    }
}

#[test]
fn ts_model_families_false_for_plan_included_models() {
    for v in [
        "anthropic/claude-opus-5",
        "anthropic/claude-opus-4-8",
        "anthropic/claude-sonnet-4-6",
        "openai-codex/gpt-6-astra",
        "google-antigravity/gemini-3.1-pro",
    ] {
        assert!(!is_api_only_model(v), "{v}");
    }
}

#[test]
fn ts_model_families_picks_opus_5_out_of_a_mixed_anthropic_list() {
    let models = mk(&[
        "anthropic/claude-opus-4-8",
        "anthropic/claude-sonnet-4-6",
        "anthropic/claude-opus-5",
    ]);
    assert_eq!(preferred(&models), Some("anthropic/claude-opus-5"));
}

#[test]
fn ts_model_families_opus_5_5_outranks_opus_5_when_both_are_offered_its_entry_precedes_and_the_opus_5_entry_is_end_anchored()
 {
    let both = mk(&["anthropic/claude-opus-5", "anthropic/claude-opus-5-5"]);
    assert_eq!(preferred(&both), Some("anthropic/claude-opus-5-5"));
    assert_eq!(
        preferred(&mk(&["anthropic/claude-opus-5"])),
        Some("anthropic/claude-opus-5")
    );
}

#[test]
fn ts_model_families_sonnet_5_5_p_model_6_outranks_sonnet_5_on_every_route_spelling_and_never_outranks_opus_5_5()
 {
    for s55 in [
        "anthropic/claude-sonnet-5-5",
        "amazon-bedrock/global.anthropic.claude-sonnet-5-5",
        "google-vertex/claude-sonnet-5-5@default",
        "openrouter/anthropic/claude-sonnet-5.5",
    ] {
        let models = mk(&["anthropic/claude-sonnet-5", s55]);
        assert_eq!(preferred(&models), Some(s55));
    }
    assert_eq!(
        preferred(&mk(&["anthropic/claude-sonnet-5"])),
        Some("anthropic/claude-sonnet-5")
    );
    assert_eq!(
        preferred(&mk(&[
            "anthropic/claude-sonnet-5-5",
            "anthropic/claude-opus-5-5"
        ])),
        Some("anthropic/claude-opus-5-5")
    );
    assert_eq!(
        capability_tier("anthropic/claude-sonnet-5-5"),
        capability_tier("anthropic/claude-sonnet-5")
    );
    assert_eq!(
        cmp_models_by_level("anthropic/claude-sonnet-5-5", "anthropic/claude-sonnet-5"),
        Ordering::Less
    );
}

#[test]
fn ts_model_families_a_bigger_version_digit_does_not_win_across_families_opus_5_beats_gpt_6_astra_by_list_order()
 {
    for models in [
        mk(&["openai-codex/gpt-6-astra", "anthropic/claude-opus-5"]),
        mk(&["anthropic/claude-opus-5", "openai-codex/gpt-6-astra"]),
    ] {
        assert_eq!(preferred(&models), Some("anthropic/claude-opus-5"));
    }
}

#[test]
fn ts_model_families_returns_gpt_6_astra_when_no_claude_is_offered() {
    let models = mk(&[
        "openai-codex/gpt-6-astra",
        "openai-codex/gpt-5.5",
        "google-antigravity/gemini-3.1-pro",
    ]);
    assert_eq!(preferred(&models), Some("openai-codex/gpt-6-astra"));
}

#[test]
fn ts_model_families_gpt_6_3_astra_p_model_12_is_the_gpt_default_over_every_older_astra_when_codex_lists_it()
 {
    let models = mk(&[
        "openai-codex/gpt-6-astra",
        "openai-codex/gpt-6.3-astra",
        "openai-codex/gpt-6.2-astra",
        "openai-codex/gpt-6.1-sol",
    ]);
    assert_eq!(preferred(&models), Some("openai-codex/gpt-6.3-astra"));
}

#[test]
fn ts_model_families_gpt_6_tiers_rank_astra_then_sol_then_luna_a_provider_without_astra_defaults_to_sol_never_the_fast_tier()
 {
    for (models, want) in [
        (
            &[
                "openai/gpt-6-luna",
                "openai/gpt-6-sol",
                "openai/gpt-6-astra",
            ][..],
            "openai/gpt-6-astra",
        ),
        (
            &["openai/gpt-6-luna", "openai/gpt-6-sol"],
            "openai/gpt-6-sol",
        ),
        (
            &["openai/gpt-6-sol", "openai/gpt-6-luna"],
            "openai/gpt-6-sol",
        ),
        (
            &["openai/gpt-6-luna", "openai-codex/gpt-5.5"],
            "openai/gpt-6-luna",
        ),
    ] {
        assert_eq!(preferred(&mk(models)), Some(want));
    }
}

#[test]
fn ts_model_families_respects_the_accept_predicate_an_unconfigured_provider_is_invisible() {
    let models = mk(&["anthropic/claude-opus-5", "openai-codex/gpt-6-astra"]);
    let got = preferred_default_model(&models, |v| v.starts_with("openai-codex/"));
    assert_eq!(
        got.map(|m| m.value.as_str()),
        Some("openai-codex/gpt-6-astra")
    );
}

#[test]
fn ts_model_families_skips_deprecated_china_origin_rag_and_auxiliary_entries() {
    let models = mk(&[
        "openai-codex/gpt-5.1-codex-max",
        "deepseek/deepseek-v3",
        "asksage-query/rag",
        "openai-codex/codex-auto-review",
        "anthropic/claude-fable-5",
    ]);
    assert_eq!(preferred(&models), Some("anthropic/claude-fable-5"));
}

#[test]
fn ts_model_families_prefers_the_direct_route_over_a_gov_copy_of_the_same_curated_entry() {
    let models = mk(&[
        "asksage-anthropic/google-claude-fable-5",
        "anthropic/claude-fable-5",
    ]);
    assert_eq!(preferred(&models), Some("anthropic/claude-fable-5"));
}

#[test]
fn ts_model_families_falls_back_to_the_highest_level_survivor_when_nothing_curated_is_on_offer() {
    let models = mk(&["myserver/llama-3.3-70b", "myserver/llama-3.3-8b"]);
    assert_eq!(preferred(&models), Some("myserver/llama-3.3-70b"));
}

#[test]
fn ts_model_families_returns_null_on_an_empty_list_and_when_every_option_is_filtered_out() {
    assert_eq!(preferred(&[]), None);
    assert_eq!(
        preferred(&mk(&["deepseek/deepseek-v3", "asksage-query/rag"])),
        None
    );
    assert_eq!(
        preferred(&mk(&[
            "stepfun/step-5-preview",
            "openrouter/stepfun/step-3.7-flash"
        ])),
        None
    );
}

#[test]
fn ts_model_families_no_curated_entry_can_ever_select_a_small_fast_model_except_the_exact_gemini_3_8_flash_id()
 {
    for pat in &DEFAULT_MODEL_PREFERENCE {
        for small in [
            "claude-opus-5-mini",
            "claude-opus-5-5-mini",
            "gpt-6-mini",
            "gpt-6-nano",
            "gpt-5.6-mini",
            "gemini-3.1-pro-lite",
            "claude-fable-5-lite",
            "gemini-3.8-flash-lite",
            "gemini-3.8-flash-tts",
            "gemini-3.8-flash-lite-tts",
            "gemini-3.7-flash",
            "gemini-3.1-flash-lite",
            "gemini-4-hydrogen",
            "gemini-4-neon-lite",
            "gemini-4-neon-tts",
        ] {
            assert!(!pat.matches(small), "{pat:?} {small}");
        }
    }
    let models = mk(&["openai-codex/gpt-6-mini", "openai-codex/gpt-6-astra"]);
    assert_eq!(preferred(&models), Some("openai-codex/gpt-6-astra"));
}

// ---- P-MODEL.10 ----

const F52: &str = "anthropic/claude-fable-5-2";
const M52: &str = "anthropic/claude-mythos-5-2";

#[test]
fn ts_model_families_are_claude_family_flagship_tier_api_credit_billed_and_never_deprecated() {
    for v in [F52, M52, "openrouter/anthropic/claude-fable-5.2"] {
        assert_eq!(family(v), "claude");
        assert_eq!(capability_tier(v), 2);
        assert!(is_api_only_model(v));
        assert!(!is_deprecated_model(v));
    }
}

#[test]
fn ts_model_families_rank_above_5_1_and_5_within_their_families_the_version_tiebreak_at_the_same_tier()
 {
    for (a, b) in [
        (F52, "anthropic/claude-fable-5-1"),
        (F52, "anthropic/claude-fable-5"),
        (M52, "anthropic/claude-mythos-5-1"),
    ] {
        assert_eq!(cmp_models_by_level(a, b), Ordering::Less, "{a} {b}");
    }
    let models = mk(&[
        "anthropic/claude-fable-5",
        "anthropic/claude-fable-5-1",
        F52,
    ]);
    assert_eq!(top(&models), Some(F52));
}

#[test]
fn ts_model_families_fable_5_2_replaces_5_1_in_the_curated_default_it_still_sits_below_opus_5_5_opus_5_and_gpt_6()
 {
    let fables = mk(&[
        "anthropic/claude-fable-5",
        "anthropic/claude-fable-5-1",
        F52,
    ]);
    assert_eq!(preferred(&fables), Some(F52));
    assert_eq!(
        preferred(&mk(&[F52, "anthropic/claude-opus-5-5"])),
        Some("anthropic/claude-opus-5-5")
    );
    assert_eq!(
        preferred(&mk(&[F52, "openai-codex/gpt-6-astra"])),
        Some("openai-codex/gpt-6-astra")
    );
    assert!(!any_preference("claude-fable-5-1"));
    assert!(!any_preference("claude-mythos-5-1"));
    assert!(!any_preference("claude-fable-5-20"));
}

#[test]
fn ts_model_families_mythos_5_2_is_never_synthesized_it_is_picked_only_when_the_account_s_model_list_carries_it()
 {
    assert_eq!(
        preferred(&mk(&[F52, "anthropic/claude-haiku-4-5"])),
        Some(F52)
    );
    assert_eq!(
        preferred(&mk(&[M52, "anthropic/claude-fable-5-1"])),
        Some(M52)
    );
}

// ---- P-MODEL.8 ----

/// The Google API-key catalog as omp discovers it, chat routes only.
const GOOGLE: [&str; 7] = [
    "google/gemini-2.5-pro",
    "google/gemini-3.1-pro-preview",
    "google/gemini-3.5-flash",
    "google/gemini-3.7-flash",
    "google/gemini-3.8-flash",
    "google/gemini-3.8-flash-lite-tts",
    "google/gemini-4-argon",
];
const GOOGLE4: [&str; 4] = [
    "google/gemini-4-hydrogen",
    "google/gemini-4-carbon",
    "google/gemini-4-argon",
    "google/gemini-4-neon",
];

fn google_and(more: &[&str]) -> Vec<ModelOption> {
    let mut models = mk(&GOOGLE);
    models.extend(mk(more));
    models
}

#[test]
fn ts_model_families_argon_ranks_as_a_flagship_and_leads_the_gemini_group_above_3_1_pro() {
    assert_eq!(capability_tier("google/gemini-4-argon"), 2);
    assert_eq!(capability_tier("google/gemini-4-argon-lite"), 0);
    assert_eq!(capability_tier("google/gemini-3.8-flash"), 0);
    let google = mk(&GOOGLE);
    assert_eq!(
        sort_gov_first_by_level(&google)[0].value,
        "google/gemini-4-argon"
    );
    assert_eq!(top(&google), Some("google/gemini-4-argon"));
}

#[test]
fn ts_model_families_a_google_install_without_gemini_4_neon_falls_back_to_3_8_flash_never_the_expensive_argon_or_a_pro()
 {
    assert_eq!(preferred(&mk(&GOOGLE)), Some("google/gemini-3.8-flash"));
    assert_eq!(
        preferred(&mk(&["google/gemini-3-8-flash", "google/gemini-4-argon"])),
        Some("google/gemini-3-8-flash")
    );
}

#[test]
fn ts_model_families_gemini_4_tiers_neon_is_a_flagship_carbon_balanced_hydrogen_the_fast_tier() {
    assert_eq!(capability_tier("google/gemini-4-neon"), 2);
    assert_eq!(capability_tier("gemini-4-neon"), 2);
    assert_eq!(capability_tier("google/gemini-4-carbon"), 1);
    assert_eq!(capability_tier("google/gemini-4-hydrogen"), 0);
    assert_eq!(capability_tier("openrouter/google/gemini-4-hydrogen"), 0);
    for v in [
        "google/gemini-4-neon",
        "google/gemini-4-carbon",
        "google/gemini-4-hydrogen",
    ] {
        assert_eq!(family(v), "gemini");
    }
}

#[test]
fn ts_model_families_gemini_4_neon_is_the_google_default_on_every_route_spelling_ahead_of_the_3_8_flash_fallback()
 {
    let google4 = mk(&GOOGLE4);
    assert_eq!(preferred(&google4), Some("google/gemini-4-neon"));
    assert_eq!(
        preferred(&google_and(&GOOGLE4)),
        Some("google/gemini-4-neon")
    );
    for neon in [
        "gemini-4-neon",
        "google-vertex/gemini-4-neon",
        "openrouter/google/gemini-4-neon",
        "github-copilot/gemini-4-neon",
    ] {
        assert_eq!(
            preferred(&mk(&["google/gemini-3.8-flash", neon])),
            Some(neon)
        );
    }
    assert_eq!(top(&google4), Some("google/gemini-4-argon"));
    assert_eq!(
        ids(&sort_gov_first_by_level(&google4)),
        [
            "google/gemini-4-argon",
            "google/gemini-4-neon",
            "google/gemini-4-carbon",
            "google/gemini-4-hydrogen",
        ]
    );
}

#[test]
fn ts_model_families_without_neon_gemini_4_carbon_and_hydrogen_never_pre_empt_3_8_flash_alone_they_rank_carbon_over_hydrogen()
 {
    assert_eq!(
        preferred(&mk(&[
            "google/gemini-4-carbon",
            "google/gemini-4-hydrogen",
            "google/gemini-3.8-flash"
        ])),
        Some("google/gemini-3.8-flash")
    );
    assert_eq!(
        preferred(&mk(&["google/gemini-4-hydrogen", "google/gemini-4-carbon"])),
        Some("google/gemini-4-carbon")
    );
}

#[test]
fn ts_model_families_without_3_8_flash_the_gemini_pick_falls_to_3_1_pro_not_an_older_flash() {
    assert_eq!(
        preferred(&mk(&[
            "google/gemini-3.7-flash",
            "google/gemini-3.1-pro-preview"
        ])),
        Some("google/gemini-3.1-pro-preview")
    );
}

#[test]
fn ts_model_families_a_curated_claude_or_gpt_flagship_still_outranks_the_gemini_default() {
    assert_eq!(
        preferred(&google_and(&["anthropic/claude-opus-5-5"])),
        Some("anthropic/claude-opus-5-5")
    );
    assert_eq!(
        preferred(&google_and(&["openai-codex/gpt-6-sol"])),
        Some("openai-codex/gpt-6-sol")
    );
    assert_eq!(
        preferred(&google_and(&[
            "google/gemini-4-neon",
            "anthropic/claude-opus-5-5"
        ])),
        Some("anthropic/claude-opus-5-5")
    );
}

// ---- local providers ----

fn dgx() -> LocalProviderRef {
    LocalProviderRef {
        omp_provider: "dgx-spark".into(),
        enabled: true,
        models: vec!["glm-5.3-flash".into()],
    }
}

fn old_box() -> LocalProviderRef {
    LocalProviderRef {
        omp_provider: "old-box".into(),
        enabled: false,
        models: vec!["llama-3.3-70b".into()],
    }
}

fn local_list() -> Vec<ModelOption> {
    vec![
        opt("anthropic/claude-fable-5", "Claude Fable 5"),
        opt("dgx-spark/glm-5.3-flash", "GLM-5.3-Flash"),
        opt("zai/glm-5", "GLM-5"),
    ]
}

#[test]
fn ts_model_families_providerprefixof_reads_the_prefix_and_never_invents_one_for_a_bare_id() {
    assert_eq!(provider_prefix_of("dgx-spark/glm-5.3-flash"), "dgx-spark");
    assert_eq!(provider_prefix_of("glm-5.3-flash"), "");
}

#[test]
fn ts_model_families_localprefixset_holds_enabled_providers_only_so_a_disabled_box_cannot_pin_models()
 {
    let providers = [dgx(), old_box()];
    let prefixes = local_prefix_set(&providers);
    assert!(prefixes.contains("dgx-spark"));
    assert!(!prefixes.contains("old-box"));
}

#[test]
fn ts_model_families_splitlocalmodels_pins_the_dgx_model_and_leaves_the_cloud_glm_in_the_general_list()
 {
    let providers = [dgx()];
    let list = local_list();
    let (local, rest) = split_local_models(&list, &local_prefix_set(&providers));
    assert_eq!(ids(&local), ["dgx-spark/glm-5.3-flash"]);
    assert_eq!(ids(&rest), ["anthropic/claude-fable-5", "zai/glm-5"]);
}

#[test]
fn ts_model_families_pendinglocalmodels_names_exactly_the_declared_models_omp_has_not_reported() {
    let before = pending_local_models(&[dgx()], &[opt("anthropic/claude-fable-5", "x")]);
    assert_eq!(owned_ids(&before), ["dgx-spark/glm-5.3-flash"]);
    assert!(pending_local_models(&[dgx()], &local_list()).is_empty());
    assert!(pending_local_models(&[old_box()], &[]).is_empty());
}

#[test]
fn ts_model_families_the_china_gate_reasoning_holds_the_self_hosted_glm_matches_ischinamodel_by_name()
 {
    assert!(is_china_model("dgx-spark/glm-5.3-flash"));
    assert!(is_china_model("zai/glm-5"));
}

// ---- Grok, ambient providers, Apple ----

#[test]
fn ts_model_families_groups_grok_4_7_any_provider_prefix_under_xai_grok_not_other() {
    for v in [
        "xai-oauth/grok-4.7",
        "xai/grok-4.7",
        "github-copilot/grok-4.7",
        "xai/grok-4.20-0309-non-reasoning",
    ] {
        assert_eq!(family(v), "grok");
    }
    let models = vec![opt("xai/grok-4.7", "Grok 4.7"), opt("dgx/glm-5", "GLM")];
    assert_eq!(group_ids(&models, None), ["grok", "other"]);
}

#[test]
fn ts_model_families_a_failing_grok_falls_back_to_another_grok_and_a_failing_claude_never_to_a_grok_as_same_family()
 {
    let options = vec![
        opt("xai/grok-4.7", "Grok 4.7"),
        opt("xai/grok-4.20-0309-non-reasoning", "Grok 4.20"),
        opt("anthropic/claude-opus-5-5", "Opus 5.5"),
    ];
    assert_eq!(
        fallbacks("xai/grok-4.7", &options).0.as_deref(),
        Some("xai/grok-4.20-0309-non-reasoning")
    );
    assert_eq!(fallbacks("anthropic/claude-opus-5-5", &options).0, None);
}

#[test]
fn ts_model_families_hides_amazon_bedrock_and_bedrock_mantle_models_until_the_amazon_bedrock_provider_is_configured()
 {
    let none = set(&["anthropic"]);
    assert!(is_unconfigured_ambient_model(
        "amazon-bedrock/global.anthropic.claude-opus-5-5",
        &none
    ));
    assert!(is_unconfigured_ambient_model(
        "bedrock-mantle/anthropic.claude-opus-5-5",
        &none
    ));
    assert!(!is_unconfigured_ambient_model(
        "amazon-bedrock/global.anthropic.claude-opus-5-5",
        &set(&["amazon-bedrock"])
    ));
}

#[test]
fn ts_model_families_never_touches_other_providers_bare_ids_or_gov_routes() {
    let none = HashSet::<&str>::new();
    for v in [
        "anthropic/claude-opus-5-5",
        "claude-opus-5-5",
        "aws-bedrock-claude-45-sonnet-gov",
        "dgx-spark/glm-5.3-flash",
    ] {
        assert!(!is_unconfigured_ambient_model(v, &none), "{v}");
    }
}

#[test]
fn ts_model_families_lists_apple_on_darwin_only_never_on_win32_or_linux_and_not_while_the_engine_platform_is_unknown()
 {
    assert!(provider_allowed_on_platform("apple", Some("darwin")));
    for p in [Some("win32"), Some("linux"), None] {
        assert!(!provider_allowed_on_platform("apple", p));
    }
}

#[test]
fn ts_model_families_leaves_every_other_provider_alone_on_every_platform_incl_a_prototype_named_id()
{
    for prov in ["anthropic", "stepfun", "dgx-spark", "", "constructor"] {
        for p in [Some("darwin"), Some("win32"), Some("linux"), None] {
            assert!(provider_allowed_on_platform(prov, p));
        }
    }
}

#[test]
fn ts_model_families_groups_apple_on_device_under_apple_on_device_anchored_on_the_provider_prefix()
{
    assert_eq!(family("apple/on-device"), "apple");
    assert_eq!(family_of("apple/on-device").label, "Apple on-device");
    assert_eq!(family("pineapple/on-device"), "other");
    assert!(!is_china_model("apple/on-device"));
}

#[test]
fn ts_model_families_hides_google_vertex_models_until_the_google_vertex_descriptor_holds_a_key() {
    assert!(is_unconfigured_ambient_model(
        "google-vertex/gemini-3.1-pro",
        &set(&["google"])
    ));
    assert!(!is_unconfigured_ambient_model(
        "google-vertex/gemini-3.1-pro",
        &set(&["google-vertex"])
    ));
    assert!(!is_unconfigured_ambient_model(
        "google-gemini-cli/gemini-3.1-pro",
        &HashSet::<&str>::new()
    ));
}

// ---- usage order ----

fn curated() -> Vec<ModelOption> {
    vec![
        opt("anthropic/claude-opus-5-5", "Claude Opus 5.5"),
        opt(
            "amazon-bedrock/eu.anthropic.claude-opus-5-5",
            "Claude Opus 5.5 (EU)",
        ),
        opt("anthropic/claude-sonnet-5", "Claude Sonnet 5"),
        opt("anthropic/claude-haiku-4-5", "Claude Haiku 4.5"),
        opt(
            "xai/grok-4.20-0309-non-reasoning",
            "Grok 4.20 non-reasoning",
        ),
        opt("anthropic/claude-fable-5-1", "Claude Fable 5.1"),
    ]
}

#[test]
fn ts_model_families_ranks_by_last_use_then_by_session_count_keeps_the_curated_order_for_unused_and_sinks_variants()
 {
    let usage = usage_from_sessions([
        ("anthropic/claude-haiku-4-5", 100.0),
        ("anthropic/claude-sonnet-5", 300.0),
        ("anthropic/claude-sonnet-5", 200.0),
        ("claude-fable-5-1", 300.0),
        ("amazon-bedrock/eu.anthropic.claude-opus-5-5", 900.0),
        ("-", 999.0),
    ]);
    let models = curated();
    assert_eq!(
        ids(&order_by_usage(&models, &usage)),
        [
            "anthropic/claude-sonnet-5",
            "anthropic/claude-fable-5-1",
            "anthropic/claude-haiku-4-5",
            "anthropic/claude-opus-5-5",
            "amazon-bedrock/eu.anthropic.claude-opus-5-5",
            "xai/grok-4.20-0309-non-reasoning",
        ]
    );
}

#[test]
fn ts_model_families_with_no_history_the_curated_order_stands_variants_still_last() {
    let models = curated();
    assert_eq!(
        ids(&order_by_usage(&models, &HashMap::new())),
        [
            "anthropic/claude-opus-5-5",
            "anthropic/claude-sonnet-5",
            "anthropic/claude-haiku-4-5",
            "anthropic/claude-fable-5-1",
            "amazon-bedrock/eu.anthropic.claude-opus-5-5",
            "xai/grok-4.20-0309-non-reasoning",
        ]
    );
}

#[test]
fn ts_model_families_isspecialvariantmodel_geo_prefixes_and_region_tags_not_ordinary_ids() {
    for v in [
        "amazon-bedrock/us-gov.anthropic.claude-opus-5-5",
        "amazon-bedrock/global.anthropic.claude-opus-5-5",
    ] {
        assert!(is_special_variant_model(&opt(v, v)), "{v}");
    }
    assert!(is_special_variant_model(&opt(
        "x/y",
        "Claude Opus 5.5 (GovCloud)"
    )));
    for v in [
        "anthropic/claude-opus-5-5",
        "openai-codex/gpt-5.2",
        "dgx-spark/glm-5.3-flash",
        "google-gemini-cli/gemini-3.1-pro",
    ] {
        assert!(!is_special_variant_model(&opt(v, v)), "{v}");
    }
}
