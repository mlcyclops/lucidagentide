// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/model_families.ts
//
// P-IDE.1 (ADR-0029): model family classification for the picker. Pure, DOM-free, and unit-tested
// here so the regex order + grouping behavior can't silently regress as the model list grows. The
// renderer (app.ts) wraps these in collapsible sections + the per-model hover card.

export interface ModelOption { value: string; name: string }
export interface ModelFamily { id: string; label: string; icon: string; match: RegExp }

// ORDER MATTERS: the o-series bucket is matched BEFORE the general GPT bucket, so `gpt-o3` lands in
// o-series, not GPT. Classification is on the model id (robust to provider prefixes like
// `asksage-openai/`). Families with no matching models are dropped by `groupByFamily`.
export const MODEL_FAMILIES: ModelFamily[] = [
  { id: "claude", label: "Anthropic Claude", icon: "spark", match: /claude|fable/i },
  { id: "gpt-o", label: "OpenAI o-series", icon: "brain", match: /gpt-o\d/i },
  { id: "gpt", label: "OpenAI GPT", icon: "command", match: /gpt/i },
  { id: "gemini", label: "Google Gemini", icon: "graph", match: /gemini/i },
  // P-MODEL.5 (ADR-0392): xAI Grok gets its own group. Unmatched, every Grok (4.7 included) sank into
  // "Other models" at the bottom of the picker, and "same family" fallbacks paired it with unrelated models.
  { id: "grok", label: "xAI Grok", icon: "eye", match: /grok/i },
  // P-MODEL.6: omp's keyless `apple` provider (Apple Foundation Models, on-device, macOS 27+ on Apple
  // silicon; ids such as `apple/on-device` are discovered at runtime). Matched on the provider prefix so
  // no other vendor's id can land here. Listed on macOS only: see providerAllowedOnPlatform.
  { id: "apple", label: "Apple on-device", icon: "shield", match: /^apple\//i },
  { id: "rag", label: "AskSage RAG", icon: "search", match: /(^|[/-])rag$/i },
];
// Catch-all for anything unmatched (e.g. a newly-added open-source provider). `/.^/` never matches,
// so `familyOf` only returns this via the explicit fallback - keeping it out of the ordered scan.
export const OTHER_FAMILY: ModelFamily = { id: "other", label: "Other models", icon: "bolt", match: /.^/ };

/** The family a model id belongs to (first match wins; OTHER_FAMILY if none). */
export function familyOf(value: string): ModelFamily {
  for (const f of MODEL_FAMILIES) if (f.match.test(value)) return f;
  return OTHER_FAMILY;
}

// ── P-LOCALPICK.1 (ADR-0371): local/self-hosted providers pin to the TOP of the picker ───────────
// A user with a box on their own LAN configured it because they intend to USE it, so its models are
// the likeliest first choice, and they were the least visible: a self-hosted id matches no family
// regex, so `dgx-spark/glm-5.3-flash` landed in "Other models" at the very bottom. Worse, a freshly
// DISCOVERED model is absent from omp's report until the app restarts, so the picker showed nothing
// at all and gave no reason. These helpers are pure so both behaviors are unit-tested.

/** The minimal slice of a LocalProviderDef the picker needs. Kept structural so this module stays
 *  free of desktop imports and the tests need no fixture heavier than an object literal. */
export interface LocalProviderRef { ompProvider: string; enabled: boolean; models: readonly { id: string }[] }

/** The provider prefix of a model id ("dgx-spark/glm-5.3-flash" -> "dgx-spark"; bare ids -> ""). */
export function providerPrefixOf(value: string): string {
  const i = value.indexOf("/");
  return i === -1 ? "" : value.slice(0, i);
}

// omp providers whose transport self-resolves an AMBIENT credential chain (a stray ~/.aws profile, an
// instance role). omp lists their whole catalog on that mere possibility, so a machine with an unrelated AWS
// CLI setup grows six regional Claude rows that all fail on the first turn. The LUCID descriptor id is what
// "configured" means to LUCID (auth_status.ts MAJORS "amazon-bedrock"); until it is, the rows stay hidden.
// google-vertex is the same shape: Application Default Credentials on the box make omp list its catalog.
const AMBIENT_PROVIDERS: Record<string, string> = { "amazon-bedrock": "amazon-bedrock", "bedrock-mantle": "amazon-bedrock", "google-vertex": "google-vertex" };

/** True when `value` comes from an ambient-credential provider whose LUCID descriptor holds NO credential
 *  (`credentialedProviderIds`: a key, an OAuth login or a secret field, never a bare project id / region). */
export function isUnconfiguredAmbientModel(value: string, credentialedProviderIds: ReadonlySet<string>): boolean {
  const owner = AMBIENT_PROVIDERS[providerPrefixOf(value)];
  return owner !== undefined && !credentialedProviderIds.has(owner);
}

// P-MODEL.6: omp providers that exist on ONE host OS only, keyed by omp provider id, valued by the
// `process.platform` they run on. `apple` is Apple Foundation Models, driven in-process on the Mac.
const PLATFORM_BOUND_PROVIDERS: Record<string, string> = { apple: "darwin" };

/** P-MODEL.6: whether models of omp provider `provider` may be listed where the engine runs on
 *  `platform` (its `process.platform`; null when not known yet, e.g. an older engine). The single place
 *  this decision lives: `apple` is listed on darwin only, never on win32 or linux, and stays hidden
 *  while the platform is unknown; every other provider is unaffected. */
export function providerAllowedOnPlatform(provider: string, platform: string | null): boolean {
  if (!Object.hasOwn(PLATFORM_BOUND_PROVIDERS, provider)) return true; // own keys only: a prototype name is never a bound provider
  return PLATFORM_BOUND_PROVIDERS[provider] === platform;
}

// ── Picker order inside a family: what you use, then the rest, then the special-case routes ──────
/** When a model was last run and how many sessions ran it, from the session list. Keys are the ids as
 *  the session index records them (`provider/model`, or a bare id on older rows). */
export interface ModelUsage { lastUsedAt: number; uses: number }
export function usageFromSessions(sessions: readonly { model: string; updatedAt: number }[]): Map<string, ModelUsage> {
  const out = new Map<string, ModelUsage>();
  for (const s of sessions) {
    if (!s.model || s.model === "-") continue;
    const u = out.get(s.model);
    if (u) { u.uses++; if (s.updatedAt > u.lastUsedAt) u.lastUsedAt = s.updatedAt; }
    else out.set(s.model, { lastUsedAt: s.updatedAt, uses: 1 });
  }
  return out;
}
/** A special-case route of a model rather than the model itself: a regional / cross-region inference
 *  profile (Bedrock `au.`/`eu.`/`us-gov.`… ids, "(EU)"-style name tags) or an explicit non-reasoning
 *  variant. They exist for a compliance or latency reason, so they sit at the bottom of their family. */
export function isSpecialVariantModel(m: ModelOption): boolean {
  const id = m.value.slice(m.value.indexOf("/") + 1).toLowerCase();
  if (/^(?:au|eu|jp|apac|us|us-gov|global|ca|in)\./.test(id)) return true;
  if (/non-reasoning/.test(id)) return true;
  return /\((?:AU|EU|JP|APAC|US|CA|IN|GovCloud|Global)\)\s*$/i.test(m.name);
}

/** Reorder a curated list (family grouping preserves this relative order): models this workspace has
 *  run come first, most recently used to least used; then the rest in their curated order; then the
 *  special-case routes, used or not. Stable, so ties keep the caller's order. */
export function orderByUsage(models: readonly ModelOption[], usage: ReadonlyMap<string, ModelUsage>): ModelOption[] {
  const used: { m: ModelOption; u: ModelUsage }[] = [];
  const rest: ModelOption[] = [];
  const special: ModelOption[] = [];
  for (const m of models) {
    if (isSpecialVariantModel(m)) { special.push(m); continue; }
    const u = usage.get(m.value) ?? usage.get(m.value.slice(m.value.indexOf("/") + 1)); // older rows: bare id
    if (u) used.push({ m, u }); else rest.push(m);
  }
  used.sort((a, b) => (b.u.lastUsedAt - a.u.lastUsedAt) || (b.u.uses - a.u.uses));
  return [...used.map((x) => x.m), ...rest, ...special];
}

/** The omp provider prefixes of the ENABLED local providers. */
export function localPrefixSet(providers: readonly LocalProviderRef[]): Set<string> {
  return new Set(providers.filter((p) => p.enabled && p.ompProvider).map((p) => p.ompProvider));
}

/** omp's KEYLESS local engines, which it probes on its own with no LUCID configuration at all
 *  (pi-coding-agent model-registry.ts #addImplicitDiscoverableProviders: Ollama on :11434, llama.cpp on
 *  :8080, LM Studio on :1234, Apple's on-device model, plus the keyless `local` provider). */
export const IMPLICIT_LOCAL_PROVIDERS: ReadonlySet<string> = new Set(["ollama", "llama.cpp", "lm-studio", "apple", "local"]);

/** A model served from the user's own machine or network rather than a cloud provider: an omp implicit
 *  local engine, or one of the user's configured Local Providers (`localPrefixes`, see localPrefixSet).
 *  Cloud-only default (fix/v2.5.1-provider-default-models): the AUTOMATIC default never selects one of
 *  these. A local model becomes active only through an explicit user pick. */
export function isLocalModel(value: string, localPrefixes: ReadonlySet<string> = new Set()): boolean {
  const p = providerPrefixOf(value);
  if (!p) return false;
  return IMPLICIT_LOCAL_PROVIDERS.has(p.toLowerCase()) || localPrefixes.has(p);
}

/** Split a curated list into local-provider models (pinned first) and everything else. Relative
 *  order inside each half is preserved: the caller already curated it. */
export function splitLocalModels(models: readonly ModelOption[], prefixes: ReadonlySet<string>): { local: ModelOption[]; rest: ModelOption[] } {
  const local: ModelOption[] = [];
  const rest: ModelOption[] = [];
  for (const m of models) (prefixes.has(providerPrefixOf(m.value)) ? local : rest).push(m);
  return { local, rest };
}

/** Models the user's enabled local providers DECLARE but omp has not reported yet: the exact set a
 *  restart will load. This is the answer to "I discovered it and the picker does not show it", said
 *  in the picker itself instead of a Settings banner three surfaces away. Compared on full
 *  `<ompProvider>/<modelId>` ids, the shape omp reports custom providers under. */
export function pendingLocalModels(
  providers: readonly LocalProviderRef[],
  reported: readonly ModelOption[],
): { value: string; name: string }[] {
  const have = new Set(reported.map((m) => m.value));
  const out: { value: string; name: string }[] = [];
  for (const p of providers) {
    if (!p.enabled || !p.ompProvider) continue;
    for (const m of p.models) {
      const full = `${p.ompProvider}/${m.id}`;
      if (!have.has(full)) out.push({ value: full, name: m.id });
    }
  }
  return out;
}

// ── P-IDE.1c (ADR-0029): catalog curation + data-sovereignty gating ──────────
// omp exposes no deprecation/provider metadata over ACP, so these rules live here (pure + tested).

/** Gov-gateway (AskSage CIV/MIL) model - only shown when an AskSage key is configured. */
export function isGovModel(value: string): boolean { return /asksage/i.test(value); }

/** An EMBEDDING / reranker model: it turns text into vectors and cannot answer a chat turn at all.
 *  omp's implicit Ollama probe (127.0.0.1:11434, model-discovery.ts) lists EVERY pulled tag as a chat
 *  model, ignoring Ollama's `capabilities: ["embedding"]`, so a user who pulled `nomic-embed-text` for
 *  RAG got it in the picker. Worse, with no cloud provider authed yet it was the only survivor of the
 *  fresh-install default ladder (`qwen…` is China-gated, `…:7b` is tier 0), so LUCID opened on it, every
 *  turn came back empty ("returned nothing ... end_turn"), and lastModel pinned it across the later
 *  OAuth and every relaunch. Id heuristic: anything naming `embed`, `rerank`, or a well-known embedding
 *  family that does not (bge, gte, e5, all-minilm, paraphrase-multilingual). */
export function isEmbeddingModel(value: string): boolean {
  return /embed|rerank|(^|[/:_-])(bge|gte|e5|all-minilm|paraphrase-multilingual)([-:._]|$)/i.test(value);
}

/** omp auxiliary (non-chat) models - tab-completion, codex auto-review, and embedding/reranker models.
 *  Never shown in the picker and never eligible as a default, fallback, or remembered chat model. */
export function isAuxiliaryModel(value: string): boolean {
  return /tab_flash|tab_jump|auto-review/i.test(value) || isEmbeddingModel(value);
}

/** China-origin model (no U.S. data sovereignty). Hidden until the user acknowledges in Settings.
 *  Forward-looking: matches the providers the user flagged (DeepSeek, Kimi/Moonshot, MiniMax, GLM/Zhipu)
 *  plus common siblings, so a newly-configured one is gated by default rather than silently listed.
 *  P-MODEL.6: StepFun (omp 18.4's `stepfun` provider, and its ids resold as `stepfun/…` / `stepfun-ai/…`
 *  by aggregators) by name, and a bare StepFun id (`step-3.7-flash`, `step-5-preview`, `step-r1-v-mini`)
 *  only where a path segment STARTS with `step-` and a version digit (or `r` + digit) follows, so
 *  `step-by-step`, `multistep-2` or `footstep-3` never gate.
 *  P-MODEL.7: omp 18.8's `helmcode` (an EU gateway) resells GLM as the bare id `glm5.3`, no hyphen, which
 *  the `glm(-|\b)` tail missed; a version digit straight after `glm` now gates too. */
export function isChinaModel(value: string): boolean {
  return /deepseek|kimi|moonshot|minimax|(^|[-/])glm(-|\d|\b)|zhipu|qwen|ernie|hunyuan|doubao|(^|[-/])yi-|01-ai|stepfun|(^|\/)step-r?\d/i.test(value);
}

/** The GPT-5.x/4.x numeric version (e.g. 5.4), or null for non-versioned GPT (o-series, gpt-oss). */
export function gptVersion(value: string): number | null {
  const m = /gpt-(\d+(?:\.\d+)?)/i.exec(value);
  return m ? parseFloat(m[1]!) : null;
}

/** A catalog entry omp lists but the provider's own backend rejects for real accounts, so offering it only
 *  produces a failed first turn. Issue #722: the Antigravity CLI (`agy`) answers `Unknown model ID` for
 *  `antigravity-cli/gemini-3.8-flash` on a real AI Pro account (Gemini 4 Hydrogen, Carbon and Neon work).
 *  Provider-scoped on purpose: the same id on the Gemini API key route (`google/gemini-3.8-flash`) is fine. */
export function isRejectedByProvider(value: string): boolean {
  return /^antigravity-cli\/gemini-3[-.]8-flash(?![\w.-])/i.test(value);
}

/** Deprecated/superseded model under the "moderate" policy (ADR-0029 P-IDE.1c):
 *  - dated-snapshot duplicates (…-20251001) and `-latest` aliases
 *  - clearly-legacy families: Claude 3.x and Claude 4.0/4.1 (keep 4.5+), Gemini 2.0 (keep 2.5+)
 *  - GPT below 5.4 everywhere (gov AND direct) - o-series and gpt-oss are version-less, kept.
 *  - a model its provider rejects (isRejectedByProvider), so the picker, the default ladder and the fallback
 *    recommendations (all of which already filter on this) never offer it. */
export function isDeprecatedModel(value: string): boolean {
  if (isRejectedByProvider(value)) return true;
  const s = value.toLowerCase();
  if (/-\d{8}(\b|$)/.test(s) || /-latest(\b|$)/.test(s)) return true;     // dated snapshot / alias
  if (/claude-3(\b|[-.])/.test(s)) return true;                            // Claude 3.x
  if (/claude-(?:opus|sonnet|haiku)-4-[01](\b|[-.])/.test(s)) return true; // Claude 4.0 / 4.1
  if (/gemini-2\.0(\b|[-.])/.test(s)) return true;                         // Gemini 2.0
  const gv = gptVersion(s);
  if (gv !== null && gv < 5.4) return true;                                // GPT < 5.4 (gov + direct)
  return false;
}

/** Sort key: numeric version groups, newest first. Ignores dates / param-counts (≥1000 and ≥100). */
function versionGroups(value: string): number[] {
  const tail = value.replace(/^[^/]*\//, "");
  return (tail.match(/\d+/g) ?? []).map(Number).filter((n) => n < 100);
}
/** Compare two model ids newest→oldest by version, breaking ties alphabetically. */
export function cmpModelsNewestFirst(a: string, b: string): number {
  const va = versionGroups(a), vb = versionGroups(b);
  for (let i = 0; i < Math.max(va.length, vb.length); i++) {
    const d = (vb[i] ?? -1) - (va[i] ?? -1);
    if (d) return d;
  }
  return a.localeCompare(b);
}

/** The model id without its provider prefix, lowercased. Every id heuristic below matches on THIS, so a
 *  gateway prefix (`asksage-openai/`) can never change a verdict and callers never have to pre-strip. */
function bareId(value: string): string { return value.replace(/^[^/]*\//, "").toLowerCase(); }

/** Capability tier from the model id (name heuristic): 2 = flagship/frontier, 1 = balanced, 0 = small/
 *  fast. The SINGLE source of truth for "how capable" a model is: the renderer's inferModelInfo maps these
 *  to the hover-card Intelligence (iq) stars, and the picker / default-select / fallback all rank by it,
 *  so "highest level" means the same thing everywhere. `\bmini` (word boundary) so "ge·mini" is not
 *  mis-read as a small model; "-mini" in gpt-5-mini etc. still matches.
 *
 *  P-MODEL.2: GPT tiering is VERSION-AWARE (`gptVersion() >= 5`) instead of a literal `gpt-5` substring.
 *  The old regex only knew the ids that existed the day it was written, so `gpt-6-astra` scored 1
 *  (balanced) and every future `gpt-7` would have repeated that. The small-model test stays FIRST, so
 *  `gpt-6-mini` / `gpt-6-nano` are still 0.
 *
 *  INVARIANT: this is the ONE capability heuristic for the chat picker. startup_model.ts carried a private
 *  1/2/3 copy that had already drifted (it knew `grok` and `spark`, this did not); both tokens are folded
 *  in here and that copy is deleted. `trainer_model.ts:trainerTier` is the last remaining variant (its own
 *  1..3 distillation scale); collapse it into this the next time it is touched. Never add a third. */
export function capabilityTier(value: string): 0 | 1 | 2 {
  const s = bareId(value);
  if (/\bmini|nano|lite|flash|haiku|oss|spark|hydrogen|-8b|-7b/.test(s)) return 0; // `spark` folded in from startup_model; `hydrogen` = Gemini 4's fast tier
  const gv = gptVersion(s);
  if (gv !== null && gv >= 5) return 2;                                   // gpt-5/6/7… incl. tier codenames
  if (/opus|pro|max|fable|mythos|ultra|grok|gpt-o/.test(s)) return 2;     // `grok` folded in from startup_model
  if (/gemini-\d+(?:\.\d+)?-(?:argon|neon)/.test(s)) return 2;            // Gemini 4 Argon (P-MODEL.8) and Neon, Google's flagships (no "pro" in the id); Carbon stays balanced (1)
  return 1;
}
/** Compare two model ids by LEVEL — highest capability first, then newest version, then alpha. Unlike
 *  cmpModelsNewestFirst (pure version), this ranks an older Pro ABOVE a newer Flash: "highest level for
 *  that provider", not "highest version number". The version tiebreak is only meaningful WITHIN a family
 *  (a GPT "5.6" and a Claude "fable-5" are different scales), so cross-family callers filter by family. */
export function cmpModelsByLevel(a: string, b: string): number {
  const d = capabilityTier(b) - capabilityTier(a);
  if (d) return d;
  return cmpModelsNewestFirst(a, b);
}
/** The single highest-LEVEL model in a list (capability, then newest), or null when empty. Auxiliary
 *  (tab / auto-review) models are never eligible; pass `accept` to further restrict the pool (e.g. gov-only,
 *  same-family, or "currently selectable"). Used to pick the default / best model for a provider.
 *  Generic over the option shape (P-MODEL.2): ranking only ever reads `.value`, so a caller holding a
 *  richer option type (acp's `{ value; name?; description? }`) ranks in place instead of copying every
 *  option into a `ModelOption` just to satisfy the signature. */
export function topModel<T extends { value: string }>(models: readonly T[], accept: (value: string) => boolean = () => true): T | null {
  const pool = models.filter((m) => !isAuxiliaryModel(m.value) && accept(m.value));
  if (!pool.length) return null;
  return pool.slice().sort((a, b) => cmpModelsByLevel(a.value, b.value))[0]!;
}

// ── P-MODEL.2: the curated fresh-install default ─────────────────────────────
// WHY a hand-written list instead of "just take the newest/highest": version digits are NOT comparable
// across families (cmpModelsByLevel says so itself: a GPT "5.6" and a Claude "fable-5" are different
// scales). The old cross-family sort therefore put `gpt-6-astra` [6] above `claude-opus-5` [5] purely
// because 6 > 5, which made the first model a new user ever sees an artifact of regex digit racing rather
// than a decision. Landing a new flagship is now a deliberate one-line edit HERE, reviewed like any other
// product choice, and can never be an emergent property of a number. P-MODEL.13 narrows that to new LINES:
// a newer release of a line already listed (Opus 5.6 after 5.5) wins inside its own entry, comparing
// versions of one line only, which is the comparison cmpModelsByLevel calls meaningful.

/** P-MODEL.8: the ONE deliberate small-tier default, now the Google FALLBACK behind Gemini 4 Neon (the
 *  first Google entry in DEFAULT_MODEL_PREFERENCE, omp 19.4.1's own default Google model). When Neon is not
 *  on offer the session opens on Gemini 3.8 Flash, not on a Pro and never on Gemini 4 Argon: Argon is the
 *  flagship (capabilityTier 2) but bills heavily (about 2x the output tokens per task of its peers, at a
 *  $4/$20 rate), so it is reserved for the heavy omp roles instead of every turn (desktop/model_roles.ts).
 *  Exact id, end-anchored: it admits `gemini-3.8-flash` / `gemini-3-8-flash` and nothing else (no -lite,
 *  -tts, -live), which is why preferredDefaultModel exempts it from the small-model guard. */
export const GEMINI_DEFAULT = /gemini-3[-.]8-flash(?![\w.-])/;

/** P-MODEL.13 (ADR-0837): a DEFAULT_MODEL_PREFERENCE entry for whole Claude lines at major 5 and newer:
 *  `claude-<line>-<major>` with an optional `[-.]<minor>`, end-anchored like every entry, so `-mini`,
 *  `-fast`, dated snapshots and `-1m` variants never match. Opus 4.x stays below the GPT-6 entries through
 *  its own entry; this floor is what keeps it there. */
function claudeLinesFrom5(...lines: string[]): RegExp {
  return new RegExp(`claude-(?:${lines.join("|")})-(?:[5-9]|[1-9]\\d)(?:[-.]\\d{1,2})?(?![\\w.-])`);
}

/** P-MODEL.2: the ordered list of ids we deliberately want a FRESH install to open on, best first.
 *  Matched UNANCHORED against the provider-stripped, lowercased id (`bareId`, hence no `i` flag), so a gov
 *  copy (`asksage-anthropic/google-claude-fable-5`) hits the same entry as the direct route and the two are
 *  separated by cmpModelsByLevel. Every entry ends in `(?![\w.-])` = "the id stops here", so
 *  `claude-opus-5` can never also match `claude-opus-5-mini` at the wrong rank, and each optional
 *  tier-codename group excludes the small-model tokens so no entry can select a tier-0 model, with ONE
 *  deliberate exception, GEMINI_DEFAULT. Google sits below every Claude/GPT flagship, so a Gemini default
 *  only applies when no curated Anthropic/OpenAI model is on offer. */
export const DEFAULT_MODEL_PREFERENCE: readonly RegExp[] = [
  // P-MODEL.13 (ADR-0837): a Claude entry names a LINE from a floor version up, not one release. Every
  // survivor of one entry is ranked by cmpModelsByLevel, whose version tiebreak puts the newest first, so
  // Opus 5.6 (2026-12-21) outranks Opus 5.5 and Opus 5, and the next Opus outranks 5.6 the day omp lists
  // it, with no edit here. The cross-family order of the entries is still the deliberate decision P-MODEL.2
  // asks for: a new LINE, or moving one line above another, stays a reviewed edit of this list.
  claudeLinesFrom5("opus"),                                             // Opus 5 and newer: the house default line since Opus 5
  // GPT-6 tier codenames (omp 18.2.10, 2026-09-23): Astra is the flagship, Sol the mid tier, Luna the fast
  // tier. Three entries, not one, so a provider carrying Sol and Luna but not Astra defaults to Sol: a
  // single catch-all put Luna and Sol on one rank and left the pick to survivor order.
  /gpt-6(?:\.\d+)?-astra(?![\w.-])/,
  /gpt-6(?:\.\d+)?-sol(?![\w.-])/,
  /gpt-6(?:\.\d+)?(?:-(?!mini|nano|lite|flash|oss|luna)[a-z]+)?(?![\w.-])/, // any other GPT-6 tier, and bare gpt-6
  /gpt-6(?:\.\d+)?-luna(?![\w.-])/,
  // P-MODEL.10: Fable and Mythos (API-credit billed, see isApiOnlyModel) are one model sold under two names;
  // Mythos is listed only to Anthropic-verified orgs, so it matches only when the account's list carries it.
  // One entry for both lines: the newest version wins, and at the same version Fable sorts ahead of Mythos.
  claudeLinesFrom5("fable", "mythos"),
  // Sonnet 5 and newer: the balanced tier, below every flagship entry.
  claudeLinesFrom5("sonnet"),
  /gpt-5[-.]6(?:-(?!mini|nano|lite|flash|oss)[a-z]+)?(?![\w.-])/,       // 5.6 + the gov tier codenames (luna/sol/terra)
  /claude-opus-4[-.]8(?![\w.-])/,
  /gemini-4-neon(?![\w.-])/,                                            // Gemini 4 Neon (omp 19.4.1's default Google model, $3/$15): the Google pick, ahead of the 3.8 Flash fallback
  GEMINI_DEFAULT,
  /gemini-3[-.]1-pro(?:-(?!mini|nano|lite|flash|oss)[a-z]+)?(?![\w.-])/, // the gov gateway exposes it as …-pro-com
];

/** The model a fresh session should default to, out of the options omp actually reports. Walks
 *  DEFAULT_MODEL_PREFERENCE in order and returns the first survivor matching the current entry; when
 *  several survivors match ONE entry (a direct route and its gov copy) cmpModelsByLevel breaks the tie, so
 *  the higher tier wins and, on a true tie, `anthropic/…` sorts ahead of `asksage-…`. Survivors exclude
 *  auxiliary routes, deprecated ids, sovereignty-gated China-origin models and the unusable RAG route;
 *  `accept` narrows further (e.g. "this provider still holds a credential"). When NOTHING curated is on
 *  offer the pick degrades to topModel(survivors), so an unknown-but-configured provider still yields a
 *  sane default rather than null. Null ONLY when nothing survives the filters. */
export function preferredDefaultModel<T extends { value: string }>(
  models: readonly T[],
  accept: (value: string) => boolean = () => true,
): T | null {
  const survivors = models.filter((m) =>
    !isAuxiliaryModel(m.value) && !isDeprecatedModel(m.value) && !isChinaModel(m.value)
    && !/(^|\/)rag$/i.test(m.value) && accept(m.value));
  if (!survivors.length) return null;
  for (const pat of DEFAULT_MODEL_PREFERENCE) {
    // The capabilityTier guard is belt-and-braces: no curated entry may EVER resolve to a small model, even
    // if a vendor invents a suffix ("-tiny") that a pattern happens to admit before we notice. The one
    // exemption is GEMINI_DEFAULT, an exact id chosen BECAUSE it is the fast tier (P-MODEL.8).
    let best: T | null = null;
    for (const m of survivors) {
      if (!pat.test(bareId(m.value)) || (capabilityTier(m.value) === 0 && pat !== GEMINI_DEFAULT)) continue;
      if (!best || cmpModelsByLevel(m.value, best.value) < 0) best = m;
    }
    if (best) return best;
  }
  return topModel(survivors);
}

/** P-MODEL.2: a model that bills as pay-as-you-go API credits rather than being included in a
 *  subscription plan's limits. Anthropic's Fable and Mythos families bill outside Pro and standard
 *  Team/Enterprise seat limits, so they only work with a connected credential that has credit on it, and
 *  the UI warns about cost before a session opens on one. A PURE id test with no auth knowledge: pair it
 *  with `!isGovModel(v)` when the warning is specifically about Anthropic billing, since a gov-routed copy
 *  is drawn from the AskSage quota instead. */
export function isApiOnlyModel(value: string): boolean {
  return /claude-(?:fable|mythos)(?![a-z])/.test(bareId(value));
}

/** Order a model list so that, WITHIN each family (groupByFamily preserves relative order), gov models
 *  come first and each group is highest-LEVEL first (capability tier, then newest). Renamed from
 *  sortGovFirstNewest: the top row of each provider is now its most CAPABLE model, not merely its highest
 *  version number (a newer Flash no longer outranks an older Pro). (ADR-0029 P-IDE.1c.) */
export function sortGovFirstByLevel(models: ModelOption[]): ModelOption[] {
  return models.slice().sort((a, b) => {
    const ga = isGovModel(a.value), gb = isGovModel(b.value);
    if (ga !== gb) return ga ? -1 : 1;
    return cmpModelsByLevel(a.value, b.value);
  });
}

/** Filter models by a free-text query across id + display name (empty query → all). */
export function filterModels(models: ModelOption[], q: string): ModelOption[] {
  const ql = q.trim().toLowerCase();
  if (!ql) return models;
  return models.filter((o) => o.name.toLowerCase().includes(ql) || o.value.toLowerCase().includes(ql));
}

/** Bucket models into families, dropping empty ones. Family order defaults to MODEL_FAMILIES (OTHER
 *  last); pass `order` (a list of family ids) to override - e.g. gov-first when AskSage is configured.
 *  Any family omitted from `order` is appended in its default position. Order WITHIN a family
 *  preserves the caller's input order (already curated upstream). */
export function groupByFamily(models: ModelOption[], order?: string[]): { fam: ModelFamily; models: ModelOption[] }[] {
  const buckets = new Map<string, ModelOption[]>();
  for (const m of models) {
    const id = familyOf(m.value).id;
    if (!buckets.has(id)) buckets.set(id, []);
    buckets.get(id)!.push(m);
  }
  const all = [...MODEL_FAMILIES, OTHER_FAMILY];
  let seq = all;
  if (order) {
    const ranked = all.filter((f) => order.includes(f.id)).sort((a, b) => order.indexOf(a.id) - order.indexOf(b.id));
    const rest = all.filter((f) => !order.includes(f.id));
    seq = [...ranked, ...rest];
  }
  return seq.filter((f) => buckets.has(f.id)).map((f) => ({ fam: f, models: buckets.get(f.id)! }));
}

/** Family order when the AskSage gov gateway is configured: GPT + o-series + Gemini ABOVE Claude
 *  (the gov gateway's OpenAI/Google models are the user's primary surface in that mode). */
export const ASKSAGE_FAMILY_ORDER = ["gpt-o", "gpt", "gemini", "claude", "grok", "rag", "other"];

// ── P-NORESP.1: fallback recommendation when a model returns nothing (overloaded) ────────────
/** A human label for the PROVIDER behind a model id — for a "no response from X" message. */
export function providerLabelOf(value: string): string {
  if (isGovModel(value)) return "AskSage (gov gateway)";
  const v = value.toLowerCase();
  if (/claude|fable/.test(v)) return "Anthropic";
  if (/gemini/.test(v)) return "Google";
  if (/gpt|(^|[-/])o\d|openai/.test(v)) return "OpenAI";
  return "the provider";
}

export interface FallbackRecs { sameFamily: ModelOption | null; otherProvider: ModelOption | null }

/** The restart hint on the "no response" card. A turn that returns nothing right after a cloud sign-in is
 *  very often the picker never receiving that provider's models (the OAuth broker or omp respawn hung), so
 *  the session sat on whatever model it already had. `strong` = a cloud provider is connected but none of
 *  its models are listed, or the failed model is local while a cloud provider is connected: in both cases
 *  refreshing providers is the likeliest fix. Otherwise a milder last-resort line. Wording is advisory only
 *  (the card offers a non-destructive "Refresh providers" action; it never restarts anything by itself). */
export interface RestartHint { strong: boolean; text: string }
export function noResponseRestartHint(input: { cloudConnected: boolean; cloudModelsListed: boolean; failedIsLocal: boolean }): RestartHint {
  const strong = input.cloudConnected && (!input.cloudModelsListed || input.failedIsLocal);
  return strong
    ? { strong, text: "If you just signed in, your cloud providers may still be loading. Refresh providers below, or restart LUCID, to reload your providers and the model list, then try again." }
    : { strong, text: "Still not responding? Restart LUCID to refresh your providers and the model list, then try again." };
}

/** When `failed` returned nothing (likely overloaded), recommend fallbacks from the user's ACCESSIBLE
 *  list, matching the failed model's gov-ness (so a lockdown session stays gov-routed):
 *   / sameFamily   / the HIGHEST-LEVEL sibling (capability tier, then newest), excluding the failed model.
 *     A failing GPT-5.6 tier now prefers ANOTHER 5.6 tier over dropping to 5.5 (the "falls back to 5.5
 *     instead of 5.6" complaint); it only reaches a lower version when no equal-or-higher sibling is left.
 *   / otherProvider/ a DIFFERENT provider's best (Claude preferred: a separate GPU pool), highest-level.
 *  Non-deprecated is always preferred. Either may be null if nothing suitable is accessible. Pure + tested. */
export function recommendFallbacks(failed: string, models: ModelOption[]): FallbackRecs {
  const fam = familyOf(failed).id;
  const gov = isGovModel(failed);
  const pool = models.filter((m) => m.value !== failed && isGovModel(m.value) === gov && !isAuxiliaryModel(m.value));
  const pickPreferFresh = (list: ModelOption[]): ModelOption | null =>
    list.find((m) => !isDeprecatedModel(m.value)) ?? list[0] ?? null;

  // Keep the ceiling: the most capable remaining sibling, not a deliberately lower version.
  const sameFamAll = pool.filter((m) => familyOf(m.value).id === fam).sort((a, b) => cmpModelsByLevel(a.value, b.value));
  const sameFamily = pickPreferFresh(sameFamAll);

  const cross = pool
    .filter((m) => familyOf(m.value).id !== fam)
    .sort((a, b) => {
      const ca = familyOf(a.value).id === "claude" ? 0 : 1, cb = familyOf(b.value).id === "claude" ? 0 : 1;
      return ca - cb || cmpModelsByLevel(a.value, b.value); // Claude first (different pool), then highest level
    });
  const otherProvider = pickPreferFresh(cross);
  return { sameFamily, otherProvider };
}
