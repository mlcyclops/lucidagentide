// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/model_pricing.ts
//
// P-GOAL.7 (ADR-0049): a per-model token PRICE, used to put a rough dollar figure on a /goal loop run.
// Two sources, in priority order:
//   1. ACTUAL — the user's own usage ledger (omp reports real cost + tokens per model). If they've run
//      a model before, that's the truest price for THEM (their plan, their region, their discounts).
//   2. LIST — a built-in per-tier table (approximate public list prices, USD per 1M tokens) so a model
//      they've never run still gets a sensible estimate.
// Both are estimates; the UI says so. PURE + unit-tested; no I/O (the ledger is passed in).

import { claudeReleaseFor } from "./claude_releases.ts";

export interface Price { inPerM: number; outPerM: number } // USD per 1,000,000 tokens

// Built-in list prices by tier, matched in order (cheapest/most-specific markers first so e.g.
// "flash-lite" matches lite, "gpt-5-mini" matches mini, before the broader family fallbacks). A row is a
// marker and its price, or a function that prices the id or passes (null) to the next row.
type Row = [RegExp, Price] | ((n: string) => Price | null);
const TABLE: Row[] = [
  // P-MODEL.6: omp's `apple` provider runs Apple's Foundation Model on the Mac itself (keyless, no API
  // bill), so its list price is zero rather than the sonnet-ish default. Anchored on the provider prefix.
  [/^apple\//, { inPerM: 0, outPerM: 0 }],
  [/nano/, { inPerM: 0.05, outPerM: 0.40 }],
  [/lite/, { inPerM: 0.10, outPerM: 0.40 }],
  [/\bmini\b/, { inPerM: 0.25, outPerM: 2.00 }], // \b so it never matches the "mini" inside "geMINI"
  // P-MODEL.13 (ADR-0837): every Claude 5.x price (Opus 5 to 5.6, Sonnet 5.5 and 5.6, Haiku 5.5, Fable and
  // Mythos 5 to 5.2) comes from the release table in claude_releases.ts, on every route spelling. A release
  // newer than the table is estimated at its line's newest row (Opus 5.7 at Opus 5.6's $4/$20) instead of
  // dropping to the older generic row below; metered usage replaces the estimate after its first run. Ids
  // below a line's first row (Opus 4.x, Sonnet 4.x and 5, Haiku 4.5) fall through to the generic rows.
  (n) => { const r = claudeReleaseFor(n); return r ? { inPerM: r.inPerM, outPerM: r.outPerM } : null; },
  [/haiku/, { inPerM: 0.80, outPerM: 4.00 }],
  [/flash/, { inPerM: 0.30, outPerM: 2.50 }],
  [/oss/, { inPerM: 0.10, outPerM: 0.40 }],
  [/spark/, { inPerM: 0.25, outPerM: 2.00 }],
  // P-MODEL.2: Fable / Mythos list at $10/$50 per Mtok. Without a row they fell through to DEFAULT_PRICE
  // (sonnet-ish $3/$15), understating the priciest models in the catalog by more than 3x. These are also
  // the models that bill as pay-as-you-go credits outside a plan's included usage, so a low estimate is
  // exactly the wrong direction to be wrong in. Versioned Fable / Mythos ids are priced by the Claude row
  // above; this row keeps the gateway spellings that carry no `claude-<line>-<version>` id.
  [/fable|mythos/, { inPerM: 10.0, outPerM: 50.0 }],
  [/opus/, { inPerM: 15.0, outPerM: 75.0 }],
  [/sonnet/, { inPerM: 3.00, outPerM: 15.0 }],
  [/\bpro\b/, { inPerM: 1.25, outPerM: 10.0 }],
  [/\bo[34]\b|o3|o4/, { inPerM: 2.00, outPerM: 8.00 }],
  // Widened from `gpt-?5|gpt-?4` to any numbered GPT generation, so GPT-6 (and 7, and 8) lands on the
  // GPT family estimate instead of silently falling through to the sonnet-ish default. The figure is the
  // known GPT-5 tier price used as a placeholder: OpenAI has not published GPT-6 rates, and an
  // in-family estimate is a better-informed guess than an unrelated default. The user's own metered
  // usage supersedes this the moment they run the model once (priceFor prefers "actual").
  // GPT-6 tiers (2026-09-23, from omp 18.2.10's catalog, provider openai): Astra $10/$50, Sol $2/$10,
  // Luna $0.10/$0.50 per Mtok. Ordered before the generic GPT row, which stays the estimate for ids the
  // catalog has not priced (a bare `gpt-6`, GPT-7). `[-.]?` tolerates `gpt-6.1-sol` style revisions.
  // P-MODEL.12 (ADR-0828): GPT-6.2 and 6.3 Astra (omp 19.6.0's catalog, openai and openai-codex) list at
  // $8/$40, below GPT-6 Astra. On the OpenAI API a prompt over 272K input tokens bills $16/$60, which Price
  // cannot express, so the base rate is the estimate. Must precede the GPT-6 Astra row.
  [/gpt-?6\.[23]-astra/, { inPerM: 8.0, outPerM: 40.0 }],
  [/gpt-?6(?:\.\d+)?-astra/, { inPerM: 10.0, outPerM: 50.0 }],
  [/gpt-?6(?:\.\d+)?-sol/, { inPerM: 2.0, outPerM: 10.0 }],
  [/gpt-?6(?:\.\d+)?-luna/, { inPerM: 0.10, outPerM: 0.50 }],
  [/gpt-?\d|codex/, { inPerM: 1.25, outPerM: 10.0 }],
  // Grok 4.6 / 4.7 (2026-09-24, from omp 18.2.10's catalog, providers xai + xai-oauth): $2/$6 per Mtok
  // (cache read $0.50), rising to $4/$12 once a prompt exceeds 200K input tokens. Price has no tier
  // fields, so the base rate is the estimate; metered usage supersedes it as with every row here.
  [/grok-?4[.-][67](\b|[-.])/, { inPerM: 2.0, outPerM: 6.0 }],
  // P-MODEL.8: Gemini 4 Argon (2026-09-30) launched at an INTRODUCTORY $2/$10 per Mtok (cached input 95%
  // off) and Google's standard rate is $4/$20. The estimate uses the standard rate: a /goal budget sized
  // on the promo would silently halve once it ends, and Argon already writes about 2x the output tokens
  // per task of its peers. Metered usage supersedes this after the first run.
  // Gemini 4 Carbon (omp 19.4.1's google catalog) shares Argon's shape: $4/$20 list (cache read $0.20),
  // launched at a $2/$10 promo that ended 2026-12-01 (omp carries that as a time-based rate), so the
  // list rate is the estimate from here on. Neon is the $3/$15 default (cache read $0.15) and Hydrogen
  // the $1.50/$7.50 fast tier (cache read $0.075). All four are 1M-context reasoning models; ids arrive
  // as `google/gemini-4-neon` (aggregators) and bare `gemini-4-neon` (google, vertex, copilot, venice).
  [/gemini-?\d+(?:\.\d+)?-(?:argon|carbon)/, { inPerM: 4.0, outPerM: 20.0 }],
  [/gemini-?\d+(?:\.\d+)?-neon/, { inPerM: 3.0, outPerM: 15.0 }],
  [/gemini-?\d+(?:\.\d+)?-hydrogen/, { inPerM: 1.5, outPerM: 7.5 }],
  // Amazon Ergo 1.0 (OpenRouter `amazon/ergo-1.0`, Bedrock `global.amazon.ergo-1.0` / `us.amazon.ergo-1.0`):
  // $1/$3 per Mtok (cache read $0.03), 1M context. `\b` keeps a longer name ending in "ergo" out.
  [/\bergo-1\.0/, { inPerM: 1.0, outPerM: 3.0 }],
  [/gemini/, { inPerM: 1.25, outPerM: 10.0 }],
];
const DEFAULT_PRICE: Price = { inPerM: 3.00, outPerM: 15.0 }; // sonnet-ish, when nothing matches

// OpenRouter lists a `:batch` variant of a model (`google/gemini-4-neon:batch`) at half the standard rate.
const BATCH_SUFFIX = ":batch";

/** List price for a model id, matched by tier markers. Always returns a price (default if unknown). */
export function listPrice(model: string): Price {
  const n = (model || "").toLowerCase();
  if (n.endsWith(BATCH_SUFFIX)) {
    const p = listPrice(n.slice(0, -BATCH_SUFFIX.length));
    return { inPerM: p.inPerM / 2, outPerM: p.outPerM / 2 };
  }
  for (const row of TABLE) {
    const p = typeof row === "function" ? row(n) : row[0].test(n) ? row[1] : null;
    if (p) return p;
  }
  return DEFAULT_PRICE;
}

// Just the shape we need from the usage ledger (kept loose so callers can pass the full ledger).
export interface LedgerModel { model: string; tokens?: { input?: number; output?: number }; cost?: { input?: number; output?: number } }
export interface LedgerLike { models?: LedgerModel[]; totals?: { cacheHitRate?: number } }

/** The price for a model: derived from the user's actual usage if that model has metered input AND
 *  output in the ledger, otherwise the list price. */
export function priceFor(model: string, ledger?: LedgerLike | null): { price: Price; source: "actual" | "list" } {
  const m = ledger?.models?.find((x) => x.model === model);
  const ti = m?.tokens?.input ?? 0, to = m?.tokens?.output ?? 0;
  const ci = m?.cost?.input ?? 0, co = m?.cost?.output ?? 0;
  if (ti > 0 && to > 0 && ci > 0 && co > 0) {
    return { price: { inPerM: (ci / ti) * 1e6, outPerM: (co / to) * 1e6 }, source: "actual" };
  }
  return { price: listPrice(model), source: "list" };
}

/** The cache-hit rate to assume (0..1): the user's observed overall rate if the ledger has one, else a
 *  modest default — a goal loop re-sends a large, identical prefix every iteration, so reuse is real. */
export function assumedCacheRate(ledger?: LedgerLike | null): number {
  const r = ledger?.totals?.cacheHitRate;
  return typeof r === "number" && r >= 0 && r <= 1 ? r : 0.35;
}
