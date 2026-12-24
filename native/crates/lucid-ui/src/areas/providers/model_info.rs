// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Context windows and hover-card text per model: `app.ts` `MODEL_CTX`, `MODEL_INFO`,
//! `inferModelInfo` and `resolveModelInfo`. The two tables were generated from that source.

use std::borrow::Cow;

use super::picker_families::{capability_tier, family_of};

/// Context window in tokens, by short model id.
const CTX: &[(&str, u64)] = &[
    ("openai-codex/gpt-6.3-astra", 922_000),
    ("openai/gpt-6.3-astra", 272_000),
    ("claude-fable-5-2", 1_000_000),
    ("claude-mythos-5-2", 1_000_000),
    ("claude-fable-5-1", 1_000_000),
    ("claude-mythos-5-1", 1_000_000),
    ("claude-fable-5", 1_000_000),
    ("claude-mythos-5", 1_000_000),
    ("claude-opus-5-5", 1_000_000),
    ("claude-opus-5", 1_000_000),
    ("claude-opus-4-8", 1_000_000),
    ("claude-opus-4-7", 1_000_000),
    ("claude-opus-4-6", 1_000_000),
    ("claude-sonnet-4-6", 1_000_000),
    ("claude-sonnet-4-5", 1_000_000),
    ("claude-haiku-4-5", 200_000),
    ("claude-sonnet-5-5", 1_000_000),
    ("claude-haiku-5-5", 1_000_000),
    ("gpt-6-astra", 1_000_000),
    ("gpt-6-sol", 1_000_000),
    ("gpt-6-luna", 1_000_000),
    ("grok-4.7", 500_000),
    ("grok-4.6", 500_000),
    ("gpt-5.6-luna", 256_000),
    ("gpt-5.6-sol", 256_000),
    ("gpt-5.6-terra", 256_000),
    ("gpt-5.2", 256_000),
    ("gpt-5.5", 256_000),
    ("gpt-5.4", 256_000),
    ("gpt-5.1", 256_000),
    ("gpt-5", 256_000),
    ("gpt-5-mini", 256_000),
    ("gpt-4.1", 1_000_000),
    ("gpt-o3", 200_000),
    ("gpt-o3-mini", 200_000),
    ("gpt-o4-mini", 200_000),
    ("google-claude-45-opus", 200_000),
    ("google-claude-45-sonnet", 200_000),
    ("google-claude-45-haiku", 200_000),
    ("google-claude-sonnet-5", 200_000),
    ("google-claude-fable-5", 200_000),
    ("google-claude-48-opus", 200_000),
    ("google-claude-47-opus", 200_000),
    ("google-claude-46-opus", 200_000),
    ("google-claude-46-sonnet", 200_000),
    ("aws-bedrock-claude-45-sonnet-gov", 200_000),
    ("claude-opus-4", 200_000),
    ("claude-sonnet-4", 200_000),
    ("google-gemini-3.1-pro-com", 1_000_000),
    ("google-gemini-3.5-flash-gov", 1_000_000),
    ("google-gemini-2.5-pro", 1_000_000),
    ("google-gemini-2.5-flash", 1_000_000),
    ("gemini-4-argon", 1_000_000),
    ("gemini-3.8-flash", 1_000_000),
    ("gemini-4-neon", 1_048_576),
    ("gemini-4-hydrogen", 1_048_576),
    ("gemini-4-carbon", 1_048_576),
    ("amazon/ergo-1.0", 1_048_576),
    ("rag", 256_000),
];

type Card = (
    &'static str,
    u8,
    u8,
    &'static str,
    &'static str,
    Option<&'static str>,
);

/// Curated hover-card text: id, token expense, intelligence, efficiency, best for, context.
#[rustfmt::skip]
const INFO: &[Card] = &[

    ("claude-fable-5-2", 5, 5, "The current frontier ceiling at $8/$40 per Mtok, billed as pay-as-you-go credits rather than from your plan's included usage.", "The hardest novel reasoning and long-horizon agentic work, when cost is not the constraint.", Some("1M")),
    ("claude-mythos-5-2", 5, 5, "Fable 5.2's model for Anthropic-verified organizations, at $8/$40 per Mtok, billed as pay-as-you-go credits rather than from your plan's included usage.", "The hardest novel reasoning and long-horizon agentic work, when cost is not the constraint.", Some("1M")),
    ("claude-fable-5-1", 5, 5, "The prior frontier ceiling at $10/$50 per Mtok, billed as pay-as-you-go credits rather than from your plan's included usage.", "The hardest novel reasoning and long-horizon agentic work, when cost is not the constraint.", Some("1M")),
    ("claude-mythos-5-1", 5, 5, "The prior frontier ceiling at $10/$50 per Mtok, billed as pay-as-you-go credits rather than from your plan's included usage.", "The hardest novel reasoning and long-horizon agentic work, when cost is not the constraint.", Some("1M")),
    ("claude-fable-5", 5, 5, "Frontier capability at a premium price - worth it only when the task needs the ceiling.", "The hardest novel reasoning and long-horizon agentic work.", Some("1M")),
    ("claude-mythos-5", 5, 5, "Frontier capability at a premium price - worth it only when the task needs the ceiling.", "The hardest novel reasoning and long-horizon agentic work.", Some("1M")),
    ("claude-opus-5-5", 3, 5, "First of the Claude 5.5 family: Fable-5.1-level results on most work at 40% lower cost than Opus 5, with adaptive thinking always on.", "Hard bugs, architecture, and long-horizon agentic coding.", Some("1M")),
    ("claude-opus-5", 3, 5, "Frontier-class reasoning at about half the prior Opus price; a low/medium/high effort toggle trades cost for depth.", "Hard bugs, architecture, and long-horizon agentic coding.", Some("1M")),
    ("claude-opus-4-8", 4, 5, "Top-tier reasoning with strong value at the Opus tier.", "Hard bugs, architecture, multi-file refactors.", Some("1M")),
    ("claude-opus-4-7", 4, 5, "Near-4.8 capability for a little less.", "Complex coding when 4.8 is overkill.", Some("1M")),
    ("claude-opus-4-6", 4, 4, "Prior Opus - very capable, good to pin to.", "Complex work needing a stable version.", Some("1M")),
    ("claude-sonnet-5-5", 2, 4, "The Claude 5.5 family's balanced tier at $2/$10 per Mtok, half Opus 5.5's rate, with a 1M context window.", "Everyday coding, refactors, and code review at a workhorse price.", Some("1M")),
    ("claude-sonnet-4-6", 2, 4, "The best all-round speed-to-cost-to-quality balance.", "Everyday coding, refactors, code review.", Some("1M")),
    ("claude-sonnet-4-5", 2, 4, "Strong balanced workhorse (prior Sonnet).", "Everyday coding; a version pin.", Some("1M")),
    ("claude-haiku-5-5", 1, 3, "The Claude 5.5 family's fast tier at $0.10/$0.50 per Mtok, with a 1M context window and adaptive thinking.", "Quick edits, lookups, checkers, and high-volume subagent work.", Some("1M")),
    ("claude-haiku-4-5", 1, 3, "Fastest and cheapest Claude - excellent tokens-per-dollar.", "Quick edits, lookups, high-volume tasks.", Some("200K")),
    ("gpt-6-astra", 4, 5, "The first GPT-6 Astra flagship, with a 1M context window.", "Hard reasoning, architecture, and very long-context analysis.", Some("1M")),
    ("gpt-6.3-astra", 4, 5, "OpenAI's newest flagship: GPT-6.3 Astra at $8/$40 per Mtok, doubling input past 272K on the API; 922K context on Codex (272K on the API unless extended context is on).", "Hard reasoning, architecture, and very long-context analysis.", Some("922K")),
    ("gpt-6-sol", 2, 4, "GPT-6 mid tier: most of Astra's reasoning at $2/$10 per Mtok; 1M context.", "Everyday coding, analysis and long-context work at a workhorse price.", Some("1M")),
    ("gpt-6-luna", 1, 3, "GPT-6 fast tier at $0.10/$0.50 per Mtok; 1M context.", "Quick edits, lookups, and high-volume long-context tasks.", Some("1M")),
    ("grok-4.7", 2, 4, "xAI's newest Grok: strong reasoning at $2/$6 per Mtok, doubling past 200K input; 500K context.", "Everyday coding and analysis with long context at a low price.", Some("500K")),
    ("grok-4.6", 2, 4, "Prior Grok at the same $2/$6 price and 500K context.", "A version pin for Grok work.", Some("500K")),
    ("on-device", 1, 2, "Apple's on-device Foundation Model: runs on this Mac with no key and no network, so nothing you send leaves the machine.", "Quick private drafts, summaries, and lookups, even offline.", None),
    ("gpt-5.6-luna", 3, 5, "Newest mid-tier GPT-5.6; the default RAG model.", "General gov coding, analysis, and RAG grounding.", Some("256K")),
    ("gpt-5.6-sol", 4, 5, "GPT-5.6 tier variant.", "Demanding gov reasoning.", Some("256K")),
    ("gpt-5.6-terra", 4, 5, "GPT-5.6 tier variant.", "Demanding gov reasoning.", Some("256K")),
    ("gpt-5.2", 3, 4, "Solid general reasoning.", "General gov coding and analysis.", Some("256K")),
    ("gpt-5.5", 4, 5, "The most capable GPT-5 on the gateway.", "The hardest gov reasoning tasks.", Some("256K")),
    ("gpt-5.4", 4, 5, "High-capability GPT-5 variant.", "Demanding gov reasoning.", Some("256K")),
    ("gpt-5.1", 3, 4, "Capable GPT-5 variant.", "General-purpose gov work.", Some("256K")),
    ("gpt-5", 3, 4, "Solid GPT-5 baseline.", "Everyday gov coding and writing.", Some("256K")),
    ("gpt-5-mini", 2, 3, "Cheaper, faster GPT-5 - strong tokens-per-dollar.", "High-volume, latency-sensitive tasks.", Some("256K")),
    ("gpt-4.1", 2, 3, "Pre-GPT-5; huge context at lower cost.", "Very long context on a budget.", Some("1M")),
    ("gpt-o3", 4, 5, "Deliberate o-series reasoning.", "Math, logic, hard step-by-step problems.", Some("200K")),
    ("gpt-o3-mini", 2, 3, "Efficient reasoning at lower cost.", "Reasoning tasks on a budget.", Some("200K")),
    ("gpt-o4-mini", 2, 4, "Latest-gen reasoning, cost-effective.", "Cost-efficient deep reasoning.", Some("200K")),
    ("google-claude-sonnet-5", 4, 5, "Claude Sonnet 5 via the gov gateway - the newest Sonnet generation.", "Fast, frontier-strong gov coding.", Some("200K")),
    ("google-claude-fable-5", 4, 5, "Claude Fable 5 via the gov gateway.", "Frontier gov reasoning + synthesis.", Some("200K")),
    ("google-claude-48-opus", 5, 5, "Claude 4.8 Opus via the gov gateway - the strongest Claude Opus.", "The hardest gov coding, architecture, and reasoning.", Some("200K")),
    ("google-claude-47-opus", 5, 5, "Claude 4.7 Opus via the gov gateway.", "Very hard gov coding and reasoning.", Some("200K")),
    ("google-claude-46-opus", 5, 5, "Claude 4.6 Opus via the gov gateway.", "Hard gov coding and reasoning.", Some("200K")),
    ("google-claude-46-sonnet", 3, 4, "Balanced Claude 4.6 Sonnet via the gov gateway.", "Everyday gov coding and review.", Some("200K")),
    ("google-claude-45-opus", 5, 5, "Claude 4.5 Opus via the gov gateway.", "The hardest gov coding and reasoning.", Some("200K")),
    ("google-claude-45-sonnet", 3, 4, "Balanced Claude 4.5 via the gov gateway.", "Everyday gov coding and review.", Some("200K")),
    ("google-claude-45-haiku", 2, 3, "Fast, low-cost Claude 4.5 Haiku via the gov gateway.", "Quick gov edits, lookups, high-volume tasks.", Some("200K")),
    ("aws-bedrock-claude-45-sonnet-gov", 3, 4, "Claude 4.5 Sonnet inside AWS GovCloud.", "FedRAMP / IL-bound Sonnet workloads.", Some("200K")),
    ("claude-opus-4", 4, 5, "Claude Opus 4 via the gov gateway.", "Complex gov tasks.", Some("200K")),
    ("claude-sonnet-4", 3, 4, "Claude Sonnet 4 via the gov gateway.", "Balanced gov coding.", Some("200K")),
    ("google-gemini-3.1-pro-com", 3, 5, "Gemini 3.1 Pro with a 1M context.", "Huge-context gov analysis.", Some("1M")),
    ("google-gemini-3.5-flash-gov", 2, 3, "Fast Gemini in GovCloud; 1M context.", "Fast long-context gov tasks.", Some("1M")),
    ("google-gemini-2.5-pro", 3, 4, "Gemini 2.5 Pro; 1M context.", "Long-context reasoning.", Some("1M")),
    ("google-gemini-2.5-flash", 1, 3, "Fast, cheap Gemini; 1M context.", "High-volume long-context work.", Some("1M")),
    ("gemini-3.1-pro", 4, 5, "Google's flagship Gemini 3.1 Pro - top reasoning, 1M context.", "Complex reasoning, architecture, huge-context analysis.", Some("1M")),
    ("gemini-3.1-pro-preview", 4, 5, "Preview of Gemini 3.1 Pro - flagship reasoning, 1M context.", "Complex reasoning + huge-context analysis (preview).", Some("1M")),
    ("gemini-3-pro", 4, 5, "Gemini 3 Pro - top-tier reasoning, 1M context.", "Hard bugs, architecture, complex reasoning.", Some("1M")),
    ("gemini-3-pro-preview", 4, 5, "Preview of Gemini 3 Pro - top-tier reasoning, 1M context.", "Complex reasoning + architecture (preview).", Some("1M")),
    ("gemini-4-argon", 5, 5, "Google's flagship Gemini 4 Argon, 1M context. Expensive: $4/$20 per Mtok now that the $2/$10 launch promo has ended, and about twice the output tokens per task of its peers.", "Hard engineering, deep research, architecture, and subagent work. LUCID routes those to it from a Gemini session.", Some("1M")),
    ("gemini-4-neon", 4, 5, "Google's default Gemini 4 Neon, 1M context. Flagship-class reasoning at $3/$15 per Mtok, below Argon's price and LUCID's Gemini default.", "Everyday engineering, long-context analysis, and agent work.", Some("1M")),
    ("gemini-4-hydrogen", 2, 4, "Fast, low-cost Gemini 4 Hydrogen, 1M context. Reasoning at $1.50/$7.50 per Mtok, the cheapest Gemini 4.", "Quick edits, lookups, and high-volume long-context tasks.", Some("1M")),
    ("gemini-4-carbon", 4, 4, "Balanced Gemini 4 Carbon, 1M context. $4/$20 per Mtok at list now that its launch promo has ended.", "Steady coding and analysis between Hydrogen's speed and Neon's depth.", Some("1M")),
    ("gemini-3.8-flash", 1, 3, "Fast, cost-efficient Gemini 3.8 Flash, the current Flash line and LUCID's Gemini fallback when Neon is not offered; 1M context.", "Everyday turns, quick edits, lookups, high-volume long-context tasks.", Some("1M")),
    ("gemini-3.5-flash", 1, 3, "Fast, cost-efficient Gemini 3.5 Flash; 1M context.", "Quick edits, lookups, high-volume long-context tasks.", Some("1M")),
    ("gemini-3-flash", 1, 3, "Fast, cost-efficient Gemini 3 Flash; 1M context.", "Quick edits, lookups, high-volume tasks.", Some("1M")),
    ("gemini-3-flash-preview", 1, 3, "Preview of Gemini 3 Flash - fast + cheap; 1M context.", "Quick edits + high-volume tasks (preview).", Some("1M")),
    ("gemini-3.1-flash-image", 2, 3, "Gemini 3.1 Flash with image generation; 1M context.", "Fast multimodal + image-generation tasks.", Some("1M")),
    ("gemini-3.1-flash-lite", 1, 3, "Lightest, fastest Gemini; 1M context.", "High-volume, latency-sensitive tasks.", Some("1M")),
    ("gemini-3.1-flash-lite-preview", 1, 3, "Preview of the lightest, fastest Gemini; 1M context.", "High-volume, latency-sensitive tasks (preview).", Some("1M")),
    ("gemini-2.5-pro", 3, 4, "Gemini 2.5 Pro - strong balanced reasoning; 1M context.", "Long-context reasoning and everyday Pro work.", Some("1M")),
    ("gemini-2.5-flash", 1, 3, "Fast, cheap Gemini 2.5 Flash; 1M context.", "High-volume long-context work.", Some("1M")),
    ("amazon/ergo-1.0", 2, 4, "Amazon Ergo 1.0 via OpenRouter, 1M context. Reasoning at $1/$3 per Mtok.", "Long-context agent work on a budget.", Some("1M")),
    ("rag", 3, 4, "Dataset-grounded answers with citations - only as good as your selected datasets.", "Questions over your selected knowledge bases.", Some("256K")),
];

/// What a model's hover card says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    /// Token expense, 1 to 5.
    pub exp: u8,
    /// Intelligence level, 1 to 5.
    pub iq: u8,
    /// The one-paragraph description.
    pub eff: Cow<'static, str>,
    /// "Best for".
    pub best: &'static str,
    /// Context window as written, e.g. "1M".
    pub ctx: Option<Cow<'static, str>>,
}

/// `shortModelId`: without the `anthropic/` or `asksage-<provider>/` prefix.
pub fn short_model_id(value: &str) -> &str {
    let v = value.strip_prefix("anthropic/").unwrap_or(value);
    match v.strip_prefix("asksage-").and_then(|r| r.split_once('/')) {
        Some((provider, id))
            if !provider.is_empty() && provider.bytes().all(|b| b.is_ascii_lowercase()) =>
        {
            id
        }
        _ => v,
    }
}

/// The id without its first path segment (`stripProvider`).
fn base_id(value: &str) -> &str {
    value.split_once('/').map_or(value, |(_, id)| id)
}

/// `modelCtx`: the model's real context window, if known. omp's reported size is wrong for the
/// gateway models, so this wins over it.
pub fn model_ctx(value: &str) -> Option<u64> {
    let of = |key: &str| CTX.iter().find(|r| r.0 == key).map(|r| r.1);
    of(short_model_id(value)).or_else(|| of(base_id(value)))
}

/// `resolveModelInfo`: the curated card, else one inferred from family and tier.
pub fn model_info(value: &str) -> ModelInfo {
    let of = |key: &str| INFO.iter().find(|r| r.0 == key);
    if let Some(&(_, exp, iq, eff, best, ctx)) =
        of(short_model_id(value)).or_else(|| of(base_id(value)))
    {
        return ModelInfo {
            exp,
            iq,
            eff: eff.into(),
            best,
            ctx: ctx.map(Into::into),
        };
    }
    let family = family_of(value).id;
    let tier = capability_tier(value);
    let (small, big) = (tier == 0, tier == 2);
    let name = match family {
        "claude" => "Anthropic Claude",
        "gemini" => "Google Gemini",
        "gpt" => "OpenAI GPT",
        "gpt-o" => "OpenAI o-series",
        "apple" => "Apple on-device",
        "rag" => "AskSage RAG",
        _ => "this provider",
    };
    let kind = if small {
        "fast, cost-efficient"
    } else if big {
        "top-capability"
    } else {
        "balanced"
    };
    ModelInfo {
        exp: if big {
            4
        } else if small {
            1
        } else {
            3
        },
        iq: if big {
            5
        } else if small {
            3
        } else {
            4
        },
        eff: format!("A {kind} {name} model.").into(),
        best: if family == "gpt-o" {
            "Step-by-step reasoning, math, logic."
        } else if small {
            "Quick edits, lookups, high-volume tasks."
        } else if big {
            "Hard bugs, architecture, complex reasoning."
        } else {
            "Everyday coding and analysis."
        },
        ctx: model_ctx(value).map(|n| {
            if n >= 1_000_000 {
                "1M".into()
            } else {
                format!("{}K", (n + 500) / 1000).into()
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_and_cards_resolve_through_route_prefixes() {
        assert_eq!(
            short_model_id("asksage-google/google-gemini-2.5-pro"),
            "google-gemini-2.5-pro"
        );
        assert_eq!(model_ctx("anthropic/claude-haiku-4-5"), Some(200_000));
        assert_eq!(model_ctx("xai-oauth/grok-4.7"), Some(500_000));
        assert_eq!(model_ctx("openai-codex/gpt-6.3-astra"), Some(922_000));
        assert_eq!(model_ctx("openai/gpt-6.3-astra"), Some(272_000));
        assert_eq!(
            model_ctx("asksage-gov/google-claude-45-opus"),
            Some(200_000)
        );
        assert_eq!(model_ctx("amazon/ergo-1.0"), Some(1_048_576));
        assert_eq!(model_ctx("acme/unknown"), None);
        assert_eq!(model_info("google-antigravity/gemini-3-pro").iq, 5);
        assert_eq!(model_info("acme/unknown").ctx, None);
    }
}
