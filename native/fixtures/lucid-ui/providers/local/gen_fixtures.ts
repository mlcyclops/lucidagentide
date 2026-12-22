// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden fixtures for the Rust port of desktop/renderer/local_providers_ui.ts and local_presets.ts.
// Run from the repo root: bun native/fixtures/lucid-ui/providers/local/gen_fixtures.ts
// Writes local.json (inputs + the TS outputs) next to this file. Private builders (modelSummary,
// endpointModelSummary, endpointKeyText) are read back out of the exported HTML builders.

import {
  contextFieldValue, draftFromForm, endpointConfirmHtml, localProvidersCardBody, modelEndpointsHtml,
  modelsFieldValue, parseContextWindowField, providerStatus, providerWithDiscovered, resultWindowControlHtml,
  resultWindowSummary, type ResultWindowControlView,
} from "../../../../../desktop/renderer/local_providers_ui.ts";
import { enrichModelFromCatalog, localPresetChipsHtml, normalizeModelId, presetForServedId } from "../../../../../desktop/renderer/local_presets.ts";
import type { LocalModelDef, LocalProviderDef } from "../../../../../desktop/local_providers.ts";
import type { ModelEndpointListing, ModelEndpointReview } from "../../../../../desktop/model_endpoints.ts";

const dir = import.meta.dir;
const NOW = 1_700_000_000_000;
const unesc = (s: string): string => s.replace(/&quot;/g, "\"").replace(/&#39;/g, "'").replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");
const all = (re: RegExp, s: string): string[] => [...s.matchAll(re)].map((m) => unesc(m[1]!));

const ids = ["glm-5.3-flash", "zai-org/GLM-5.3-Flash-FP8", "qwen3-coder:30b", "Qwen3-Coder-30B-A3B-Instruct", "meta-llama/Llama-3.3-70B", "llama3.1:8b", "qwen", "gemma-4:q4_k_m", "gpt-oss-120b-mlx-4bit", "amazon/ergo-1.0", "", "DeepSeek-V3.2-latest", "laguna_2.1_poolside-awq"];

const prov = (over: Partial<LocalProviderDef>): LocalProviderDef => ({
  id: "lp_box_1", name: "Box", ompProvider: "box", baseUrl: "http://10.0.0.5:8000/v1", api: "openai-completions", authKind: "none",
  zone: "internal", models: [{ id: "llama3.1:8b" }], enabled: true, createdAt: 1, updatedAt: 1, ...over,
});
const providers: LocalProviderDef[] = [
  prov({}),
  prov({ id: "lp_dgx_2", name: "DGX Spark with a rather long name that ellipsizes", authKind: "bearer", vaultRef: "lpkey_lp_dgx_2", models: [{ id: "glm-5.3-flash", contextWindow: 524288 }, { id: "a" }, { id: "b", contextWindow: 9000 }, { id: "c" }], enclave: true }),
  prov({ id: "lp_ext_3", name: "Ext", authKind: "apikey", vaultRef: "missing_ref", zone: "external", models: [] }),
  prov({ id: "lp_one_4", name: "One", authKind: "bearer", models: [{ id: "x<y", contextWindow: 8192 }, { id: "z" }] }),
];
const vaultRefs = new Set(["lpkey_lp_dgx_2"]);
const body = localProvidersCardBody(providers, vaultRefs, true);
const subs = all(/class="lp-sub">([^<]*)<\/div>/g, body);

const forms = [
  { name: "Box", baseUrl: "http://localhost:11434/v1", auth: "none", models: "llama3.1:8b, gemma3:12b" },
  { name: "  Gateway  ", baseUrl: " https://gw.lan/v1 ", auth: "bearer", models: "zai-org/GLM-5.3-Flash-FP8\nqwen3-coder:30b,,", contextWindow: "131,072" },
  { name: "OpenAI", baseUrl: "http://x/v1", auth: "none", models: "m" },
  { name: "AskSage Box", baseUrl: "http://x/v1", auth: "none", models: "m" },
  { name: "", baseUrl: "localhost:11434", auth: "weird", models: "" },
  { name: "Ctx", baseUrl: "http://x/v1", auth: "apikey", models: "m", contextWindow: "8" },
  { name: "Dup", baseUrl: "ftp://x/v1", auth: "none", models: "a, a" },
  { name: "Encl", baseUrl: "http://x/v1", auth: "none", models: "m", external: true, enclave: true },
  { name: "Ok Encl", baseUrl: "HTTP://Box.Local:8000/v1", auth: "basic", models: "gemma-4", enclave: true, contextWindow: " 32 768 " },
  { name: "!!!", baseUrl: "http://", auth: "none", models: "m" },
];

const rwViews: ResultWindowControlView[] = [
  { setting: "auto", model: "glm-5.3-flash", contextTokens: 524288, window: { thresholdKb: 32 } as never },
  { setting: "auto", model: "claude", contextTokens: null, window: null },
  { setting: "auto", model: "", contextTokens: null, window: null },
  { setting: "omp", model: "m", contextTokens: 8192, window: null },
  { setting: 8, model: "m", contextTokens: 8192, window: { thresholdKb: 8 } as never },
  { setting: 12, model: "m", contextTokens: null, window: { thresholdKb: 12 } as never },
];

const review = (over: Partial<ModelEndpointReview>): ModelEndpointReview => ({ id: "dgx", origin: "http://10.0.0.9:8000", host: "10.0.0.9:8000", hostClass: "private", vaultRef: "", confirm: [], action: "add", ...over });
const cfg = (id: string, over: Record<string, unknown> = {}) => ({ kind: "lucid-model-endpoint", version: 1, id, label: `Endpoint ${id}`, engine: "vllm", baseUrl: `http://${id}.lan:8000/v1`, zone: "internal", auth: { kind: "none" }, models: [{ id: "m1", contextWindow: 131072 }], ...over });
const listing: ModelEndpointListing = {
  endpoints: [
    cfg("a"),
    cfg("b", { auth: { kind: "bearer", credentialName: "DGX_KEY" }, models: [{ id: "m1", contextWindow: 8192 }, { id: "m2", contextWindow: 131072 }, { id: "m3" }, { id: "m4" }] }),
    cfg("c", { auth: { kind: "apikey", credentialName: "LPKEY_STORED" }, models: [{ id: "m1" }] }),
    cfg("d"),
    cfg("e", { models: [] }),
  ] as never,
  rejects: [{ file: "bad.json", reason: "not JSON" }],
  overflow: 0,
  reviews: [
    review({ id: "a", host: "localhost:8000", hostClass: "loopback", action: "added", provider: { id: "lp_a", name: "Saved A" } }),
    review({ id: "b", host: "203.0.113.5", hostClass: "public", origin: "https://203.0.113.5", vaultRef: "DGX_KEY", confirm: ["the host is public", "DGX_KEY is already stored"] }),
    review({ id: "c", host: "169.254.1.1", hostClass: "link-local", action: "update", provider: { id: "lp_c", name: "Saved C" }, vaultRef: "LPKEY_STORED", confirm: ["rebind"] }),
    review({ id: "e" }),
  ],
};
const meVault = new Set(["LPKEY_STORED"]);
const meHtml = modelEndpointsHtml(listing, meVault);
const notes = all(/<div class="set-note">[^<]*<svg[\s\S]*?<\/svg>\s*([^<]*)<\/div>/g, meHtml);

const listings: ModelEndpointListing[] = [
  { endpoints: [], rejects: [], overflow: 0, reviews: [] },
  { endpoints: [], rejects: [{ file: "a.json", reason: "x" }, { file: "b.json", reason: "y" }], overflow: 1, reviews: [] },
  { endpoints: [], rejects: [], overflow: 3, reviews: [] },
];

const discovered: LocalModelDef[] = [{ id: "zai-org/GLM-5.3-Flash-FP8", contextWindow: 262144 }, { id: "new-model" }];

const out = {
  normalize: ids.map((input) => ({ input, output: normalizeModelId(input) })),
  presetFor: ids.map((input) => ({ input, output: presetForServedId(input)?.id ?? null })),
  enrich: [
    ...ids.map((id) => ({ id })),
    { id: "glm-5.3-flash", contextWindow: 4096, name: "  " },
    { id: "amazon/ergo-1.0", maxTokens: 10, name: "Mine" },
  ].map((input) => ({ input, output: enrichModelFromCatalog(input as LocalModelDef) })),
  ctxField: ["", "  ", "131,072", "8", "1024", "1023", "100000000", "100000001", "12.5", "-5", "1_000_000", "abc", "99999999999999999999"].map((input) => ({ input, output: parseContextWindowField(input) })),
  ctxValue: [[], [{ id: "a" }], [{ id: "a", contextWindow: 8192 }, { id: "b", contextWindow: 4096 }], [{ id: "a", contextWindow: 512 }, { id: "b", contextWindow: 8192 }], [{ id: "a", contextWindow: 0 }]].map((input) => ({ input, output: contextFieldValue(input as LocalModelDef[]) })),
  drafts: forms.map((input) => ({ input, output: draftFromForm(input, NOW) })),
  providers: providers.map((p, i) => ({ input: p, status: providerStatus(p, vaultRefs), sub: subs[i] })),
  vaultRefs: [...vaultRefs],
  windows: rwViews.map((input) => ({ input, summary: resultWindowSummary(input), options: all(/<option[^>]*>([^<]*)<\/option>/g, resultWindowControlHtml(input)), selected: all(/<option value="([^"]*)" selected>/g, resultWindowControlHtml(input)) })),
  endpoints: {
    listing, vaultRefs: [...meVault],
    names: all(/class="lp-name-tx" title="([^"]*)"/g, meHtml),
    hostTips: all(/class="lp-pill lp-host[^"]*" title="([^"]*)"/g, meHtml),
    subs: all(/class="lp-sub" title="([^"]*)"/g, meHtml),
    confirms: listing.reviews.map((r) => r.confirm.length ? all(/<div class="set-note">[\s\S]*?<\/svg>\s*([^<]*)<\/div>/g, endpointConfirmHtml(r))[0] : null),
    notes,
    skipped: listings.map((l) => all(/<div class="set-note">[\s\S]*?<\/svg>\s*([^<]*)<\/div>/g, modelEndpointsHtml(l, new Set())).slice(1)[0] ?? null),
    empty: modelEndpointsHtml(listings[0]!, new Set()),
  },
  chips: { labels: all(/data-lp-preset="[^"]*"[^>]*>([^<]*)<\/button>/g, localPresetChipsHtml()), tips: all(/data-tip="([^"]*)"/g, localPresetChipsHtml()) },
  discovered: {
    def: providers[1], input: discovered,
    output: providerWithDiscovered(providers[1]!, discovered, NOW),
    emptyUnchanged: providerWithDiscovered(providers[1]!, [], NOW).def === providers[1],
    field: modelsFieldValue(discovered),
  },
};
await Bun.write(`${dir}/local.json`, JSON.stringify(out, null, 1) + "\n");
console.log("wrote local.json");
