// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import * as m from "../../../../../desktop/renderer/model_families.ts";

// Deterministic generator: the fixture must regenerate byte for byte.
let seed = 0x5eed;
const next = (n: number): number => {
  seed = (Math.imul(seed, 1103515245) + 12345) >>> 0;
  return (seed >>> 8) % n;
};
const pick = <T>(xs: readonly T[]): T => xs[next(xs.length)]!;

const PREFIXES = [
  "", "anthropic/", "openai/", "openai-codex/", "google/", "google-antigravity/", "google-vertex/", "amazon-bedrock/",
  "bedrock-mantle/", "antigravity-cli/", "asksage-openai/", "asksage-anthropic/", "ASKSAGE/", "ollama/", "Ollama/",
  "llama.cpp/", "dgx-spark/", "My Box/", "openrouter/anthropic/", "openrouter/meta-llama/", "apple/", "pineapple/",
  "stepfun/", "xai/", "/", "zai/",
] as const;
const STEMS = [
  "claude-opus-5", "claude-opus-5-5", "claude-opus-5.5", "claude-opus-4-8", "claude-opus-4-1", "claude-opus-4-0",
  "claude-sonnet-5", "claude-sonnet-5-5", "claude-sonnet-4-6", "claude-haiku-4-5", "claude-fable-5", "claude-fable-5-2",
  "claude-mythos-5.2", "claude-3-5-sonnet", "google-claude-48-opus", "Claude-Opus-5", "claude-fables", "gpt-6",
  "gpt-6-astra", "gpt-6.3-astra", "gpt-6-sol", "gpt-6.1-luna", "gpt-6-terra", "gpt-6-mini", "gpt-6.", "gpt-5", "gpt-5.4",
  "gpt-5.6", "gpt-5-6-luna", "gpt-4.1", "gpt-oss-120b", "gpt-o3", "gpt-o4-mini", "GPT-5.2", "gpt-7", "gpt-", "gpt-.5",
  "gemini-4-argon", "gemini-4-neon", "gemini-4-carbon", "gemini-4-hydrogen", "gemini-4.5-neon", "gemini-3.8-flash",
  "gemini-3-8-flash", "gemini-3.1-pro", "gemini-3-1-pro", "gemini-2.0-flash", "gemini-2.5-pro", "gemini--neon", "grok-4.7",
  "grok-4.20-0309", "eu.anthropic.claude-opus-5-5", "us-gov.anthropic.claude-opus-5-5", "global.meta", "ca.x", "europe.x",
  "non-reasoning-1", "rag", "my-rag", "drag", "nomic-embed-text", "bge-m3", "xbge-m3", "gte.large", "e5-small", "te5",
  "all-minilm", "paraphrase-multilingual:v2", "bge-reranker", "tab_flash_lite", "tab_jump", "codex-auto-review",
  "deepseek-v3", "kimi-k2", "glm", "glm5", "glm-4.6", "glmnet", "xglm-1", "qwen3", "yi-34b", "tinyyi-1", "01-ai",
  "step-3.7-flash", "step-r1", "step-rx", "step-by-step", "footstep-3", "o3", "o1-preview", "solo3", "mistral-large",
  "llama-3.3-70b", "llama-3.3-8b", "phi-4-mini", "gemma3:12b", "mini", "germini", "minimax", "nano", "pro", "max-1",
  "spark-4-ultra", "-7b", "spark", "openai", "\u212Aimi", "\u0130nstruct-GPT-6", "caf\u00e9-pro", "",
] as const;
const SUFFIXES = [
  "", "", "", "", "-20251001", "-2025100", "-202510012", "-20251001x", "-latest", "-latestx", "-latest.1", "-mini",
  "-lite", "-pro-com", "-pro-preview", "-com", "-luna", "-sol", "-medium", "-tts", "-lite-tts", "-1m", "-fast", "-12",
  "-5", ".1", ".x", "@default", ":latest", ":7b", ":8b", "_x", "-gov", " (EU)",
] as const;
const NAMES = [
  "n", "Claude Opus 5.5 (EU)", "x (GovCloud)  ", "x (global)\u00a0", "x (us)\ufeff", "x (au) y", "(jp)", "x (XX)", "Gemini 2.5 Pro",
] as const;

const EDGES = [
  "asksage-query/rag", "a-rag", "a/rag", "Rag", "antigravity-cli/gemini-3.8-flash", "antigravity-cli/gemini-3.8-flash-lite",
  "antigravity-cli/gemini-3.8-flash_x", "x/antigravity-cli/gemini-3.8-flash", "claude-fable-5-20", "claude-opus-5-mini",
  "a/b/c", "gpt-99999999999999999999", "claude-12345678", "claude-123456789",
];

const LOCAL = new Set(["dgx-spark", "My Box"]);
const values = (xs: readonly { value: string }[]): string[] => xs.map((x) => x.value);

export function cases(): unknown {
  const ids = [...EDGES];
  for (const s of STEMS) ids.push(s, pick(PREFIXES) + s);
  while (ids.length < 900) ids.push(pick(PREFIXES) + pick(STEMS) + pick(SUFFIXES));

  const rows = ids.map((v) => {
    let mask = 0;
    m.DEFAULT_MODEL_PREFERENCE.forEach((p, i) => { if (p.test(v.replace(/^[^/]*\//, "").toLowerCase())) mask |= 1 << i; });
    return JSON.stringify([
      v, m.familyOf(v).id, m.providerPrefixOf(v), m.isGovModel(v), m.isEmbeddingModel(v), m.isAuxiliaryModel(v),
      m.isChinaModel(v), m.gptVersion(v), m.isRejectedByProvider(v), m.isDeprecatedModel(v), m.capabilityTier(v),
      m.isApiOnlyModel(v), m.providerLabelOf(v), m.isLocalModel(v, LOCAL), m.isUnconfiguredAmbientModel(v, new Set()), mask,
    ]);
  });

  const special = [];
  for (let i = 0; i < 300; i++) {
    const value = pick(ids), name = pick(NAMES);
    special.push(JSON.stringify([value, name, m.isSpecialVariantModel({ value, name })]));
  }

  const pairs: string[] = [];
  const pair = (a: string, b: string): void => {
    pairs.push(JSON.stringify([a, b, Math.sign(m.cmpModelsNewestFirst(a, b)), Math.sign(m.cmpModelsByLevel(a, b))]));
  };
  for (let i = 0; i < 700; i++) pair(pick(ids.filter((v) => /^[\x20-\x7e]*$/.test(v))), pick(ids.filter((v) => /^[\x20-\x7e]*$/.test(v))));
  // Collation alone: every printable ASCII character against its neighbours and random short strings.
  const ascii = Array.from({ length: 95 }, (_, i) => String.fromCharCode(32 + i));
  for (const a of ascii) for (let i = 0; i < 6; i++) pair(`m${a}`, `m${pick(ascii)}`);
  const word = (): string => Array.from({ length: next(5) }, () => pick(["a", "A", "b", "B", "-", "_", ".", ":", "/", " ", "0", "9", "~"])).join("");
  for (let i = 0; i < 600; i++) pair(word(), word());

  const lists: string[] = [];
  for (let i = 0; i < 250; i++) {
    const chosen = [...new Set(Array.from({ length: 1 + next(10) }, () => pick(ids.filter((v) => /^[\x20-\x7e]*$/.test(v)))))];
    const models = chosen.map((value) => ({ value, name: pick(NAMES) }));
    const sessions = Array.from({ length: next(6) }, () => {
      const v = pick(chosen);
      return { model: pick([v, v.slice(v.indexOf("/") + 1), "-", ""]), updatedAt: next(4) };
    });
    const order = pick([undefined, m.ASKSAGE_FAMILY_ORDER, ["gemini"], ["other", "claude"], ["nope", "rag", "gpt", "rag"]]);
    const failed = pick(chosen);
    const rec = m.recommendFallbacks(failed, models);
    const q = pick(["", " ", "PRO", "claude", " gpt-6 ", "(eu)", "zzz", "\u00a0o3\ufeff"]);
    const providers = [
      { ompProvider: "dgx-spark", enabled: next(3) > 0, models: [{ id: "glm5" }, { id: "claude-opus-5" }] },
      { ompProvider: "", enabled: true, models: [{ id: "x" }] },
    ];
    const split = m.splitLocalModels(models, m.localPrefixSet(providers));
    lists.push(JSON.stringify({
      models, sessions, order: order ?? null, failed, q, enabled: providers[0]!.enabled,
      preferred: m.preferredDefaultModel(models)?.value ?? null,
      top: m.topModel(models)?.value ?? null,
      sorted: values(m.sortGovFirstByLevel(models)),
      usage: values(m.orderByUsage(models, m.usageFromSessions(sessions))),
      groups: m.groupByFamily(models, order).map((g) => [g.fam.id, values(g.models)]),
      same: rec.sameFamily?.value ?? null,
      other: rec.otherProvider?.value ?? null,
      filtered: values(m.filterModels(models, q)),
      local: values(split.local),
      pending: values(m.pendingLocalModels(providers, models)),
    }));
  }

  const hints = [];
  for (let i = 0; i < 8; i++) {
    const input = { cloudConnected: !!(i & 1), cloudModelsListed: !!(i & 2), failedIsLocal: !!(i & 4) };
    hints.push(JSON.stringify([input, m.noResponseRestartHint(input)]));
  }

  return {
    constants: JSON.stringify({
      families: [...m.MODEL_FAMILIES, m.OTHER_FAMILY].map((f) => [f.id, f.label, f.icon]),
      asksage: m.ASKSAGE_FAMILY_ORDER,
      implicit: [...m.IMPLICIT_LOCAL_PROVIDERS],
      preferences: m.DEFAULT_MODEL_PREFERENCE.length,
      geminiDefault: m.DEFAULT_MODEL_PREFERENCE.indexOf(m.GEMINI_DEFAULT),
    }),
    rows, special, pairs, lists, hints,
  };
}
