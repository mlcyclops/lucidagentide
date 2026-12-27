// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Regenerates tests/fixtures/egress_branch.json from the TypeScript on THIS branch (harness/runs/egress_proxy.ts,
// desktop/egress_policy.ts, desktop/network_whitelist.ts as checked out), so tests/diff_egress_branch.rs can say,
// case by case, where the Rust proxy decides as the TypeScript does and where it is stricter.
// Run: bun native/crates/lucid-policy/diff/gen_egress_branch.ts
//
// The store files are read by the real `loadEgress` and `loadWhitelist`, which take the home folder at process
// start: each pair of files is written under a scratch HOME and decided in a child Bun.
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { buildRefusal, decideEgress, egressBlockAudit, hostFromAbsoluteUri, normalizeHost, parseDnsQuestion, type DecideFn, type ProxyEvent } from "../../../../harness/runs/egress_proxy.ts";
import { egressDecide, loadEgress, type EgressStore } from "../../../../desktop/egress_policy.ts";
import { loadWhitelist, type WhitelistStore } from "../../../../desktop/network_whitelist.ts";

/** What a child asks the proxy for: a DNS name or a CONNECT target. */
const TARGETS = [
  "pypi.org", "github.com", "allowed.example", "sub.allowed.example", "pinned.example", "sub.pinned.example", "other.example", "listed.example",
  "attacker.cn", "example.de", "shop.co.uk", "x.io", "claude.ai", "z.us", "in.test", "a.in.test", "out.test",
  "localhost", "app.localhost", "build01", "printer.local", "a.lan", "a.internal", "a.home", "metadata.google.internal", "metadata.goog",
  "127.0.0.1", "10.1.2.3", "192.168.0.5", "172.16.9.9", "100.64.1.1", "169.254.169.254", "169.254.9.9", "8.8.8.8", "1.1.1.1", "0.0.0.0",
  "::1", "[::1]:443", "2001:db8::1", "[2001:db8::1]:443", "[fd00::5]:8080", "fe80::1", "[::ffff:10.0.0.1]:80", "[::ffff:203.0.113.9]:443", "::",
  "[fd00:ec2::254]:80", "PyPI.org:443", "example.com.", "example.com..", "EXAMPLE.COM", "allowed.example:8443", "Allowed.Example.",
  "bad host", "a/b", "", "   ", "\u0000", "example.de@example.com", "example.com#.example.de", "example.com?.example.de", "0x7f.1", "2130706433",
  "127.1", "010.0.0.1", "example.com:99999", "example.xn--p1ai", "xn--80ak6aa92e.com", "b\u00fccher.example", "a_b.test", "*.example.com",
  "host:22", "name:abc", "[::1", "[::1]x", "\texample.com", `${"a".repeat(250)}.example`, "example.com\\example.org",
  "x.other.example", "metadata", "8.8.4.4", "example.org", "api.example.org", "fd00::5", "[::1]", "169.254.170.2", "100.100.100.200",
];

/** `~/.omp/lucid-egress.json`; null: no file. */
const EGRESS: (string | null)[] = [
  null,
  "{}",
  '{"allowHosts":["allowed.example","in.test"],"alwaysAskHosts":["pinned.example"]}',
  '{"dangerMode":true,"alwaysAskHosts":["pinned.example"]}',
  '{"dangerMode":true,"allowHosts":["pinned.example"],"alwaysAskHosts":["pinned.example"]}',
  "not json",
  "[]",
  "null",
  '{"allowHosts":"allowed.example"}',
  '{"dangerMode":"yes"}',
  '{"allowHosts":["*.in.test","Allowed.Example","pypi.org:443"," out.test ","10.0.0.0/8","https://github.com/x"]}',
  '{"dangerMode":true,"alwaysAskHosts":["*.org",7]}',
  '{"dangerMode":true,"alwaysAskHosts":["Pinned.Example"]}',
  '{"allowHosts":["::1","[2001:db8::1]","fd00::5","metadata.goog","169.254.169.254"]}',
  '{"dangerMode":1}',
];

/** `~/.omp/lucid-whitelist.json`; null: no file (Allow all websites is then on). */
const WHITELIST: (string | null)[] = [
  null,
  '{"posture":{"allowAll":false,"allowWebSearch":false}}',
  JSON.stringify({
    version: 1,
    posture: { allowAll: false, allowWebSearch: false },
    entries: [
      { id: "1", kind: "domain", pattern: "*.listed.example", zone: "external", scope: "always" },
      { id: "2", kind: "ip", pattern: "10.0.0.0/8", zone: "internal", scope: "always" },
      { id: "3", kind: "domain", pattern: "attacker.cn", zone: "external", scope: "always" },
      { id: "4", kind: "domain", pattern: "pinned.example", zone: "external", scope: "always" },
      { id: "5", kind: "domain", pattern: "*.internal", zone: "internal", scope: "always" },
      { id: "6", kind: "domain", pattern: "in.test", zone: "external", scope: "loop" },
    ],
  }),
  "not json",
  '{"posture":{"allowAll":"no"}}',
  JSON.stringify({
    posture: { allowAll: false },
    entries: [
      { id: "1", kind: "domain", pattern: "::1" },
      { id: "2", kind: "domain", pattern: "https://github.com/x" },
      { id: "3", kind: "domain", pattern: "EXAMPLE.de:443" },
      { id: "4", kind: "domain", pattern: ".other.example" },
      { id: "5", kind: "ip", pattern: "0x7f.1" },
      { id: "6", kind: "ip", pattern: " 8.8.8.8 " },
      { id: "7", kind: "ip", pattern: "169.254.0.0/16" },
      { id: "8", kind: "domain", pattern: "*.goog" },
      { id: "9", kind: "domain", pattern: "*.xn--p1ai" },
      { id: "10", kind: "domain", pattern: "z.us", scope: "soon" },
      { id: "11", kind: "ip", pattern: "::ffff:8.8.4.4" },
      { id: "12", kind: "domain", pattern: "*.", callBudget: -1 },
      { id: "13", kind: "domain", pattern: "x.io", callBudget: "many" },
      { id: "14", kind: "ip", pattern: "100.100.100.200" },
      { id: "15", kind: "domain", pattern: "fd00::5", scope: "project", project: "/p" },
    ],
  }),
];

/** `security.egress` of the policy file; null: none. */
const MANAGED: (object | null)[] = [
  null,
  { deniedHosts: ["github.com", "10.1.2.3", " Pinned.Example "] },
  { allowedHosts: ["allowed.example", "pypi.org"] },
  { disableDangerMode: true },
  { allowedHosts: ["*.example", "PyPI.org", "10.0.0.0/8", "::1", "x.io"] },
  { deniedHosts: ["*.example", "example.org"], allowedHosts: [] },
];

/** What `decideEgress` can answer, as `action|reason|via`; a decision is written as its place in this list. */
const OUTCOMES = [
  "allow|allowed|whitelist", "allow|allowed|allow-all", "allow|allowed|host", "deny|prompt-not-auto-allowed|host",
  "deny|unparseable-host|fail-closed", "deny|decision-error|fail-closed",
];

/** `defaultDecide` of egress_proxy.ts with the lists handed in: the same URL goes to the same `egressDecide`. */
function brain(whitelist: WhitelistStore, egress: EgressStore, managed: object | null): DecideFn {
  return (host) => {
    const url = host.includes(":") && !host.startsWith("[") ? `https://[${host}]/` : `https://${host}/`;
    const d = egressDecide({ url, whitelist, egress, managed: managed ?? undefined });
    return { verdict: d.verdict, via: d.via };
  };
}

if (process.argv[2] === "--child") {
  // HOME is the scratch one: the files are the case's.
  const whitelist = loadWhitelist();
  const egress = loadEgress();
  const out = MANAGED.map((managed) => {
    const decide = brain(whitelist, egress, managed);
    return TARGETS.map((t) => {
      const d = decideEgress(t, decide);
      return OUTCOMES.indexOf(`${d.action}|${d.reason}|${d.via}`);
    });
  });
  console.log(JSON.stringify(out));
  process.exit(0);
}

const hex = (b: Uint8Array): string => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");

function query(name: string, tail: number[] = [0, 1, 0, 1]): Uint8Array {
  const body: number[] = [];
  for (const l of name.split(".").filter(Boolean)) { body.push(l.length); for (const ch of l) body.push(ch.charCodeAt(0)); }
  return Uint8Array.from([0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0, ...body, 0, ...tail]);
}

const PACKETS: Uint8Array[] = [
  query("example.com"), query("a.b.c.pypi.org"), query("PyPI.org"), new Uint8Array(5), new Uint8Array(12),
  Uint8Array.from([0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0xc0, 0x0c]), // a compression pointer
  Uint8Array.from([0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 5, 0x61, 0x62]), // a label cut short
  Uint8Array.from([0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0, 0]), // the root name, no type or class
  Uint8Array.from([0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1]), // the root name
  query("example.com", []), // no type or class
  query("example.com", [0, 65, 0, 1]), // HTTPS
  query("example.com", [0, 255, 0, 1]), // every type
  query("example.com", [0, 1, 0, 1, 0x73, 0x6d]), // bytes after the question
  (() => { const q = query("example-com"); q[20] = 0x2e; return q; })(), // one label with a dot in it
  (() => { const q = query("exa mple.com"); return q; })(), // a space in a label
  (() => { const q = query("example.com"); q[2] = 0x81; return q; })(), // a response, not a query
  (() => { const q = query("example.com"); q[5] = 2; return q; })(), // two questions announced
  (() => { const q = query("example.com"); q[13] = 0xff; return q; })(), // a byte above ASCII in a label
];

const LINES = [
  "GET http://evil.example/path HTTP/1.1", "GET /relative HTTP/1.1", "GET http://Evil.Example:8080/ HTTP/1.1", "GET ftp://files.example/x HTTP/1.1",
  "BREW http://[nope HTTP/1.1", "GET http://user@evil.example/ HTTP/1.1", "GET http://[::1]:8/ HTTP/1.1", "", "GET", "CONNECT evil.example:443 HTTP/1.1",
  "GET http://0x7f.1/ HTTP/1.1", `GET http://${"a".repeat(2000)}.example/ HTTP/1.1`,
];

const deny = (channel: "dns" | "connect", host: string, reason: string): ProxyEvent => ({ channel, decision: { action: "deny", host, reason, via: "host" } });
const EVENTS: ProxyEvent[] = [
  deny("dns", "attacker.cn", "prompt-not-auto-allowed"), deny("connect", "evil.example", "prompt-not-auto-allowed"), deny("dns", "", "unparseable-host"),
  deny("connect", "", "unsupported-request"), deny("connect", "pypi.org", "decision-error"),
  { channel: "dns", decision: { action: "allow", host: "pypi.org", reason: "allowed", via: "whitelist" } },
];

const here = dirname(fileURLToPath(import.meta.url));
const scratch = mkdtempSync(join(tmpdir(), "lucid-egress-branch-"));
const decisions: { egress: string | null; whitelist: string | null; byManaged: number[][] }[] = [];
try {
  let n = 0;
  for (const egress of EGRESS) {
    for (const whitelist of WHITELIST) {
      const home = join(scratch, String(n++));
      mkdirSync(join(home, ".omp"), { recursive: true });
      if (egress !== null) writeFileSync(join(home, ".omp", "lucid-egress.json"), egress);
      if (whitelist !== null) writeFileSync(join(home, ".omp", "lucid-whitelist.json"), whitelist);
      const env = { ...process.env, HOME: home, USERPROFILE: home };
      const r = Bun.spawnSync([process.execPath, fileURLToPath(import.meta.url), "--child"], { env, stdout: "pipe", stderr: "pipe" });
      const line = r.stdout.toString().trim().split("\n").at(-1) ?? "";
      if (r.exitCode !== 0 || !line.startsWith("[")) throw new Error(`child failed (${r.exitCode}): ${r.stderr.toString().slice(-1500)}`);
      if (line.includes("-1")) throw new Error("an outcome that is not in OUTCOMES");
      decisions.push({ egress, whitelist, byManaged: JSON.parse(line) as number[][] });
    }
  }
} finally {
  rmSync(scratch, { recursive: true, force: true });
}

const all = {
  targets: TARGETS,
  managed: MANAGED,
  outcomes: OUTCOMES,
  normalize: TARGETS.map((t) => normalizeHost(t)),
  decisions,
  dns: PACKETS.map((p) => ({ packet: hex(p), name: parseDnsQuestion(p), refusal: hex(buildRefusal(p)) })),
  absolute: LINES.map((line) => ({ line, host: hostFromAbsoluteUri(line) })),
  audit: EVENTS.map((event) => ({ event, audit: egressBlockAudit(event) })),
};
const out = join(here, "..", "tests", "fixtures", "egress_branch.json");
writeFileSync(out, JSON.stringify(all) + "\n");
console.log(`${out}: ${decisions.length} file pairs x ${MANAGED.length} policies x ${TARGETS.length} targets`);
