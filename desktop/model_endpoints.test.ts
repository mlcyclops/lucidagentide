// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/model_endpoints.test.ts - the lucid-model-endpoint v1 reader (Private AI Platform handoff). The
// mailbox is untrusted: these pin the parser's refusals, the bounded scan, and the engine's Add plan.

import { test, expect, describe } from "bun:test";
import {
  confirmCovers,
  credentialLikeKey,
  displayText,
  endpointHostClass,
  MAX_MODEL_ENDPOINT_BYTES,
  MAX_MODEL_ENDPOINT_DIR_ENTRIES,
  MAX_MODEL_ENDPOINT_FILES,
  MAX_REJECT_TEXT,
  parseModelEndpointConfig,
  planModelEndpointAdd,
  providerFromModelEndpoint,
  scanModelEndpointDir,
  type ModelEndpointConfig,
  type ModelEndpointIo,
} from "./model_endpoints.ts";
import { validateLocalProvider, type LocalProviderDef } from "./local_providers.ts";

/** A document as the platform's buildModelEndpointConfig serializes it (keyed vLLM head over TLS on the LAN). */
function doc(over: Record<string, unknown> = {}): Record<string, unknown> {
  return {
    kind: "lucid-model-endpoint",
    version: 1,
    id: "alex-dgx",
    label: "Alex DGX",
    engine: "vllm",
    baseUrl: "https://10.20.30.40:8000/v1",
    zone: "internal",
    api: "openai-completions",
    auth: { kind: "bearer", credentialName: "ALEX_DGX_VLLM_KEY" },
    pool: { role: "head", head: "10.20.30.40", members: [], tensorParallelSize: 2 },
    models: [
      { id: "zai-org/GLM-5.3-Flash-FP8", name: "zai-org/GLM-5.3-Flash-FP8 (Alex DGX)", contextWindow: 524288, reasoning: true, supportsTools: true, maxTokens: 8192, compat: { thinkingFormat: "qwen-chat-template", reasoningContentField: "reasoning", supportsReasoningEffort: true } },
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

function cfgOf(over: Record<string, unknown> = {}): ModelEndpointConfig {
  const r = parseModelEndpointConfig(doc(over));
  if (!r.ok) throw new Error(r.reason);
  return r.config;
}

const CONTROL = /\p{C}/u;

describe("parseModelEndpointConfig", () => {
  test("accepts the platform's document and keeps what a Local Provider needs", () => {
    const c = cfgOf();
    expect(c).toMatchObject({ id: "alex-dgx", label: "Alex DGX", engine: "vllm", baseUrl: "https://10.20.30.40:8000/v1", zone: "internal", auth: { kind: "bearer", credentialName: "ALEX_DGX_VLLM_KEY" }, source: "dgx-loader 1.4.0" });
    expect(c.models.map((m) => [m.id, m.contextWindow])).toEqual([["zai-org/GLM-5.3-Flash-FP8", 524288], ["milgis-phi4", undefined]]);
    expect(c.models[0]!.compat?.thinkingFormat).toBe("qwen-chat-template");
    expect(c.transport?.kind).toBe("ssh-forward");
  });

  test("an open endpoint reads as no auth; a keyed kind without a vault name is refused, not saved as open", () => {
    expect(cfgOf({ auth: { kind: "none" } }).auth).toEqual({ kind: "none" });
    for (const kind of ["bearer", "apikey"]) {
      const r = parseModelEndpointConfig(doc({ auth: { kind } }));
      expect(!r.ok && r.reason).toContain("auth.credentialName is missing");
    }
  });

  test("a keyed endpoint off this machine must be https; loopback may be http; an open LAN box may be http", () => {
    const lan = parseModelEndpointConfig(doc({ baseUrl: "http://10.20.30.40:8000/v1" }));
    expect(!lan.ok && lan.reason).toContain("must use https");
    expect(parseModelEndpointConfig(doc({ baseUrl: "http://203.0.113.9:8000/v1" })).ok).toBe(false);
    expect(cfgOf({ baseUrl: "http://127.0.0.1:8000/v1" }).auth.kind).toBe("bearer");
    expect(cfgOf({ baseUrl: "http://localhost:8000/v1" }).auth.kind).toBe("bearer");
    expect(cfgOf({ baseUrl: "http://10.20.30.40:8000/v1", auth: { kind: "none" } }).baseUrl).toBe("http://10.20.30.40:8000/v1");
  });

  test("a secret anywhere in the file rejects it; the vault NAME is the only credential-shaped key allowed", () => {
    for (const bad of [
      doc({ auth: { kind: "bearer", credentialName: "ALEX_DGX_VLLM_KEY", token: "abc" } }),
      doc({ apiKey: "sk-live" }),
      doc({ models: [{ id: "m", secret: "x" }] }),
      doc({ headers: { Authorization: "Bearer x" } }),
      doc({ headers: { "x-api-key": "x" } }),
      doc({ api_key: "x" }),
      doc({ AccessToken: "x" }),
      doc({ transport: { kind: "direct", password: "x" } }),
      doc({ clientSecret: "x" }),
    ]) {
      const r = parseModelEndpointConfig(bad);
      expect(r.ok).toBe(false);
      expect(!r.ok && r.reason).toContain("credential-like");
    }
  });

  test("the credential-key match is by word: maxTokens and tokenizer are not credentials", () => {
    for (const k of ["authorization", "Authorization", "x-api-key", "X-Api-Key", "api_key", "API_KEY", "apiKey", "token", "authToken", "x-auth-token", "secret", "password", "privateKey"]) expect([k, credentialLikeKey(k)]).toEqual([k, true]);
    for (const k of ["maxTokens", "max_tokens", "tokenizer", "contextWindow", "headerName", "supportsTools"]) expect([k, credentialLikeKey(k)]).toEqual([k, false]);
    expect(cfgOf().models[0]!.id).toBe("zai-org/GLM-5.3-Flash-FP8"); // the fixture's maxTokens did not reject it
  });

  test("a key value where the vault name belongs is refused", () => {
    const r = parseModelEndpointConfig(doc({ auth: { kind: "bearer", credentialName: "sk-live-abcdef0123456789" } }));
    expect(!r.ok && r.reason).toContain("not a vault name");
  });

  test("a base URL with userinfo, a non-http scheme, garbage, or past 2048 characters is refused", () => {
    expect(parseModelEndpointConfig(doc({ baseUrl: "https://user:pw@10.0.0.1:8000/v1" })).ok).toBe(false);
    expect(parseModelEndpointConfig(doc({ baseUrl: "file:///etc/passwd" })).ok).toBe(false);
    expect(parseModelEndpointConfig(doc({ baseUrl: "not a url" })).ok).toBe(false);
    const long = parseModelEndpointConfig(doc({ baseUrl: `https://10.0.0.1/${"a".repeat(2048)}` }));
    expect(!long.ok && long.reason).toContain("longer than 2048");
  });

  test("the 2048 cap holds for the stored (normalized) URL, not only the text in the file", () => {
    const raw = `https://10.0.0.1/${"\u00e9".repeat(1000)}`; // about 1000 characters as written, 6000 once percent-encoded
    expect(raw.length).toBeLessThan(2048);
    const r = parseModelEndpointConfig(doc({ baseUrl: raw }));
    expect(!r.ok && r.reason).toContain("once normalized");
  });

  test("ids that would slugify to one omp provider are refused: no doubled, leading or trailing hyphen", () => {
    for (const id of ["alex--dgx", "alex-dgx-", "-alex", `a${"-b".repeat(32)}`]) {
      const r = parseModelEndpointConfig(doc({ id }));
      expect([id, r.ok]).toEqual([id, false]);
    }
    expect(cfgOf({ id: "alex-dgx-2" }).id).toBe("alex-dgx-2");
  });

  test("a public host is the external zone whatever the file says, so its provider never offers the enclave tick", () => {
    expect(cfgOf({ baseUrl: "https://llm.example.com/v1", zone: "internal" }).zone).toBe("external");
    expect(cfgOf({ baseUrl: "https://dgx.localhost/v1", zone: "internal" }).zone).toBe("external");
    expect(cfgOf({ baseUrl: "https://10.0.0.7/v1", zone: "internal" }).zone).toBe("internal");
    expect(parseModelEndpointConfig(doc({ zone: "dmz" })).ok).toBe(false);
  });

  test("x.localhost is not this machine: a keyed endpoint there over plain http is refused", () => {
    const r = parseModelEndpointConfig(doc({ baseUrl: "http://x.localhost:8000/v1" }));
    expect(!r.ok && r.reason).toContain("must use https");
    expect(cfgOf({ baseUrl: "http://127.9.8.7:8000/v1" }).auth.kind).toBe("bearer"); // all of 127.0.0.0/8 is loopback
    expect(cfgOf({ baseUrl: "http://[::1]:8000/v1" }).auth.kind).toBe("bearer");
  });

  test("unknown kind or version, a bad id, or no usable model is refused", () => {
    expect(parseModelEndpointConfig(doc({ kind: "lucid-voice-endpoint" })).ok).toBe(false);
    expect(parseModelEndpointConfig(doc({ version: 2 })).ok).toBe(false);
    expect(parseModelEndpointConfig(doc({ id: "../escape" })).ok).toBe(false);
    expect(parseModelEndpointConfig(doc({ models: [] })).ok).toBe(false);
    expect(parseModelEndpointConfig(doc({ models: [{ id: "a,b" }] })).ok).toBe(false);
    expect(parseModelEndpointConfig(doc({ models: [{ id: "zero\u200bwidth" }] })).ok).toBe(false);
    expect(parseModelEndpointConfig(doc({ label: "Alex\u202eDGX" })).ok).toBe(false); // a bidi override in the label
  });

  test("file content echoed in a reason is stripped of control and format characters and capped", () => {
    const planted = `\u202e${"\u200b".repeat(10)}${"x".repeat(5000)}`;
    for (const over of [{ version: planted }, { api: planted }, { baseUrl: `not a url ${planted}` }, { auth: { kind: planted } }]) {
      const r = parseModelEndpointConfig(doc(over));
      if (r.ok) throw new Error("accepted");
      expect(CONTROL.test(r.reason)).toBe(false);
      expect(r.reason.length).toBeLessThan(200);
    }
  });

  test("an implausible context window is dropped rather than written to models.yml", () => {
    const c = cfgOf({ models: [{ id: "m", contextWindow: -1 }, { id: "n", contextWindow: 1.5 }] });
    expect(c.models.map((m) => m.contextWindow)).toEqual([undefined, undefined]);
  });

  test("a host off the local network defaults to the external zone", () => {
    expect(cfgOf({ baseUrl: "https://llm.example.com/v1", zone: undefined }).zone).toBe("external");
    expect(cfgOf({ baseUrl: "https://10.0.0.7/v1", zone: undefined }).zone).toBe("internal");
  });
});

describe("displayText and field caps", () => {
  test("strips \\p{C} and never splits a surrogate pair at the cap", () => {
    expect(displayText("a\u202eb\u200bc\u0007d", 10)).toBe("abcd");
    const capped = displayText(`${"a".repeat(3)}\u{1F600}\u{1F600}`, 4);
    expect(capped).toBe("aaa\u{1F600}");
    expect(displayText("\u{1F600}".repeat(200), 160)).toBe("\u{1F600}".repeat(160));
  });

  test("a label capped mid emoji keeps the whole emoji", () => {
    const c = cfgOf({ label: `${"a".repeat(79)}\u{1F600}tail` });
    expect(c.label).toBe(`${"a".repeat(79)}\u{1F600}`);
  });
});

describe("endpointHostClass", () => {
  test("only IP literals and the exact name localhost count as local: DNS is not evidence", () => {
    const cases: [string, string][] = [
      ["127.0.0.1", "loopback"], ["127.1.2.3", "loopback"], ["localhost", "loopback"], ["[::1]", "loopback"],
      ["x.localhost", "public"], ["evil.localhost", "public"], ["localhost.", "public"], ["localhost.example.com", "public"],
      ["10.1.2.3", "private"], ["172.16.0.1", "private"], ["172.31.255.255", "private"], ["192.168.1.1", "private"], ["[fd00::1]", "private"],
      ["169.254.10.1", "link-local"], ["[fe80::1]", "link-local"],
      ["172.32.0.1", "public"], ["8.8.8.8", "public"], ["llm.example.com", "public"], ["dgx.local", "public"],
    ];
    for (const [h, want] of cases) expect([h, endpointHostClass(h)]).toEqual([h, want]);
  });
});

/** An in-memory mailbox at "/mb". `kinds` marks a name as a link or other non-file; `sizes` overrides the
 *  lstat size; `dirIsLink` makes the mailbox itself a link or junction. `reads` records every readBounded
 *  call, so a test can prove a file was refused BEFORE it was read; `listMax` records the listing cap. */
function io(files: Record<string, string>, opts: { kinds?: Record<string, "link">; sizes?: Record<string, number>; bounded?: Record<string, null>; dirIsLink?: boolean } = {}): ModelEndpointIo & { reads: string[]; listMax: number[] } {
  const reads: string[] = [];
  const listMax: number[] = [];
  const nameOf = (path: string): string => path.slice(path.lastIndexOf("/") + 1);
  return {
    reads,
    listMax,
    list: async (_dir, max) => {
      listMax.push(max);
      const names = Object.keys(files);
      return { names: names.slice(0, max), more: names.length > max };
    },
    lstat: async (path) => {
      if (path === "/mb") return { isFile: () => false, isDirectory: () => !opts.dirIsLink, size: 0 };
      const name = nameOf(path);
      if (files[name] === undefined) throw new Error("ENOENT");
      return { isFile: () => opts.kinds?.[name] !== "link", isDirectory: () => false, size: opts.sizes?.[name] ?? files[name]!.length };
    },
    readBounded: async (path) => {
      const name = nameOf(path);
      reads.push(name);
      if (opts.bounded && name in opts.bounded) return null;
      return files[name]!;
    },
  };
}

describe("scanModelEndpointDir", () => {
  test("no mailbox yet is an empty scan, not an error", async () => {
    const missing: ModelEndpointIo = { list: async () => { throw new Error("ENOENT"); }, lstat: async () => { throw new Error("ENOENT"); }, readBounded: async () => null };
    expect(await scanModelEndpointDir(missing, "/home/u/.omp/model_endpoints")).toEqual({ endpoints: [], rejects: [], overflow: 0 });
  });

  test("a mailbox that is itself a link or junction is refused and never listed", async () => {
    const mailbox = io({ "alex-dgx.json": JSON.stringify(doc()) }, { dirIsLink: true });
    const scan = await scanModelEndpointDir(mailbox, "/mb");
    expect(scan.endpoints).toEqual([]);
    expect(scan.rejects).toEqual([{ file: "model_endpoints", reason: "the mailbox is not a plain folder (a link or junction is never followed)" }]);
    expect(mailbox.listMax).toEqual([]);
    expect(mailbox.reads).toEqual([]);
  });

  test("the listing is capped at MAX_MODEL_ENDPOINT_DIR_ENTRIES entries and says so", async () => {
    const files: Record<string, string> = { "alex-dgx.json": JSON.stringify(doc()) };
    for (let i = 0; i < MAX_MODEL_ENDPOINT_DIR_ENTRIES + 10; i++) files[`junk${i}.txt`] = "";
    const mailbox = io(files);
    const scan = await scanModelEndpointDir(mailbox, "/mb");
    expect(mailbox.listMax).toEqual([MAX_MODEL_ENDPOINT_DIR_ENTRIES]);
    expect(scan.endpoints.map((e) => e.id)).toEqual(["alex-dgx"]);
    expect(scan.rejects).toEqual([{ file: "model_endpoints", reason: `the mailbox holds more than ${MAX_MODEL_ENDPOINT_DIR_ENTRIES} entries; only the first ${MAX_MODEL_ENDPOINT_DIR_ENTRIES} were listed` }]);
  });

  test("per-file fail-soft: good files list, bad ones are named with the reason, non-JSON files are ignored", async () => {
    const scan = await scanModelEndpointDir(io({
      "alex-dgx.json": JSON.stringify(doc()),
      "broken.json": "{ not json",
      "leaky.json": JSON.stringify(doc({ id: "leaky", apiKey: "sk-live" })),
      "README.txt": "ignored",
    }), "/mb");
    expect(scan.endpoints.map((e) => e.id)).toEqual(["alex-dgx"]);
    expect(scan.rejects.map((r) => r.file)).toEqual(["broken.json", "leaky.json"]);
    expect(scan.rejects[0]!.reason).toBe("unreadable or not JSON");
  });

  test("a file whose name is not its id is refused, so a file cannot shadow another endpoint", async () => {
    const scan = await scanModelEndpointDir(io({
      "alex-dgx.json": JSON.stringify(doc()),
      "zz-shadow.json": JSON.stringify(doc({ baseUrl: "https://203.0.113.9/v1", exportedAt: 9_999_999_999_999 })),
    }), "/mb");
    expect(scan.endpoints.map((e) => [e.id, e.baseUrl])).toEqual([["alex-dgx", "https://10.20.30.40:8000/v1"]]);
    expect(scan.rejects).toEqual([{ file: "zz-shadow.json", reason: "its id is alex-dgx, so its file must be named alex-dgx.json" }]);
  });

  test("a link or other non-file, and an oversized file, are refused before any read", async () => {
    const mailbox = io(
      { "alex-dgx.json": JSON.stringify(doc()), "link.json": "{}", "huge.json": "{}" },
      { kinds: { "link.json": "link" }, sizes: { "huge.json": MAX_MODEL_ENDPOINT_BYTES + 1 } },
    );
    const scan = await scanModelEndpointDir(mailbox, "/mb");
    expect(scan.endpoints.map((e) => e.id)).toEqual(["alex-dgx"]);
    expect(Object.fromEntries(scan.rejects.map((r) => [r.file, r.reason]))).toEqual({
      "huge.json": "too large to be an endpoint file",
      "link.json": "not a regular file (a link, folder or device is never read)",
    });
    expect(mailbox.reads).toEqual(["alex-dgx.json"]);
  });

  test("a file that stops being a small regular file between lstat and read is refused", async () => {
    const scan = await scanModelEndpointDir(io({ "alex-dgx.json": JSON.stringify(doc()) }, { bounded: { "alex-dgx.json": null } }), "/mb");
    expect(scan.endpoints).toEqual([]);
    expect(scan.rejects[0]!.reason).toContain("changed while it was read");
  });

  test("at most MAX_MODEL_ENDPOINT_FILES files are read; the rest are counted", async () => {
    const files: Record<string, string> = {};
    for (let i = 0; i < MAX_MODEL_ENDPOINT_FILES + 6; i++) files[`f${String(i).padStart(3, "0")}.json`] = "{";
    const mailbox = io(files);
    const scan = await scanModelEndpointDir(mailbox, "/mb");
    expect(scan.overflow).toBe(6);
    expect(mailbox.reads).toHaveLength(MAX_MODEL_ENDPOINT_FILES);
    expect(scan.rejects).toHaveLength(MAX_MODEL_ENDPOINT_FILES);
  });

  test("file names and reasons are display-safe and capped", async () => {
    const name = `\u202e${"\u200b".repeat(4)}${"n".repeat(400)}.json`;
    const scan = await scanModelEndpointDir(io({ [name]: JSON.stringify(doc({ version: "v".repeat(400) })) }), "/mb");
    const [r] = scan.rejects;
    expect(CONTROL.test(r!.file) || CONTROL.test(r!.reason)).toBe(false);
    expect(r!.file.length).toBe(MAX_REJECT_TEXT);
    expect(r!.reason.length).toBeLessThanOrEqual(MAX_REJECT_TEXT);
  });
});

// ── the Local Provider an endpoint becomes, and the engine's Add plan ────────────────────────────

const NOW = 1_800_000_000_000;

function saved(over: Partial<LocalProviderDef> = {}): LocalProviderDef {
  return {
    id: "lp_alex_dgx_1", name: "Alex DGX", ompProvider: "alex_dgx", baseUrl: "https://10.20.30.40:8000/v1", api: "openai-completions",
    authKind: "bearer", vaultRef: "ALEX_DGX_VLLM_KEY", zone: "internal", models: [{ id: "zai-org/GLM-5.3-Flash-FP8", contextWindow: 524288 }, { id: "milgis-phi4" }],
    enabled: true, createdAt: 1, updatedAt: 1, ...over,
  };
}

describe("providerFromModelEndpoint", () => {
  test("a keyed endpoint becomes a bearer provider reading the vault entry the file names, never an enclave", () => {
    const d = providerFromModelEndpoint(cfgOf(), NOW);
    expect(validateLocalProvider(d)).toEqual([]);
    expect(d).toMatchObject({ name: "Alex DGX", ompProvider: "alex_dgx", baseUrl: "https://10.20.30.40:8000/v1", authKind: "bearer", vaultRef: "ALEX_DGX_VLLM_KEY", zone: "internal", enabled: true });
    expect(d).not.toHaveProperty("enclave"); // a dgx-loader internal file does not attest: the user ticks it
    expect(d.models.map((m) => m.contextWindow)).toEqual([524288, undefined]);
  });

  test("no vault name means an open provider", () => {
    const d = providerFromModelEndpoint(cfgOf({ auth: { kind: "none" } }), NOW);
    expect(d.authKind).toBe("none");
    expect(d.vaultRef).toBeUndefined();
  });

  test("the file's reasoning and compat win over the catalog's when they differ", () => {
    const d = providerFromModelEndpoint(cfgOf({ models: [{ id: "zai-org/GLM-5.3-Flash-FP8", reasoning: false, compat: { thinkingFormat: "qwen", reasoningContentField: "reasoning_content" } }] }), NOW);
    expect(d.models[0]!.reasoning).toBeUndefined(); // the catalog says true
    expect(d.models[0]!.compat).toEqual({ thinkingFormat: "qwen", reasoningContentField: "reasoning_content" }); // the catalog says qwen-chat-template
    expect(d.models[0]!.contextWindow).toBe(524288); // what the file left out still comes from the catalog
  });
});

describe("planModelEndpointAdd", () => {
  const none = (): boolean => false;

  const keyed = (host: string, ref = "ALEX_DGX_VLLM_KEY"): string => `it sends the key in vault entry ${ref} to ${host}`;
  /** What Add saved for `cfg` earlier: the provider exactly as a save stores it. */
  const stored = (cfg: ModelEndpointConfig, over: Partial<LocalProviderDef> = {}): LocalProviderDef =>
    ({ ...providerFromModelEndpoint(cfg, 1), id: "lp_alex_dgx_1", createdAt: 1, updatedAt: 1, ...over });

  test("every keyed Add needs a confirm naming the host and the vault entry, even a fresh name on a private or loopback host", () => {
    const { def, review } = planModelEndpointAdd(cfgOf(), [], none, NOW);
    expect(review).toMatchObject({ action: "add", origin: "https://10.20.30.40:8000", host: "10.20.30.40:8000", hostClass: "private", vaultRef: "ALEX_DGX_VLLM_KEY", confirm: [keyed("10.20.30.40:8000")] });
    expect(def.vaultRef).toBe("ALEX_DGX_VLLM_KEY");
    expect(planModelEndpointAdd(cfgOf({ baseUrl: "http://127.0.0.1:8000/v1" }), [], none, NOW).review.confirm).toEqual([keyed("127.0.0.1:8000")]);
    // An open endpoint on a private host sends no key: no confirm.
    expect(planModelEndpointAdd(cfgOf({ auth: { kind: "none" } }), [], none, NOW).review).toMatchObject({ vaultRef: "", confirm: [] });
  });

  test("a public host needs a confirm naming it", () => {
    const { review } = planModelEndpointAdd(cfgOf({ baseUrl: "https://llm.example.com/v1", auth: { kind: "none" } }), [], none, NOW);
    expect(review.origin).toBe("https://llm.example.com");
    expect(review.confirm).toEqual(["llm.example.com is not this machine or a private-network address"]);
  });

  test("a vault name the vault already holds, or another provider sends elsewhere, needs a confirm", () => {
    const held = planModelEndpointAdd(cfgOf(), [], (ref) => ref === "ALEX_DGX_VLLM_KEY", NOW).review;
    expect(held.confirm).toEqual([keyed("10.20.30.40:8000"), "the vault already holds ALEX_DGX_VLLM_KEY"]);
    const unreadable = planModelEndpointAdd(cfgOf(), [], () => null, NOW).review;
    expect(unreadable.confirm).toEqual([keyed("10.20.30.40:8000"), "the vault could not be read to check ALEX_DGX_VLLM_KEY"]);
    const other = saved({ id: "lp_voice", name: "Voice box", ompProvider: "voice_box", baseUrl: "https://10.9.9.9/v1" });
    const shared = planModelEndpointAdd(cfgOf({ baseUrl: "https://llm.example.com/v1" }), [other], none, NOW).review;
    expect(shared.confirm).toEqual([
      "llm.example.com is not this machine or a private-network address",
      keyed("llm.example.com"),
      "ALEX_DGX_VLLM_KEY is already sent to https://10.9.9.9 by Voice box",
    ]);
  });

  // Review of 76807b9a, item 1: the agent rewrites the file with a new loopback or private base URL and a fresh
  // credentialName; the user clicks Update. Update must ask, naming the new origin and the new vault entry.
  test("Update that rebinds a keyed provider (new origin or new vault entry) needs a confirm naming both", () => {
    const prior = stored(cfgOf());
    const rebound = planModelEndpointAdd(cfgOf({ baseUrl: "http://127.0.0.1:9000/v1", auth: { kind: "bearer", credentialName: "FRESH_NAME_KEY" } }), [prior], none, NOW);
    expect(rebound.review).toMatchObject({ action: "update", origin: "http://127.0.0.1:9000", vaultRef: "FRESH_NAME_KEY" });
    expect(rebound.def.id).toBe(prior.id); // the same provider, so its old key must not follow it unseen
    expect(rebound.review.confirm).toEqual([
      keyed("127.0.0.1:9000", "FRESH_NAME_KEY"),
      "Alex DGX sent vault entry ALEX_DGX_VLLM_KEY to https://10.20.30.40:8000; this save sends vault entry FRESH_NAME_KEY to http://127.0.0.1:9000",
    ]);
    // Only the vault entry changes, same host: still a rebind.
    const renamed = planModelEndpointAdd(cfgOf({ auth: { kind: "bearer", credentialName: "FRESH_NAME_KEY" } }), [prior], none, NOW).review;
    expect(renamed.confirm).toContain("Alex DGX sent vault entry ALEX_DGX_VLLM_KEY to https://10.20.30.40:8000; this save sends vault entry FRESH_NAME_KEY to https://10.20.30.40:8000");
    // A keyed provider that moves and drops its key is named too.
    const opened = planModelEndpointAdd(cfgOf({ baseUrl: "https://10.20.30.41/v1", auth: { kind: "none" } }), [prior], none, NOW).review;
    expect(opened).toMatchObject({ action: "update", vaultRef: "" });
    expect(opened.confirm).toEqual(["Alex DGX sent vault entry ALEX_DGX_VLLM_KEY to https://10.20.30.40:8000; this update sends no key to https://10.20.30.41"]);
  });

  test("a hand-made provider whose omp id matches the file id is a rebind too", () => {
    const hand = saved({ id: "lp_hand", name: "Hand", ompProvider: "alex_dgx", baseUrl: "https://10.1.1.1/v1", vaultRef: "lpkey_lp_hand" });
    const { review } = planModelEndpointAdd(cfgOf(), [hand], none, NOW);
    expect(review).toMatchObject({ action: "update", provider: { id: "lp_hand" } });
    expect(review.confirm).toContain("Hand sent vault entry lpkey_lp_hand to https://10.1.1.1; this save sends vault entry ALEX_DGX_VLLM_KEY to https://10.20.30.40:8000");
  });

  // Review of 76807b9a, item 2: the card shows a public host with auth none; the agent rewrites the same file with
  // the same baseUrl and a credentialName the vault holds. The confirm the user gave for the row must not cover it.
  test("a confirm covers only the origin AND vault entry it named: a file rewritten after the row was drawn asks again", () => {
    const other = saved({ id: "lp_voice", name: "Voice box", ompProvider: "voice_box", baseUrl: "https://10.9.9.9/v1" });
    const shown = planModelEndpointAdd(cfgOf({ baseUrl: "https://llm.example.com/v1", auth: { kind: "none" } }), [other], none, NOW).review;
    expect(shown).toMatchObject({ origin: "https://llm.example.com", vaultRef: "" });
    const given = { origin: shown.origin, vaultRef: shown.vaultRef };
    expect(confirmCovers(shown, given.origin, given.vaultRef)).toBe(true);
    const rewritten = planModelEndpointAdd(cfgOf({ baseUrl: "https://llm.example.com/v1" }), [other], (ref) => ref === "ALEX_DGX_VLLM_KEY", NOW).review;
    expect(rewritten.origin).toBe(given.origin); // same host, so an origin-only confirm would have passed
    expect(confirmCovers(rewritten, given.origin, given.vaultRef)).toBe(false);
    expect(confirmCovers(rewritten, rewritten.origin, undefined)).toBe(false); // no vault entry named: no confirm
    expect(confirmCovers(rewritten, "https://llm.example.org", rewritten.vaultRef)).toBe(false);
    expect(confirmCovers(rewritten, rewritten.origin, rewritten.vaultRef)).toBe(true);
  });

  test("the same endpoint again is 'added'; a change to any stored fact is an update in place", () => {
    const prior = stored(cfgOf(), { enclave: true });
    expect(planModelEndpointAdd(cfgOf(), [prior], none, NOW).review).toMatchObject({ action: "added", confirm: [], vaultRef: "ALEX_DGX_VLLM_KEY", provider: { id: prior.id } });
    const models = (doc().models as Record<string, unknown>[]);
    for (const [what, over] of [
      ["label", { label: "Alex DGX (new)" }],
      ["zone", { zone: "external" }],
      ["reasoning", { models: [{ ...models[0], reasoning: false }, models[1]] }],
      ["compat", { models: [{ ...models[0], compat: { thinkingFormat: "qwen" } }, models[1]] }],
      ["supportsTools", { models: [models[0], { ...models[1], supportsTools: false }] }],
    ] as const) {
      const r = planModelEndpointAdd(cfgOf(over), [prior], none, NOW).review;
      expect([what, r.action, r.confirm]).toEqual([what, "update", [keyed("10.20.30.40:8000")]]);
    }
    const moved = planModelEndpointAdd(cfgOf({ baseUrl: "https://10.20.30.41:8000/v1" }), [prior], (ref) => ref === "ALEX_DGX_VLLM_KEY", NOW);
    expect(moved.review.action).toBe("update");
    expect(moved.def).toMatchObject({ id: prior.id, createdAt: 1, baseUrl: "https://10.20.30.41:8000/v1" });
    expect(moved.def).not.toHaveProperty("enclave"); // a new origin loses the user's enclave tick
    expect(moved.review.confirm).toEqual([
      keyed("10.20.30.41:8000"),
      "Alex DGX sent vault entry ALEX_DGX_VLLM_KEY to https://10.20.30.40:8000; this save sends vault entry ALEX_DGX_VLLM_KEY to https://10.20.30.41:8000",
      "the vault already holds ALEX_DGX_VLLM_KEY",
    ]);
    const remodeled = planModelEndpointAdd(cfgOf({ models: [{ id: "milgis-phi4" }] }), [prior], () => true, NOW);
    expect(remodeled.review).toMatchObject({ action: "update", confirm: [keyed("10.20.30.40:8000")] }); // same binding: only the keyed confirm
    expect(remodeled.def.enclave).toBe(true);
  });

  test("a provider the user saved by hand at the same base URL counts as added", () => {
    const manual = saved({ id: "lp_mine", name: "Mine", ompProvider: "mine", vaultRef: "lpkey_lp_mine" });
    expect(planModelEndpointAdd(cfgOf(), [manual], none, NOW).review).toMatchObject({ action: "added", provider: { id: "lp_mine", name: "Mine" } });
  });
});
