// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/model_endpoints.test.ts - the lucid-model-endpoint v1 reader (Private AI Platform handoff).

import { test, expect, describe } from "bun:test";
import { parseModelEndpointConfig, scanModelEndpointDir, type ModelEndpointIo } from "./model_endpoints.ts";

/** A document exactly as the platform's buildModelEndpointConfig serializes it (keyed vLLM head over SSH). */
function doc(over: Record<string, unknown> = {}): Record<string, unknown> {
  return {
    kind: "lucid-model-endpoint",
    version: 1,
    id: "alex-dgx",
    label: "Alex DGX",
    engine: "vllm",
    baseUrl: "http://10.20.30.40:8000/v1",
    zone: "internal",
    api: "openai-completions",
    auth: { kind: "bearer", credentialName: "ALEX_DGX_VLLM_KEY" },
    pool: { role: "head", head: "10.20.30.40", members: [], tensorParallelSize: 2 },
    models: [
      { id: "zai-org/GLM-5.3-Flash-FP8", name: "zai-org/GLM-5.3-Flash-FP8 (Alex DGX)", contextWindow: 524288, reasoning: true, supportsTools: true, compat: { thinkingFormat: "qwen-chat-template", reasoningContentField: "reasoning", supportsReasoningEffort: true } },
      { id: "milgis-phi4", name: "milgis-phi4 (Alex DGX)", supportsTools: true },
    ],
    limits: { maxConcurrentSequences: 64 },
    observed: { probedAt: 1_790_000_000_000, ttftP50Ms: 120, endpointsLive: 1 },
    transport: { kind: "ssh-forward", command: "ssh -N -L 8000:127.0.0.1:8000 operator@192.0.2.8" },
    exportedAt: 1_790_000_000_000,
    source: "dgx-loader 1.4.0",
    ...over,
  };
}

describe("parseModelEndpointConfig", () => {
  test("accepts the platform's document and keeps what a Local Provider needs", () => {
    const r = parseModelEndpointConfig(doc());
    if (!r.ok) throw new Error(r.reason);
    expect(r.config).toMatchObject({ id: "alex-dgx", label: "Alex DGX", engine: "vllm", baseUrl: "http://10.20.30.40:8000/v1", zone: "internal", auth: { kind: "bearer", credentialName: "ALEX_DGX_VLLM_KEY" }, source: "dgx-loader 1.4.0" });
    expect(r.config.models.map((m) => [m.id, m.contextWindow])).toEqual([["zai-org/GLM-5.3-Flash-FP8", 524288], ["milgis-phi4", undefined]]);
    expect(r.config.models[0]!.compat?.thinkingFormat).toBe("qwen-chat-template");
    expect(r.config.transport?.kind).toBe("ssh-forward");
  });

  test("an open endpoint, or a keyed kind without a vault name, reads as no auth", () => {
    const open = parseModelEndpointConfig(doc({ auth: { kind: "none" } }));
    const nameless = parseModelEndpointConfig(doc({ auth: { kind: "bearer" } }));
    expect(open.ok && open.config.auth).toEqual({ kind: "none" });
    expect(nameless.ok && nameless.config.auth).toEqual({ kind: "none" });
  });

  test("a secret anywhere in the file rejects it; the vault NAME is the only credential-shaped key allowed", () => {
    for (const bad of [
      doc({ auth: { kind: "bearer", credentialName: "ALEX_DGX_VLLM_KEY", token: "abc" } }),
      doc({ apiKey: "sk-live" }),
      doc({ models: [{ id: "m", secret: "x" }] }),
    ]) {
      const r = parseModelEndpointConfig(bad);
      expect(r.ok).toBe(false);
      expect(!r.ok && r.reason).toContain("credential-like");
    }
  });

  test("a key value where the vault name belongs is refused", () => {
    const r = parseModelEndpointConfig(doc({ auth: { kind: "bearer", credentialName: "sk-live-abcdef0123456789" } }));
    expect(!r.ok && r.reason).toContain("not a vault name");
  });

  test("a base URL with userinfo, a non-http scheme, or garbage is refused", () => {
    expect(parseModelEndpointConfig(doc({ baseUrl: "http://user:pw@10.0.0.1:8000/v1" })).ok).toBe(false);
    expect(parseModelEndpointConfig(doc({ baseUrl: "file:///etc/passwd" })).ok).toBe(false);
    expect(parseModelEndpointConfig(doc({ baseUrl: "not a url" })).ok).toBe(false);
  });

  test("unknown kind or version, a bad id, or no usable model is refused", () => {
    expect(parseModelEndpointConfig(doc({ kind: "lucid-voice-endpoint" })).ok).toBe(false);
    expect(parseModelEndpointConfig(doc({ version: 2 })).ok).toBe(false);
    expect(parseModelEndpointConfig(doc({ id: "../escape" })).ok).toBe(false);
    expect(parseModelEndpointConfig(doc({ models: [] })).ok).toBe(false);
    expect(parseModelEndpointConfig(doc({ models: [{ id: "a,b" }] })).ok).toBe(false);
    expect(parseModelEndpointConfig(doc({ models: [{ id: "zero\u200bwidth" }] })).ok).toBe(false);
  });

  test("an implausible context window is dropped rather than written to models.yml", () => {
    const r = parseModelEndpointConfig(doc({ models: [{ id: "m", contextWindow: -1 }, { id: "n", contextWindow: 1.5 }] }));
    expect(r.ok && r.config.models.map((m) => m.contextWindow)).toEqual([undefined, undefined]);
  });
});

function io(files: Record<string, string>): ModelEndpointIo {
  return {
    listJson: () => Object.keys(files),
    readText: (path) => {
      const name = path.slice(path.lastIndexOf("/") + 1);
      const text = files[name];
      if (text === undefined) throw new Error("ENOENT");
      return text;
    },
  };
}

describe("scanModelEndpointDir", () => {
  test("no mailbox yet is an empty scan, not an error", () => {
    const missing: ModelEndpointIo = { listJson: () => { throw new Error("ENOENT"); }, readText: () => "" };
    expect(scanModelEndpointDir(missing, "/home/u/.omp/model_endpoints")).toEqual({ endpoints: [], rejects: [] });
  });

  test("per-file fail-soft: good files list, bad ones are named with the reason, non-JSON files are ignored", () => {
    const scan = scanModelEndpointDir(io({
      "alex-dgx.json": JSON.stringify(doc()),
      "broken.json": "{ not json",
      "leaky.json": JSON.stringify(doc({ id: "leaky", apiKey: "sk-live" })),
      "README.txt": "ignored",
    }), "/mb");
    expect(scan.endpoints.map((e) => e.id)).toEqual(["alex-dgx"]);
    expect(scan.rejects.map((r) => r.file)).toEqual(["broken.json", "leaky.json"]);
    expect(scan.rejects[0]!.reason).toBe("unreadable or not JSON");
  });

  test("two files with the same id keep the newer export", () => {
    const scan = scanModelEndpointDir(io({
      "a.json": JSON.stringify(doc({ baseUrl: "http://10.0.0.1:8000/v1", exportedAt: 2 })),
      "b.json": JSON.stringify(doc({ baseUrl: "http://10.0.0.2:8000/v1", exportedAt: 1 })),
    }), "/mb");
    expect(scan.endpoints).toHaveLength(1);
    expect(scan.endpoints[0]!.baseUrl).toBe("http://10.0.0.1:8000/v1");
  });
});
