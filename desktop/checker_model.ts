// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/checker_model.ts
//
// P-GOAL.6 (ADR-0048): pick a good CHECKER model for the /goal loop. The loop's checker (ADR-0046) runs
// once per iteration to decide whether the verifiable condition holds — a small, frequent, read-only
// judgment. Running it on the maker's model (often a flagship) is wasteful: a checker wants a model
// that's CHEAP and FAST yet capable and RECENT. This module recommends one from the user's OWN model
// picker — i.e. only models their configured providers/subscriptions actually expose — so the default
// always works, and the user can still override it with any model they like.
//
// PURE module: no I/O. `recommendCheckerModel(models, current)` is fully unit-tested. The heuristic,
// in order: (1) stay in the user's CURRENT provider family when it offers a small-tier model — same
// credentials/billing they're already using; (2) prefer the small-but-capable tier (haiku / flash /
// mini) over both ultra-cheap-but-weak (nano / lite / oss) and flagship overkill (opus / sonnet / pro /
// full gpt); (3) prefer the NEWEST version; (4) prefer a clean "latest" alias over a date-pinned id.
//
// R-07 (#347): resolveGovernedModel extends the ADR-0217 lockdown clamp with the managed
// allowed/denied model policy (ADR-0068). Still pure: the policy arrives as a parameter, never read
// from ambient config here.

import { modelAllowed, type ManagedModels } from "./managed_config.ts";
// The lockdown predicate lives in the DOM-free lockdown_route.ts so the renderer evaluates the identical test.
import { isLockdownRoutable, LOCKDOWN_NO_ROUTE_ERROR } from "./lockdown_route.ts";
import { isAuxiliaryModel } from "./renderer/model_families.ts"; // ADR-0498: embedding models never chat

/** A model option as omp reports it in the `model` config (provider-prefixed value + display name). */
export interface ModelOption { value: string; name?: string; description?: string }

/** A refused route always carries a reason; callers narrow on ok before using the model. */
export type ModelResolution = { ok: true; model?: string; error?: never } | { ok: false; error: string; model?: never };

/** No enclave providers: the fail-closed default (only AskSage-routed models pass under lockdown). */
const NO_ENCLAVE: ReadonlySet<string> = new Set();

/** ADR-0217, extended for CUI lockdown: FAIL-CLOSED resolution of the model a turn MUST use under lockdown.
 *  Lock off → the current model stands. Lock on → keep the current model if it is lockdown-routable
 *  (AskSage-routed, or served by an enabled DGX enclave Local Provider in `enclaveProviders`, see
 *  lockdown_route.ts), else pick the first routable option from the accessible list. Lock on but NOTHING
 *  routable → { ok:false } so the caller BLOCKS the turn rather than silently routing to a direct provider.
 *  The enclave set is passed in (never read from settings here) so this stays pure + unit-tested. */
export function resolveLockdownModel(locked: boolean, current: string, optionValues: string[], enclaveProviders: ReadonlySet<string> = NO_ENCLAVE): ModelResolution {
  if (!locked) return { ok: true, model: current };
  if (isLockdownRoutable(current, enclaveProviders)) return { ok: true, model: current };
  const first = optionValues.find((v) => isLockdownRoutable(v, enclaveProviders));
  if (!first) return { ok: false, error: LOCKDOWN_NO_ROUTE_ERROR };
  return { ok: true, model: first };
}

/** R-07 (#347): FAIL-CLOSED resolution of the model a turn MUST use under the FULL model policy:
 *  the AskSage lockdown (ADR-0217) AND the managed allowed/denied lists (ADR-0068, previously
 *  schema-only). The lock resolves first (sovereignty routing), then the allowlist; when the resolved
 *  model is denied, the first option satisfying BOTH constraints wins; nothing qualifies -> { ok:false }
 *  so the caller BLOCKS the turn rather than routing to a denied provider. Unmanaged + unlocked ->
 *  the current model stands. `enclaveProviders` widens the lock exactly as in resolveLockdownModel.
 *  Pure + unit-tested. */
export function resolveGovernedModel(locked: boolean, models: ManagedModels | undefined, current: string, optionValues: string[], enclaveProviders: ReadonlySet<string> = NO_ENCLAVE): ModelResolution {
	const lock = resolveLockdownModel(locked, current, optionValues, enclaveProviders);
	if (!lock.ok) return lock;
	const resolved = lock.model ?? current;
	if (modelAllowed(resolved, models)) return { ok: true, model: resolved };
	const candidate = optionValues.find((v) => modelAllowed(v, models) && (!locked || isLockdownRoutable(v, enclaveProviders)));
	if (candidate) return { ok: true, model: candidate };
	return { ok: false, error: "Your organization's model policy denies the current model, and no permitted model is available in the picker. Ask your admin to adjust the managed models policy or add a permitted provider." };
}

/** Checker fitness tier of a model name. Higher = better fit for a frequent, cheap judgment call. */
function tier(name: string): 0 | 1 | 2 {
  const n = name.toLowerCase();
  // Ultra-cheap / possibly-too-weak FIRST (so "flash-lite" scores as lite, not flash).
  if (/nano|lite|oss/.test(n)) return 1;
  if (/haiku|flash|mini|spark/.test(n)) return 2;        // small + capable: the checker sweet spot
  return 0;                                              // sonnet / opus / pro / full gpt / o3 — overkill
}

/** Numeric version of a model id, version-comparable WITHIN a family. Dates are stripped first so a
 *  date suffix never reads as a huge version. "claude-3-5-haiku" → 3.5, "claude-haiku-4-5" → 4.5,
 *  "gpt-5.4-mini" → 5.4, "gemini-2.5-flash" → 2.5, "gpt-5" → 5. Unknown → 0. */
function version(value: string): number {
  const id = value.split("/").pop() ?? value;
  const noDate = id.replace(/\d{6,8}/g, " ");           // drop YYYYMMDD-style pins
  const m = /(\d+)(?:[.\-](\d+))?/.exec(noDate);
  if (!m) return 0;
  const major = Number(m[1]);
  const minor = m[2] != null ? Number(m[2]) : 0;
  return major + minor / 10;
}

function provider(value: string): string {
  const i = value.indexOf("/");
  return i < 0 ? "" : value.slice(0, i);
}

/** Cost penalty for flagship markers — only breaks ties WITHIN a tier (so a flagship-only fallback
 *  prefers the cheaper family, e.g. sonnet over opus, and "max" tiers rank last). */
function sizePenalty(name: string): number {
  const n = name.toLowerCase();
  if (/opus|ultra|-max\b|-argon\b/.test(n)) return 400; // P-MODEL.8: Gemini 4 Argon bills like an Opus
  if (/\bpro\b|-pro\b/.test(n)) return 150;
  return 0;
}

/** True for a clean "latest"-pointer id (no date pin / "-latest" alias) — preferred so the checker
 *  tracks the newest snapshot automatically. */
function isAlias(value: string): boolean {
  const id = value.split("/").pop() ?? value;
  return !/\d{6,8}/.test(id);
}

/** A RAG / image / preview-only route, or an embedding/auxiliary model (ADR-0498), can't act as a checker. */
function isUsable(value: string): boolean {
  if (isAuxiliaryModel(value)) return false;
  const n = value.toLowerCase();
  return !/\b(rag|image|review|tab_)\b|antigravity\/tab|query\/rag|codex-auto-review/.test(n);
}

export interface CheckerRecommendation { value: string; why: string }

/** P-ASKLUCID.MODEL1: the live model list plus every id omp offered on this machine before, but only for
 *  providers in the live list (a provider that is gone now contributes nothing). Right after a start omp lists
 *  only its built-in models, so without this a recommendation drops a generation (Haiku 4.5 for 5.5). */
export function withSeenModels(live: readonly ModelOption[], seen: Iterable<string>): ModelOption[] {
  const providers = new Set(live.map((m) => provider(m.value)));
  const have = new Set(live.map((m) => m.value));
  const out = [...live];
  for (const v of seen) if (v && !have.has(v) && providers.has(provider(v))) { out.push({ value: v }); have.add(v); }
  return out;
}

/** Recommend a checker model from the user's accessible `models`, biased toward the `current` (chat)
 *  model's provider. Returns null only when the list is empty. */
export function recommendCheckerModel(models: ModelOption[], current: string): CheckerRecommendation | null {
  const usable = models.filter((m) => m?.value && isUsable(m.value));
  if (!usable.length) return null;
  const curProvider = provider(current);

  const score = (m: ModelOption): number => {
    const t = tier(m.value);
    const sameProvider = provider(m.value) === curProvider && curProvider ? 1 : 0;
    // tier dominates; then same-provider (same auth/billing); then newest, minus a flagship-cost
    // penalty (only matters within a tier); then a clean "latest" alias.
    return t * 1_000_000 + sameProvider * 100_000 + version(m.value) * 100 - sizePenalty(m.value) + (isAlias(m.value) ? 5 : 0);
  };

  let best = usable[0]!;
  let bestScore = score(best);
  for (const m of usable) { const s = score(m); if (s > bestScore) { best = m; bestScore = s; } }

  const t = tier(best.value);
  const same = provider(best.value) === curProvider && curProvider;
  const why = t === 2
    ? `newest small-tier model${same ? ` in your ${curProvider} family` : ""}: fast and cheap to run every iteration`
    : t === 1
    ? `lightest capable model available${same ? ` in your ${curProvider} family` : ""}: keeps per-iteration checks cheap`
    : `no small/fast model in your providers; using the most economical capable one available`;
  return { value: best.value, why };
}

/** Resolve the model the checker should actually use: the user's explicit choice if it's still in the
 *  accessible list, else the recommendation, else the maker's `current` model (the ADR-0046 default).
 *  Fail-safe: a stale/removed override never blocks the loop — it falls through to the recommendation. */
export function resolveCheckerModel(opts: { chosen: string; models: ModelOption[]; current: string }): { value: string; source: "chosen" | "recommended" | "maker" } {
  const has = (v: string) => opts.models.some((m) => m.value === v);
  if (opts.chosen && isUsable(opts.chosen) && has(opts.chosen)) return { value: opts.chosen, source: "chosen" };
  const rec = recommendCheckerModel(opts.models, opts.current);
  if (rec) return { value: rec.value, source: "recommended" };
  return { value: opts.current, source: "maker" };
}

/** P-BUDDY.1 (ADR-0667): buddy fitness of a model. 3 = the provider's mid tier ("Sonnet level": sonnet, the
 *  plain gpt, Gemini flash), 2 = small (haiku/mini), 1 = ultra-cheap (nano/lite), 0 = flagship. Gemini flash is
 *  Google's mid tier, so it ranks with sonnet rather than with haiku. */
function buddyTier(value: string): 0 | 1 | 2 | 3 {
  if (sizePenalty(value) > 0) return 0;
  const n = value.toLowerCase();
  if (/gemini[^/]*flash/.test(n) && !/lite/.test(n)) return 3; // any route to Gemini (google/, vertex, gateways)
  const t = tier(n);
  return t === 0 ? 3 : t === 2 ? 2 : 1;
}

/** P-BUDDY.1 (ADR-0667): the model a floating Agent buddy writes its ideas with. A buddy's ideas are short
 *  but should be good, so it wants a current mid-tier model, not a flagship and not the checker's small one:
 *  mid tier first, then small, then ultra-cheap; within a tier the current provider, then the newest
 *  version, then a clean alias. A flagship is never picked while `current` can stand in instead. */
export function recommendBuddyModel(models: ModelOption[], current: string): CheckerRecommendation | null {
  const usable = models.filter((m) => m?.value && isUsable(m.value));
  const curProvider = provider(current);
  const score = (m: ModelOption): number => {
    const sameProvider = provider(m.value) === curProvider && curProvider ? 1 : 0;
    return buddyTier(m.value) * 1_000_000 + sameProvider * 100_000 + version(m.value) * 100 - sizePenalty(m.value) + (isAlias(m.value) ? 5 : 0);
  };
  let best: ModelOption | null = null;
  let bestScore = -Infinity;
  for (const m of usable) { const s = score(m); if (s > bestScore) { best = m; bestScore = s; } }
  const t = best ? buddyTier(best.value) : 0;
  if (!best || t === 0) {
    if (current) return { value: current, why: "No mid-tier or small model is available, so the buddy uses your current model." };
    return best ? { value: best.value, why: "Only flagship models are available, so the buddy uses the most economical one." } : null;
  }
  const where = provider(best.value) === curProvider && curProvider ? ` in your ${curProvider} family` : "";
  const why = t === 3
    ? `Newest mid-tier model${where}: good ideas at a fraction of flagship cost.`
    : `No mid-tier model is available, so the buddy uses the newest small model${where}.`;
  return { value: best.value, why };
}
