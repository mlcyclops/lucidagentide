// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/local_providers.ts. Deterministic: no clock, no randomness.
// Encoding notes (mirrored by tests/differential/local_providers.rs):
// - Outputs go through JSON (undefined object keys vanish); a top-level undefined becomes null.
// - newLocalProviderId `now`: a number, or one of the strings "NaN" | "Infinity" | "-Infinity".
// - vaultBindingReasons `vault`: lookup table ref -> true | false | null (unreadable); a ref not in the table is false.
// - toOmpConfigOverlay `secrets`: lookup table ref -> secret; a ref not in the table resolves to undefined.
// - toOmpRuntimeOverlay `refs`: the available vault refs (a Set in TS).
// - HostConfirmRequired: in {origin, vaultRef, reasons}; out {message, origin, vaultRef, reasons}.
import {
  sanitizeModelCompat,
  slugify,
  newLocalProviderId,
  providerModelsUrl,
  parseDiscoveredModels,
  hostFromBaseUrl,
  scanForInlineSecret,
  validateLocalProvider,
  baseUrlOrigin,
  localProviderOwnVaultRef,
  vaultBindingReasons,
  HostConfirmRequired,
  providerRunnable,
  toOmpProviderEntry,
  toOmpConfigOverlay,
  providerEnvVar,
  discoveryHeaders,
  toOmpRuntimeOverlay,
  egressProposal,
  type LocalProviderDef,
} from "../../../../desktop/local_providers.ts";

type Case = { in: unknown; out: unknown };
const j = (v: unknown): unknown => (v === undefined ? null : JSON.parse(JSON.stringify(v)));

function def(over: Partial<LocalProviderDef> = {}): LocalProviderDef {
  return {
    id: "lp_dgx_x",
    name: "DGX Spark · Vienna VA",
    ompProvider: "dgx-vienna",
    baseUrl: "https://10.20.30.40:8000/v1",
    api: "openai-completions",
    authKind: "bearer",
    vaultRef: "cred_apikey_1_abc",
    zone: "internal",
    enabled: true,
    models: [{ id: "llama-3.1-70b-instruct", name: "Llama 3.1 70B", contextWindow: 131072, maxTokens: 8192 }],
    createdAt: 1_700_000_000_000,
    updatedAt: 1_700_000_000_000,
    ...over,
  };
}
const clean = (d: LocalProviderDef): LocalProviderDef => JSON.parse(JSON.stringify(d));

// WHATWG URL edge cases shared by every URL-taking function.
const URLS: string[] = [
  "",
  "   ",
  "not a url",
  "not-a-url",
  "http://localhost:11434/v1",
  "https://10.0.0.1:8000/v1/",
  "https://10.20.30.40:8000/v1",
  "https://api.corp.internal:8443/v1",
  "HTTP://EXAMPLE.COM/V1",
  "HTTPS://Host.COM.:8443/x",
  "https://user:pass@host.com:443/x",
  "https://user@host.com/x",
  "http://h:80/v1",
  "https://h:80/v1",
  "http://h:443",
  "http://example.com:0/",
  "http://example.com:65535/",
  "http://example.com:65536/",
  "http://host:/x",
  "http://[::1]:8080/v1",
  "http://[2001:DB8::1]/",
  "http://[::ffff:1.2.3.4]/",
  "http://[::1",
  "http://127.0.0.1:11434/v1",
  "http://0x7f.1/",
  "http://2130706433/",
  "http://01.02.03.04/",
  "http://999.1.1.1/",
  "http://256.0.0.1/",
  "http://1.2.3.4.5/",
  "http://1.2.3/",
  "  http://x.com/v1//  ",
  "http://x.com/v1///",
  "http://x.com",
  "http://x.com?q=1",
  "http://x.com/v1#frag",
  "http:example.com/v1",
  "http:\\\\host\\path",
  "http://ho\tst.com/",
  "http://a b.com/",
  "http://exa%41mple.com/",
  "http://münchen.de/v1",
  "http://例え.テスト/",
  "http://ＥＸＡＭＰＬＥ.com/",
  "http://xn--mnchen-3ya.de/",
  "http://",
  "https:///x",
  "ftp://x/y",
  "file:///etc/passwd",
  "ws://x.com/",
  "javascript:alert(1)",
  "mailto:a@b.com",
  "//x.com/v1",
  "/v1",
];

function parseDiscovered(): Case[] {
  const bodies: unknown[] = [
    null,
    0,
    "",
    "list",
    [],
    {},
    { data: null },
    { data: {} },
    { data: "x" },
    { models: [{ id: "x" }] },
    { data: [] },
    {
      object: "list",
      data: [
        { id: "glm-5.3-flash", object: "model", owned_by: "vllm", parent: null, max_model_len: 131072, permission: [] },
        { id: "qwen3-coder-30b", max_model_len: 262144 },
      ],
    },
    {
      data: [
        { id: "a", context_length: 8000 },
        { id: "b", max_model_len: 4096, context_length: 999 },
        { id: "c" },
        { id: "d", max_model_len: 0, context_length: 5 },
        { id: "e", max_model_len: -1 },
        { id: "f", max_model_len: 1.5 },
        { id: "g", max_model_len: "131072" },
        { id: "h", max_model_len: 100000000 },
        { id: "i", max_model_len: 100000001 },
        { id: "k", max_model_len: true },
        { id: "l", max_model_len: null, context_length: 2 },
        { id: "m", max_model_len: 1e300 },
      ],
    },
    {
      data: [
        { id: "good" },
        { id: "has,comma" },
        { id: "has\nnewline" },
        { id: "tab\there" },
        { id: "zero\u200bwidth" },
        { id: "bidi\u202eoverride" },
        { id: "soft\u00adhyphen" },
        { id: "unassigned\u0378" },
        { id: "private\ue000use" },
        { id: "x".repeat(201) },
        { id: "y".repeat(200) },
        { id: "😀".repeat(100) },
        { id: "😁".repeat(101) },
        { id: "é".repeat(150) },
        { id: "  " },
        { id: 42 },
        { id: ["a"] },
        { id: "good" },
        { id: " good " },
        null,
        "not-an-object",
        [],
        42,
      ],
    },
    { data: [{ id: " b " }, { id: "a" }, { id: "\u00a0nbsp\u00a0" }, { id: "\ufeffbom" }, { id: "\u2028ls" }, { id: "\u3000ideo" }, { id: "Ünïcødé/π" }, { id: "a/b\\c" }] },
    { data: Array.from({ length: 150 }, (_, i) => ({ id: `m${i}`, context_length: i + 1 })) },
    { data: [...Array.from({ length: 100 }, (_, i) => ({ id: `n${i}` })), { id: "" }, { id: "n0" }, { id: "late" }] },
  ];
  return bodies.map((b) => ({ in: b, out: j(parseDiscoveredModels(b)) }));
}

function scanDefs(): LocalProviderDef[] {
  const k = "abcdefghijklmnopqrstuvwx";
  return [
    def(),
    def({ name: `key sk-${k}` }),
    def({ name: `xsk-${k}` }),
    def({ name: `ésk-${k}` }),
    def({ name: `sk-${k.slice(0, 15)}` }),
    def({ name: "AKIAABCDEFGHIJKLMNOP box" }),
    def({ name: "AKIAABCDEFGHIJKLMNOPQ" }),
    def({ baseUrl: "https://h/v1?k=-----BEGIN RSA PRIVATE KEY-----" }),
    def({ headerName: `ghp_${"a".repeat(20)}` }),
    def({ ompProvider: `xoxb-${"1".repeat(10)}` }),
    def({ models: [{ id: "m", name: `AIza${"Z".repeat(20)}` }] }),
    def({ models: [{ id: `bearer ${"t".repeat(20)}` }] }),
    def({ name: `BEARER\u00a0${"t".repeat(20)}` }),
    def({ name: `Bearer\n${"t".repeat(20)}` }),
    def({ name: `Bearer ${"t".repeat(19)}` }),
    def({ name: `ghp_${"a".repeat(20)}`, baseUrl: "-----BEGIN PRIVATE KEY-----" }),
    def({ name: `sk-${k} AKIAABCDEFGHIJKLMNOP` }),
    def({ name: "", baseUrl: "", ompProvider: "", headerName: undefined, models: [] }),
    def({ name: `sk-${k}é` }),
    def({ name: `gho_${"a".repeat(19)}` }),
  ];
}

function validateDefs(): LocalProviderDef[] {
  return [
    def(),
    def({ baseUrl: "ftp://x/y" }),
    def({ baseUrl: "not a url" }),
    def({ ompProvider: "Bad ID!" }),
    def({ ompProvider: "" }),
    def({ ompProvider: "_a" }),
    def({ ompProvider: "a" }),
    def({ ompProvider: "anthropic" }),
    def({ ompProvider: "asksage" }),
    def({ ompProvider: "asksage-openai" }),
    def({ ompProvider: "openrouter" }),
    def({ models: [] }),
    def({ enclave: true }),
    def({ enclave: false, zone: "external" }),
    def({ enclave: true, zone: "external" }),
    def({ models: [{ id: "m" }, { id: "m" }, { id: "m" }] }),
    def({ models: [{ id: "m", contextWindow: 0, maxTokens: -1 }] }),
    def({ models: [{ id: "m", contextWindow: 1.5, maxTokens: 2 }] }),
    def({ models: [{ id: "  " }, { id: "" }, { id: "ok" }] }),
    def({ models: [{ id: " a" }, { id: "a" }] }),
    def({ name: "   " }),
    def({ name: "\ufeff" }),
    def({ name: "\u00a0" }),
    def({ name: "AKIAABCDEFGHIJKLMNOP box", baseUrl: "https://h/v1" }),
    def({ name: "", ompProvider: "Gemini", baseUrl: "", models: [], enclave: true, zone: "external" }),
    def({ baseUrl: "http://[::1]:8080/v1", authKind: "none", vaultRef: undefined }),
    def({ baseUrl: "http://münchen.de/v1" }),
  ];
}

function bindingCases(): Case[] {
  const other = def({ id: "lp_other", name: "Other", baseUrl: "https://10.9.9.9/v1" });
  const bad = def({ id: "lp_bad", name: "Bad", baseUrl: "not a url" });
  const rows: { def: LocalProviderDef; providers: LocalProviderDef[]; vault: Record<string, boolean | null> }[] = [
    { def: def({ vaultRef: undefined }), providers: [], vault: { cred_apikey_1_abc: true } },
    { def: def({ vaultRef: "" }), providers: [], vault: {} },
    { def: def({ vaultRef: "lpkey_lp_dgx_x" }), providers: [], vault: { lpkey_lp_dgx_x: true } },
    { def: def(), providers: [def()], vault: { cred_apikey_1_abc: true } },
    { def: def(), providers: [], vault: {} },
    { def: def(), providers: [], vault: { cred_apikey_1_abc: true } },
    { def: def(), providers: [], vault: { cred_apikey_1_abc: null } },
    { def: def({ baseUrl: "https://10.20.30.41/v1" }), providers: [def()], vault: {} },
    { def: def({ vaultRef: "FRESH_NAME_KEY" }), providers: [def()], vault: {} },
    { def: def({ vaultRef: "FRESH_NAME_KEY" }), providers: [def({ vaultRef: undefined, authKind: "none" })], vault: {} },
    { def: def(), providers: [other], vault: {} },
    { def: def(), providers: [def({ id: "lp_twin" })], vault: {} },
    { def: def(), providers: [def({ baseUrl: "https://10.20.30.40:8000/other" })], vault: {} },
    { def: def({ baseUrl: "garbage" }), providers: [def(), other, bad], vault: { cred_apikey_1_abc: null } },
    { def: def({ baseUrl: "garbage" }), providers: [def({ baseUrl: "also garbage" })], vault: {} },
    { def: def(), providers: [bad, other, def({ id: "lp_3", name: "Third", baseUrl: "HTTPS://10.20.30.40:8000/x" })], vault: { cred_apikey_1_abc: true } },
    { def: def({ baseUrl: "https://10.20.30.40:443/v1" }), providers: [def({ baseUrl: "https://10.20.30.40/v1" })], vault: {} },
    { def: def({ vaultRef: "lpkey_lp_dgx_x", baseUrl: "https://10.20.30.41/v1" }), providers: [def({ vaultRef: "lpkey_lp_dgx_x" })], vault: {} },
    { def: def({ vaultRef: "lpkey_lp_dgx_x", baseUrl: "https://10.20.30.41/v1" }), providers: [def({ vaultRef: "lpkey_lp_dgx_x" })], vault: { lpkey_lp_dgx_x: null } },
    { def: def({ vaultRef: "lpkey_lp_dgx_x", baseUrl: "https://10.20.30.40:8000/other" }), providers: [def({ vaultRef: "lpkey_lp_dgx_x" })], vault: { lpkey_lp_dgx_x: true } },
    { def: def({ vaultRef: "lpkey_lp_dgx_x" }), providers: [def()], vault: { lpkey_lp_dgx_x: true } },
  ];
  return rows.map((r) => ({
    in: j(r),
    out: j(vaultBindingReasons(r.def, r.providers, (ref) => (ref in r.vault ? r.vault[ref]! : false))),
  }));
}

function overlayDefs(): LocalProviderDef[][] {
  const compatModels = [
    { id: "plain" },
    { id: "glm", reasoning: true, compat: { thinkingFormat: "qwen-chat-template", reasoningContentField: "reasoning", supportsReasoningEffort: false } },
    { id: "junk", compat: { thinkingFormat: "glm-native" } as never },
    { id: "v", name: "  ", vision: true, supportsTools: false, contextWindow: 32768, maxTokens: 1 },
    { id: "n", name: " Named ", reasoning: false, vision: false },
  ];
  return [
    [],
    [def()],
    [def({ enabled: false })],
    [def({ authKind: "none", vaultRef: undefined, models: compatModels })],
    [def({ authKind: "apikey", headerName: "X-API-Key" })],
    [def({ authKind: "apikey", headerName: " authorization " })],
    [def({ authKind: "apikey", headerName: "  " })],
    [def({ authKind: "apikey" })],
    [def({ authKind: "basic" })],
    [def({ authKind: "basic", ompProvider: "" })],
    [def({ vaultRef: undefined })],
    [def({ vaultRef: "missing_ref" })],
    [def(), def({ id: "lp_2" })],
    [def({ ompProvider: "anthropic" }), def({ ompProvider: "" }), def({ ompProvider: "z-last", baseUrl: "  http://x.com/v1  " }), def({ ompProvider: "a-first" })],
    [def({ authKind: "none", vaultRef: "cred_apikey_1_abc", enabled: false }), def({ authKind: "none", models: [] })],
    [def({ ompProvider: "unicode-π" }), def({ ompProvider: "ok_1", name: "Ünïcødé 名前" })],
    [def({ ompProvider: "e2", zone: "external", enclave: true })],
  ];
}

export function cases(): Record<string, Case[]> {
  const out: Record<string, Case[]> = {};

  out.sanitizeModelCompat = ([
    undefined,
    {},
    { thinkingFormat: "qwen-chat-template", reasoningContentField: "reasoning", supportsReasoningEffort: false },
    { thinkingFormat: "openai" },
    { thinkingFormat: "openrouter", supportsReasoningEffort: true },
    { thinkingFormat: "zai", reasoningContentField: "reasoning_text" },
    { thinkingFormat: "qwen", reasoningContentField: "reasoning_content" },
    { thinkingFormat: "glm-native", reasoningContentField: "reasoning" },
    { thinkingFormat: "nope" },
    { thinkingFormat: "OPENAI", reasoningContentField: "Reasoning" },
    { thinkingFormat: "", reasoningContentField: "" },
    { supportsReasoningEffort: true },
    { thinkingFormat: "qwen ", reasoningContentField: "reasoning\u200b" },
  ] as never[]).map((c) => ({ in: j(c), out: j(sanitizeModelCompat(c)) }));

  out.slugify = ["", "DGX Spark · Vienna VA", "___", "ÄÖÜ abc", "İstanbul", "\u212Aelvin", "a/b\\c", "123", "--x--", "MiXeD_Case", "😀 emoji 😀", "a  b\t\nc", "ǅ", "ﬁle", "x".repeat(300)]
    .map((s) => ({ in: s, out: slugify(s) }));

  const nows: (number | string)[] = [0, 1, 35, 36, 1_700_000_000_000, 1.9, -5, -0.5, -0, 2 ** 53, 1e21, "NaN", "Infinity", "-Infinity"];
  const names = ["Ollama Box", "", "DGX · Spark", "π", "a/b"];
  out.newLocalProviderId = nows.map((n, i) => {
    const name = names[i % names.length]!;
    const now = typeof n === "string" ? Number(n) : n;
    return { in: { name, now: n }, out: newLocalProviderId(name, now) };
  });

  out.providerModelsUrl = URLS.map((u) => ({ in: u, out: j(providerModelsUrl(u)) }));
  out.parseDiscoveredModels = parseDiscovered();
  out.hostFromBaseUrl = URLS.map((u) => ({ in: u, out: j(hostFromBaseUrl(u)) }));
  out.scanForInlineSecret = scanDefs().map((d) => ({ in: j(d), out: j(scanForInlineSecret(d)) }));
  out.validateLocalProvider = validateDefs().map((d) => ({ in: j(d), out: j(validateLocalProvider(d)) }));
  out.baseUrlOrigin = URLS.map((u) => ({ in: u, out: j(baseUrlOrigin(u)) }));
  out.localProviderOwnVaultRef = ["", "lp_dgx_x", "π", "a/b\\c", " x ", "lpkey_"].map((s) => ({ in: s, out: localProviderOwnVaultRef(s) })).concat(
    ["x".repeat(500), "😀", "lp_a_1", "UPPER"].map((s) => ({ in: s, out: localProviderOwnVaultRef(s) })),
  );
  out.vaultBindingReasons = bindingCases();

  out.HostConfirmRequired = ([
    ["https://203.0.113.9", "cred_apikey_1_abc", ["cred_apikey_1_abc is already sent to https://10.20.30.40:8000 by DGX"]],
    ["https://h", "", []],
    ["", "", []],
    ["http://[::1]:8080", "k", ["a", "b", "c"]],
    ["https://x", "ref", [""]],
    ["https://x", "ref", ["", ""]],
    ["https://π.example", "π", ["ü; ö"]],
    ["o", " ", ["r"]],
    ["o", "(none)", ["x;y"]],
    ["o", "r", ["line\nbreak"]],
  ] as [string, string, string[]][]).map(([origin, vaultRef, reasons]) => {
    const e = new HostConfirmRequired(origin, vaultRef, reasons);
    return { in: { origin, vaultRef, reasons }, out: { message: e.message, origin: e.origin, vaultRef: e.vaultRef, reasons: e.reasons } };
  });

  const runnable: [LocalProviderDef, boolean][] = [
    [def({ authKind: "none", vaultRef: undefined }), false],
    [def(), false],
    [def(), true],
    [def({ enabled: false }), true],
    [def({ enabled: false, models: [] }), false],
    [def({ models: [] }), true],
    [def({ authKind: "apikey" }), false],
    [def({ authKind: "basic" }), true],
    [def({ authKind: "basic" }), false],
    [def({ name: "", ompProvider: "openai" }), true],
    [def({ baseUrl: "ftp://x" }), true],
    [def({ authKind: "none", zone: "external", enclave: true }), true],
  ];
  out.providerRunnable = runnable.map(([d, s]) => ({ in: { def: j(d), hasSecret: s }, out: j(providerRunnable(d, s)) }));

  const entries: [LocalProviderDef, string | undefined][] = [
    [def(), "SECRET"],
    [def(), undefined],
    [def(), ""],
    [def({ authKind: "apikey", headerName: "X-API-Key" }), "K"],
    [def({ authKind: "apikey", headerName: " X-API-Key " }), "K"],
    [def({ authKind: "apikey", headerName: "AUTHORIZATION" }), "K"],
    [def({ authKind: "apikey" }), "K"],
    [def({ authKind: "bearer", headerName: "X-API-Key" }), "K"],
    [def({ authKind: "basic" }), "K"],
    [def({ authKind: "none", vaultRef: undefined, models: [{ id: "llava", vision: true }] }), "IGNORED"],
    [def({ authKind: "none", baseUrl: "  http://x/v1/  ", models: overlayDefs()[3]![0]!.models }), undefined],
    [def({ models: [] }), "S"],
    [def({ models: [{ id: "m", contextWindow: 0, maxTokens: -2.5 }] }), "S"],
  ];
  out.toOmpProviderEntry = entries.map(([d, s]) => ({ in: { def: j(d), secret: s ?? null }, out: j(toOmpProviderEntry(d, s)) }));

  const secretTables: Record<string, string>[] = [{ cred_apikey_1_abc: "SECRET-TOKEN" }, {}, { cred_apikey_1_abc: "" }];
  out.toOmpConfigOverlay = overlayDefs().flatMap((defs, i) => {
    const tables = i < 3 ? secretTables : [secretTables[0]!];
    return tables.map((t) => ({ in: { defs: j(defs.map(clean)), secrets: t }, out: j(toOmpConfigOverlay(defs, (r) => t[r])) }));
  });

  out.providerEnvVar = ([
    ["dgx-vienna", "x"],
    ["", "lp_dgx_x"],
    ["", ""],
    ["straße", "x"],
    ["ﬁle", "x"],
    ["a--b__c", "x"],
    ["-lead-", "x"],
    ["π", "x"],
    ["amazon-ergo", "x"],
    ["ıi", "x"],
    ["a.b/c\\d", "x"],
  ] as [string, string][]).map(([ompProvider, id]) => ({ in: { ompProvider, id }, out: providerEnvVar({ ompProvider, id }) }));

  out.discoveryHeaders = ([
    [{ authKind: "bearer" }, "tok"],
    [{ authKind: "apikey", headerName: "X-Api-Key" }, "tok"],
    [{ authKind: "apikey", headerName: " X-Api-Key " }, "tok"],
    [{ authKind: "apikey", headerName: "Authorization" }, "tok"],
    [{ authKind: "apikey", headerName: "AUTHORIZATION" }, "tok"],
    [{ authKind: "apikey", headerName: "   " }, "tok"],
    [{ authKind: "apikey" }, "tok"],
    [{ authKind: "bearer" }, undefined],
    [{ authKind: "bearer" }, ""],
    [{ authKind: "none" }, "tok"],
    [{ authKind: "basic" }, "tok"],
    [{ authKind: "bearer", headerName: "X-Api-Key" }, "tök π"],
  ] as [{ authKind: LocalProviderDef["authKind"]; headerName?: string }, string | undefined][]).map(([d, s]) => ({
    in: { authKind: d.authKind, headerName: d.headerName ?? null, secret: s ?? null },
    out: j(discoveryHeaders(d, s)),
  }));

  const refSets: string[][] = [["cred_apikey_1_abc"], []];
  out.toOmpRuntimeOverlay = overlayDefs().flatMap((defs, i) => {
    const sets = i < 3 ? refSets : [refSets[0]!];
    return sets.map((refs) => ({ in: { defs: j(defs.map(clean)), refs }, out: j(toOmpRuntimeOverlay(defs, new Set(refs))) }));
  });

  out.egressProposal = [
    def(),
    def({ baseUrl: "http://localhost:11434/v1", authKind: "none", vaultRef: undefined }),
    def({ authKind: "none" }),
    def({ vaultRef: undefined }),
    def({ baseUrl: "http://[::1]:8080/v1", zone: "external" }),
    def({ baseUrl: "HTTPS://API.Example.COM:8443/v1", authKind: "apikey" }),
    def({ baseUrl: "ftp://x" }),
    def({ baseUrl: "" }),
    def({ baseUrl: "http://0x7f.1/" }),
    def({ baseUrl: "http://münchen.de/" }),
    def({ baseUrl: "http://1.2.3.4.example/", authKind: "basic" }),
    def({ baseUrl: "http://[::ffff:1.2.3.4]/" }),
  ].map((d) => ({ in: j(d), out: j(egressProposal(d)) }));

  return out;
}
