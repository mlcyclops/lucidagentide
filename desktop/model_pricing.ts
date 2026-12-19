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

export interface Price { inPerM: number; outPerM: number } // USD per 1,000,000 tokens

// Built-in list prices by tier, matched in order (cheapest/most-specific markers first so e.g.
// "flash-lite" matches lite, "gpt-5-mini" matches mini, before the broader family fallbacks).
const TABLE: [RegExp, Price][] = [
  // P-MODEL.6: omp's `apple` provider runs Apple's Foundation Model on the Mac itself (keyless, no API
  // bill), so its list price is zero rather than the sonnet-ish default. Anchored on the provider prefix.
  [/^apple\//, { inPerM: 0, outPerM: 0 }],
  [/nano/, { inPerM: 0.05, outPerM: 0.40 }],
  [/lite/, { inPerM: 0.10, outPerM: 0.40 }],
  [/\bmini\b/, { inPerM: 0.25, outPerM: 2.00 }], // \b so it never matches the "mini" inside "geMINI"
  // Haiku 5.5 (2026-10-08, from omp 18.8.6's catalog: anthropic and vercel-ai-gateway's dotted
  // `claude-haiku-5.5`): $0.10/$0.50 per Mtok (cache read $0.01 / write $0.125; above 100K input tokens
  // the tier is $0.50/$2.50, which Price cannot express, so the base rate is the estimate). Must precede
  // the generic /haiku/ row, which stays the $0.80/$4 Haiku 4.5 estimate. Same version tail as Sonnet 5.5.
  [/haiku-?5[-.]5(\b|[-.])/, { inPerM: 0.10, outPerM: 0.50 }],
  [/haiku/, { inPerM: 0.80, outPerM: 4.00 }],
  [/flash/, { inPerM: 0.30, outPerM: 2.50 }],
  [/oss/, { inPerM: 0.10, outPerM: 0.40 }],
  [/spark/, { inPerM: 0.25, outPerM: 2.00 }],
  // P-MODEL.2: three corrections, all ORDER-SENSITIVE (first match wins, so these must precede the
  // broader family rows below).
  // Fable / Mythos list at $10/$50 per Mtok. Without a row they fell through to DEFAULT_PRICE
  // (sonnet-ish $3/$15), understating the priciest models in the catalog by more than 3x. These are also
  // the models that bill as pay-as-you-go credits outside a plan's included usage, so a low estimate is
  // exactly the wrong direction to be wrong in.
  // P-MODEL.10 (ADR-pending): Fable 5.2 / Mythos 5.2 (2026-11-09, from omp 18.18.6's catalog) cut that
  // to $8/$40 per Mtok (cache read $0.20, 5m cache write $10, 1h cache write $16; Price carries no cache
  // fields). Must precede the generic Fable / Mythos row, which keeps Fable 5 and 5.1 at $10/$50. The
  // `(\b|[-.])` tail ends the version (same as Haiku 5.5), so a future `fable-5-20` never lands here.
  [/(?:fable|mythos)-?5[-.]2(\b|[-.])/, { inPerM: 8.0, outPerM: 40.0 }],
  [/fable|mythos/, { inPerM: 10.0, outPerM: 50.0 }],
  // Opus 5.5 (2026-09-22) cut the flagship rate again to $4/$20 (cache read $0.20 / write $5 per Mtok on
  // the API; Price carries no cache fields, so those live in this comment). Must be matched BEFORE the
  // Opus 5 row, whose `[-.]` tail would otherwise eat the second "5" and price 5.5 at the 5 rate.
  [/opus-?5[-.]5(\b|[-.])/, { inPerM: 4.0, outPerM: 20.0 }],
  // Opus 5 halved the Opus price to $5/$25. It must be matched BEFORE the generic /opus/ row, which
  // still correctly prices 4.6/4.7/4.8 at $15/$75.
  [/opus-?5(\b|[-.])/, { inPerM: 5.0, outPerM: 25.0 }],
  [/opus/, { inPerM: 15.0, outPerM: 75.0 }],
  // Sonnet 5.5 (2026-09-30, from omp 18.4.4's catalog: anthropic, amazon-bedrock, google-vertex, and the
  // aggregators' dotted `claude-sonnet-5.5`): $2/$10 per Mtok (cache read $0.20 / write $2.50). Must precede
  // the generic /sonnet/ row, which stays the $3/$15 estimate for Sonnet 4.x and 5. `(\b|[-.])` ends the
  // version so a future `sonnet-5-50` never lands here.
  [/sonnet-?5[-.]5(\b|[-.])/, { inPerM: 2.0, outPerM: 10.0 }],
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
  // P-MODEL.12 (ADR-0809): GPT-6.2 and 6.3 Astra (omp 19.6.0's catalog, openai and openai-codex) list at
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
  for (const [re, p] of TABLE) if (re.test(n)) return p;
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
