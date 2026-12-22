// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden fixtures for the Rust port of desktop/renderer/model_families.ts and model_favorites.ts.
// Run from the repo root: bun native/fixtures/lucid-ui/providers/picker/gen_fixtures.ts
// Writes families.json (inputs + the TS outputs) next to this file.

import * as F from "../../../../../desktop/renderer/model_families.ts";
import * as V from "../../../../../desktop/renderer/model_favorites.ts";
import { enclaveProviderSet, isAsksageRouted, isLockdownRoutable } from "../../../../../desktop/lockdown_route.ts";
import { loginLabel, providerRoute } from "../../../../../desktop/renderer/spoke_prefs.ts";

const ids = [
  "anthropic/claude-opus-5-6", "anthropic/claude-sonnet-5-6", "anthropic/claude-opus-5-5", "anthropic/claude-opus-5", "anthropic/claude-opus-5-mini", "anthropic/claude-sonnet-5-5",
  "anthropic/claude-sonnet-5", "anthropic/claude-sonnet-4-6", "anthropic/claude-haiku-4-5", "anthropic/claude-opus-4-1",
  "anthropic/claude-opus-4-0", "anthropic/claude-opus-4-8", "anthropic/claude-3-5-sonnet", "anthropic/claude-3.7-sonnet",
  "anthropic/claude-fable-5", "anthropic/claude-fable-5-2", "anthropic/claude-mythos-5.2", "anthropic/claude-mythos-5",
  "anthropic/claude-sonnet-4-5-20250929", "anthropic/claude-opus-latest", "asksage-anthropic/google-claude-fable-5",
  "openai/gpt-6-astra", "openai/gpt-6-sol", "openai/gpt-6-luna", "openai/gpt-6", "openai/gpt-6.1-astra", "openai/gpt-6-mini",
  "openai/gpt-6-nano", "openai/gpt-6-terra", "openai/gpt-5.6", "openai/gpt-5-6-sol", "openai/gpt-5.6-mini", "openai/gpt-5.5",
  "openai/gpt-5.4", "openai/gpt-5.3", "openai/gpt-4o", "openai/gpt-o3", "openai/o3-pro", "openai/gpt-oss-120b",
  "asksage-openai/gpt-5.6-luna", "asksage-openai/gpt-o4-mini", "google/gemini-4-neon", "google/gemini-4-argon",
  "google/gemini-4-carbon", "google/gemini-4-hydrogen", "google/gemini-3.8-flash", "google/gemini-3-8-flash-lite",
  "antigravity-cli/gemini-3.8-flash", "antigravity-cli/gemini-3.8-flash-lite", "google/gemini-3.1-pro", "asksage-google/gemini-3.1-pro-com",
  "google/gemini-2.0-flash", "google/gemini-2.5-pro", "xai/grok-4.7", "xai/grok-4-fast", "apple/on-device", "asksage/rag",
  "asksage-openai/foo-rag", "deepseek/deepseek-v4", "moonshot/kimi-k3", "zai/glm-5.3", "helmcode/glm5.3", "dgx-spark/glm-5.3-flash",
  "qwen/qwen3-coder", "stepfun/step-3.7-flash", "openrouter/step-r1-v-mini", "foo/step-by-step", "foo/multistep-2", "foo/yi-large",
  "ollama/nomic-embed-text", "ollama/bge-m3", "ollama/all-minilm:latest", "ollama/e5-large", "ollama/llama3:8b", "ollama/foo-7b",
  "ollama/mxbai-rerank", "openai/tab_flash", "openai/codex-auto-review", "amazon-bedrock/us.anthropic.claude-opus-5",
  "amazon-bedrock/eu.anthropic.claude-sonnet-5", "bedrock-mantle/claude-opus-5", "google-vertex/gemini-4-neon",
  "openai/gpt-6-non-reasoning", "local/model", "lm-studio/qwen", "llama.cpp/x", "mistral/mistral-large-2", "mistral/mixtral-8x7b",
  "Anthropic/Claude-Opus-5", "claude-opus-5", "gpt-6", "o3", "openai/o4-mini", "foo/bar", "ernie-4", "x/01-ai-yi",
];
const opts = ids.map((value) => ({ value, name: value.split("/").pop()! }));
const named = [
  { value: "amazon-bedrock/anthropic.claude-opus-5", name: "Claude Opus 5 (EU)" },
  { value: "x/a", name: "Thing (GovCloud) " },
  { value: "x/b", name: "Thing (US)x" },
];

const perId = ids.map((v) => ({
  id: v,
  family: F.familyOf(v).id,
  prefix: F.providerPrefixOf(v),
  gov: F.isGovModel(v),
  embedding: F.isEmbeddingModel(v),
  auxiliary: F.isAuxiliaryModel(v),
  china: F.isChinaModel(v),
  gptVersion: F.gptVersion(v),
  rejected: F.isRejectedByProvider(v),
  deprecated: F.isDeprecatedModel(v),
  tier: F.capabilityTier(v),
  apiOnly: F.isApiOnlyModel(v),
  local: F.isLocalModel(v, new Set(["dgx-spark"])),
  label: F.providerLabelOf(v),
  ambient: F.isUnconfiguredAmbientModel(v, new Set(["google-vertex"])),
}));

const special = [...opts, ...named].map((m) => ({ m, out: F.isSpecialVariantModel(m) }));

const defaults: Record<string, string[]> = {
  all: ids,
  noClaude: ids.filter((v) => !/claude/.test(v)),
  googleOnly: ids.filter((v) => v.startsWith("google/")),
  gov: ids.filter((v) => v.startsWith("asksage")),
  geminiSmall: ["google/gemini-3.8-flash", "google/gemini-4-hydrogen", "google/gemini-3-8-flash-lite"],
  localOnly: ["ollama/llama3:8b", "ollama/nomic-embed-text", "qwen/qwen3-coder"],
  unknown: ["mistral/mistral-large-2", "mistral/mixtral-8x7b", "foo/bar"],
  gpt6: ["openai/gpt-6-luna", "openai/gpt-6-terra", "openai/gpt-6-mini"],
  nothing: ["openai/tab_flash", "deepseek/deepseek-v4"],
  // Claude entries name a line: its newest release wins, one nobody has listed yet included.
  opusNewest: ["anthropic/claude-opus-5-5", "anthropic/claude-opus-5-6", "anthropic/claude-opus-5"],
  opusNext: ["anthropic/claude-opus-5-6", "openrouter/anthropic/claude-opus-5.7", "openai/gpt-6-astra"],
  opusSuffixes: ["anthropic/claude-opus-5-7-mini", "anthropic/claude-opus-5-7-fast", "anthropic/claude-opus-5-777", "anthropic/claude-opus-05", "openai/gpt-6-astra"],
  opusMajors: ["anthropic/claude-opus-10", "anthropic/claude-opus-6-1", "anthropic/claude-opus-4-8"],
  fableMythos: ["anthropic/claude-mythos-5-2", "anthropic/claude-fable-5-2", "anthropic/claude-fable-5-1"],
  mythosNewer: ["anthropic/claude-mythos-5-3", "anthropic/claude-fable-5-2", "anthropic/claude-sonnet-5-6"],
  sonnetNewest: ["anthropic/claude-sonnet-5-5", "anthropic/claude-sonnet-5-6", "anthropic/claude-opus-4-8"],
};
// accept: the "this provider still holds a credential" style narrowing, here "not anthropic/".
const notAnthropic = (v: string) => !v.startsWith("anthropic/");
const defaultCases = Object.entries(defaults).map(([name, list]) => ({
  name, input: list, output: F.preferredDefaultModel(list.map((value) => ({ value })))?.value ?? null,
  top: F.topModel(list.map((value) => ({ value })))?.value ?? null,
  acceptNotAnthropic: F.preferredDefaultModel(list.map((value) => ({ value })), notAnthropic)?.value ?? null,
  topNotAnthropic: F.topModel(list.map((value) => ({ value })), notAnthropic)?.value ?? null,
}));

// app.ts providerLabel: loginLabel(providerRoute(v)) || prefix minus asksage-
const providerLabel = (v: string) => loginLabel(providerRoute(v)) || (/^([^/]+)\//.exec(v)?.[1]?.replace(/^asksage-/, "") ?? "");
const labelIds = [...ids, "xai-oauth/grok-4.7", "xai/grok-4.7", "openai-codex/gpt-6", "github-copilot/x", "google-gemini-cli/g", "google-antigravity/c", " xai/grok", "asksage-openai/gpt-5.6"];
const labels = labelIds.map((v) => ({ id: v, out: providerLabel(v) }));

const lockProviders = [
  { ompProvider: "DGX-Enclave", enabled: true, enclave: true },
  { ompProvider: "lan-box", enabled: true, enclave: false },
  { ompProvider: "off-enclave", enabled: false, enclave: true },
  { ompProvider: "", enabled: true, enclave: true },
];
const lockIds = [...ids, "dgx-enclave/glm-5.3", "DGX-ENCLAVE/x", "lan-box/y", "off-enclave/z", "dgx/asksage-clone", "asksage", "AskSage-query/rag", "", "/x"];
const lockdown = (["user", "managed"] as const).map((who) => {
  const set = enclaveProviderSet(lockProviders, who === "managed");
  return { managed: who === "managed", set: [...set].sort(), cases: lockIds.map((v) => ({ id: v, routed: isAsksageRouted(v), routable: isLockdownRoutable(v, set) })) };
});

const sortCases = {
  newest: ids.slice().sort(F.cmpModelsNewestFirst),
  byLevel: ids.slice().sort(F.cmpModelsByLevel),
  govFirst: F.sortGovFirstByLevel(opts).map((m) => m.value),
};

const usage = F.usageFromSessions([
  { model: "openai/gpt-5.6", updatedAt: 10 }, { model: "claude-opus-5", updatedAt: 30 }, { model: "openai/gpt-5.6", updatedAt: 20 },
  { model: "-", updatedAt: 99 }, { model: "", updatedAt: 99 }, { model: "xai/grok-4.7", updatedAt: 20 },
]);
const usageList = [...opts.slice(0, 30), ...named, { value: "anthropic/claude-opus-5", name: "x" }];
const orderCase = {
  sessions: [["openai/gpt-5.6", 10], ["claude-opus-5", 30], ["openai/gpt-5.6", 20], ["-", 99], ["", 99], ["xai/grok-4.7", 20]],
  input: [...opts, ...named],
  output: F.orderByUsage([...opts, ...named], usage).map((m) => m.value),
};
void usageList;

const filters = ["", "  ", "claude", "GPT-6", "flash", "zzz", "ON-DEVICE"].map((q) => ({ q, output: F.filterModels(opts, q).map((m) => m.value) }));
const groups = [
  { order: null, output: F.groupByFamily(opts).map((g) => [g.fam.id, g.fam.label, g.models.map((m) => m.value)]) },
  { order: F.ASKSAGE_FAMILY_ORDER, output: F.groupByFamily(opts, F.ASKSAGE_FAMILY_ORDER).map((g) => [g.fam.id, g.fam.label, g.models.map((m) => m.value)]) },
];

const lps = [
  { ompProvider: "dgx-spark", enabled: true, models: [{ id: "glm-5.3-flash" }, { id: "new-model" }] },
  { ompProvider: "off-box", enabled: false, models: [{ id: "a" }] },
  { ompProvider: "", enabled: true, models: [{ id: "b" }] },
];
const local = {
  providers: lps,
  prefixes: [...F.localPrefixSet(lps)],
  split: F.splitLocalModels(opts, F.localPrefixSet(lps)).local.map((m) => m.value),
  pending: F.pendingLocalModels(lps, opts),
};

const platform = [["apple", "darwin"], ["apple", "linux"], ["apple", null], ["anthropic", null], ["constructor", null]].map(([p, pl]) => ({ provider: p, platform: pl, out: F.providerAllowedOnPlatform(p!, pl ?? null) }));
const hints = [[true, true, false], [true, false, false], [true, true, true], [false, false, true]].map(([a, b, c]) => ({ input: [a, b, c], ...F.noResponseRestartHint({ cloudConnected: a!, cloudModelsListed: b!, failedIsLocal: c! }) }));

// favorites
const many = Array.from({ length: 30 }, (_, i) => `m${i}`);
const parse = [null, "", "nope", "{}", "[1,\"a\",\"a\",\"\",\"b\"]", JSON.stringify(many)].map((raw) => ({ raw, out: V.parseFavs(raw) }));
const full = many.slice(0, 24);
const toggle = [
  { favs: ["a", "b"], value: "a", out: V.toggleFav(["a", "b"], "a") },
  { favs: ["a"], value: "b", out: V.toggleFav(["a"], "b") },
  { favs: full, value: "new", out: V.toggleFav(full, "new") },
];
const favModels = [{ value: "a" }, { value: "b" }, { value: "c" }];
const starred = [[], ["c", "a", "gone"]].map((favs) => ({ favs, out: V.starredOf(favModels, favs).map((m) => m.value) }));
const offered = [[[], "b"], [["c"], "a"], [["c"], "c"]].map(([favs, cur]) => ({ favs, current: cur, out: V.offeredModels(favModels, favs as string[], cur as string).map((m) => m.value) }));

await Bun.write(`${import.meta.dir}/families.json`, JSON.stringify({
  perId, special, defaultCases, labels, lockProviders, lockdown, sortCases, orderCase, filters, groups, local, platform, hints,
  favorites: { max: V.MAX_FAVS, parse, toggle, starred, offered },
}, null, 1) + "\n");
console.log("wrote families.json");
