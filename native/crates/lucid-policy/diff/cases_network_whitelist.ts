// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import * as W from "../../../../desktop/network_whitelist.ts";

type Case = { input: unknown; output: unknown };
const j = (x: unknown): unknown => (x === undefined ? null : JSON.parse(JSON.stringify(x)));

const e = (o: Record<string, unknown>) => ({ kind: "domain", zone: "external", scope: "always", ...o });
const st = (...es: unknown[]) => ({ version: 1, entries: es, posture: { allowAll: true, allowWebSearch: true } });

export default function cases(): Record<string, Case[]> {
  // Heterogeneous exported fns are driven with JSON inputs, so the call is deliberately unchecked.
  type Fn = (...a: never[]) => unknown;
  const call = (fn: Fn, a: unknown[]): unknown => (fn as unknown as (...x: unknown[]) => unknown)(...a);
  const one = (fn: Fn, ins: unknown[]): Case[] => ins.map((a) => ({ input: a, output: j(call(fn, [a])) }));
  const many = (fn: Fn, ins: unknown[][]): Case[] => ins.map((a) => ({ input: a, output: j(call(fn, a)) }));

  const hosts = ["", "   ", "https://API.Example.com:8443/x?y=1", "example.com/path", "HTTP://10.0.0.5", "bing.com",
    "http://[::1]:80/", "https://bücher.de/x", "ftp://user:pw@host.org/f", "C:\\Users\\x", "host:22", "mailto:a@b.com",
    "http://", "//cdn.x.com/a", "  spaced.com  ", "[", "[]", "[::1", "localhost:3000", "host:", ":80", "HTTP://[::1]:80",
    "file://C:/x", "file://C|/x", "file:///C:/x", "foo://u@/x", "file:///", "file://", "file://localhost/x", "file://host/x", "file://c:", "foo:///x", "foo://@/x", "foo://u:p@/x"];
  const ips = ["0.0.0.0", "255.255.255.255", "10.0.0.5", "256.0.0.1", "10.0.0", "example.com", " 1.2.3.4 ", "01.2.3.4",
    "1.2.3.4.5", "", "1..2.3", "1234.1.1.1", "١.٢.٣.٤"];
  const domains: [string, string][] = [["api.example.com", "api.example.com"], ["api.example.com", "www.example.com"],
    ["*.example.com", "example.com"], ["*.example.com", "a.b.example.com"], ["*.example.com", "example.com.evil.com"],
    ["*.com", "bing.com"], ["*.com", "notcom"], ["Example.COM", "example.com"], [".example.com", "example.com"], ["", "x"],
    ["*.", "x.com"], ["x.com", ""], ["*.bücher.de", "a.bücher.de"], ["**.com", "a.com"]];
  const cidrs: [string, string][] = [["10.0.0.5", "10.0.0.5"], ["10.0.0.5", "10.0.0.6"], ["10.0.0.0/8", "10.255.3.9"],
    ["10.0.0.0/8", "11.0.0.1"], ["192.168.1.0/24", "192.168.1.200"], ["0.0.0.0/0", "8.8.8.8"], ["10.0.0.0/33", "10.0.0.1"],
    ["10.0.0.0/x", "10.0.0.1"], ["10.0.0.0/8", "example.com"], ["10.0.0.1/32", "10.0.0.1"], ["10.0.0.0/", "10.0.0.1"],
    ["10.0.0.0/8.5", "10.0.0.1"], [" 10.0.0.0/8 ", "10.1.1.1"], ["x/8", "10.0.0.1"],
    ["10.0.0.0/0x8", "10.0.0.1"], ["10.0.0.0/1e1", "10.0.0.1"], ["10.0.0.0/+8", "10.0.0.1"], ["10.0.0.0/-1", "10.0.0.1"], ["10.0.0.0/ 8", "10.0.0.1"],
    ["10.0.0.0/08", "10.1.1.1"], ["10.0.0.0/0", "10.0.0.1"], ["10.0.0.0/32", "10.0.0.1"], ["10.0.0.0/0b11", "10.0.0.1"], ["10.0.0.0/1_0", "10.0.0.1"]];
  const projects = ["C:/Work/App/", "C:\\Work\\App\\", "  /home/x  ", "", "/", "\\\\", "/ÄBC/déf//", "a/\\/b/", "MiXeD", "/x/ "];
  const proj = e({ id: "p", pattern: "*.example.com", scope: "project", project: "C:/work/app" });
  const loop = e({ id: "l", pattern: "*.example.com", scope: "loop" });
  const ipE = e({ id: "ip", kind: "ip", pattern: "10.0.0.0/8", zone: "internal" });
  const matchIns: unknown[][] = [
    [st(e({ id: "1", pattern: "*.example.com" })), "https://api.example.com/x", {}],
    [st(ipE), "http://10.1.2.3:9000", {}],
    [st(ipE), "http://11.1.2.3", {}],
    [st(proj), "https://api.example.com", { project: "C:/WORK/app/" }],
    [st(proj), "https://api.example.com", { project: "C:/work/other" }],
    [st(proj), "https://api.example.com", {}],
    [st(loop), "https://api.example.com", { loop: true }],
    [st(loop), "https://api.example.com", { loop: false }],
    [null, "https://example.com", {}],
    [st(), "https://example.com", {}],
    [st(e({ id: "x", pattern: "" }), e({ id: "ok", pattern: "example.com" })), "https://example.com", {}],
    [st(e({ id: "1", pattern: "example.com" })), "", {}],
    [st(e({ id: "1", pattern: "a.com" }), e({ id: "2", pattern: "*.a.com" })), "a.com", {}],
    // project that normalizes to empty: never matches (TS tests !proj AFTER normProject)
    ...["/", "  ", "\\", "//", " / "].flatMap((p): unknown[][] => [
      [st(e({ id: "p", pattern: "*.example.com", scope: "project", project: p })), "https://api.example.com", { project: p }],
      [st(e({ id: "p", pattern: "*.example.com", scope: "project", project: p })), "https://api.example.com", { project: "/work" }],
      [st(e({ id: "p", pattern: "*.example.com", scope: "project", project: "/work" })), "https://api.example.com", { project: p }],
    ]),
  ];
  const budgets: unknown[][] = [[0, null], [999, null], [0, 3], [2, 3], [3, 3], [4, 3], [0, 0], [2.5, 3], [-1, 0], [3, 2.9]];
  const raws: unknown[] = [null, {}, { entries: [] }, { entries: "x" }, [],
    { entries: [{ id: "a", pattern: " example.com ", kind: "weird", zone: "nope", scope: "bogus" }, { pattern: "no-id" }, { id: "b" }, "junk", null] },
    { entries: [{ id: "a", pattern: "x.com", auth: { kind: "jwt", vaultRef: "c1", username: "u", header: "H", note: "n", secret: "S" } },
      { id: "b", pattern: "y.com", auth: { kind: "jwt" } }, { id: "c", pattern: "z.com", auth: { kind: "nope", vaultRef: "r" } }] },
    { entries: [{ id: "a", pattern: "x", kind: "ip", zone: "internal", scope: "loop", project: "/p", callBudget: 3.7, addedAt: 12.5 }] },
    { entries: [{ id: "a", pattern: "x", callBudget: -1 }, { id: "b", pattern: "y", callBudget: "3" }, { id: "", pattern: "z" }] },
    { entries: [{ id: "a", pattern: "x", scope: "projct" }, { id: "b", pattern: "y", callBudget: "5" }, { id: "c", pattern: "z", callBudget: null, scope: null }] },
    { entries: [{ id: "a", pattern: "x", localAddress: true, loopbackAddress: false, noLookup: "true" }, { id: "b", pattern: "  ", scope: 5 }, { id: "d", pattern: "y".repeat(300), scope: "nope" }] },
    { posture: { allowAll: false }, entries: [{ id: "ü", pattern: "bücher.de", project: 5 }] },
    { posture: { allowAll: "no", allowWebSearch: false } },
  ];
  const postures: unknown[] = [null, {}, { allowAll: false }, { allowWebSearch: false, junk: 1 }, { allowAll: "yes" },
    { allowAll: false, allowWebSearch: false }, [], "str", 0, { allowAll: 1, allowWebSearch: null }];
  const base = st(e({ id: "1", pattern: "a.com" }), e({ id: "2", pattern: "b.com" }));
  const setIns: unknown[][] = [[base, {}], [base, { allowAll: false }], [base, { allowWebSearch: false }],
    [base, { allowAll: false, allowWebSearch: false }], [st(), { allowAll: true }], [{ ...base, posture: { allowAll: false, allowWebSearch: false } }, {}],
    [{ ...base, posture: { allowAll: false, allowWebSearch: false } }, { allowAll: true }], [st(), {}], [base, { allowAll: false, allowWebSearch: true }],
    [{ version: 1, entries: [], posture: { allowAll: false, allowWebSearch: true } }, { allowWebSearch: false }]];
  const upIns: unknown[][] = [[st(), e({ id: "1", pattern: "a.com" })], [base, e({ id: "1", pattern: "c.com" })],
    [base, e({ id: "3", pattern: "c.com" })], [base, e({ id: "", pattern: "c.com" })], [base, e({ id: "4", pattern: "  " })],
    [base, e({ id: "5", pattern: " d.com ", kind: "ip", scope: "loop", callBudget: 2.2 })],
    [base, e({ id: "6", pattern: "e.com", auth: { kind: "pem", vaultRef: "v" } })],
    [base, e({ id: "7", pattern: "f.com", auth: { kind: "pem" } })], [st(), e({ id: "ü", pattern: "ü.de" })],
    [base, e({ id: "2", pattern: "b2.com", scope: "project", project: "C:\\x" })]];
  const rmIns: unknown[][] = [[base, "1"], [base, "2"], [base, "3"], [base, ""], [st(), "1"],
    [st(e({ id: "1", pattern: "a" }), e({ id: "1", pattern: "b" })), "1"], [base, "ü"], [base, "1 "], [base, " 2"], [base, "12"],
    [{ ...base, posture: { allowAll: false, allowWebSearch: false } }, "1"]];

  hosts.push("2001:db8::1", "[::1]:3000", "http://[::ffff:10.0.0.1]:8/", "http://010.0.0.1/", "3405803785", "example.de../", "1.2.3.4..",
    "example.com:8443/docs", "user@example.com/x", "example.com?x=a.org", "example.com\\a.org", "a b.example.com", "http://256.1.1.1/",
    "https://ex%61mple.com/", "https://example\u3002com/", "https:////y.test", "HTTP:/x.test", "name:abc", "build01:443", "a.b:x",
    "localhost.:80", "\texa\nmple.com", "ws://s.test", "u".repeat(1012) + "@example.com", "u".repeat(1013) + "@example.com",
    "https://" + "u".repeat(1012) + "@example.com", "https://" + "u".repeat(1013) + "@example.com",
    "\u00fc".repeat(1013) + "@example.com", "\ud83d\ude00".repeat(507) + "@example.com");
  const entries = ["", " ", "*", "*.", ".", "build01:443x", "name:", "name:80", "https:/exa mple.org", "metadata", "fd00:42::42", "169.254.42.42", "example.com", "*.example.com", ".example.com", "EXAMPLE.com.", "example.com:443",
    "https://example.com/x", "http://", "exa mple.com", "*example.com", "api.*.example.com", "a_b-c", "b\u00fccher.example", "build01:443",
    "10.0.0.0/8", " 10.1.0.0/16 ", "10.0.0.0/33", "10.0.0.0/x", "*.10.0.0.0/8", "fd00::/8", "fd00::5", "[fd00::5]", "[fd00::5]:80",
    "example.com/path", "10.0.0.1", "127.1", "~/x", "/abs", "\\\\srv", "name:abc", "ftp://files.test", "https://[::1]/x", "a..b"];
  const canonical = ["", "example.com", "169.254.169.254", "169.254.170.2", "169.254.170.23", "100.100.100.200", "10.0.0.1",
    "fd00:ec2::254", "fd00:ec2::23", "fd20:ce::254", "fd00:c1::a9fe:a9fe", "metadata.google.internal", "metadata.goog",
    "::ffff:a9fe:a9fe", "64:ff9b::a9fe:a9fe", "::ffff:a00:1", "64:ff9b::cb00:7109", "64:ff9b:1::a00:1", "::", "::1", "1::", "2001:db8::1",
    "fe80::1", "1:2:3:4:5:6:7:8"];
  const lists = [null, {}, { deniedHosts: ["example.com"] }, { allowedHosts: ["example.com"] }, { allowedHosts: ["*.example.com"] },
    { allowedHosts: ["", " "] }, { deniedHosts: ["10.0.0.0/8", "fd00::5"] }, { deniedHosts: ["exa mple.com"] }, { allowedHosts: [5] },
    { deniedHosts: "example.com" }, { allowedHosts: ["api.example.com"], deniedHosts: ["example.com"] }];
  const targets = ["https://example.com/", "https://api.example.com./", "https://notexample.com/", "user@example.com/x",
    "http://[::ffff:10.1.2.3]/", "http://[fd00::5]:8080/", "not a url", "ftp://example.com/x"];
  const meta = [e({ id: "c", kind: "ip", pattern: "169.254.0.0/16" }), e({ id: "w", pattern: "*.internal" })];
  for (const url of ["http://169.254.169.254/", "http://metadata.google.internal/", "http://169.254.1.1/", "http://a.internal/"]) {
    matchIns.push([st(...meta), url, {}], [st(...meta, e({ id: "x", kind: "ip", pattern: "169.254.169.254" })), url, {}]);
  }

  return {
    normalizeHost: one(W.normalizeHost, hosts),
    parseHostEntry: one(W.parseHostEntry, entries),
    ipv4Of: one(W.ipv4Of, canonical),
    ipv6Groups: one(W.ipv6Groups, canonical),
    isMetadataHost: one(W.isMetadataHost, canonical),
    managedHostProblem: many(W.managedHostProblem, lists.flatMap((l) => targets.map((t) => [l, t]))),
    isIpv4: one(W.isIpv4, ips),
    ipv4ToInt: one(W.ipv4ToInt, ips),
    matchDomain: many(W.matchDomain, domains),
    matchIp: many(W.matchIp, cidrs),
    normProject: one(W.normProject, projects),
    whitelistMatch: many(W.whitelistMatch, matchIns),
    whitelistVerdict: many(W.whitelistVerdict, matchIns),
    withinCallBudget: many(W.withinCallBudget, budgets),
    sanitizeStore: one(W.sanitizeStore, raws),
    sanitizePosture: one(W.sanitizePosture, postures),
    setPosture: many(W.setPosture, setIns),
    upsertEntry: many(W.upsertEntry, upIns),
    removeEntry: many(W.removeEntry, rmIns),
    emptyStore: [{ input: [], output: j(W.emptyStore()) }],
  };
}
