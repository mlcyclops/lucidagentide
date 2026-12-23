// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/egress_policy.ts (the pure functions).

import * as e from "../../../../desktop/egress_policy.ts";
import { isLocalFileTarget } from "../../../../desktop/local_file_target.ts";

type Case = { input: unknown; output: unknown };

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
  "2001:db8::1", "[::1]:3000", "http://[::ffff:10.0.0.1]/", "http://[::ffff:203.0.113.9]/", "http://[64:ff9b::169.254.169.254]/",
  "http://[fe80::1]/", "http://[fec0::1]/", "http://[fd00::5]:8080/", "[::]", "::g", "http://metadata.google.internal./", "metadata.goog",
  "http://169.254.169.254/latest/", "https://example.de../", "https://a.test../", "http://1.2.3.4../", "https://./", "http://256.1.1.1/",
  "example.com:8443/docs", "user@example.com/x", "3405803785", "127.1", "http://010.0.0.1/", "https://ex%61mple.com/",
  "https://\uff45\uff58\uff41\uff4d\uff50\uff4c\uff45.com/", "https://example\u3002com/", "example.com\\example.org", "host:22",
  "name:abc", "app.localhost:3000", "HTTP:/x.test", "https:////y.test", "wss://example.com/live", "ftp://printer.local/x",
  "\t exa\nmple.com", "\u00a0example.com\u00a0", "a_b.test", "*.example.com", "example.com.:443", "http://notexample.com",
  "https://www.example.com/", "https://api.example.org/", "http://10.1.2.3:9000/",
];
const MANAGED: (string | null)[] = [
  null, "{}", '{"deniedHosts":[" BANK.example ","",  "in.test"]}', '{"allowedHosts":["in.test","github.com"]}', '{"allowedHosts":["", " "]}',
  '{"allowedHosts":[]}', '{"disableDangerMode":true}', '{"disableDangerMode":0,"deniedHosts":null}', '{"deniedHosts":"bank.example"}',
  '{"allowedHosts":[7]}', '{"allowedHosts":"in.test"}', '{"allowedHosts":["in.test"],"deniedHosts":["in.test"]}',
  '{"deniedHosts":["*.org","10.0.0.0/8","[fd00::5]","https://example.com","b\u00fccher.example"]}',
  '{"allowedHosts":["*.example.com","localhost:3000",".in.test"]}', '{"deniedHosts":["exa mple.com"]}', '{"deniedHosts":["fd00::/8"]}',
];
const STORES: e.EgressStore[] = [
  {}, { dangerMode: true }, { allowHosts: ["in.test", "out.test", "bank.example", "IN.TEST ", "in.test"] },
  { dangerMode: true, alwaysAskHosts: ["bank.example", "Good.test"], allowHosts: ["bank.example"] },
  { allowHosts: ["*.in.test", "Example.com:443", ".localhost", "10.0.0.0/8", "exa mple.com", "*example.com", "metadata.goog", "*.internal", "http://[::1]:5/"],
    alwaysAskHosts: ["*.org", "good.test.", "https://bank.example/x", "fd00::/8", "exa mple.com"] },
  { dangerMode: true, unreadable: true, allowHosts: ["in.test"] },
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
    { id: "5", kind: "ip", pattern: "169.254.0.0/16", zone: "internal", scope: "always" },
    { id: "6", kind: "domain", pattern: "*.internal", zone: "internal", scope: "always" },
    { id: "7", kind: "domain", pattern: "metadata.goog", zone: "internal", scope: "always" },
    { id: "8", kind: "domain", pattern: "*.example.com", zone: "external", scope: "always" },
  ],
} as const;

const norm = (s: e.EgressStore) => ({ dangerMode: s.dangerMode ?? false, allowHosts: s.allowHosts ?? [], alwaysAskHosts: s.alwaysAskHosts ?? [], unreadable: s.unreadable ?? false });

/** One letter per URL: the layer that allowed it (W, A, H), or "." for a prompt. */
const decisions = (managed: unknown, egress: e.EgressStore, allowAll: boolean): string => URLS.map((url) => {
  const whitelist = { ...WHITELIST, posture: { ...WHITELIST.posture, allowAll } };
  const d = e.egressDecide({ url, whitelist: whitelist as never, egress, managed: managed as never });
  return d.verdict === "prompt" ? "." : d.via === "whitelist" ? "W" : d.via === "allow-all" ? "A" : "H";
}).join("");

export default function cases(): Record<string, Case[]> {
  const out: Record<string, Case[]> = {};
  out.url = URLS.map((url) => ({
    input: { url },
    output: {
      host: e.extractHost(url), local: isLocalFileTarget(url), allowAll: e.egressAllowAllVerdict(url),
      lan: e.isPrivateOrLanHost(url), foreign: e.isForeignTld(url),
      verdicts: STORES.map((s) => e.egressVerdict(s, url)),
      applied: [STORES[3]!, STORES[4]!].flatMap((s) => CHOICES.map((c) => norm(e.applyEgressChoice(s, url, c)))),
    },
  }));
  out.managed = MANAGED.map((managed) => {
    const m = managed === null ? undefined : JSON.parse(managed);
    return {
      input: { managed },
      output: {
        clamped: STORES.map((s) => norm(e.clampEgress(s, m))),
        decisions: STORES.flatMap((s) => [true, false].map((allowAll) => decisions(m, s, allowAll))),
        posture: [true, false].map((allowAll) => e.clampPosture({ allowAll, allowWebSearch: true }, m)),
        entries: URLS.map((url) => e.egressWhitelistEntry(WHITELIST as never, url, m, { loop: false })?.id ?? null),
        loopEntries: URLS.map((url) => e.egressWhitelistEntry(WHITELIST as never, url, m, { loop: true })?.id ?? null),
      },
    };
  });
  out.fixed = [{ input: { urls: URLS, whitelist: WHITELIST, stores: STORES }, output: null }];
  return out;
}
