// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/model_pricing.test.ts` plus characterization tests (expected values taken from running the TS).
use lucid_models::model_pricing::*;

fn p(in_per_m: f64, out_per_m: f64) -> Price {
    Price {
        in_per_m,
        out_per_m,
    }
}

fn all(ids: &[&str], want: Price) {
    for id in ids {
        assert_eq!(list_price(id), want, "{id:?}");
    }
}

fn metered(model: &str, ti: f64, to: f64, ci: f64, co: f64) -> LedgerModel {
    LedgerModel {
        model: model.to_string(),
        tokens: Some(TokenCounts {
            input: Some(ti),
            output: Some(to),
        }),
        cost: Some(TokenCounts {
            input: Some(ci),
            output: Some(co),
        }),
    }
}

fn opus_ledger() -> LedgerLike {
    LedgerLike {
        models: Some(vec![metered(
            "anthropic/claude-opus-4-8",
            1_000_000.0,
            500_000.0,
            12.0,
            30.0,
        )]),
        totals: Some(LedgerTotals {
            cache_hit_rate: Some(0.6),
        }),
    }
}

fn rate(r: f64) -> LedgerLike {
    LedgerLike {
        models: None,
        totals: Some(LedgerTotals {
            cache_hit_rate: Some(r),
        }),
    }
}

#[test]
fn ts_model_pricing_matches_the_cheapest_most_specific_marker_first() {
    assert_eq!(list_price("openai-codex/gpt-5.4-nano").in_per_m, 0.05);
    assert_eq!(list_price("google/gemini-3.1-flash-lite").in_per_m, 0.10);
    assert_eq!(list_price("asksage-openai/gpt-5-mini").in_per_m, 0.25);
    assert_eq!(list_price("anthropic/claude-haiku-4-5").in_per_m, 0.80);
    assert_eq!(
        list_price("asksage-google/google-gemini-3.5-flash-gov").in_per_m,
        0.30
    );
}

#[test]
fn ts_model_pricing_flagships_and_family_fallbacks() {
    assert_eq!(list_price("anthropic/claude-opus-4-8"), p(15.0, 75.0));
    assert_eq!(list_price("anthropic/claude-sonnet-4-6"), p(3.0, 15.0));
    assert_eq!(list_price("google/gemini-3-pro").in_per_m, 1.25);
    assert_eq!(list_price("openai-codex/gpt-5.5").in_per_m, 1.25);
}

#[test]
fn ts_model_pricing_gemini_4_argon_p_model_8_is_estimated_at_the_4_20_standard() {
    all(
        &[
            "google/gemini-4-argon",
            "gemini-4-argon",
            "openrouter/google/gemini-4-argon",
        ],
        p(4.0, 20.0),
    );
    assert_eq!(list_price("google/gemini-3.8-flash"), p(0.30, 2.50));
    assert_eq!(list_price("google/gemini-3.1-pro-preview"), p(1.25, 10.0));
}

#[test]
fn ts_model_pricing_gemini_4_neon_and_hydrogen_omp_19_4_1_carry_their_cataloged() {
    all(
        &[
            "google/gemini-4-neon",
            "gemini-4-neon",
            "openrouter/google/gemini-4-neon",
            "vercel-ai-gateway/google/gemini-4-neon",
        ],
        p(3.0, 15.0),
    );
    all(
        &[
            "google/gemini-4-hydrogen",
            "gemini-4-hydrogen",
            "openrouter/google/gemini-4-hydrogen",
        ],
        p(1.5, 7.5),
    );
}

#[test]
fn ts_model_pricing_gemini_4_carbon_is_priced_at_its_4_20_list_rate_the_2_10() {
    all(
        &[
            "google/gemini-4-carbon",
            "gemini-4-carbon",
            "openrouter/google/gemini-4-carbon",
        ],
        p(4.0, 20.0),
    );
}

#[test]
fn ts_model_pricing_an_openrouter_batch_variant_lists_at_half_the_standard_rate() {
    assert_eq!(
        list_price("openrouter/google/gemini-4-neon:batch"),
        p(1.5, 7.5)
    );
    assert_eq!(
        list_price("openrouter/google/gemini-4-hydrogen:batch"),
        p(0.75, 3.75)
    );
    assert_eq!(
        list_price("openrouter/google/gemini-4-carbon:batch"),
        p(2.0, 10.0)
    );
}

#[test]
fn ts_model_pricing_amazon_ergo_1_0_carries_its_1_3_rate_on_the_openrouter_and() {
    all(
        &[
            "amazon/ergo-1.0",
            "openrouter/amazon/ergo-1.0",
            "global.amazon.ergo-1.0",
            "us.amazon.ergo-1.0",
            "ergo-1.0",
        ],
        p(1.0, 3.0),
    );
}

#[test]
fn ts_model_pricing_opus_5_is_priced_at_its_own_halved_rate_not_the_generic() {
    assert_eq!(list_price("anthropic/claude-opus-5"), p(5.0, 25.0));
    assert_eq!(list_price("anthropic/claude-opus-4-8"), p(15.0, 75.0));
}

#[test]
fn ts_model_pricing_opus_5_5_is_priced_at_its_own_4_20_rate_not_the_opus_5_row() {
    assert_eq!(list_price("anthropic/claude-opus-5-5"), p(4.0, 20.0));
    assert_eq!(list_price("anthropic/claude-opus-5"), p(5.0, 25.0));
}

#[test]
fn ts_model_pricing_haiku_5_5_p_model_7_carries_its_cataloged_0_10_0_50_on_both() {
    all(
        &[
            "anthropic/claude-haiku-5-5",
            "vercel-ai-gateway/anthropic/claude-haiku-5.5",
            "claude-haiku-5-5",
        ],
        p(0.10, 0.50),
    );
    all(
        &[
            "anthropic/claude-haiku-4-5",
            "anthropic/claude-haiku-4-5-20251001",
        ],
        p(0.80, 4.00),
    );
}

#[test]
fn ts_model_pricing_gpt_6_3_and_6_2_astra_p_model_12_carry_their_cataloged_8_40() {
    all(
        &[
            "openai-codex/gpt-6.3-astra",
            "openai/gpt-6.3-astra",
            "openrouter/openai/gpt-6.3-astra",
            "vercel-ai-gateway/openai/gpt-6.3-astra",
            "opencode-zen/gpt-6.3-astra",
            "openai-codex/gpt-6.2-astra",
        ],
        p(8.0, 40.0),
    );
    all(
        &["openai-codex/gpt-6-astra", "openai/gpt-6-astra"],
        p(10.0, 50.0),
    );
}

#[test]
fn ts_model_pricing_sonnet_5_5_p_model_6_carries_its_cataloged_2_10_on_every() {
    all(
        &[
            "anthropic/claude-sonnet-5-5",
            "amazon-bedrock/global.anthropic.claude-sonnet-5-5",
            "google-vertex/claude-sonnet-5-5@default",
            "openrouter/anthropic/claude-sonnet-5.5",
            "kilo/anthropic/claude-sonnet-5.5",
            "vercel-ai-gateway/anthropic/claude-sonnet-5.5",
            "claude-sonnet-5-5",
        ],
        p(2.0, 10.0),
    );
    all(
        &["anthropic/claude-sonnet-5", "anthropic/claude-sonnet-4-6"],
        p(3.0, 15.0),
    );
}

#[test]
fn ts_model_pricing_opus_5_6_and_sonnet_5_6_p_model_13_keep_the_5_5_rates_on() {
    all(
        &[
            "anthropic/claude-opus-5-6",
            "openrouter/anthropic/claude-opus-5.6",
            "kilo/anthropic/claude-opus-5.6",
            "vercel-ai-gateway/anthropic/claude-opus-5.6",
            "stencil/anthropic/claude-opus-5-6",
            "amazon-bedrock/global.anthropic.claude-opus-5-6",
            "google-vertex/claude-opus-5-6@default",
        ],
        p(4.0, 20.0),
    );
    all(
        &[
            "anthropic/claude-sonnet-5-6",
            "openrouter/anthropic/claude-sonnet-5.6",
            "amazon-bedrock/global.anthropic.claude-sonnet-5-6",
        ],
        p(2.0, 10.0),
    );
}

#[test]
fn ts_model_pricing_a_claude_release_newer_than_the_table_is_estimated_at_its() {
    all(
        &["anthropic/claude-opus-5-7", "anthropic/claude-opus-6"],
        p(4.0, 20.0),
    );
    all(
        &[
            "openrouter/anthropic/claude-sonnet-5.7",
            "anthropic/claude-sonnet-5-50",
        ],
        p(2.0, 10.0),
    );
    assert_eq!(list_price("anthropic/claude-haiku-5-50"), p(0.10, 0.50));
    all(
        &["anthropic/claude-fable-5-20", "anthropic/claude-mythos-6"],
        p(8.0, 40.0),
    );
    assert_eq!(list_price("anthropic/claude-opus-5-7-mini").in_per_m, 0.25);
}

#[test]
fn ts_model_pricing_omp_s_on_device_apple_provider_has_no_api_bill_so_it_lists() {
    assert_eq!(list_price("apple/on-device"), p(0.0, 0.0));
    assert_eq!(list_price("pineapple/on-device"), p(3.0, 15.0));
}

#[test]
fn ts_model_pricing_fable_mythos_are_priced_at_the_frontier_rate_not_the_sonnet() {
    all(
        &[
            "anthropic/claude-fable-5",
            "anthropic/claude-fable-5-1",
            "anthropic/claude-mythos-5-1",
        ],
        p(10.0, 50.0),
    );
}

#[test]
fn ts_model_pricing_fable_mythos_5_2_p_model_10_carry_their_cataloged_8_40_on() {
    all(
        &[
            "anthropic/claude-fable-5-2",
            "anthropic/claude-mythos-5-2",
            "vercel-ai-gateway/anthropic/claude-fable-5.2",
            "amazon-bedrock/anthropic.claude-mythos-5-2",
        ],
        p(8.0, 40.0),
    );
    all(
        &[
            "anthropic/claude-fable-5",
            "anthropic/claude-fable-5-1",
            "anthropic/claude-mythos-5-1",
        ],
        p(10.0, 50.0),
    );
}

#[test]
fn ts_model_pricing_the_gpt_6_tiers_carry_their_cataloged_rates_astra_sol_luna() {
    assert_eq!(list_price("openai-codex/gpt-6-astra"), p(10.0, 50.0));
    assert_eq!(list_price("openai/gpt-6-sol"), p(2.0, 10.0));
    assert_eq!(list_price("openai/gpt-6-luna"), p(0.10, 0.50));
    assert_eq!(list_price("openai-codex/gpt-6-mini").in_per_m, 0.25);
}

#[test]
fn ts_model_pricing_an_unpriced_gpt_generation_still_falls_into_the_gpt_family() {
    assert_eq!(list_price("openai/gpt-6").in_per_m, 1.25);
    assert_eq!(list_price("openai/gpt-7-astra").in_per_m, 1.25);
}

#[test]
fn ts_model_pricing_unknown_a_sane_default() {
    assert_eq!(list_price("acme/whatever-7"), p(3.0, 15.0));
}

#[test]
fn ts_model_pricing_derives_the_actual_per_million_price_from_the_user_s_usage() {
    let (price, source) = price_for("anthropic/claude-opus-4-8", Some(&opus_ledger()));
    assert_eq!(source, PriceSource::Actual);
    // toBeCloseTo(x, 5): |got - x| < 0.5e-5
    assert!((price.in_per_m - 12.0).abs() < 0.5e-5, "{price:?}");
    assert!((price.out_per_m - 60.0).abs() < 0.5e-5, "{price:?}");
}

#[test]
fn ts_model_pricing_falls_back_to_list_price_for_a_model_not_in_the_ledger_or() {
    let l = opus_ledger();
    assert_eq!(
        price_for("anthropic/claude-haiku-4-5", Some(&l)).1,
        PriceSource::List
    );
    assert_eq!(
        price_for("anthropic/claude-haiku-4-5", Some(&l)).0.in_per_m,
        0.80
    );
    assert_eq!(
        price_for("anthropic/claude-opus-4-8", None).1,
        PriceSource::List
    );
}

#[test]
fn ts_model_pricing_prefers_the_ledger_s_observed_rate_else_a_modest_default() {
    assert_eq!(assumed_cache_rate(Some(&rate(0.7))), 0.7);
    assert_eq!(assumed_cache_rate(None), 0.35);
    assert_eq!(assumed_cache_rate(Some(&rate(2.0))), 0.35);
}

#[test]
fn ts_model_pricing_price_at_the_cataloged_2_6_per_mtok_with_or_without_a() {
    all(
        &[
            "xai-oauth/grok-4.7",
            "xai/grok-4.7",
            "grok-4.7",
            "xai/grok-4.6",
            "github-copilot/grok-4.7",
        ],
        p(2.0, 6.0),
    );
}

#[test]
fn ts_model_pricing_older_grok_ids_the_catalog_prices_differently_are_not_swept() {
    assert_ne!(list_price("xai/grok-4.20-0309-reasoning"), p(2.0, 6.0));
}

#[test]
fn characterization_model_id_is_lowercased_before_matching() {
    assert_eq!(list_price("APPLE/On-Device"), p(0.0, 0.0));
    assert_eq!(list_price("Anthropic/Claude-OPUS-4-7"), p(15.0, 75.0));
    assert_eq!(list_price("GEMINI-4-ARGON"), p(4.0, 20.0));
    assert_eq!(list_price("AMAZON/ERGO-1.0"), p(1.0, 3.0));
    // U+212A KELVIN SIGN lowercases to ASCII k; U+0130 lowercases to "i\u{307}".
    assert_eq!(list_price("HAI\u{212a}U"), p(0.80, 4.00));
    assert_eq!(list_price("\u{130}NANO"), p(0.05, 0.40));
    assert_eq!(list_price("\u{130}"), p(3.0, 15.0));
}

#[test]
fn characterization_word_boundaries_are_ascii_only() {
    // JS \b (no u flag) treats every non-ASCII char as a non-word char, so é ends the version like "-" would.
    assert_eq!(list_price("grok-4.7é"), p(2.0, 6.0));
    // "_" and letters are word chars, so they do not end a version or a marker.
    assert_eq!(list_price("grok-4.7x"), p(3.0, 15.0));
    assert_eq!(list_price("mini_x"), p(3.0, 15.0));
    assert_eq!(list_price("pro_x"), p(3.0, 15.0));
    assert_eq!(list_price("xergo-1.0"), p(3.0, 15.0));
    assert_eq!(list_price("_ergo-1.0"), p(3.0, 15.0));
    assert_eq!(list_price("x-mini.y"), p(0.25, 2.00));
    assert_eq!(list_price("x.pro.y"), p(1.25, 10.0));
}

#[test]
fn characterization_digits_are_ascii_only() {
    // JS \d (no u flag) is [0-9]: Arabic-Indic digits never complete a gpt or gemini version.
    assert_eq!(list_price("gpt-\u{663}"), p(3.0, 15.0));
    assert_eq!(list_price("gemini-\u{664}-neon"), p(1.25, 10.0));
}

#[test]
fn characterization_first_matching_row_wins_and_markers_are_unanchored() {
    assert_eq!(list_price("apple/gpt-5-nano"), p(0.0, 0.0));
    assert_eq!(list_price("x/apple/foo"), p(3.0, 15.0));
    assert_eq!(list_price("geminimini"), p(1.25, 10.0));
    assert_eq!(list_price("boss"), p(0.10, 0.40));
    assert_eq!(list_price("sparkle"), p(0.25, 2.00));
    assert_eq!(list_price("gemini-4-argon-pro"), p(1.25, 10.0));
    assert_eq!(list_price("gpt-6.2-astra-pro"), p(1.25, 10.0));
    assert_eq!(list_price("ergo-1.0-pro"), p(1.25, 10.0));
    assert_eq!(list_price("O3-PRO"), p(1.25, 10.0));
    assert_eq!(list_price("openai/o4-mini"), p(0.25, 2.00));
    assert_eq!(list_price("foo3"), p(2.0, 8.0));
    assert_eq!(list_price("photo4k"), p(2.0, 8.0));
    assert_eq!(list_price("gemini-4-argonaut"), p(4.0, 20.0));
    assert_eq!(list_price("gemini-4.x-neon"), p(1.25, 10.0));
    assert_eq!(list_price("C:\\models\\opus"), p(15.0, 75.0));
}

#[test]
fn characterization_version_tails() {
    // A Claude version ends where its digits do; what follows does not matter.
    all(
        &[
            "claude-haiku5.5",
            "claude-haiku-5.5.1",
            "claude-haiku-5-5é",
            "claude-haiku-5-5x",
            "claude-haiku-5-5_",
        ],
        p(0.10, 0.50),
    );
    all(
        &["claude-opus-5-5é", "claude-opus-5-55", "claude-opus-50"],
        p(4.0, 20.0),
    );
    all(
        &["claude-opus-5é", "claude-opus-5x", "claude-opus-5.1"],
        p(5.0, 25.0),
    );
    // Without `claude-<line>` it is no release id, so the generic row prices it.
    all(&["fable-5-2é", "fable-5-2x"], p(10.0, 50.0));
    assert_eq!(list_price("gpt6.2-astra"), p(8.0, 40.0));
    assert_eq!(list_price("gpt-6.23-astra"), p(10.0, 50.0));
    assert_eq!(list_price("gpt-6.4-astra"), p(10.0, 50.0));
    assert_eq!(list_price("gpt6.1-sol"), p(2.0, 10.0));
    assert_eq!(list_price("grok4-6"), p(2.0, 6.0));
    assert_eq!(list_price("xai/grok-4.8"), p(3.0, 15.0));
    assert_eq!(list_price("gemini-10.25-carbon"), p(4.0, 20.0));
    assert_eq!(list_price("gpt-x"), p(3.0, 15.0));
}

#[test]
fn characterization_batch_suffix_halves_recursively_after_lowercasing() {
    assert_eq!(list_price("x:BATCH"), p(1.5, 7.5));
    assert_eq!(list_price(":batch"), p(1.5, 7.5));
    assert_eq!(list_price(":batch:batch"), p(0.75, 3.75));
    assert_eq!(list_price("apple/x:batch"), p(0.0, 0.0));
    assert_eq!(list_price("gpt-5-nano:batch"), p(0.025, 0.2));
    assert_eq!(list_price("gpt-6-astra:batch"), p(5.0, 25.0));
    assert_eq!(list_price("acme/whatever:batch "), p(3.0, 15.0));
    assert_eq!(list_price("acme:batched"), p(3.0, 15.0));
}

#[test]
fn characterization_empty_and_odd_ids_get_the_default() {
    for id in ["", "   ", "ünï/cødé-🦀", "apple", "o5", "acme/whatever-7"] {
        assert_eq!(list_price(id), p(3.0, 15.0), "{id:?}");
    }
    assert_eq!(list_price(&"x".repeat(500)), p(3.0, 15.0));
}

#[test]
fn characterization_price_for_matches_the_ledger_id_exactly_and_takes_the_first_entry() {
    let l = opus_ledger();
    // Ledger lookup is case-sensitive and not batch-aware, even though list_price lowercases.
    assert_eq!(
        price_for("ANTHROPIC/CLAUDE-OPUS-4-8", Some(&l)),
        (p(15.0, 75.0), PriceSource::List)
    );
    let neon = LedgerLike {
        models: Some(vec![metered("gemini-4-neon", 1.0, 1.0, 1.0, 1.0)]),
        totals: None,
    };
    assert_eq!(
        price_for("gemini-4-neon:batch", Some(&neon)),
        (p(1.5, 7.5), PriceSource::List)
    );
    // find() returns the FIRST entry with the id, even when it has no metered usage.
    let unmetered = LedgerModel {
        model: "m".into(),
        tokens: None,
        cost: None,
    };
    let dup = LedgerLike {
        models: Some(vec![unmetered, metered("m", 2.0, 2.0, 1.0, 1.0)]),
        totals: None,
    };
    assert_eq!(
        price_for("m", Some(&dup)),
        (p(3.0, 15.0), PriceSource::List)
    );
    let dup = LedgerLike {
        models: Some(vec![
            metered("m", 1.0, 1.0, 1.0, 1.0),
            metered("m", 2.0, 2.0, 1.0, 1.0),
        ]),
        totals: None,
    };
    assert_eq!(
        price_for("m", Some(&dup)),
        (p(1_000_000.0, 1_000_000.0), PriceSource::Actual)
    );
}

#[test]
fn characterization_price_for_needs_all_four_counts_strictly_positive() {
    let one = |m: LedgerModel| LedgerLike {
        models: Some(vec![m]),
        totals: None,
    };
    let partial = LedgerModel {
        model: "m".into(),
        tokens: Some(TokenCounts {
            input: Some(10.0),
            output: Some(10.0),
        }),
        cost: Some(TokenCounts {
            input: Some(1.0),
            output: None,
        }),
    };
    for l in [
        LedgerLike::default(),
        LedgerLike {
            models: Some(vec![]),
            totals: None,
        },
        one(LedgerModel {
            model: "m".into(),
            tokens: None,
            cost: None,
        }),
        one(partial),
        one(metered("m", 10.0, 0.0, 1.0, 1.0)),
        one(metered("m", -10.0, 10.0, 1.0, 1.0)),
        one(metered("m", 10.0, 10.0, -1.0, 1.0)),
    ] {
        assert_eq!(
            price_for("m", Some(&l)),
            (p(3.0, 15.0), PriceSource::List),
            "{l:?}"
        );
    }
}

#[test]
fn characterization_price_for_actual_is_cost_over_tokens_times_a_million() {
    let one = |m: LedgerModel| LedgerLike {
        models: Some(vec![m]),
        totals: None,
    };
    // (ci / ti) * 1e6, in that order: the float results below are what JS produced.
    assert_eq!(
        price_for("m", Some(&one(metered("m", 3.0, 7.0, 0.1, 0.2)))).0,
        p(33_333.333_333_333_336, 28_571.428_571_428_572)
    );
    assert_eq!(
        price_for("", Some(&one(metered("", 3.0, 7.0, 0.001, 0.0042)))).0,
        p(333.333_333_333_333_3, 600.0)
    );
    let u = "ünï/cødé-🦀";
    assert_eq!(
        price_for(u, Some(&one(metered(u, 1000.0, 1000.0, 0.003, 0.015)))).0,
        p(3.0, 14.999_999_999_999_998)
    );
    // A ledger that only carries totals still prices from the list.
    assert_eq!(
        price_for("apple/on-device", Some(&rate(0.9))),
        (p(0.0, 0.0), PriceSource::List)
    );
}

#[test]
fn characterization_assumed_cache_rate_bounds_are_inclusive() {
    assert_eq!(assumed_cache_rate(Some(&rate(0.0))), 0.0);
    assert_eq!(assumed_cache_rate(Some(&rate(1.0))), 1.0);
    assert_eq!(assumed_cache_rate(Some(&rate(5e-324))), 5e-324);
    assert_eq!(assumed_cache_rate(Some(&rate(-0.01))), 0.35);
    assert_eq!(assumed_cache_rate(Some(&rate(1.000_000_1))), 0.35);
    assert_eq!(assumed_cache_rate(Some(&rate(f64::NAN))), 0.35);
    assert_eq!(assumed_cache_rate(Some(&LedgerLike::default())), 0.35);
    let no_rate = LedgerLike {
        models: None,
        totals: Some(LedgerTotals {
            cache_hit_rate: None,
        }),
    };
    assert_eq!(assumed_cache_rate(Some(&no_rate)), 0.35);
}
