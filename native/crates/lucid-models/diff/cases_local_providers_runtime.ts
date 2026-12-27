// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/local_providers_runtime.ts. materialize runs against a private temp models.yml
// named by LUCID_OMP_MODELS_YAML; the temp path never reaches the fixture.
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { toOmpRuntimeOverlay, type LocalProviderDef } from "../../../../desktop/local_providers.ts";
import { localProviderEgressEntry, materializeLocalProviders, mergeModelsYaml } from "../../../../desktop/local_providers_runtime.ts";

const def = (over: Partial<LocalProviderDef> = {}): LocalProviderDef => ({
  id: "dgx1", name: "DGX Vienna", ompProvider: "dgx-vienna", baseUrl: "https://10.20.30.40:8000/v1",
  api: "openai-completions", authKind: "bearer", vaultRef: "cred_dgx", zone: "internal",
  models: [{ id: "llama-3.1-70b", name: "Llama 3.1 70B" }], enabled: true, createdAt: 1, updatedAt: 1, ...over,
});
const full = def({
  id: "gw", name: "Gateway é🦀", ompProvider: "gw", baseUrl: " http://ai.internal.example/v1 ", authKind: "apikey", headerName: "x-api-key", vaultRef: "cred_gw", zone: "external",
  models: [{ id: "m", contextWindow: 65536, maxTokens: 1, reasoning: true, vision: true, supportsTools: false, compat: { thinkingFormat: "qwen", reasoningContentField: "reasoning", supportsReasoningEffort: false } }],
});
const open = def({ id: "o", ompProvider: "open-box", baseUrl: "http://localhost:11434/v1", authKind: "none", vaultRef: undefined });
const off = def({ id: "off", ompProvider: "off", enabled: false });
const basic = def({ id: "b", ompProvider: "basic-box", authKind: "basic" });
const badUrl = def({ id: "u", ompProvider: "bad-url", baseUrl: "ftp://x" });

const DEFS: LocalProviderDef[][] = [[], [def()], [full], [open], [off, basic, badUrl], [full, open, def(), def({ id: "dgx2" })]];
const EXISTING = [
  "", "  \n", "\ufeff{}", "{}", "[]", "null", "1", '"s"', "not json", "providers:\n  a: {}",
  '{"providers":null}', '{"providers":5}', '{"providers":{}}', '{"other":{"z":1,"a":[1,2,{}]},"providers":{"mine":{"baseUrl":"x","models":[]},"dgx-vienna":{"old":true},"gone":{}},"tail":"é"}',
  '{"b":2,"a":1}', '{"providers":{"mine":{}},"providers":{"other":{}}}',
];
const MANAGED = [[], ["dgx-vienna", "gone", "missing"]];
const SECRETS: Record<string, string>[] = [{}, { cred_dgx: "sk-dgx", cred_gw: "sk-gw" }, { cred_dgx: "" }];

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  const dir = mkdtempSync(join(tmpdir(), "lucid-diff-lpr-"));
  const before = process.env.LUCID_OMP_MODELS_YAML;
  try {
    let n = 0;
    const materialize = (c: { defs: LocalProviderDef[]; secrets: Record<string, string>; existing: string; managed: string | null }) => {
      const sub = mkdtempSync(join(dir, `${n++}-`));
      const file = join(sub, "models.yml");
      const sidecar = join(sub, ".lucid-local-managed.json");
      process.env.LUCID_OMP_MODELS_YAML = file;
      if (c.existing) writeFileSync(file, c.existing);
      if (c.managed !== null) writeFileSync(sidecar, c.managed);
      const r = materializeLocalProviders({ defs: c.defs, readSecret: (ref) => c.secrets[ref] ?? null });
      const read = (p: string): string | null => { try { return readFileSync(p, "utf8"); } catch { return null; } };
      return { childEnv: r.childEnv, included: r.included, skipped: r.skipped, wrote: r.wrote, file: read(file), managed: read(sidecar) };
    };
    const materialized = [
      ...DEFS.flatMap((defs) => SECRETS.map((secrets) => ({ defs, secrets, existing: "", managed: null as string | null }))),
      ...["not json", "[1]", '{"providers":{"mine":{},"old":{}}}'].map((existing) => ({ defs: [open], secrets: {}, existing, managed: '["old",5]' })),
      { defs: [] as LocalProviderDef[], secrets: {}, existing: '{"providers":{"old":{},"mine":{}}}', managed: '["old"]' },
      { defs: [open], secrets: {}, existing: "", managed: "not json" },
      { defs: [open], secrets: {}, existing: "", managed: '{"a":1}' },
    ];
    return {
      merge_models_yaml: EXISTING.flatMap((existing) => DEFS.flatMap((defs) => MANAGED.map((managed) => {
        const refs = ["cred_dgx", "cred_gw"];
        const r = mergeModelsYaml(existing, toOmpRuntimeOverlay(defs, new Set(refs)).overlay, managed);
        return { in: { existing, defs, refs, managed }, out: r.ok ? { content: r.content, managedIds: r.managedIds, preserved: r.preserved } : { reason: r.reason } };
      }))),
      materialize: materialized.map((c) => ({ in: c, out: materialize(c) })),
      egress_entry: [def(), full, open, off, basic, badUrl, def({ vaultRef: "" }), def({ vaultRef: undefined })].map((d) => ({ in: d, out: localProviderEgressEntry(d, 1_700_000_000_000) })),
    };
  } finally {
    if (before === undefined) delete process.env.LUCID_OMP_MODELS_YAML;
    else process.env.LUCID_OMP_MODELS_YAML = before;
    rmSync(dir, { recursive: true, force: true });
  }
}
