// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/model_pricing.ts. Every TABLE row is hit at least once (plus its order neighbours),
// with :batch, case and unicode variants. Encodings:
// - list_price: in = model id; out = { inPerM, outPerM }.
// - price_for: in = { model, ledger } (ledger null = absent; absent members are omitted); out = { price, source }.
// - assumed_cache_rate: in = ledger (null = absent); out = number.
// All outputs are finite numbers (no Infinity/NaN can arise from these inputs).
import { assumedCacheRate, listPrice, priceFor, type LedgerLike } from "../../../../desktop/model_pricing.ts";

const IDS: string[] = [
  "",
  // apple (anchored on the provider prefix)
  "apple/on-device", "APPLE/On-Device", "pineapple/on-device", "apple", "x/apple/foo", "apple/gpt-5-nano",
  // nano, lite, mini
  "openai-codex/gpt-5.4-nano", "nano", "NANO-banana", "google/gemini-3.1-flash-lite", "lite", "asksage-openai/gpt-5-mini",
  "mini", "gpt-5-MINI", "google/gemini-3-pro", "mini_x", "x-mini.y", "geminimini", "minimal",
  // haiku 5.5, haiku
  "anthropic/claude-haiku-5-5", "vercel-ai-gateway/anthropic/claude-haiku-5.5", "claude-haiku-5-5", "claude-haiku5.5",
  "claude-haiku-5-5x", "claude-haiku-5-5_", "claude-haiku-5-5é", "claude-haiku-5-5-20260101", "claude-haiku-5.5.1",
  "anthropic/claude-haiku-4-5", "anthropic/claude-haiku-4-5-20251001", "anthropic/claude-haiku-5-50", "HAI\u212AU",
  // flash, oss, spark
  "google/gemini-3.8-flash", "asksage-google/google-gemini-3.5-flash-gov", "flash", "openai/gpt-oss-120b", "boss",
  "openai-codex/gpt-5.3-codex-spark", "sparkle",
  // fable / mythos 5.2, fable / mythos
  "anthropic/claude-fable-5-2", "anthropic/claude-mythos-5-2", "vercel-ai-gateway/anthropic/claude-fable-5.2",
  "amazon-bedrock/anthropic.claude-mythos-5-2", "fable5.2", "fable-5-2é", "fable-5-2x", "anthropic/claude-fable-5",
  "anthropic/claude-fable-5-1", "anthropic/claude-mythos-5-1", "anthropic/claude-fable-5-20", "MYTHOS",
  // opus 5.5, opus 5, opus
  "anthropic/claude-opus-5-5", "anthropic/claude-opus-5.5", "claude-opus5-5", "claude-opus-5-5é", "claude-opus-5-55",
  "anthropic/claude-opus-5", "claude-opus-5.1", "claude-opus5", "claude-opus-5x", "claude-opus-50", "claude-opus-5é",
  "anthropic/claude-opus-4-8", "Anthropic/Claude-OPUS-4-7",
  // sonnet 5.5, sonnet
  "anthropic/claude-sonnet-5-5", "amazon-bedrock/global.anthropic.claude-sonnet-5-5", "google-vertex/claude-sonnet-5-5@default",
  "openrouter/anthropic/claude-sonnet-5.5", "claude-sonnet-5-5", "anthropic/claude-sonnet-5", "anthropic/claude-sonnet-4-6",
  "anthropic/claude-sonnet-5-50",
  // the Claude release row: 5.6, releases newer than the table, a small-tier marker, a gateway spelling
  "anthropic/claude-opus-5-6", "openrouter/anthropic/claude-opus-5.6", "google-vertex/claude-opus-5-6@default", "claude-opus-5-6:batch",
  "anthropic/claude-sonnet-5-6", "anthropic/claude-opus-5-7", "anthropic/claude-opus-6", "anthropic/claude-mythos-6", "anthropic/claude-opus-5-7-mini",
  "asksage-anthropic/google-claude-fable-5",
  // pro
  "google/gemini-3.1-pro-preview", "pro", "pro_x", "prox", "x.pro.y", "gemini-4-argon-pro", "gpt-6.2-astra-pro",
  // o3 / o4
  "openai/o3", "openai/o4-mini", "o3", "o4", "foo3", "photo4k", "o5", "O3-PRO",
  // GPT-6.2 / 6.3 astra, GPT-6 astra / sol / luna, gpt / codex
  "openai-codex/gpt-6.3-astra", "openai/gpt-6.3-astra", "openrouter/openai/gpt-6.3-astra", "opencode-zen/gpt-6.3-astra",
  "openai-codex/gpt-6.2-astra", "gpt6.2-astra", "gpt-6.4-astra", "gpt-6.23-astra", "gpt-6.10-astra", "openai-codex/gpt-6-astra",
  "openai/gpt-6-astra", "gpt-6.1-astra", "openai/gpt-6-sol", "gpt6.1-sol", "openai/gpt-6-luna", "gpt-6.5-luna", "openai-codex/gpt-6-mini",
  "openai/gpt-6", "openai/gpt-7-astra", "openai-codex/gpt-5.5", "gpt9", "GPT-4.1", "codex", "my-codex-x", "gpt-x", "gpt-\u0663",
  "gpt-6-astra:batch",
  // grok 4.6 / 4.7
  "xai-oauth/grok-4.7", "xai/grok-4.7", "grok-4.7", "xai/grok-4.6", "github-copilot/grok-4.7", "grok4-6", "grok-4.7x",
  "grok-4.7é", "xai/grok-4.20-0309-reasoning", "xai/grok-4.8", "grok-3",
  // gemini argon / carbon, neon, hydrogen
  "google/gemini-4-argon", "gemini-4-argon", "openrouter/google/gemini-4-argon", "gemini4-argon", "gemini-4.1-argon",
  "gemini-10.25-carbon", "google/gemini-4-carbon", "gemini-4-carbon", "google/gemini-4-neon", "gemini-4-neon",
  "vercel-ai-gateway/google/gemini-4-neon", "gemini-4.x-neon", "google/gemini-4-hydrogen", "gemini-4-hydrogen",
  "openrouter/google/gemini-4-hydrogen", "gemini-\u0664-neon", "GEMINI-4-ARGON",
  // ergo
  "amazon/ergo-1.0", "openrouter/amazon/ergo-1.0", "global.amazon.ergo-1.0", "us.amazon.ergo-1.0", "ergo-1.0", "xergo-1.0",
  "_ergo-1.0", "ergo-1x0", "ergo-1.0-pro", "AMAZON/ERGO-1.0",
  // gemini fallback
  "gemini", "google/gemini-2.5", "gemini-4-argonaut", "gemini-4-xenon",
  // :batch
  "openrouter/google/gemini-4-neon:batch", "openrouter/google/gemini-4-hydrogen:batch", "openrouter/google/gemini-4-carbon:batch",
  "x:BATCH", ":batch", ":batch:batch", "apple/x:batch", "gpt-5-nano:batch", "acme/whatever:batch ", "acme:batched", "batch",
  // default and odd input
  "acme/whatever-7", "   ", "ünï/cødé-🦀", "İ", "\u0130NANO", "C:\\models\\opus", "a/b/../sonnet", "x".repeat(500),
];

const LEDGER: LedgerLike = {
  models: [{ model: "anthropic/claude-opus-4-8", tokens: { input: 1_000_000, output: 500_000 }, cost: { input: 12, output: 30 } }],
  totals: { cacheHitRate: 0.6 },
};

const PRICE_FOR: [string, LedgerLike | null][] = [
  ["anthropic/claude-opus-4-8", LEDGER],
  ["anthropic/claude-haiku-4-5", LEDGER],
  ["anthropic/claude-opus-4-8", null],
  ["ANTHROPIC/CLAUDE-OPUS-4-8", LEDGER],
  ["", { models: [{ model: "", tokens: { input: 3, output: 7 }, cost: { input: 0.001, output: 0.0042 } }] }],
  ["m", {}],
  ["m", { models: [] }],
  ["m", { models: [{ model: "m" }] }],
  ["m", { models: [{ model: "m", tokens: { input: 10, output: 10 } }] }],
  ["m", { models: [{ model: "m", tokens: { input: 10, output: 10 }, cost: { input: 1 } }] }],
  ["m", { models: [{ model: "m", tokens: { input: 10, output: 0 }, cost: { input: 1, output: 1 } }] }],
  ["m", { models: [{ model: "m", tokens: { input: -10, output: 10 }, cost: { input: 1, output: 1 } }] }],
  ["m", { models: [{ model: "m", tokens: { input: 10, output: 10 }, cost: { input: -1, output: 1 } }] }],
  ["m", { models: [{ model: "m", tokens: { input: 3, output: 7 }, cost: { input: 0.1, output: 0.2 } }] }],
  ["m", { models: [{ model: "m", tokens: { input: 1e-9, output: 1e12 }, cost: { input: 1e-12, output: 1e9 } }] }],
  ["m", { models: [{ model: "m", tokens: { input: 1, output: 1 }, cost: { input: 1, output: 1 } }, { model: "m", tokens: { input: 2, output: 2 }, cost: { input: 1, output: 1 } }] }],
  ["m", { models: [{ model: "m" }, { model: "m", tokens: { input: 2, output: 2 }, cost: { input: 1, output: 1 } }] }],
  ["gemini-4-neon:batch", { models: [{ model: "gemini-4-neon", tokens: { input: 1, output: 1 }, cost: { input: 1, output: 1 } }] }],
  ["ünï/cødé-🦀", { models: [{ model: "ünï/cødé-🦀", tokens: { input: 1000, output: 1000 }, cost: { input: 0.003, output: 0.015 } }] }],
  ["apple/on-device", { totals: { cacheHitRate: 0.9 } }],
];

const CACHE: (LedgerLike | null)[] = [
  null,
  {},
  { totals: {} },
  { totals: { cacheHitRate: 0.7 } },
  { totals: { cacheHitRate: 2 } },
  { totals: { cacheHitRate: 0 } },
  { totals: { cacheHitRate: 1 } },
  { totals: { cacheHitRate: -0.01 } },
  { totals: { cacheHitRate: 1.0000001 } },
  { totals: { cacheHitRate: 5e-324 } },
  { totals: { cacheHitRate: 0.35 } },
  { models: [], totals: { cacheHitRate: 0.123456789012345 } },
  { models: [{ model: "x" }] },
];

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  return {
    list_price: IDS.map((id) => ({ in: id, out: listPrice(id) })),
    price_for: PRICE_FOR.map(([model, ledger]) => ({ in: { model, ledger }, out: priceFor(model, ledger) })),
    assumed_cache_rate: CACHE.map((l) => ({ in: l, out: assumedCacheRate(l) })),
  };
}
