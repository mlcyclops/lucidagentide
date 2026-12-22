// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import * as m from "../../../desktop/lockdown_route.ts";

type Case = { input: unknown; output: unknown };
const nul = (v: unknown) => (v === undefined ? null : v);

const PROV: m.EnclaveProviderRef[] = [
  { ompProvider: "DGX-Spark", enabled: true, enclave: true, baseUrl: "http://192.0.2.21:8000/v1" },
  { ompProvider: "ollama-local", enabled: true, baseUrl: "http://localhost:11434/v1" },
  { ompProvider: "dgx-off", enabled: false, enclave: true, baseUrl: "http://10.0.0.99:8000/v1" },
  { ompProvider: "ëncläve", enabled: true, enclave: true, baseUrl: "https://[FE80::1]:9/x" },
  { ompProvider: "", enabled: true, enclave: true, baseUrl: "ftp://files.example.com" },
  { ompProvider: "dgx-spark", enabled: true, enclave: true },
];
const provSets: [m.EnclaveProviderRef[] | null, boolean][] = [
  [null, false], [[], false], [PROV, false], [PROV, true], [PROV.slice(0, 1), false], [PROV.slice(1, 3), false],
  [PROV.slice(3), false], [[PROV[0]!, PROV[0]!], false], [PROV.slice(4), false], [PROV.slice(5), true],
];

const routeVals = ["", "asksage", "AskSage-openai/x", "asksage-query/rag", "dgx-spark/glm", "DGX-SPARK/glm", "ollama-local/asksage-clone",
  "/asksage", "x/asksage/y", "ëncläve/m", "glm-5.3-flash", "dgx-off/m"];
const urls = [null, "", "http://localhost:1", "HTTPS://Example.COM/a", "http://[::1]:8084", "ftp://x.y", "not a url",
  "  http://127.0.0.1:9  ", "http://ドメイン.テスト/", "https://user:pw@h.example:8443/p", "file:///C:/x", "http://192.0.2.21:8000/v1",
  // hosts `new URL` rejects (finding 3), huge label (4), number forms, ports, %-escapes (17)
  "http://xn--x.localhost/", "http://%ff.localhost/", "http://a.xn--/", "http://\uFFFD/", "http://a\u200Db.com/", "http://\u0301a.com/",
  `http://${"a".repeat(40_000)}\u{1F600}.com/`, "http://0x7f.1/", "http://127.1:80/", "http://1.2.3.4.5/", "http://%41.com/", "http://[::1]:99999/",
  "http://host:65536/", "http://host:0080/", "http://999.1.1.1/", "http://0300.0250.0.1/", "http://a..b/", "http://-a.com/", "file://C:/x"];
const hosts = ["localhost", "LOCALHOST", "a.localhost", "127.0.0.1", "127.255.255.255", "127.1", "128.0.0.1", "::1", "[::1]",
  "localhost.example", "", "127.0.0.1000", "xn--x.localhost", "%ff.localhost", "a.xn--", "\uFFFD.localhost", "x.localhost.", "localhost.", "0x7f.1", "127.0.0.1:80", "[::1]:80"];
const egress = [null, "", "http://localhost:5173/", "HTTP://127.0.0.1/", "http://192.0.2.21:8000/v1/models", "https://example.com/",
  "localhost docs", "//localhost/x", "http://[::1]/", "https://fe80::1/", "http://10.0.0.99:8000/", "http://a.localhost:3/",
  "http://xn--x.localhost/", "http://%ff.localhost/", "http://a.xn--/", "http://\uFFFD.localhost/", "http://a\u200Db.localhost/", "http://\u0301a.localhost/",
  "http://0x7f.1/", "http://127.1:80/", "http://localhost:99999/", "http://%6cocalhost/", "http://LOCALHOST./", "http://127.0.0.1%2f@evil.com/"];
const voice: [boolean, m.VoiceKind, string, string | null][] = [
  [false, "tts", "elevenlabs", null], [true, "tts", "elevenlabs", null], [true, "stt", "elevenlabs", null], [true, "music", "elevenlabs", null],
  [true, "tts", "openai-tts", "https://api.openai.com"], [true, "stt", "whisper", "http://localhost:9000"], [true, "stt", "whisper", "not a url"],
  [true, "stt", "whisper", "https://stt.example.com"], [true, "stt", "whistle", null], [true, "tts", "dots-tts", "http://192.0.2.21:8084"],
  [true, "tts", "mystery-tts-ünïcode-with-a-very-long-name-over-forty-chars-xxxxxxxx", "http://localhost:1"], [true, "music", "local-tts", null],
  [true, "tts", "local-tts", "http://[::1]:8880"], [true, "stt", "", null],
];

export default function cases(): Record<string, Case[]> {
  const hostArr = [...m.enclaveHostSet(PROV, false)];
  return {
    isAsksageRouted: routeVals.map((v) => ({ input: v, output: m.isAsksageRouted(v) })),
    enclaveProviderSet: provSets.map(([p, l]) => ({ input: { providers: p, managedLocked: l }, output: [...m.enclaveProviderSet(p, l)] })),
    isLockdownRoutable: routeVals.flatMap((v) => [[] as string[], ["dgx-spark", "ëncläve"]].map((set) => ({ input: { value: v, enclaveProviders: set }, output: m.isLockdownRoutable(v, new Set(set)) }))),
    lockdownToggleDecision: [false, true].flatMap((enable) => [false, true].flatMap((asksageConfigured) => [false, true].flatMap((managedLocked) =>
      [null, PROV.slice(1, 3), PROV.slice(0, 1)].map((providers) => {
        const input = { enable, asksageConfigured, providers, managedLocked };
        const d = m.lockdownToggleDecision(input);
        return { input, output: { ok: d.ok, reason: nul(d.reason) } };
      })))),
    httpHost: urls.map((u) => ({ input: u, output: m.httpHost(u) })),
    isLoopbackHost: hosts.map((h) => ({ input: h, output: m.isLoopbackHost(h) })),
    enclaveHostSet: provSets.map(([p, l]) => ({ input: { providers: p, managedLocked: l }, output: [...m.enclaveHostSet(p, l)] })),
    lockdownEgressExempt: egress.map((t) => ({ input: { target: t, enclaveHosts: hostArr }, output: m.lockdownEgressExempt(t, new Set(hostArr)) })),
    lockdownVoiceVerdict: voice.map(([locked, kind, engine, url]) => ({ input: { locked, kind, engine, url, enclaveHosts: hostArr }, output: m.lockdownVoiceVerdict(locked, kind, engine, url, new Set(hostArr)) })),
  };
}
