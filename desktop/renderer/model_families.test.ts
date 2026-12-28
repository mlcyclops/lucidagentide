// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/model_families.test.ts
//
// P-IDE.1 (ADR-0029): the model-picker family classification. The regex ORDER (o-series before
// GPT) and the gateway-prefix robustness are the easy things to break, so they're pinned here.

import { describe, expect, it } from "bun:test";
import { ASKSAGE_FAMILY_ORDER, capabilityTier, cmpModelsByLevel, cmpModelsNewestFirst, DEFAULT_MODEL_PREFERENCE, familyOf, filterModels, groupByFamily, gptVersion, isApiOnlyModel, isAuxiliaryModel, isLocalModel, noResponseRestartHint, isChinaModel, isDeprecatedModel, isGovModel, isRejectedByProvider, isSpecialVariantModel, isUnconfiguredAmbientModel, localPrefixSet, MODEL_FAMILIES, orderByUsage, pendingLocalModels, preferredDefaultModel, providerAllowedOnPlatform, providerLabelOf, providerPrefixOf, recommendFallbacks, sortGovFirstByLevel, splitLocalModels, topModel, usageFromSessions, type LocalProviderRef, type ModelOption } from "./model_families.ts";

describe("familyOf", () => {
  it("classifies direct Anthropic models (incl. fable) as Claude", () => {
    expect(familyOf("claude-opus-4-8").id).toBe("claude");
    expect(familyOf("claude-fable-5").id).toBe("claude");
    expect(familyOf("claude-haiku-4-5").id).toBe("claude");
  });
  it("o-series wins over the general GPT bucket (order matters)", () => {
    expect(familyOf("gpt-o3").id).toBe("gpt-o");
    expect(familyOf("gpt-o4-mini").id).toBe("gpt-o");
    expect(familyOf("gpt-5.2").id).toBe("gpt");
    expect(familyOf("gpt-4.1").id).toBe("gpt");
  });
  it("classifies Gemini and RAG", () => {
    expect(familyOf("google-gemini-3.1-pro-com").id).toBe("gemini");
    expect(familyOf("rag").id).toBe("rag");
  });
  it("is robust to AskSage provider prefixes", () => {
    expect(familyOf("asksage-openai/gpt-5.2").id).toBe("gpt");
    expect(familyOf("asksage-openai/gpt-o3").id).toBe("gpt-o");
    expect(familyOf("asksage-google/google-claude-45-opus").id).toBe("claude");
    expect(familyOf("aws-bedrock-claude-45-sonnet-gov").id).toBe("claude");
    expect(familyOf("asksage-google/google-gemini-2.5-pro").id).toBe("gemini");
  });
  it("falls back to 'other' for unknown providers", () => {
    expect(familyOf("mistral-large").id).toBe("other");
    expect(familyOf("llama-3-70b").id).toBe("other");
  });
});

describe("groupByFamily", () => {
  const models: ModelOption[] = [
    { value: "claude-opus-4-8", name: "Claude Opus 4.8" },
    { value: "gpt-5.2", name: "GPT-5.2" },
    { value: "gpt-o3", name: "o3" },
    { value: "google-gemini-2.5-pro", name: "Gemini 2.5 Pro" },
    { value: "claude-haiku-4-5", name: "Claude Haiku 4.5" },
    { value: "mistral-large", name: "Mistral Large" },
  ];
  it("orders families per MODEL_FAMILIES, OTHER last, drops empties", () => {
    const groups = groupByFamily(models);
    expect(groups.map((g) => g.fam.id)).toEqual(["claude", "gpt-o", "gpt", "gemini", "other"]);
  });
  it("buckets multiple models into the same family, preserving input order", () => {
    const claude = groupByFamily(models).find((g) => g.fam.id === "claude")!;
    expect(claude.models.map((m) => m.value)).toEqual(["claude-opus-4-8", "claude-haiku-4-5"]);
  });
  it("an empty input produces no groups", () => {
    expect(groupByFamily([])).toEqual([]);
  });
  it("honors an explicit family order (AskSage gov-first), omitted families fall to default position", () => {
    const groups = groupByFamily(models, ASKSAGE_FAMILY_ORDER);
    // ASKSAGE_FAMILY_ORDER = gpt-o, gpt, gemini, claude, rag, other → claude drops below gpt/gemini
    expect(groups.map((g) => g.fam.id)).toEqual(["gpt-o", "gpt", "gemini", "claude", "other"]);
  });
  it("a partial order keeps unlisted families after the ordered ones", () => {
    const groups = groupByFamily(models, ["gemini"]); // only gemini promoted
    expect(groups[0]!.fam.id).toBe("gemini");
    // the rest follow in default MODEL_FAMILIES order
    expect(groups.map((g) => g.fam.id)).toEqual(["gemini", "claude", "gpt-o", "gpt", "other"]);
  });
  it("every family in the fixture except none is present (no phantom empties)", () => {
    const ids = new Set(groupByFamily(models).map((g) => g.fam.id));
    expect(ids.has("rag")).toBe(false); // no rag model in the fixture → family omitted
  });
});

describe("filterModels", () => {
  const models: ModelOption[] = [
    { value: "claude-opus-4-8", name: "Claude Opus 4.8" },
    { value: "gpt-5.2", name: "GPT-5.2" },
    { value: "google-gemini-2.5-pro", name: "Gemini 2.5 Pro" },
  ];
  it("empty query returns all", () => expect(filterModels(models, "")).toHaveLength(3));
  it("matches on display name (case-insensitive)", () => {
    expect(filterModels(models, "opus").map((m) => m.value)).toEqual(["claude-opus-4-8"]);
  });
  it("matches on model id", () => {
    expect(filterModels(models, "gemini").map((m) => m.value)).toEqual(["google-gemini-2.5-pro"]);
  });
  it("no match returns empty", () => expect(filterModels(models, "zzz")).toHaveLength(0));
});

describe("P-IDE.1c curation - isDeprecatedModel (moderate policy)", () => {
  it("drops dated snapshots and -latest aliases", () => {
    expect(isDeprecatedModel("anthropic/claude-3-5-sonnet-20241022")).toBe(true);
    expect(isDeprecatedModel("anthropic/claude-opus-4-1-20250805")).toBe(true);
    expect(isDeprecatedModel("anthropic/claude-3-5-haiku-latest")).toBe(true);
  });
  it("drops legacy Claude (3.x, 4.0, 4.1) but keeps 4.5+", () => {
    expect(isDeprecatedModel("anthropic/claude-3-opus-20240229")).toBe(true);
    expect(isDeprecatedModel("anthropic/claude-opus-4-0")).toBe(true);
    expect(isDeprecatedModel("anthropic/claude-opus-4-1")).toBe(true);
    expect(isDeprecatedModel("anthropic/claude-opus-4-5")).toBe(false);
    expect(isDeprecatedModel("anthropic/claude-opus-4-8")).toBe(false);
    expect(isDeprecatedModel("anthropic/claude-sonnet-4-6")).toBe(false);
    expect(isDeprecatedModel("anthropic/claude-fable-5")).toBe(false);
    // A brand-new flagship (e.g. Opus 5, released same-day) must NOT be curated out - it surfaces the
    // moment omp's catalog carries it. It is Claude family, not China-origin, and sorts ahead of 4.8.
    expect(isDeprecatedModel("anthropic/claude-opus-5")).toBe(false);
    expect(familyOf("claude-opus-5").id).toBe("claude");
    expect(isChinaModel("anthropic/claude-opus-5")).toBe(false);
    expect(cmpModelsNewestFirst("anthropic/claude-opus-5", "anthropic/claude-opus-4-8")).toBeLessThan(0);
  });
  it("drops Gemini 2.0 but keeps 2.5+ / 3.x", () => {
    expect(isDeprecatedModel("google-gemini-cli/gemini-2.0-flash")).toBe(true);
    expect(isDeprecatedModel("google-antigravity/gemini-2.5-pro")).toBe(false);
    expect(isDeprecatedModel("google-antigravity/gemini-3-pro")).toBe(false);
  });
  it("issue #722: hides antigravity-cli/gemini-3.8-flash (agy answers Unknown model ID) and keeps the rest of that catalog", () => {
    expect(isRejectedByProvider("antigravity-cli/gemini-3.8-flash")).toBe(true);
    expect(isRejectedByProvider("antigravity-cli/gemini-3-8-flash")).toBe(true);
    expect(isDeprecatedModel("antigravity-cli/gemini-3.8-flash")).toBe(true); // what the picker and default ladder filter on
    for (const id of ["claude-opus-5-5", "claude-sonnet-5-5", "gemini-4-argon", "gemini-4-carbon", "gemini-4-hydrogen", "gemini-4-neon", "gpt-oss-120b-medium"]) {
      expect(isDeprecatedModel(`antigravity-cli/${id}`)).toBe(false);
    }
    // Scoped to that provider: the same id on the Gemini API key route is a working model, and a longer id is not it.
    expect(isDeprecatedModel("google/gemini-3.8-flash")).toBe(false);
    expect(isDeprecatedModel("google-vertex/gemini-3.8-flash")).toBe(false);
    expect(isRejectedByProvider("antigravity-cli/gemini-3.8-flash-lite")).toBe(false);
  });
  it("issue #722: an Antigravity-only account defaults to a model agy accepts, never to the rejected Flash", () => {
    const models = ["antigravity-cli/gemini-3.8-flash", "antigravity-cli/gemini-4-neon", "antigravity-cli/gemini-4-argon"].map((value) => ({ value }));
    expect(preferredDefaultModel(models)?.value).toBe("antigravity-cli/gemini-4-neon");
    expect(preferredDefaultModel([{ value: "antigravity-cli/gemini-3.8-flash" }])).toBeNull();
  });
  it("drops GPT below 5.4 everywhere (gov + direct); keeps 5.4+; o-series & gpt-oss exempt", () => {
    expect(isDeprecatedModel("openai-codex/gpt-5")).toBe(true);
    expect(isDeprecatedModel("openai-codex/gpt-5.1-codex-max")).toBe(true);
    expect(isDeprecatedModel("asksage-openai/gpt-5.2")).toBe(true);
    expect(isDeprecatedModel("asksage-openai/gpt-4.1")).toBe(true);
    expect(isDeprecatedModel("openai-codex/gpt-5.4")).toBe(false);
    expect(isDeprecatedModel("openai-codex/gpt-5.4-mini")).toBe(false);
    expect(isDeprecatedModel("asksage-openai/gpt-5.5")).toBe(false);
    expect(isDeprecatedModel("asksage-openai/gpt-o3")).toBe(false); // o-series not a GPT-5.x
    expect(isDeprecatedModel("google-antigravity/gpt-oss-120b")).toBe(false); // open-source, version-less
  });
  it("gptVersion parses the numeric version, null for non-versioned", () => {
    expect(gptVersion("openai-codex/gpt-5.4")).toBe(5.4);
    expect(gptVersion("asksage-openai/gpt-4.1")).toBe(4.1);
    expect(gptVersion("asksage-openai/gpt-o3")).toBeNull();
    expect(gptVersion("google-antigravity/gpt-oss-120b")).toBeNull();
  });
});

describe("P-IDE.1c - gov / auxiliary / china detection", () => {
  it("isGovModel matches AskSage", () => {
    expect(isGovModel("asksage-openai/gpt-5.5")).toBe(true);
    expect(isGovModel("openai-codex/gpt-5.5")).toBe(false);
  });
  it("isAuxiliaryModel matches omp's non-chat helpers", () => {
    expect(isAuxiliaryModel("google-antigravity/tab_flash_lite_preview")).toBe(true);
    expect(isAuxiliaryModel("google-antigravity/tab_jump_flash_lite_preview")).toBe(true);
    expect(isAuxiliaryModel("openai-codex/codex-auto-review")).toBe(true);
    expect(isAuxiliaryModel("openai-codex/gpt-5.4")).toBe(false);
  });
  it("isAuxiliaryModel treats embedding/reranker models as non-chat (v2.5.1 nomic-embed-text default bug)", () => {
    for (const e of ["ollama/nomic-embed-text:latest", "ollama/mxbai-embed-large", "ollama/bge-m3", "ollama/all-minilm:l6-v2",
      "ollama/snowflake-arctic-embed2", "ollama/granite-embedding:278m", "openai/text-embedding-3-small", "ollama/bge-reranker-v2-m3"]) {
      expect(isAuxiliaryModel(e)).toBe(true);
    }
    for (const c of ["ollama/qwen2.5:7b-instruct", "ollama/llama3.1:8b", "ollama/gemma3:12b", "anthropic/claude-opus-5-5",
      "openai-codex/gpt-5.5", "openai-codex/gpt-6-astra", "google-antigravity/gemini-3.8-flash"]) {
      expect(isAuxiliaryModel(c)).toBe(false);
    }
  });
  it("preferredDefaultModel never lands on an embedding model, even when it is the only local survivor", () => {
    const localOnly = [{ value: "ollama/nomic-embed-text:latest" }, { value: "ollama/qwen2.5:7b-instruct" }];
    expect(preferredDefaultModel(localOnly)).toBeNull();
    const withCloud = [...localOnly, { value: "anthropic/claude-opus-5-5" }];
    expect(preferredDefaultModel(withCloud)?.value).toBe("anthropic/claude-opus-5-5");
  });
  it("isLocalModel: omp's implicit engines and configured Local Providers are local; cloud ids are not", () => {
    for (const l of ["ollama/llama3.1:8b", "llama.cpp/qwen3-8b", "lm-studio/gemma-3", "apple/on-device", "local/x"]) expect(isLocalModel(l)).toBe(true);
    expect(isLocalModel("dgx-spark/glm-5.3-flash", new Set(["dgx-spark"]))).toBe(true);
    expect(isLocalModel("dgx-spark/glm-5.3-flash")).toBe(false); // unknown prefix without the configured set
    for (const c of ["anthropic/claude-opus-5-5", "openai-codex/gpt-5.5", "ollama-cloud/gpt-oss-120b", "asksage-openai/gpt-5.6-luna", "openrouter/meta-llama/llama-3.3-70b", "bare-id"]) {
      expect(isLocalModel(c)).toBe(false);
    }
  });
  it("noResponseRestartHint: strong when a cloud provider is connected but its models are missing, or the failed model is local", () => {
    expect(noResponseRestartHint({ cloudConnected: true, cloudModelsListed: false, failedIsLocal: false }).strong).toBe(true);
    expect(noResponseRestartHint({ cloudConnected: true, cloudModelsListed: true, failedIsLocal: true }).strong).toBe(true);
    expect(noResponseRestartHint({ cloudConnected: true, cloudModelsListed: true, failedIsLocal: false }).strong).toBe(false);
    expect(noResponseRestartHint({ cloudConnected: false, cloudModelsListed: false, failedIsLocal: true }).strong).toBe(false);
    const strong = noResponseRestartHint({ cloudConnected: true, cloudModelsListed: false, failedIsLocal: false }).text;
    expect(strong).toContain("If you just signed in");
    expect(strong).toContain("restart LUCID");
    expect(noResponseRestartHint({ cloudConnected: false, cloudModelsListed: false, failedIsLocal: false }).text).toContain("Restart LUCID");
    for (const t of [strong, noResponseRestartHint({ cloudConnected: false, cloudModelsListed: true, failedIsLocal: false }).text]) expect(t).not.toContain(String.fromCharCode(0x2014)); // CLAUDE.md: no em dashes in UI copy
  });
  it("recommendFallbacks never suggests an embedding model", () => {
    const models = [{ value: "ollama/nomic-embed-text:latest", name: "nomic" }, { value: "ollama/llama3.1:8b", name: "llama" }];
    const r = recommendFallbacks("ollama/llama3.2:3b", models);
    expect([r.sameFamily?.value, r.otherProvider?.value]).not.toContain("ollama/nomic-embed-text:latest");
  });
  it("isChinaModel matches flagged providers, not Western ones", () => {
    for (const c of ["deepseek/deepseek-v3", "moonshot/kimi-k2", "minimax/abab", "zhipu/glm-4.6", "openrouter/glm-4", "qwen/qwen-max"]) expect(isChinaModel(c)).toBe(true);
    for (const w of ["anthropic/claude-opus-4-8", "openai-codex/gpt-5.4", "google-antigravity/gemini-3-pro", "asksage-google/google-gemini-2.5-pro"]) expect(isChinaModel(w)).toBe(false);
  });
  it("P-MODEL.6: StepFun gates by provider and by a segment-leading `step-<digit>` id, nothing else containing `step`", () => {
    // omp 18.4.4's own provider, its bare ids, and the aggregator resales in the same catalog.
    for (const c of ["stepfun/step-5-preview", "step-3.7-flash", "stepfun/step-3.5-flash-2603", "openrouter/stepfun/step-3.5-flash",
                     "huggingface/stepfun-ai/Step-3.7-Flash", "nanogpt/step-r1-v-mini", "nanogpt/step-2-16k-exp", "zenmux/stepfun/step-3"]) {
      expect(isChinaModel(c)).toBe(true);
    }
    for (const w of ["anthropic/claude-sonnet-5-5", "acme/step-by-step-v1", "local/multistep-2", "dgx/footstep-3",
                     "vendor/model-step-2", "openai/gpt-6-stepwise", "stepper/llama-3.3-70b"]) {
      expect(isChinaModel(w)).toBe(false);
    }
  });
  it("P-MODEL.7: helmcode's bare `glm5.3` (no hyphen) gates like every other GLM spelling; `gemma4` beside it does not", () => {
    for (const c of ["helmcode/glm5.3", "helmcode/deepseek-v4-flash", "helmcode/qwen3.6", "openrouter/glm5"]) expect(isChinaModel(c)).toBe(true);
    for (const w of ["helmcode/gemma4", "helmcode/claude-sonnet-5-5", "acme/glmnet-1", "vendor/paradigm-7"]) expect(isChinaModel(w)).toBe(false);
  });
});

describe("sortGovFirstByLevel", () => {
  it("gov models first, each group newest→oldest", () => {
    const models: ModelOption[] = [
      { value: "openai-codex/gpt-5.4", name: "5.4" },
      { value: "asksage-openai/gpt-5.5", name: "gov 5.5" },
      { value: "openai-codex/gpt-5.5", name: "5.5" },
      { value: "asksage-openai/gpt-5.4", name: "gov 5.4" },
    ];
    expect(sortGovFirstByLevel(models).map((m) => m.value)).toEqual([
      "asksage-openai/gpt-5.5", "asksage-openai/gpt-5.4", // gov, newest first
      "openai-codex/gpt-5.5", "openai-codex/gpt-5.4",     // then direct, newest first
    ]);
  });
  it("ranks capability BEFORE version - an older Pro outranks a newer Flash", () => {
    const gem: ModelOption[] = [
      { value: "google-antigravity/gemini-3.5-flash", name: "flash" },
      { value: "google-antigravity/gemini-3.1-pro", name: "pro" },
    ];
    expect(sortGovFirstByLevel(gem).map((m) => m.value)).toEqual([
      "google-antigravity/gemini-3.1-pro", "google-antigravity/gemini-3.5-flash",
    ]);
  });
  it("cmpModelsNewestFirst orders versions descending", () => {
    expect(cmpModelsNewestFirst("x/gpt-5.5", "x/gpt-5.4")).toBeLessThan(0);
    expect(cmpModelsNewestFirst("a/claude-opus-4-6", "a/claude-opus-4-8")).toBeGreaterThan(0);
  });
});

describe("capabilityTier / cmpModelsByLevel / topModel (level ranking)", () => {
  it("flagship=2, balanced=1, small=0; 'gemini' is not mis-read as small", () => {
    expect(capabilityTier("anthropic/claude-fable-5")).toBe(2);
    expect(capabilityTier("anthropic/claude-opus-4-8")).toBe(2);
    expect(capabilityTier("asksage-openai/gpt-5.6-luna")).toBe(2);
    expect(capabilityTier("google-antigravity/gemini-3.1-pro")).toBe(2);
    expect(capabilityTier("anthropic/claude-haiku-4-5")).toBe(0);
    expect(capabilityTier("google-antigravity/gemini-3.5-flash")).toBe(0);
    expect(capabilityTier("asksage-openai/gpt-5-mini")).toBe(0);
  });
  it("cmpModelsByLevel: capability beats version, then newest within a tier", () => {
    expect(cmpModelsByLevel("x/gemini-3.1-pro", "x/gemini-3.5-flash")).toBeLessThan(0); // Pro over newer Flash
    expect(cmpModelsByLevel("x/gpt-5.6-luna", "x/gpt-5.5")).toBeLessThan(0);
    expect(cmpModelsByLevel("a/claude-fable-5", "a/claude-opus-4-8")).toBeLessThan(0);
  });
  it("topModel: highest level within the pool; excludes auxiliary; honors an accept predicate", () => {
    const claude: ModelOption[] = [
      { value: "anthropic/claude-opus-4-8", name: "opus48" },
      { value: "anthropic/claude-fable-5", name: "fable" },
      { value: "anthropic/claude-haiku-4-5", name: "haiku" },
    ];
    expect(topModel(claude)?.value).toBe("anthropic/claude-fable-5");
    const mixed: ModelOption[] = [
      { value: "openai-codex/gpt-5.5", name: "5.5" },
      { value: "asksage-openai/gpt-5.6-luna", name: "gov luna" },
      { value: "openai-codex/codex-auto-review", name: "aux" },
    ];
    expect(topModel(mixed, isGovModel)?.value).toBe("asksage-openai/gpt-5.6-luna");
    expect(topModel([{ value: "openai-codex/codex-auto-review", name: "aux" }])).toBeNull();
  });
});

describe("MODEL_FAMILIES integrity", () => {
  it("every family has a known icon name", () => {
    const known = new Set(["chat","shield","brain","runs","graph","sliders","search","send","plus","chevron","spark","bolt","close","minus","square","collapse","expand","user","sidebar","folder","git","command","eye","check","info","layout","refresh","copy","download"]);
    for (const f of MODEL_FAMILIES) expect(known.has(f.icon)).toBe(true);
  });
  it("family ids are unique", () => {
    const ids = MODEL_FAMILIES.map((f) => f.id);
    expect(new Set(ids).size).toBe(ids.length);
  });
});

describe("providerLabelOf", () => {
  it("names AskSage for any gov-routed model", () => {
    expect(providerLabelOf("asksage-openai/gpt-5.6-luna")).toBe("AskSage (gov gateway)");
    expect(providerLabelOf("asksage-anthropic/google-claude-48-opus")).toBe("AskSage (gov gateway)");
  });
  it("names the direct provider for non-gov models", () => {
    expect(providerLabelOf("claude-opus-4-8")).toBe("Anthropic");
    expect(providerLabelOf("gpt-5.5")).toBe("OpenAI");
    expect(providerLabelOf("gemini-2.5-pro")).toBe("Google");
  });
});

describe("recommendFallbacks (P-NORESP.1)", () => {
  // A realistic gov picker + one commercial model that must NEVER be recommended for a gov failure.
  const models: ModelOption[] = [
    { value: "asksage-openai/gpt-5.6-luna", name: "GPT-5.6 Luna · Gov" },
    { value: "asksage-openai/gpt-5.6-sol", name: "GPT-5.6 Sol · Gov" },
    { value: "asksage-openai/gpt-5.5", name: "GPT-5.5 · Gov" },
    { value: "asksage-openai/gpt-5.4", name: "GPT-5.4 · Gov" },
    { value: "asksage-anthropic/google-claude-48-opus", name: "Claude 4.8 Opus · Gov" },
    { value: "asksage-google/google-gemini-3.1-pro-com", name: "Gemini 3.1 Pro · Gov" },
    { value: "claude-opus-4-8", name: "Claude 4.8 Opus (commercial)" },
  ];

  it("recommends the HIGHEST-LEVEL sibling (another 5.6 tier, not 5.5) + a cross-provider equivalent (Claude)", () => {
    const r = recommendFallbacks("asksage-openai/gpt-5.6-luna", models);
    expect(r.sameFamily?.value).toBe("asksage-openai/gpt-5.6-sol");        // keep the 5.6 ceiling, don't drop to 5.5
    expect(r.otherProvider?.value).toBe("asksage-anthropic/google-claude-48-opus"); // Claude = different pool
  });

  it("recommends Claude 4.8 Opus (gov) when Fable 5 (gov) fails — the '48' id outranks the '5' siblings", () => {
    const r = recommendFallbacks("asksage-anthropic/google-claude-fable-5", models);
    expect(r.sameFamily?.value).toBe("asksage-anthropic/google-claude-48-opus"); // drop to 4.8 Opus, same family
    expect(r.otherProvider?.value).toBe("asksage-openai/gpt-5.6-luna");           // GPT = another provider
  });

  it("stays gov-routed — never crosses to a commercial model for a gov failure (lockdown-safe)", () => {
    const r = recommendFallbacks("asksage-openai/gpt-5.6-luna", models);
    expect(isGovModel(r.sameFamily!.value)).toBe(true);
    expect(isGovModel(r.otherProvider!.value)).toBe(true);
    expect(r.otherProvider?.value).not.toBe("claude-opus-4-8");
  });

  it("falls back to a same-family sibling when no lower version exists", () => {
    // Only 5.6 tiers present → no lower version → the other 5.6 tier is offered.
    const r = recommendFallbacks("asksage-openai/gpt-5.6-luna", [
      { value: "asksage-openai/gpt-5.6-luna", name: "luna" },
      { value: "asksage-openai/gpt-5.6-sol", name: "sol" },
    ]);
    expect(r.sameFamily?.value).toBe("asksage-openai/gpt-5.6-sol");
    expect(r.otherProvider).toBeNull(); // no other family available
  });

  it("returns nulls when nothing suitable is accessible", () => {
    const r = recommendFallbacks("gpt-5.6", [{ value: "gpt-5.6", name: "only me" }]);
    expect(r.sameFamily).toBeNull();
    expect(r.otherProvider).toBeNull();
  });
});

// ── P-MODEL.2: version-aware tiering + the curated fresh-install default ─────────────────────

describe("P-MODEL.2 - capabilityTier is version-aware for GPT", () => {
  it("ranks a brand-new GPT flagship by VERSION, not by a hardcoded `gpt-5` substring", () => {
    expect(capabilityTier("openai-codex/gpt-6-astra")).toBe(2); // the bug: this used to score 1 (balanced)
    expect(capabilityTier("openai-codex/gpt-7")).toBe(2);       // and the next one needs no edit here
    expect(capabilityTier("asksage-openai/gpt-5.6-luna")).toBe(2);
    expect(capabilityTier("asksage-openai/gpt-4.1")).toBe(1);   // below 5 stays balanced
  });
  it("keeps the small-model test FIRST, so the mini/nano tier of a new flagship is still 0", () => {
    expect(capabilityTier("openai-codex/gpt-6-mini")).toBe(0);
    expect(capabilityTier("openai-codex/gpt-6-nano")).toBe(0);
    expect(capabilityTier("google-antigravity/gemini-3.1-pro")).toBe(2); // `\bmini` never eats "ge·mini"
  });
  it("absorbs the tokens startup_model's deleted private copy knew: grok flagship, spark small", () => {
    expect(capabilityTier("xai/grok-4")).toBe(2);
    expect(capabilityTier("iflytek/spark-4-ultra")).toBe(0); // small test runs first, ultra does not rescue it
  });
});

describe("P-MODEL.2 - the 2026 flagships survive curation", () => {
  it("gpt-6 / opus-5 / fable-5.1 / mythos-5.1 are NOT deprecated", () => {
    for (const v of ["openai-codex/gpt-6-astra", "anthropic/claude-opus-5", "anthropic/claude-fable-5-1", "anthropic/claude-mythos-5-1"]) {
      expect(isDeprecatedModel(v)).toBe(false);
    }
  });
  it("fable-5-1 is not caught by the legacy claude-*-4-[01] rule (the family names differ)", () => {
    expect(isDeprecatedModel("anthropic/claude-fable-5-1")).toBe(false);
    expect(isDeprecatedModel("anthropic/claude-opus-4-1")).toBe(true); // the rule still bites where it should
  });
  it("gpt-6 lands in the GPT family, never o-series (`gpt-o\\d` must not capture `gpt-6`)", () => {
    expect(familyOf("gpt-6-astra").id).toBe("gpt");
    expect(familyOf("openai-codex/gpt-6-astra").id).toBe("gpt");
    expect(familyOf("gpt-o4-mini").id).toBe("gpt-o"); // the o-series bucket still wins where it should
  });
});

describe("P-MODEL.2 - isApiOnlyModel (billed as credits, not plan-included)", () => {
  it("true for the Fable and Mythos families", () => {
    expect(isApiOnlyModel("anthropic/claude-fable-5-1")).toBe(true);
    expect(isApiOnlyModel("anthropic/claude-mythos-5-1")).toBe(true);
    expect(isApiOnlyModel("claude-fable-5")).toBe(true);
    // A pure id test: the gov copy matches too, so billing UI pairs it with !isGovModel.
    expect(isApiOnlyModel("asksage-anthropic/google-claude-fable-5")).toBe(true);
  });
  it("false for plan-included models", () => {
    for (const v of ["anthropic/claude-opus-5", "anthropic/claude-opus-4-8", "anthropic/claude-sonnet-4-6",
                     "openai-codex/gpt-6-astra", "google-antigravity/gemini-3.1-pro"]) {
      expect(isApiOnlyModel(v)).toBe(false);
    }
  });
});

describe("P-MODEL.2 - preferredDefaultModel (the curated fresh-install default)", () => {
  const mk = (...values: string[]): ModelOption[] => values.map((value) => ({ value, name: value }));

  it("picks Opus 5 out of a mixed Anthropic list", () => {
    const got = preferredDefaultModel(mk("anthropic/claude-opus-4-8", "anthropic/claude-sonnet-4-6", "anthropic/claude-opus-5"));
    expect(got?.value).toBe("anthropic/claude-opus-5");
  });
  it("P-MODEL.13: Opus 5.6 and Sonnet 5.6 are the new defaults of their lines, on every route spelling", () => {
    const all = ["anthropic/claude-opus-5", "anthropic/claude-opus-5-5", "anthropic/claude-opus-5-6", "anthropic/claude-sonnet-5-5",
                 "anthropic/claude-sonnet-5-6", "anthropic/claude-haiku-5-5", "anthropic/claude-fable-5-2", "openai-codex/gpt-6.3-astra"];
    expect(preferredDefaultModel(mk(...all))?.value).toBe("anthropic/claude-opus-5-6");
    expect(preferredDefaultModel(mk("openrouter/anthropic/claude-opus-5.5", "openrouter/anthropic/claude-opus-5.6"))?.value).toBe("openrouter/anthropic/claude-opus-5.6");
    expect(preferredDefaultModel(mk("anthropic/claude-sonnet-5-5", "anthropic/claude-sonnet-5-6", "anthropic/claude-haiku-5-5"))?.value).toBe("anthropic/claude-sonnet-5-6");
    // Sonnet stays the balanced tier: a newer Sonnet never outranks an older Opus.
    expect(preferredDefaultModel(mk("anthropic/claude-sonnet-5-6", "anthropic/claude-opus-5-5"))?.value).toBe("anthropic/claude-opus-5-5");
  });
  it("P-MODEL.13: the next Claude release becomes its line's default with no code change, and only within its line", () => {
    expect(preferredDefaultModel(mk("anthropic/claude-opus-5-6", "anthropic/claude-opus-5-7"))?.value).toBe("anthropic/claude-opus-5-7");
    expect(preferredDefaultModel(mk("anthropic/claude-opus-5-6", "anthropic/claude-opus-6"))?.value).toBe("anthropic/claude-opus-6");
    expect(preferredDefaultModel(mk("anthropic/claude-sonnet-5-6", "anthropic/claude-sonnet-5-7"))?.value).toBe("anthropic/claude-sonnet-5-7");
    // A new Sonnet does not jump over GPT-6 Astra, and a new GPT does not jump over the Opus line.
    expect(preferredDefaultModel(mk("anthropic/claude-sonnet-5-7", "openai-codex/gpt-6.3-astra"))?.value).toBe("openai-codex/gpt-6.3-astra");
    expect(preferredDefaultModel(mk("anthropic/claude-opus-5-6", "openai-codex/gpt-7-astra"))?.value).toBe("anthropic/claude-opus-5-6");
    // Opus 4.x is not part of the line entry, so it still sits below GPT-6.
    expect(preferredDefaultModel(mk("anthropic/claude-opus-4-8", "openai-codex/gpt-6-astra"))?.value).toBe("openai-codex/gpt-6-astra");
    // Variants and snapshots of a future release never match the line entry.
    for (const v of ["claude-opus-5-7-mini", "claude-opus-5-7-fast", "claude-opus-5-7-1m", "claude-opus-5-7-20270301", "claude-sonnet-5-7-lite"]) {
      expect(DEFAULT_MODEL_PREFERENCE.some((p) => p.test(v))).toBe(false);
    }
  });
  it("Opus 5.5 outranks Opus 5 when both are offered: the newest release of the line wins its entry", () => {
    expect(preferredDefaultModel(mk("anthropic/claude-opus-5", "anthropic/claude-opus-5-5"))?.value).toBe("anthropic/claude-opus-5-5");
    expect(preferredDefaultModel(mk("anthropic/claude-opus-5"))?.value).toBe("anthropic/claude-opus-5"); // no 5.5 offered -> Opus 5 still hits its own entry
  });
  it("Sonnet 5.5 (P-MODEL.6) outranks Sonnet 5 on every route spelling, and never outranks Opus 5.5", () => {
    for (const s55 of ["anthropic/claude-sonnet-5-5", "amazon-bedrock/global.anthropic.claude-sonnet-5-5",
                       "google-vertex/claude-sonnet-5-5@default", "openrouter/anthropic/claude-sonnet-5.5"]) {
      expect(preferredDefaultModel(mk("anthropic/claude-sonnet-5", s55))?.value).toBe(s55);
    }
    expect(preferredDefaultModel(mk("anthropic/claude-sonnet-5"))?.value).toBe("anthropic/claude-sonnet-5"); // the 5 entry still hits alone
    expect(preferredDefaultModel(mk("anthropic/claude-sonnet-5-5", "anthropic/claude-opus-5-5"))?.value).toBe("anthropic/claude-opus-5-5");
    // Same tier, so the version tiebreak decides wherever level ranking applies: 5-5 parses as [5,5] > [5].
    expect(capabilityTier("anthropic/claude-sonnet-5-5")).toBe(capabilityTier("anthropic/claude-sonnet-5"));
    expect(cmpModelsByLevel("anthropic/claude-sonnet-5-5", "anthropic/claude-sonnet-5")).toBeLessThan(0);
  });
  it("a bigger version digit does not win across families: Opus 5 beats gpt-6-astra by LIST ORDER", () => {
    expect(preferredDefaultModel(mk("openai-codex/gpt-6-astra", "anthropic/claude-opus-5"))?.value).toBe("anthropic/claude-opus-5");
    expect(preferredDefaultModel(mk("anthropic/claude-opus-5", "openai-codex/gpt-6-astra"))?.value).toBe("anthropic/claude-opus-5"); // input order is irrelevant
  });
  it("returns gpt-6-astra when no Claude is offered", () => {
    const got = preferredDefaultModel(mk("openai-codex/gpt-6-astra", "openai-codex/gpt-5.5", "google-antigravity/gemini-3.1-pro"));
    expect(got?.value).toBe("openai-codex/gpt-6-astra");
  });
  it("GPT-6.3 Astra (P-MODEL.12) is the GPT default over every older Astra when Codex lists it", () => {
    const got = preferredDefaultModel(mk("openai-codex/gpt-6-astra", "openai-codex/gpt-6.3-astra", "openai-codex/gpt-6.2-astra", "openai-codex/gpt-6.1-sol"));
    expect(got?.value).toBe("openai-codex/gpt-6.3-astra");
  });
  it("GPT-6 tiers rank Astra, then Sol, then Luna: a provider without Astra defaults to Sol, never the fast tier", () => {
    expect(preferredDefaultModel(mk("openai/gpt-6-luna", "openai/gpt-6-sol", "openai/gpt-6-astra"))?.value).toBe("openai/gpt-6-astra");
    expect(preferredDefaultModel(mk("openai/gpt-6-luna", "openai/gpt-6-sol"))?.value).toBe("openai/gpt-6-sol");
    expect(preferredDefaultModel(mk("openai/gpt-6-sol", "openai/gpt-6-luna"))?.value).toBe("openai/gpt-6-sol"); // input order is irrelevant
    expect(preferredDefaultModel(mk("openai/gpt-6-luna", "openai-codex/gpt-5.5"))?.value).toBe("openai/gpt-6-luna"); // Luna still beats the prior generation
  });
  it("respects the accept predicate (an unconfigured provider is invisible)", () => {
    const got = preferredDefaultModel(mk("anthropic/claude-opus-5", "openai-codex/gpt-6-astra"), (v) => v.startsWith("openai-codex/"));
    expect(got?.value).toBe("openai-codex/gpt-6-astra");
  });
  it("skips deprecated, China-origin, RAG and auxiliary entries", () => {
    const got = preferredDefaultModel(mk(
      "openai-codex/gpt-5.1-codex-max", "deepseek/deepseek-v3", "asksage-query/rag",
      "openai-codex/codex-auto-review", "anthropic/claude-fable-5"));
    expect(got?.value).toBe("anthropic/claude-fable-5");
  });
  it("prefers the direct route over a gov copy of the SAME curated entry", () => {
    const got = preferredDefaultModel(mk("asksage-anthropic/google-claude-fable-5", "anthropic/claude-fable-5"));
    expect(got?.value).toBe("anthropic/claude-fable-5");
  });
  it("falls back to the highest-LEVEL survivor when nothing curated is on offer", () => {
    expect(preferredDefaultModel(mk("myserver/llama-3.3-70b", "myserver/llama-3.3-8b"))?.value).toBe("myserver/llama-3.3-70b");
  });
  it("returns null on an empty list and when every option is filtered out", () => {
    expect(preferredDefaultModel([])).toBeNull();
    expect(preferredDefaultModel(mk("deepseek/deepseek-v3", "asksage-query/rag"))).toBeNull();
    expect(preferredDefaultModel(mk("stepfun/step-5-preview", "openrouter/stepfun/step-3.7-flash"))).toBeNull(); // P-MODEL.6: StepFun is China-gated
  });
  it("no curated entry can ever select a small/fast model except the exact Gemini 3.8 Flash id", () => {
    for (const pat of DEFAULT_MODEL_PREFERENCE) {
      for (const small of ["claude-opus-5-mini", "claude-opus-5-5-mini", "gpt-6-mini", "gpt-6-nano", "gpt-5.6-mini", "gemini-3.1-pro-lite", "claude-fable-5-lite",
                           "gemini-3.8-flash-lite", "gemini-3.8-flash-tts", "gemini-3.8-flash-lite-tts", "gemini-3.7-flash", "gemini-3.1-flash-lite",
                           "gemini-4-hydrogen", "gemini-4-neon-lite", "gemini-4-neon-tts"]) {
        expect(pat.test(small)).toBe(false);
      }
    }
    expect(preferredDefaultModel(mk("openai-codex/gpt-6-mini", "openai-codex/gpt-6-astra"))?.value).toBe("openai-codex/gpt-6-astra");
  });
});

describe("P-MODEL.10 - Fable 5.2 / Mythos 5.2 (omp 18.18.6)", () => {
  const mk = (...values: string[]): ModelOption[] => values.map((value) => ({ value, name: value }));
  const F52 = "anthropic/claude-fable-5-2", M52 = "anthropic/claude-mythos-5-2";

  it("are Claude-family, flagship-tier, API-credit billed and never deprecated", () => {
    for (const v of [F52, M52, "openrouter/anthropic/claude-fable-5.2"]) {
      expect(familyOf(v).id).toBe("claude");
      expect(capabilityTier(v)).toBe(2);
      expect(isApiOnlyModel(v)).toBe(true);
      expect(isDeprecatedModel(v)).toBe(false);
    }
  });
  it("rank above 5.1 and 5 within their families (the version tiebreak at the same tier)", () => {
    expect(cmpModelsByLevel(F52, "anthropic/claude-fable-5-1")).toBeLessThan(0);
    expect(cmpModelsByLevel(F52, "anthropic/claude-fable-5")).toBeLessThan(0);
    expect(cmpModelsByLevel(M52, "anthropic/claude-mythos-5-1")).toBeLessThan(0);
    expect(topModel(mk("anthropic/claude-fable-5", "anthropic/claude-fable-5-1", F52))?.value).toBe(F52);
  });
  it("Fable 5.2 replaces 5.1 in the curated default; it still sits below Opus 5.5 / Opus 5 and GPT-6", () => {
    expect(preferredDefaultModel(mk("anthropic/claude-fable-5", "anthropic/claude-fable-5-1", F52))?.value).toBe(F52);
    expect(preferredDefaultModel(mk(F52, "anthropic/claude-opus-5-5"))?.value).toBe("anthropic/claude-opus-5-5");
    expect(preferredDefaultModel(mk(F52, "openai-codex/gpt-6-astra"))?.value).toBe("openai-codex/gpt-6-astra");
    // P-MODEL.13: the Fable / Mythos entry names the line, so a future release outranks 5.2 with no edit.
    expect(preferredDefaultModel(mk(F52, "anthropic/claude-fable-5-3"))?.value).toBe("anthropic/claude-fable-5-3");
  });
  it("Mythos 5.2 is never synthesized: it is picked only when the account's model list carries it", () => {
    // Without Mythos in the reported list, the Fable 5.2 entry wins and nothing names Mythos.
    expect(preferredDefaultModel(mk(F52, "anthropic/claude-haiku-4-5"))?.value).toBe(F52);
    // A verified org whose list carries ONLY Mythos 5.2 (no Fable 5.2) defaults to it.
    expect(preferredDefaultModel(mk(M52, "anthropic/claude-fable-5-1"))?.value).toBe(M52);
  });
});

describe("P-MODEL.8 - Gemini 4 Argon is the flagship, Gemini 4 Neon the Gemini default, 3.8 Flash the fallback", () => {
  const mk = (...values: string[]): ModelOption[] => values.map((value) => ({ value, name: value }));
  // The Google API-key catalog as omp discovers it from GET /v1beta/models (2026-10-14), chat routes only.
  const GOOGLE = mk("google/gemini-2.5-pro", "google/gemini-3.1-pro-preview", "google/gemini-3.5-flash",
    "google/gemini-3.7-flash", "google/gemini-3.8-flash", "google/gemini-3.8-flash-lite-tts", "google/gemini-4-argon");

  it("Argon ranks as a flagship and leads the Gemini group, above 3.1 Pro", () => {
    expect(capabilityTier("google/gemini-4-argon")).toBe(2);
    expect(capabilityTier("google/gemini-4-argon-lite")).toBe(0); // the small-model test still runs first
    expect(capabilityTier("google/gemini-3.8-flash")).toBe(0);
    expect(sortGovFirstByLevel(GOOGLE)[0]!.value).toBe("google/gemini-4-argon");
    expect(topModel(GOOGLE)?.value).toBe("google/gemini-4-argon");
  });
  it("a Google install without Gemini 4 Neon falls back to 3.8 Flash, never the expensive Argon or a Pro", () => {
    expect(preferredDefaultModel(GOOGLE)?.value).toBe("google/gemini-3.8-flash");
    expect(preferredDefaultModel(mk("google/gemini-3-8-flash", "google/gemini-4-argon"))?.value).toBe("google/gemini-3-8-flash");
  });
  it("Gemini 4 tiers: Neon is a flagship, Carbon balanced, Hydrogen the fast tier", () => {
    expect(capabilityTier("google/gemini-4-neon")).toBe(2);
    expect(capabilityTier("gemini-4-neon")).toBe(2);
    expect(capabilityTier("google/gemini-4-carbon")).toBe(1);
    expect(capabilityTier("google/gemini-4-hydrogen")).toBe(0);
    expect(capabilityTier("openrouter/google/gemini-4-hydrogen")).toBe(0);
    for (const v of ["google/gemini-4-neon", "google/gemini-4-carbon", "google/gemini-4-hydrogen"]) expect(familyOf(v).id).toBe("gemini");
  });
  it("Gemini 4 Neon is the Google default on every route spelling, ahead of the 3.8 Flash fallback", () => {
    const GOOGLE4 = mk("google/gemini-4-hydrogen", "google/gemini-4-carbon", "google/gemini-4-argon", "google/gemini-4-neon");
    expect(preferredDefaultModel(GOOGLE4)?.value).toBe("google/gemini-4-neon");   // a Gemini-4-only key set
    expect(preferredDefaultModel([...GOOGLE, ...GOOGLE4])?.value).toBe("google/gemini-4-neon"); // Neon beats 3.8 Flash
    for (const neon of ["gemini-4-neon", "google-vertex/gemini-4-neon", "openrouter/google/gemini-4-neon", "github-copilot/gemini-4-neon"]) {
      expect(preferredDefaultModel(mk("google/gemini-3.8-flash", neon))?.value).toBe(neon);
    }
    // Argon stays the topModel (alphabetical tiebreak at the same tier), but is never the default.
    expect(topModel(GOOGLE4)?.value).toBe("google/gemini-4-argon");
    expect(sortGovFirstByLevel(GOOGLE4).map((m) => m.value)).toEqual(
      ["google/gemini-4-argon", "google/gemini-4-neon", "google/gemini-4-carbon", "google/gemini-4-hydrogen"]);
  });
  it("without Neon, Gemini 4 Carbon and Hydrogen never pre-empt 3.8 Flash; alone they rank Carbon over Hydrogen", () => {
    expect(preferredDefaultModel(mk("google/gemini-4-carbon", "google/gemini-4-hydrogen", "google/gemini-3.8-flash"))?.value).toBe("google/gemini-3.8-flash");
    expect(preferredDefaultModel(mk("google/gemini-4-hydrogen", "google/gemini-4-carbon"))?.value).toBe("google/gemini-4-carbon");
  });
  it("without 3.8 Flash the Gemini pick falls to 3.1 Pro, not an older Flash", () => {
    expect(preferredDefaultModel(mk("google/gemini-3.7-flash", "google/gemini-3.1-pro-preview"))?.value).toBe("google/gemini-3.1-pro-preview");
  });
  it("a curated Claude or GPT flagship still outranks the Gemini default", () => {
    expect(preferredDefaultModel([...GOOGLE, ...mk("anthropic/claude-opus-5-5")])?.value).toBe("anthropic/claude-opus-5-5");
    expect(preferredDefaultModel([...GOOGLE, ...mk("openai-codex/gpt-6-sol")])?.value).toBe("openai-codex/gpt-6-sol");
    expect(preferredDefaultModel([...GOOGLE, ...mk("google/gemini-4-neon", "anthropic/claude-opus-5-5")])?.value).toBe("anthropic/claude-opus-5-5");
  });
});

// P-LOCALPICK.1 (ADR-0371): local providers pin to the top and explain their pending models.
// The incident: a user Discovered `glm-5.3-flash` on a DGX Spark Local Provider; the picker showed
// nothing (the model loads at the next restart, and the only explanation was a Settings banner), and
// even after a restart the id matches no family regex, so it would sink to "Other models" last.
describe("local provider picker helpers", () => {
  const DGX: LocalProviderRef = { ompProvider: "dgx-spark", enabled: true, models: [{ id: "glm-5.3-flash" }] };
  const OFF: LocalProviderRef = { ompProvider: "old-box", enabled: false, models: [{ id: "llama-3.3-70b" }] };
  const list: ModelOption[] = [
    { value: "anthropic/claude-fable-5", name: "Claude Fable 5" },
    { value: "dgx-spark/glm-5.3-flash", name: "GLM-5.3-Flash" },
    { value: "zai/glm-5", name: "GLM-5" },
  ];

  it("providerPrefixOf reads the prefix and never invents one for a bare id", () => {
    expect(providerPrefixOf("dgx-spark/glm-5.3-flash")).toBe("dgx-spark");
    expect(providerPrefixOf("glm-5.3-flash")).toBe("");
  });

  it("localPrefixSet holds ENABLED providers only, so a disabled box cannot pin models", () => {
    const s = localPrefixSet([DGX, OFF]);
    expect(s.has("dgx-spark")).toBe(true);
    expect(s.has("old-box")).toBe(false);
  });

  it("splitLocalModels pins the DGX model and leaves the CLOUD glm in the general list", () => {
    // The cloud GLM shares the model family but not the hardware; only the self-hosted one pins.
    const { local, rest } = splitLocalModels(list, localPrefixSet([DGX]));
    expect(local.map((m) => m.value)).toEqual(["dgx-spark/glm-5.3-flash"]);
    expect(rest.map((m) => m.value)).toEqual(["anthropic/claude-fable-5", "zai/glm-5"]);
  });

  it("pendingLocalModels names EXACTLY the declared models omp has not reported", () => {
    // omp reported nothing local yet (pre-restart): the declared model is pending.
    const before = pendingLocalModels([DGX], [{ value: "anthropic/claude-fable-5", name: "x" }]);
    expect(before.map((p) => p.value)).toEqual(["dgx-spark/glm-5.3-flash"]);
    // After the restart omp reports it: pending must be EMPTY, or the note would nag forever.
    expect(pendingLocalModels([DGX], list)).toEqual([]);
    // A disabled provider never nags.
    expect(pendingLocalModels([OFF], [])).toEqual([]);
  });

  it("the china gate reasoning holds: the self-hosted GLM matches isChinaModel by NAME", () => {
    // This is WHY curatedModels needs the local bypass: the id alone cannot tell a LAN deployment
    // from a Beijing cloud, so provider zone (a configured Local Provider) is the deciding signal.
    expect(isChinaModel("dgx-spark/glm-5.3-flash")).toBe(true);
    expect(isChinaModel("zai/glm-5")).toBe(true);
  });
});

// ── P-MODEL.5 (ADR-0392): xAI Grok is its own family ──
describe("Grok family", () => {
  it("groups Grok 4.7 (any provider prefix) under xAI Grok, not Other", () => {
    for (const v of ["xai-oauth/grok-4.7", "xai/grok-4.7", "github-copilot/grok-4.7", "xai/grok-4.20-0309-non-reasoning"]) expect(familyOf(v).id).toBe("grok");
    const g = groupByFamily([{ value: "xai/grok-4.7", name: "Grok 4.7" }, { value: "dgx/glm-5", name: "GLM" }]);
    expect(g.map((x) => x.fam.id)).toEqual(["grok", "other"]);
  });
  it("a failing Grok falls back to another Grok, and a failing Claude never to a Grok as 'same family'", () => {
    const opts = [{ value: "xai/grok-4.7", name: "Grok 4.7" }, { value: "xai/grok-4.20-0309-non-reasoning", name: "Grok 4.20" }, { value: "anthropic/claude-opus-5-5", name: "Opus 5.5" }];
    expect(recommendFallbacks("xai/grok-4.7", opts).sameFamily?.value).toBe("xai/grok-4.20-0309-non-reasoning");
    expect(recommendFallbacks("anthropic/claude-opus-5-5", opts).sameFamily).toBeNull();
  });
});

// A stray ~/.aws profile makes omp list the whole Bedrock catalog; LUCID shows it only once Bedrock is
// configured in the hub (field report: six regional "Claude Opus 5.5" rows that all failed on send).
describe("isUnconfiguredAmbientModel (Bedrock behind the hub's configured state)", () => {
  it("hides amazon-bedrock and bedrock-mantle models until the amazon-bedrock provider is configured", () => {
    const none = new Set<string>(["anthropic"]);
    expect(isUnconfiguredAmbientModel("amazon-bedrock/global.anthropic.claude-opus-5-5", none)).toBe(true);
    expect(isUnconfiguredAmbientModel("bedrock-mantle/anthropic.claude-opus-5-5", none)).toBe(true);
    expect(isUnconfiguredAmbientModel("amazon-bedrock/global.anthropic.claude-opus-5-5", new Set(["amazon-bedrock"]))).toBe(false);
  });
  it("never touches other providers, bare ids, or gov routes", () => {
    const none = new Set<string>();
    for (const v of ["anthropic/claude-opus-5-5", "claude-opus-5-5", "aws-bedrock-claude-45-sonnet-gov", "dgx-spark/glm-5.3-flash"]) {
      expect(isUnconfiguredAmbientModel(v, none)).toBe(false);
    }
  });
});

// P-MODEL.6: omp 18.4's keyless `apple` provider is Apple Foundation Models on the Mac. Operator decision:
// listed on macOS builds only, never on Windows or Linux, in its own group rather than "Other models".
describe("providerAllowedOnPlatform + the Apple on-device family", () => {
  it("lists apple on darwin only: never on win32 or linux, and not while the engine platform is unknown", () => {
    expect(providerAllowedOnPlatform("apple", "darwin")).toBe(true);
    for (const p of ["win32", "linux", null]) expect(providerAllowedOnPlatform("apple", p)).toBe(false);
  });
  it("leaves every other provider alone on every platform (incl. a prototype-named id)", () => {
    for (const prov of ["anthropic", "stepfun", "dgx-spark", "", "constructor"]) {
      for (const p of ["darwin", "win32", "linux", null]) expect(providerAllowedOnPlatform(prov, p)).toBe(true);
    }
  });
  it("groups apple/on-device under Apple on-device, anchored on the provider prefix", () => {
    expect(familyOf("apple/on-device").id).toBe("apple");
    expect(familyOf("apple/on-device").label).toBe("Apple on-device");
    expect(familyOf("pineapple/on-device").id).toBe("other");
    expect(isChinaModel("apple/on-device")).toBe(false);
  });
});

describe("isUnconfiguredAmbientModel - google-vertex rides the same gate", () => {
  it("hides google-vertex models until the google-vertex descriptor holds a key", () => {
    expect(isUnconfiguredAmbientModel("google-vertex/gemini-3.1-pro", new Set(["google"]))).toBe(true);
    expect(isUnconfiguredAmbientModel("google-vertex/gemini-3.1-pro", new Set(["google-vertex"]))).toBe(false);
    expect(isUnconfiguredAmbientModel("google-gemini-cli/gemini-3.1-pro", new Set())).toBe(false);
  });
});

describe("orderByUsage - used first (most recent to least), rest, special-case routes last", () => {
  const mk = (value: string, name = value): ModelOption => ({ value, name });
  const curated = [
    mk("anthropic/claude-opus-5-5", "Claude Opus 5.5"),
    mk("amazon-bedrock/eu.anthropic.claude-opus-5-5", "Claude Opus 5.5 (EU)"),
    mk("anthropic/claude-sonnet-5", "Claude Sonnet 5"),
    mk("anthropic/claude-haiku-4-5", "Claude Haiku 4.5"),
    mk("xai/grok-4.20-0309-non-reasoning", "Grok 4.20 non-reasoning"),
    mk("anthropic/claude-fable-5-1", "Claude Fable 5.1"),
  ];
  it("ranks by last use, then by session count, keeps the curated order for unused, and sinks variants", () => {
    const usage = usageFromSessions([
      { model: "anthropic/claude-haiku-4-5", updatedAt: 100 },
      { model: "anthropic/claude-sonnet-5", updatedAt: 300 },
      { model: "anthropic/claude-sonnet-5", updatedAt: 200 },
      { model: "claude-fable-5-1", updatedAt: 300 }, // an older row records the bare id
      { model: "amazon-bedrock/eu.anthropic.claude-opus-5-5", updatedAt: 900 }, // used, still a variant
      { model: "-", updatedAt: 999 },
    ]);
    expect(orderByUsage(curated, usage).map((m) => m.value)).toEqual([
      "anthropic/claude-sonnet-5",     // last used 300, 2 sessions
      "anthropic/claude-fable-5-1",    // last used 300, 1 session (bare-id row matched)
      "anthropic/claude-haiku-4-5",    // last used 100
      "anthropic/claude-opus-5-5",     // never used: curated order
      "amazon-bedrock/eu.anthropic.claude-opus-5-5", // special: bottom even though used
      "xai/grok-4.20-0309-non-reasoning",
    ]);
  });
  it("with no history the curated order stands, variants still last", () => {
    expect(orderByUsage(curated, new Map()).map((m) => m.value)).toEqual([
      "anthropic/claude-opus-5-5", "anthropic/claude-sonnet-5", "anthropic/claude-haiku-4-5", "anthropic/claude-fable-5-1",
      "amazon-bedrock/eu.anthropic.claude-opus-5-5", "xai/grok-4.20-0309-non-reasoning",
    ]);
  });
  it("isSpecialVariantModel: geo prefixes and region tags, not ordinary ids", () => {
    for (const v of ["amazon-bedrock/us-gov.anthropic.claude-opus-5-5", "amazon-bedrock/global.anthropic.claude-opus-5-5"]) expect(isSpecialVariantModel(mk(v))).toBe(true);
    expect(isSpecialVariantModel(mk("x/y", "Claude Opus 5.5 (GovCloud)"))).toBe(true);
    for (const v of ["anthropic/claude-opus-5-5", "openai-codex/gpt-5.2", "dgx-spark/glm-5.3-flash", "google-gemini-cli/gemini-3.1-pro"]) expect(isSpecialVariantModel(mk(v))).toBe(false);
  });
});
