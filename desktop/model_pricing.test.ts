// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/model_pricing.test.ts
//
// P-GOAL.7 (ADR-0049): per-model pricing. Verifies the tier table matches the right markers in the right
// order (lite/mini before the family fallback), that actual usage overrides the list price, and that the
// assumed cache rate prefers the ledger's observed value.

import { describe, expect, test } from "bun:test";
import { assumedCacheRate, listPrice, priceFor, type LedgerLike } from "./model_pricing.ts";

describe("listPrice tiers", () => {
  test("matches the cheapest/most-specific marker first", () => {
    expect(listPrice("openai-codex/gpt-5.4-nano").inPerM).toBe(0.05);
    expect(listPrice("google/gemini-3.1-flash-lite").inPerM).toBe(0.10); // lite, not flash
    expect(listPrice("asksage-openai/gpt-5-mini").inPerM).toBe(0.25);    // mini, not the gpt fallback
    expect(listPrice("anthropic/claude-haiku-4-5").inPerM).toBe(0.80);
    expect(listPrice("asksage-google/google-gemini-3.5-flash-gov").inPerM).toBe(0.30);
  });
  test("flagships and family fallbacks", () => {
    expect(listPrice("anthropic/claude-opus-4-8")).toEqual({ inPerM: 15, outPerM: 75 });
    expect(listPrice("anthropic/claude-sonnet-4-6")).toEqual({ inPerM: 3, outPerM: 15 });
    expect(listPrice("google/gemini-3-pro").inPerM).toBe(1.25);
    expect(listPrice("openai-codex/gpt-5.5").inPerM).toBe(1.25);
  });
  test("Gemini 4 Argon (P-MODEL.8) is estimated at the $4/$20 standard rate; other Gemini rows unchanged", () => {
    for (const id of ["google/gemini-4-argon", "gemini-4-argon", "openrouter/google/gemini-4-argon"]) {
      expect(listPrice(id)).toEqual({ inPerM: 4, outPerM: 20 });
    }
    expect(listPrice("google/gemini-3.8-flash")).toEqual({ inPerM: 0.30, outPerM: 2.50 });
    expect(listPrice("google/gemini-3.1-pro-preview")).toEqual({ inPerM: 1.25, outPerM: 10 });
  });
  test("Gemini 4 Neon and Hydrogen (omp 19.4.1) carry their cataloged rates on every route spelling", () => {
    for (const id of ["google/gemini-4-neon", "gemini-4-neon", "openrouter/google/gemini-4-neon", "vercel-ai-gateway/google/gemini-4-neon"]) {
      expect(listPrice(id)).toEqual({ inPerM: 3, outPerM: 15 });
    }
    for (const id of ["google/gemini-4-hydrogen", "gemini-4-hydrogen", "openrouter/google/gemini-4-hydrogen"]) {
      expect(listPrice(id)).toEqual({ inPerM: 1.5, outPerM: 7.5 });
    }
  });
  test("Gemini 4 Carbon is priced at its $4/$20 list rate (the $2/$10 promo ended 2026-12-01), same as Argon", () => {
    for (const id of ["google/gemini-4-carbon", "gemini-4-carbon", "openrouter/google/gemini-4-carbon"]) {
      expect(listPrice(id)).toEqual({ inPerM: 4, outPerM: 20 });
    }
  });
  test("an OpenRouter :batch variant lists at half the standard rate", () => {
    expect(listPrice("openrouter/google/gemini-4-neon:batch")).toEqual({ inPerM: 1.5, outPerM: 7.5 });
    expect(listPrice("openrouter/google/gemini-4-hydrogen:batch")).toEqual({ inPerM: 0.75, outPerM: 3.75 });
    expect(listPrice("openrouter/google/gemini-4-carbon:batch")).toEqual({ inPerM: 2, outPerM: 10 });
  });
  test("Amazon Ergo 1.0 carries its $1/$3 rate on the OpenRouter and Bedrock spellings, not the default", () => {
    for (const id of ["amazon/ergo-1.0", "openrouter/amazon/ergo-1.0", "global.amazon.ergo-1.0", "us.amazon.ergo-1.0", "ergo-1.0"]) {
      expect(listPrice(id)).toEqual({ inPerM: 1, outPerM: 3 });
    }
  });
  // P-MODEL.2: the three rows added for the current catalog. Each is order-sensitive, so these assertions
  // are really guarding TABLE's ordering: a future insert above them silently re-prices the flagships.
  test("Opus 5 is priced at its own halved rate, NOT the generic Opus row", () => {
    expect(listPrice("anthropic/claude-opus-5")).toEqual({ inPerM: 5, outPerM: 25 });
    expect(listPrice("anthropic/claude-opus-4-8")).toEqual({ inPerM: 15, outPerM: 75 }); // older Opus unchanged
  });
  test("Opus 5.5 is priced at its own $4/$20 rate, NOT the Opus 5 row whose `[-.]` tail would eat it", () => {
    expect(listPrice("anthropic/claude-opus-5-5")).toEqual({ inPerM: 4, outPerM: 20 });
    expect(listPrice("anthropic/claude-opus-5")).toEqual({ inPerM: 5, outPerM: 25 }); // Opus 5 unchanged
  });
  test("Haiku 5.5 (P-MODEL.7) carries its cataloged $0.10/$0.50 on both route spellings; Haiku 4.5 keeps $0.80/$4", () => {
    for (const id of ["anthropic/claude-haiku-5-5", "vercel-ai-gateway/anthropic/claude-haiku-5.5", "claude-haiku-5-5"]) {
      expect(listPrice(id)).toEqual({ inPerM: 0.10, outPerM: 0.50 });
    }
    for (const id of ["anthropic/claude-haiku-4-5", "anthropic/claude-haiku-4-5-20251001"]) {
      expect(listPrice(id)).toEqual({ inPerM: 0.80, outPerM: 4.00 });
    }
  });
  test("GPT-6.3 and 6.2 Astra (P-MODEL.12) carry their cataloged $8/$40 on every route; GPT-6 Astra keeps $10/$50", () => {
    for (const id of ["openai-codex/gpt-6.3-astra", "openai/gpt-6.3-astra", "openrouter/openai/gpt-6.3-astra",
                      "vercel-ai-gateway/openai/gpt-6.3-astra", "opencode-zen/gpt-6.3-astra", "openai-codex/gpt-6.2-astra"]) {
      expect(listPrice(id)).toEqual({ inPerM: 8, outPerM: 40 });
    }
    for (const id of ["openai-codex/gpt-6-astra", "openai/gpt-6-astra"]) {
      expect(listPrice(id)).toEqual({ inPerM: 10, outPerM: 50 });
    }
  });
  test("Sonnet 5.5 (P-MODEL.6) carries its cataloged $2/$10 on every route spelling; other Sonnets keep $3/$15", () => {
    for (const id of ["anthropic/claude-sonnet-5-5", "amazon-bedrock/global.anthropic.claude-sonnet-5-5",
                      "google-vertex/claude-sonnet-5-5@default", "openrouter/anthropic/claude-sonnet-5.5",
                      "kilo/anthropic/claude-sonnet-5.5", "vercel-ai-gateway/anthropic/claude-sonnet-5.5", "claude-sonnet-5-5"]) {
      expect(listPrice(id)).toEqual({ inPerM: 2, outPerM: 10 });
    }
    for (const id of ["anthropic/claude-sonnet-5", "anthropic/claude-sonnet-4-6"]) {
      expect(listPrice(id)).toEqual({ inPerM: 3, outPerM: 15 });
    }
  });
  test("Opus 5.6 and Sonnet 5.6 (P-MODEL.13) keep the 5.5 rates on every route spelling omp 19.8.7 lists", () => {
    for (const id of ["anthropic/claude-opus-5-6", "openrouter/anthropic/claude-opus-5.6", "kilo/anthropic/claude-opus-5.6",
                      "vercel-ai-gateway/anthropic/claude-opus-5.6", "stencil/anthropic/claude-opus-5-6", "amazon-bedrock/global.anthropic.claude-opus-5-6",
                      "google-vertex/claude-opus-5-6@default"]) {
      expect(listPrice(id)).toEqual({ inPerM: 4, outPerM: 20 });
    }
    for (const id of ["anthropic/claude-sonnet-5-6", "openrouter/anthropic/claude-sonnet-5.6", "amazon-bedrock/global.anthropic.claude-sonnet-5-6"]) {
      expect(listPrice(id)).toEqual({ inPerM: 2, outPerM: 10 });
    }
  });
  test("a Claude release newer than the table is estimated at its own line's newest row, never another line's", () => {
    // The next releases nobody has added a row for: each inherits its line's latest price, not the older
    // generic row (Opus $15/$75, Sonnet $3/$15, Haiku $0.80/$4, Fable $10/$50) and not the unknown default.
    expect(listPrice("anthropic/claude-opus-5-7")).toEqual({ inPerM: 4, outPerM: 20 });
    expect(listPrice("anthropic/claude-opus-6")).toEqual({ inPerM: 4, outPerM: 20 });
    expect(listPrice("openrouter/anthropic/claude-sonnet-5.7")).toEqual({ inPerM: 2, outPerM: 10 });
    expect(listPrice("anthropic/claude-sonnet-5-50")).toEqual({ inPerM: 2, outPerM: 10 });
    expect(listPrice("anthropic/claude-haiku-5-50")).toEqual({ inPerM: 0.10, outPerM: 0.50 });
    expect(listPrice("anthropic/claude-fable-5-20")).toEqual({ inPerM: 8, outPerM: 40 });
    expect(listPrice("anthropic/claude-mythos-6")).toEqual({ inPerM: 8, outPerM: 40 });
    // A small-tier suffix on a future id is still priced by its marker first.
    expect(listPrice("anthropic/claude-opus-5-7-mini").inPerM).toBe(0.25);
  });
  test("omp's on-device apple provider has no API bill, so it lists at zero, not the default", () => {
    expect(listPrice("apple/on-device")).toEqual({ inPerM: 0, outPerM: 0 });
    expect(listPrice("pineapple/on-device")).toEqual({ inPerM: 3, outPerM: 15 }); // anchored on the provider prefix
  });
  test("Fable / Mythos are priced at the frontier rate, not the sonnet-ish default", () => {
    for (const m of ["anthropic/claude-fable-5", "anthropic/claude-fable-5-1", "anthropic/claude-mythos-5-1"]) {
      expect(listPrice(m)).toEqual({ inPerM: 10, outPerM: 50 });
    }
  });
  test("Fable / Mythos 5.2 (P-MODEL.10) carry their cataloged $8/$40 on every route spelling; 5 and 5.1 keep $10/$50", () => {
    for (const id of ["anthropic/claude-fable-5-2", "anthropic/claude-mythos-5-2", "vercel-ai-gateway/anthropic/claude-fable-5.2", "amazon-bedrock/anthropic.claude-mythos-5-2"]) {
      expect(listPrice(id)).toEqual({ inPerM: 8, outPerM: 40 });
    }
    for (const id of ["anthropic/claude-fable-5", "anthropic/claude-fable-5-1", "anthropic/claude-mythos-5-1"]) {
      expect(listPrice(id)).toEqual({ inPerM: 10, outPerM: 50 });
    }
  });
  test("the GPT-6 tiers carry their cataloged rates: Astra, Sol, Luna are three different prices", () => {
    expect(listPrice("openai-codex/gpt-6-astra")).toEqual({ inPerM: 10, outPerM: 50 });
    expect(listPrice("openai/gpt-6-sol")).toEqual({ inPerM: 2, outPerM: 10 });
    expect(listPrice("openai/gpt-6-luna")).toEqual({ inPerM: 0.10, outPerM: 0.50 });
    expect(listPrice("openai-codex/gpt-6-mini").inPerM).toBe(0.25); // small-tier markers still win
  });
  test("an unpriced GPT generation still falls into the GPT family estimate, not the unknown default", () => {
    expect(listPrice("openai/gpt-6").inPerM).toBe(1.25);
    expect(listPrice("openai/gpt-7-astra").inPerM).toBe(1.25);
  });
  test("unknown ⇒ a sane default", () => {
    expect(listPrice("acme/whatever-7")).toEqual({ inPerM: 3, outPerM: 15 });
  });
});

describe("priceFor", () => {
  const ledger: LedgerLike = {
    models: [{ model: "anthropic/claude-opus-4-8", tokens: { input: 1_000_000, output: 500_000 }, cost: { input: 12, output: 30 } }],
    totals: { cacheHitRate: 0.6 },
  };
  test("derives the ACTUAL per-million price from the user's usage when metered", () => {
    const r = priceFor("anthropic/claude-opus-4-8", ledger);
    expect(r.source).toBe("actual");
    expect(r.price.inPerM).toBeCloseTo(12, 5);  // $12 / 1M input tokens
    expect(r.price.outPerM).toBeCloseTo(60, 5); // $30 / 0.5M output tokens
  });
  test("falls back to LIST price for a model not in the ledger (or with no metered usage)", () => {
    expect(priceFor("anthropic/claude-haiku-4-5", ledger).source).toBe("list");
    expect(priceFor("anthropic/claude-haiku-4-5", ledger).price.inPerM).toBe(0.80);
    expect(priceFor("anthropic/claude-opus-4-8", null).source).toBe("list");
  });
});

describe("assumedCacheRate", () => {
  test("prefers the ledger's observed rate, else a modest default", () => {
    expect(assumedCacheRate({ totals: { cacheHitRate: 0.7 } })).toBe(0.7);
    expect(assumedCacheRate(null)).toBe(0.35);
    expect(assumedCacheRate({ totals: { cacheHitRate: 2 } })).toBe(0.35); // out of range ⇒ default
  });
});

describe("Grok 4.6 / 4.7 (omp 18.2.10 catalog)", () => {
  test("price at the cataloged $2/$6 per Mtok, with or without a provider prefix", () => {
    for (const id of ["xai-oauth/grok-4.7", "xai/grok-4.7", "grok-4.7", "xai/grok-4.6", "github-copilot/grok-4.7"]) {
      expect(listPrice(id)).toEqual({ inPerM: 2.0, outPerM: 6.0 });
    }
  });
  test("older Grok ids the catalog prices differently are not swept into the 4.6/4.7 row", () => {
    expect(listPrice("xai/grok-4.20-0309-reasoning")).not.toEqual({ inPerM: 2.0, outPerM: 6.0 });
  });
});
