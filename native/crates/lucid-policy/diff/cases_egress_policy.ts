// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/egress_policy.ts (the pure functions). A TS throw is recorded as
// {"throws": true}; the Rust test expects the prompting answer there.

import * as e from "../../../../desktop/egress_policy.ts";

type Case = { input: unknown; output: unknown };

const attempt = (f: () => unknown): unknown => {
  try { return f(); } catch { return { throws: true }; }
};

const URLS = [
  "", "   ", "https://Example.com/path?q=1", "http://sub.host.io:8080/x", "example.com/a", "EXAMPLE.COM", "example.com:443", "localhost:3000",
  "http://localhost", "http://[::1]:8/", "http://[2606:4700::1111]/", "http://0x7f.1/", "http://2130706433/", "http://8.8.8.8", "http://10.0.0.1",
  "http://100.64.1.1", "http://172.32.0.1", "http://169.254.9.9", "https://evil.ru./", "https://bank.example./", "https://bank.example/x",
  "https://in.test", "https://out.test", "https://BANK.example@good.test/", "https://good.test@bank.example/", "http://build01", "http://a.local",
  "http://a.lan", "http://a.internal", "http://a.home", "https://baidu.cn", "https://claude.ai", "https://z.us", "https://x.中国", "https://é.fr",
  "file:///etc/passwd", "file://host/share", "data:text/html,x", "about:blank", "javascript:alert(1)", "//proto.relative/x", "/abs/path", "~/x",
  "C:\\x", "\\\\srv\\share", " https://spaced.test/ ", "http://exa mple.com", "http://[bad", "ftp://files.test", "ws://s.test", "https://",
  "https:///three.test", "https:one.test", "http://a.test\\@b.test", "http://%65vil.test/", "http://ⓔxample.com", "not a url", "::::", "?q", "#f",
  "\ufefffoo.test", "foo.test\u0085bar",
];
const MANAGED: (string | null)[] = [
  null, "{}", '{"deniedHosts":[" BANK.example ","",  "in.test"]}', '{"allowedHosts":["in.test","github.com"]}', '{"allowedHosts":["", " "]}',
  '{"allowedHosts":[]}', '{"disableDangerMode":true}', '{"disableDangerMode":0,"deniedHosts":null}', '{"deniedHosts":"bank.example"}',
  '{"allowedHosts":[7]}', '{"allowedHosts":"in.test"}', '{"allowedHosts":["in.test"],"deniedHosts":["in.test"]}',
];
const STORES: e.EgressStore[] = [
  {}, { dangerMode: true }, { allowHosts: ["in.test", "out.test", "bank.example", "IN.TEST ", "in.test"] },
  { dangerMode: true, alwaysAskHosts: ["bank.example", "Good.test"], allowHosts: ["bank.example"] },
];
const CHOICES: e.EgressChoice[] = ["allow-once", "allow-site", "ask-site", "danger", "deny"];
const WHITELIST = {
  version: 1,
  posture: { allowAll: true, allowWebSearch: true },
  entries: [
    { id: "1", kind: "domain", pattern: "*.test", zone: "external", scope: "loop" },
    { id: "2", kind: "domain", pattern: "bank.example", zone: "external", scope: "always" },
    { id: "3", kind: "ip", pattern: "10.0.0.0/8", zone: "internal", scope: "always" },
    { id: "4", kind: "domain", pattern: "::1", zone: "internal", scope: "always" },
  ],
} as const;

const norm = (s: e.EgressStore) => ({ dangerMode: s.dangerMode ?? false, allowHosts: s.allowHosts ?? [], alwaysAskHosts: s.alwaysAskHosts ?? [] });

export default function cases(): Record<string, Case[]> {
  const out: Record<string, Case[]> = {};
  out.url = URLS.map((url) => ({
    input: { url },
    output: {
      host: e.extractHost(url), local: e.isLocalFileTarget(url), allowAll: e.egressAllowAllVerdict(url),
      lan: e.isPrivateOrLanHost(url), foreign: e.isForeignTld(url),
      verdicts: STORES.map((s) => e.egressVerdict(s, url)),
      applied: CHOICES.map((c) => e.applyEgressChoice(STORES[3]!, url, c)),
    },
  }));
  out.managed = MANAGED.map((managed) => {
    const m = managed === null ? undefined : JSON.parse(managed);
    return {
      input: { managed },
      output: {
        clamped: STORES.map((s) => attempt(() => norm(e.clampEgress(s, m)))),
        posture: [true, false].map((allowAll) => e.clampPosture({ allowAll, allowWebSearch: true }, m)),
        entries: URLS.map((url) => e.egressWhitelistEntry(WHITELIST as never, url, m, { loop: false })?.id ?? null),
        loopEntries: URLS.map((url) => e.egressWhitelistEntry(WHITELIST as never, url, m, { loop: true })?.id ?? null),
      },
    };
  });
  out.fixed = [{ input: { urls: URLS, whitelist: WHITELIST }, output: null }];
  return out;
}
