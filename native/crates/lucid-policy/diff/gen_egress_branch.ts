// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Regenerates tests/fixtures/egress_branch.json from the TypeScript on THIS branch (harness/runs/egress_proxy.ts,
// desktop/egress_policy.ts, desktop/network_whitelist.ts as checked out), so tests/diff_egress_branch.rs can say,
// case by case, where the Rust proxy decides as the TypeScript does and where it is stricter.
// Run: bun native/crates/lucid-policy/diff/gen_egress_branch.ts
//
// The store files are read by the real `loadEgress` and `loadWhitelist`, which take the home folder at process
// start: each pair of files is written under a scratch HOME and decided in a child Bun. The policy files of
// POLICY_FILES are read by the real `managedConfig` through LUCID_MANAGED_CONFIG, and decided by `defaultDecide`.
// A file body that starts with `hex:` is those bytes.
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { buildRefusal, decideEgress, defaultDecide, egressBlockAudit, holdDenied, hostFromAbsoluteUri, normalizeHost, parseDnsQuestion, type DecideFn, type ProxyEvent } from "../../../../harness/runs/egress_proxy.ts";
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
  "8.0.0.1", "192.168.8.1", "10.0.0.1", "192.168.10.1", "1.2.3.4",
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
  '\ufeff{"dangerMode":true,"allowHosts":["allowed.example"]}', // a byte order mark
  `hex:${Buffer.from('{"dangerMode":true,"allowHosts":["allowed.example"],"note":"').toString("hex")}ff227d`, // a byte that is not UTF-8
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
      { id: "7", kind: "ip", pattern: "010.0.0.1", zone: "external", scope: "always" },
      { id: "8", kind: "ip", pattern: "192.168.010.1", zone: "internal", scope: "always" },
      { id: "9", kind: "ip", pattern: "01.02.03.04", zone: "external", scope: "always" },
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
      { id: "16", kind: "domain", pattern: "010.0.0.1" },
      { id: "17", kind: "ip", pattern: "0300.0250.010.01" },
      { id: "18", kind: "ip", pattern: "010.0.0.0/8" },
    ],
  }),
  // Allow all websites on, with entries that name a target only when read loosely: the decision goes on to allow-all.
  JSON.stringify({
    posture: { allowAll: true },
    entries: [
      { id: "1", kind: "domain", pattern: "github.com:443" },
      { id: "2", kind: "domain", pattern: "https://attacker.cn/x" },
      { id: "3", kind: "domain", pattern: "pypi.org:443" },
      { id: "4", kind: "domain", pattern: "pypi.org" },
      { id: "5", kind: "domain", pattern: "pinned.example:443" },
      { id: "6", kind: "domain", pattern: "[::1]:443" },
      { id: "7", kind: "domain", pattern: "https://[2001:db8::1]/" },
      { id: "8", kind: "ip", pattern: "0300.0250.0.5" },
      { id: "9", kind: "domain", pattern: "Other.Example:443" },
      { id: "10", kind: "domain", pattern: "https://allowed.example" },
      { id: "11", kind: "domain", pattern: "metadata.goog:443" },
      { id: "12", kind: "domain", pattern: "https://shop.co.uk" },
    ],
  }),
  '\ufeff{"posture":{"allowAll":false},"entries":[{"id":"1","kind":"domain","pattern":"attacker.cn"}]}', // a byte order mark
  `hex:${Buffer.from('{"posture":{"allowAll":false},"entries":[{"id":"1","kind":"domain","pattern":"attacker.cn","project":"').toString("hex")}ff227d5d7d`,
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

/** The policy file LUCID_MANAGED_CONFIG names, as the administrator wrote it; read by `managedConfig`. */
const POLICY_FILES = [
  '{"security":{"egress":{"disableDangerMode":true,"deniedHosts":["pypi.org"]}}}',
  '{"security":{"egress":{"disableDangerMode":"yes"}}}',
  '{"security":{"egress":{"disableDangerMode":1}}}',
  '{"security":{"egress":{"disableDangerMode":"false"}}}',
  '{"security":{"egress":{"disableDangerMode":0,"deniedHosts":null}}}',
  '{"security":{"egress":{"allowedHosts":"allowed.example"}}}',
  '{"security":{"egress":{"deniedHosts":"github.com"}}}',
  '{"security":{"egress":{"deniedHosts":["github.com",7]}}}',
  '{"security":{"egress":{"allowedHosts":{"0":"allowed.example"}}}}',
  '{"security":{"egress":{"allowedHosts":[" ",""]}}}',
  '{"security":{"egress":{"allowedHosts":[]}}}',
  '{"security":{"egress":{"allowedHosts":["allowed.example"],"allowedHosts":[]}}}',
  '{"security":{"egress":null}}',
  '{"security":{"egress":[]}}',
  '{"security":"strict"}',
  '{"security":{"egress":{"lock":true}}}',
  "{}",
  "[]",
  "not json",
  "",
  '\ufeff{"security":{"egress":{"disableDangerMode":true}}}',
  `hex:${Buffer.from('{"security":{"egress":{"disableDangerMode":true}},"note":"').toString("hex")}ff227d`,
];

/** The store files each policy file is decided with: none, danger mode, the user's lists with Allow all websites off. */
const POLICY_STORES: [string | null, string | null][] = [
  [null, null],
  ['{"dangerMode":true,"alwaysAskHosts":["pinned.example"]}', '{"posture":{"allowAll":false,"allowWebSearch":false}}'],
  ['{"allowHosts":["allowed.example","in.test"],"alwaysAskHosts":["pinned.example"]}', '{"posture":{"allowAll":false,"allowWebSearch":false}}'],
];

/** The bytes of a file body. */
const body = (text: string): string | Uint8Array => (text.startsWith("hex:") ? Buffer.from(text.slice(4), "hex") : text);

/** What `decideEgress` can answer, as `action|reason|via`; a decision is written as its place in this list. */
const OUTCOMES = [
  "allow|allowed|whitelist", "allow|allowed|allow-all", "allow|allowed|host", "deny|prompt-not-auto-allowed|host",
  "deny|unparseable-host|fail-closed", "deny|decision-error|fail-closed",
];

/** `defaultDecide` of egress_proxy.ts with the lists handed in: the same URL goes to the same `egressDecide`, and an
 *  allow is held to the organization's denied addresses. */
function brain(whitelist: WhitelistStore, egress: EgressStore, managed: object | null): DecideFn {
  return (host) => {
    const url = host.includes(":") && !host.startsWith("[") ? `https://[${host}]/` : `https://${host}/`;
    const d = egressDecide({ url, whitelist, egress, managed: managed ?? undefined });
    return holdDenied({ verdict: d.verdict, via: d.via }, managed ?? undefined);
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

if (process.argv[2] === "--child-live") {
  // HOME and LUCID_MANAGED_CONFIG are the case's: the proxy's own default decision reads all three files.
  console.log(JSON.stringify(TARGETS.map((t) => {
    const d = decideEgress(t, defaultDecide);
    return OUTCOMES.indexOf(`${d.action}|${d.reason}|${d.via}`);
  })));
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
const policyFiles: { policy: string; egress: string | null; whitelist: string | null; row: number[] }[] = [];
/** Runs this file as a child with `env` and reads the JSON line it prints. */
function child<T>(mode: string, env: Record<string, string | undefined>): T {
  const r = Bun.spawnSync([process.execPath, fileURLToPath(import.meta.url), mode], { env, stdout: "pipe", stderr: "pipe" });
  const line = r.stdout.toString().trim().split("\n").at(-1) ?? "";
  if (r.exitCode !== 0 || !line.startsWith("[")) throw new Error(`child failed (${r.exitCode}): ${r.stderr.toString().slice(-1500)}`);
  if (line.includes("-1")) throw new Error("an outcome that is not in OUTCOMES");
  return JSON.parse(line) as T;
}
/** A scratch home with the two store files. */
function homeWith(at: string, egress: string | null, whitelist: string | null): string {
  mkdirSync(join(at, ".omp"), { recursive: true });
  if (egress !== null) writeFileSync(join(at, ".omp", "lucid-egress.json"), body(egress));
  if (whitelist !== null) writeFileSync(join(at, ".omp", "lucid-whitelist.json"), body(whitelist));
  return at;
}
try {
  let n = 0;
  for (const policy of POLICY_FILES) {
    for (const [egress, whitelist] of POLICY_STORES) {
      const home = homeWith(join(scratch, String(n++)), egress, whitelist);
      const file = join(home, "managed-config.json");
      writeFileSync(file, body(policy));
      const row = child<number[]>("--child-live", { ...process.env, HOME: home, USERPROFILE: home, LUCID_MANAGED_CONFIG: file });
      policyFiles.push({ policy, egress, whitelist, row });
    }
  }
  for (const egress of EGRESS) {
    for (const whitelist of WHITELIST) {
      const home = homeWith(join(scratch, String(n++)), egress, whitelist);
      const byManaged = child<number[][]>("--child", { ...process.env, HOME: home, USERPROFILE: home, LUCID_MANAGED_CONFIG: undefined });
      decisions.push({ egress, whitelist, byManaged });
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
  policyFiles,
  dns: PACKETS.map((p) => ({ packet: hex(p), name: parseDnsQuestion(p), refusal: hex(buildRefusal(p)) })),
  absolute: LINES.map((line) => ({ line, host: hostFromAbsoluteUri(line) })),
  audit: EVENTS.map((event) => ({ event, audit: egressBlockAudit(event) })),
};
// The file named as the first argument, or the checked-in one.
const out = process.argv[2] ?? join(here, "..", "tests", "fixtures", "egress_branch.json");
writeFileSync(out, JSON.stringify(all) + "\n");
console.log(`${out}: ${decisions.length} file pairs x ${MANAGED.length} policies x ${TARGETS.length} targets, and ${policyFiles.length} policy file cases`);
