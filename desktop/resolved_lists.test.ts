// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/resolved_lists.test.ts: what the user's answers about a site on the local network keep, which proxy from the
// environment carries a request, how LUCID's own requests reach a checked address, and how the list lock behaves. The
// list files live in a temp home; each check that reads them runs in a child process.

import { afterAll, expect, test } from "bun:test";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer, type Server } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { envProxyApplies } from "./egress_policy.ts";
import { blockedAddress, pinnedRequest } from "./kgw_url_fetch.ts";
import { localProviderEgressEntry } from "./local_providers_runtime.ts";
import { upsertEntry, type WhitelistStore } from "./network_whitelist.ts";

const work = mkdtempSync(join(tmpdir(), "lucid-resolved-lists-"));
afterAll(() => { try { chmodSync(work, 0o700); } catch { /* gone */ } rmSync(work, { recursive: true, force: true }); });

const CORP = { version: 1, posture: { allowAll: false, allowWebSearch: true },
  entries: [{ id: "g", kind: "domain", pattern: "git.corp.example", zone: "external", scope: "always" }] };

function home(whitelist: unknown = CORP): { home: string; omp: string } {
  const h = mkdtempSync(join(work, "home-"));
  mkdirSync(join(h, ".omp"));
  if (whitelist !== null) writeFileSync(join(h, ".omp", "lucid-whitelist.json"), JSON.stringify(whitelist));
  writeFileSync(join(h, "managed.json"), "{}");
  return { home: h, omp: join(h, ".omp") };
}

/** Run `body` in a child whose home is `h`; `eg`, `wl` and `lp` are the list modules. Returns what it prints as RESULT. */
function inHome(h: string, body: string): unknown {
  const clean = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(https?_proxy|all_proxy|no_proxy)$/i.test(k)));
  const r = Bun.spawnSync([process.execPath, "-e", `const eg = await import(${JSON.stringify(join(import.meta.dir, "egress_policy.ts"))});
const wl = await import(${JSON.stringify(join(import.meta.dir, "network_whitelist.ts"))});
const lp = await import(${JSON.stringify(join(import.meta.dir, "local_providers_runtime.ts"))});
const at = (a) => async () => a; const gone = async () => { throw Object.assign(new Error("ENOTFOUND"), { code: "ENOTFOUND" }); };
${body}`], { cwd: h, env: { ...clean, HOME: h, USERPROFILE: h, LUCID_MANAGED_CONFIG: join(h, "managed.json") } });
  const line = r.stdout.toString().split("\n").find((l) => l.startsWith("RESULT "));
  if (!line) throw new Error(r.stderr.toString());
  return JSON.parse(line.slice(7));
}

// ── answers ─────────────────────────────────────────────────────────────────────────────────────────

test("a name that cannot be looked up says so, and allow this site keeps that for the name", () => {
  const { home: h } = home();
  expect(inHome(h, `const a = await eg.egressDecisionResolved("https://git.corp.example/", {}, gone);
eg.recordEgress("https://git.corp.example/", "allow-site", { remember: a.remember });
const b = await eg.egressDecisionResolved("https://git.corp.example/", {}, gone);
const c = await eg.egressDecisionResolved("https://git.corp.example/", {}, at(["10.1.2.3"]));
console.log("RESULT " + JSON.stringify({ a: [a.verdict, a.question], b: b.verdict, c: c.verdict }));`)).toEqual({
    a: ["prompt", "LUCID could not look up git.corp.example"], b: "allow", c: "prompt",
  });
});

test("an answer for the local network does not cover the name moving to this machine", () => {
  const { home: h } = home();
  expect(inHome(h, `const a = await eg.egressDecisionResolved("https://git.corp.example/", {}, at(["10.1.2.3"]));
eg.recordEgress("https://git.corp.example/", "allow-site", { remember: a.remember });
const b = await eg.egressDecisionResolved("https://git.corp.example/", {}, at(["10.1.2.3"]));
const c = await eg.egressDecisionResolved("https://git.corp.example/", {}, at(["127.0.0.1"]));
console.log("RESULT " + JSON.stringify([a.remember, b.verdict, c.verdict, c.remember]));`)).toEqual(["local", "allow", "prompt", "loopback"]);
});

test("always ask for this site takes back an answer for the local network", () => {
  const { home: h } = home({ ...CORP, entries: [] });
  expect(inHome(h, `eg.recordEgress("https://git.corp.example/", "allow-site", { remember: "local" });
const a = await eg.egressDecisionResolved("https://git.corp.example/", {}, at(["10.1.2.3"]));
eg.recordEgress("https://git.corp.example/", "ask-site");
const b = await eg.egressDecisionResolved("https://git.corp.example/", {}, at(["93.184.215.14"]));
const left = wl.loadWhitelist().entries.filter((e) => e.localAddress || e.loopbackAddress || e.noLookup).length;
console.log("RESULT " + JSON.stringify([a.verdict, b.verdict, left]));`)).toEqual(["allow", "prompt", 0]);
});

test("a name the network's name service blocks is refused without a question", () => {
  const { home: h } = home(null);
  expect(inHome(h, `const d = await eg.egressDecisionResolved("https://example.com/", {}, at(["0.0.0.0"]));
console.log("RESULT " + JSON.stringify([d.verdict, !!d.refused, d.question ?? null]));`)).toEqual(["prompt", true, null]);
});

test("a request LUCID sends itself takes the user's always-ask list into account for the address", () => {
  const { home: h, omp } = home(null);
  writeFileSync(join(omp, "lucid-egress.json"), JSON.stringify({ allowHosts: [], alwaysAskHosts: ["10.0.0.0/8"] }));
  expect(inHome(h, `const r = await eg.checkedAddress("https://imgen.example.com/a.jpeg", { resolve: at(["93.184.215.14", "10.1.2.3"]) });
console.log("RESULT " + JSON.stringify(r));`)).toMatchObject({ addresses: null, refused: "10.1.2.3" });
});

test("an entry replaced by id for the same name keeps the user's answers", () => {
  const def = { id: "a", ompProvider: "a", name: "A", engine: "vllm", baseUrl: "http://gpu.corp.example:8000/v1", zone: "internal", authKind: "none", models: [], enabled: true };
  const entry = localProviderEgressEntry(def as Parameters<typeof localProviderEgressEntry>[0], 1, ["10.1.2.3"])!;
  const store: WhitelistStore = { version: 1, posture: { allowAll: false, allowWebSearch: true }, entries: [{ ...entry, noLookup: true }] };
  const again = upsertEntry(store, { id: entry.id, kind: "domain", pattern: entry.pattern, zone: "internal", scope: "always" });
  expect(again.entries[0]!.noLookup).toBe(true);
});

// ── proxy from the environment ──────────────────────────────────────────────────────────────────────

test("the proxy from the environment is read in the order fetch reads it", () => {
  const url = "https://api.example.com/x";
  const p = "http://proxy.corp.example:3128";
  const cases: [Record<string, string>, boolean][] = [
    [{ HTTPS_PROXY: p }, true],
    [{ https_proxy: "", HTTPS_PROXY: p }, true],
    [{ ALL_PROXY: p }, true],
    [{ all_proxy: p }, true],
    [{ HTTPS_PROXY: "" }, false],
    [{ HTTPS_PROXY: p, NO_PROXY: "", no_proxy: "example.com" }, false],
    [{ HTTPS_PROXY: p, NO_PROXY: "x.org", no_proxy: "example.com" }, false],
    [{ HTTPS_PROXY: p, NO_PROXY: "example.com." }, false],
    [{ HTTPS_PROXY: p, NO_PROXY: "*" }, false],
    [{ HTTPS_PROXY: p, NO_PROXY: "example.org" }, true],
  ];
  expect(cases.map(([env]) => envProxyApplies(url, env))).toEqual(cases.map(([, want]) => want));
});

function listen(onLine: (line: string) => string): Promise<{ port: number; server: Server; lines: string[] }> {
  const lines: string[] = [];
  const server = createServer((c) => c.once("data", (d) => { const line = d.toString("latin1").split("\r\n")[0]!; lines.push(line); c.end(onLine(line)); }));
  return new Promise((r) => server.listen(0, "127.0.0.1", () => r({ port: (server.address() as { port: number }).port, server, lines })));
}

test("a request sent to a checked address goes there directly, also when a proxy is set", async () => {
  const proxy = await listen(() => "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
  const site = await listen(() => "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
  try {
    const code = `const k = await import(${JSON.stringify(join(import.meta.dir, "kgw_url_fetch.ts"))});
const r = await k.fetchPinned(new URL("http://site.corp.example:${site.port}/"), ["127.0.0.1"], { method: "GET" });
console.log("RESULT " + JSON.stringify([r.status, await r.text()]));`;
    const env = { ...process.env, HTTP_PROXY: `http://127.0.0.1:${proxy.port}`, http_proxy: `http://127.0.0.1:${proxy.port}`, NO_PROXY: "corp.example" };
    const r = Bun.spawn([process.execPath, "-e", code], { env, stdout: "pipe", stderr: "pipe" });
    const out = await new Response(r.stdout).text();
    await r.exited;
    expect(out.split("\n").find((l) => l.startsWith("RESULT "))).toBe(`RESULT [200,"ok"]`);
    expect({ proxy: proxy.lines, site: site.lines }).toEqual({ proxy: [], site: ["GET / HTTP/1.1"] });
  } finally { proxy.server.close(); site.server.close(); }
});

test("a request tries the next checked address when the first one does not answer", async () => {
  const site = await listen(() => "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
  try {
    const { fetchPinned } = await import("./kgw_url_fetch.ts");
    const r = await fetchPinned(new URL(`http://site.corp.example:${site.port}/`), ["127.0.0.2", "127.0.0.1"], { method: "GET" });
    expect([r.status, await r.text()]).toEqual([200, "ok"]);
  } finally { site.server.close(); }
});

test("an address that cannot be put in the URL is not sent by name", () => {
  expect(() => pinnedRequest(new URL("https://printer.local/"), "fe80::1%2")).toThrow();
});

test("IPv4 inside the local translation prefix and the translated form is not public", () => {
  expect([blockedAddress("64:ff9b:1::a01:203"), blockedAddress("::ffff:0:a01:203"), blockedAddress("::ffff:0:a9fe:a9fe")].every((r) => r !== null)).toBe(true);
});

// ── the list lock ───────────────────────────────────────────────────────────────────────────────────

test("a leftover lock of a process that still runs is taken over after 5 s", () => {
  const { home: h, omp } = home();
  writeFileSync(join(omp, "lucid-whitelist.json.lock"), JSON.stringify({ pid: process.pid, token: "x", ts: Date.now() - 6000 }));
  const started = Date.now();
  expect(inHome(h, `wl.updateWhitelist((s) => wl.upsertEntry(s, { id: "n", kind: "domain", pattern: "example.org", zone: "external", scope: "always" }));
console.log("RESULT " + JSON.stringify(wl.loadWhitelist().entries.length));`)).toBe(2);
  expect(Date.now() - started).toBeLessThan(5000);
});

test.skipIf(process.platform === "win32" || process.getuid?.() === 0)("a list folder that refuses the lock fails at once, and the choice is reported as not saved", () => {
  const { home: h, omp } = home();
  chmodSync(omp, 0o500);
  const started = Date.now();
  try {
    expect(inHome(h, `let threw = false; try { wl.updateWhitelist((s) => s); } catch { threw = true; }
console.log("RESULT " + JSON.stringify([threw, eg.recordEgress("https://example.org/", "allow-site"), await lp.registerLocalProviderEgress([], 1)]));`)).toEqual([true, false, 0]);
  } finally { chmodSync(omp, 0o700); }
  expect(Date.now() - started).toBeLessThan(3000);
});

test.skipIf(!Bun.which("node"))("under Node a leftover lock is taken over too", async () => {
  const { home: h, omp } = home();
  writeFileSync(join(omp, "lucid-whitelist.json.lock"), JSON.stringify({ pid: process.pid, token: "x", ts: Date.now() - 6000 }));
  const src = join(h, "w.ts");
  writeFileSync(src, `import { loadWhitelist, updateWhitelist, upsertEntry } from ${JSON.stringify(join(import.meta.dir, "network_whitelist.ts"))};
updateWhitelist((s) => upsertEntry(s, { id: "n", kind: "domain", pattern: "example.org", zone: "external", scope: "always" }));
console.log("RESULT " + loadWhitelist().entries.length);`);
  expect((await Bun.build({ entrypoints: [src], target: "node", outdir: h })).success).toBe(true);
  const r = Bun.spawnSync(["node", join(h, "w.js")], { cwd: h, env: { ...process.env, HOME: h, USERPROFILE: h, LUCID_MANAGED_CONFIG: join(h, "managed.json") } });
  expect(r.stdout.toString().trim()).toBe("RESULT 2");
  expect(readFileSync(join(omp, "lucid-whitelist.json"), "utf8")).toContain("example.org");
}, 60_000);

// ── last round ──────────────────────────────────────────────────────────────────────────────────────

test("a change whose lock was taken over meanwhile is not written, and the caller is told", () => {
  const { home: h, omp } = home();
  expect(inHome(h, `const fs = await import("node:fs");
let threw = false;
try {
  wl.updateWhitelist((s) => {
    fs.writeFileSync(process.env.HOME + "/.omp/lucid-whitelist.json.lock", JSON.stringify({ pid: 1, token: "someone-else", ts: Date.now() }));
    return wl.upsertEntry(s, { id: "n", kind: "domain", pattern: "example.org", zone: "external", scope: "always" });
  });
} catch { threw = true; }
console.log("RESULT " + JSON.stringify([threw, wl.loadWhitelist().entries.length]));`)).toEqual([true, 1]);
  rmSync(join(omp, "lucid-whitelist.json.lock"), { force: true });
});

test("a lock dated in the future is taken over", () => {
  const { home: h, omp } = home();
  writeFileSync(join(omp, "lucid-whitelist.json.lock"), JSON.stringify({ pid: process.pid, token: "x", ts: Date.now() + 3_600_000 }));
  expect(inHome(h, `wl.updateWhitelist((s) => wl.upsertEntry(s, { id: "n", kind: "domain", pattern: "example.org", zone: "external", scope: "always" }));
console.log("RESULT " + JSON.stringify(wl.loadWhitelist().entries.length));`)).toBe(2);
});

test("a choice is saved whole or not at all", () => {
  const { home: h, omp } = home({ ...CORP, entries: [] });
  writeFileSync(join(omp, "lucid-whitelist.json.lock"), JSON.stringify({ pid: process.pid, token: "x", ts: Date.now() }));
  expect(inHome(h, `const saved = eg.recordEgress("https://git.corp.example/", "allow-site", { remember: "local" });
console.log("RESULT " + JSON.stringify([saved, (eg.loadEgress().allowHosts ?? []).length]));`)).toEqual([false, 0]);
});

test("after the choice to allow every site, a name LUCID cannot look up asks no more", () => {
  const { home: h, omp } = home({ ...CORP, entries: [] });
  writeFileSync(join(omp, "lucid-egress.json"), JSON.stringify({ dangerMode: true, allowHosts: [], alwaysAskHosts: ["pinned.corp.example"] }));
  expect(inHome(h, `const a = await eg.egressDecisionResolved("https://git.corp.example/", {}, gone);
const b = await eg.egressDecisionResolved("https://pinned.corp.example/", {}, gone);
console.log("RESULT " + JSON.stringify([a.verdict, b.verdict]));`)).toEqual(["allow", "prompt"]);
});

test("a download or image edit to a local address is refused while the always-ask list cannot be read", () => {
  const { home: h, omp } = home(null);
  writeFileSync(join(omp, "lucid-egress.json"), "{");
  expect(inHome(h, `const r = await eg.checkedAddress("https://imgen.example.com/a.jpeg", { resolve: at(["10.1.2.3"]) });
const p = await eg.checkedAddress("https://imgen.example.com/a.jpeg", { resolve: at(["93.184.215.14"]) });
console.log("RESULT " + JSON.stringify([r.refused, p.refused]));`)).toEqual(["10.1.2.3", null]);
});

test("a proxy value of empty quotes is no proxy, and NO_PROXY ports compare as numbers", () => {
  expect(envProxyApplies("http://api.example.com/", { HTTP_PROXY: '""' })).toBe(false);
  expect(envProxyApplies("https://api.example.com/", { HTTPS_PROXY: "http://proxy.corp.example:3128", NO_PROXY: "example.com:0443" })).toBe(false);
});

test("an entry that gets another name by id does not keep the answers for the old name", () => {
  const store: WhitelistStore = { version: 1, posture: { allowAll: false, allowWebSearch: true }, entries: [{ id: "a", kind: "domain", pattern: "git.corp.example", zone: "internal", scope: "always", localAddress: true }] };
  expect(upsertEntry(store, { id: "a", kind: "domain", pattern: "wiki.corp.example", zone: "internal", scope: "always" }).entries[0]!.localAddress).toBeUndefined();
  expect(upsertEntry(store, { id: "a", kind: "domain", pattern: "git.corp.example", zone: "internal", scope: "always" }).entries[0]!.localAddress).toBe(true);
});

test("an address that cannot be put in the URL is skipped for the next checked one", async () => {
  const site = await listen(() => "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
  try {
    const { fetchPinned } = await import("./kgw_url_fetch.ts");
    const r = await fetchPinned(new URL(`http://site.corp.example:${site.port}/`), ["fe80::1%2", "127.0.0.1"], { method: "GET" });
    expect(r.status).toBe(200);
  } finally { site.server.close(); }
});

test("a local model server gets the local marks only when its address is local when it is registered", async () => {
  const def = (baseUrl: string) => ({ id: "a", ompProvider: "a", name: "A", engine: "vllm", baseUrl, zone: "internal", authKind: "none", models: [], enabled: true }) as Parameters<typeof localProviderEgressEntry>[0];
  const marks = (e: ReturnType<typeof localProviderEgressEntry>) => [e?.localAddress ?? false, e?.loopbackAddress ?? false];
  expect(marks(localProviderEgressEntry(def("http://gpu.corp.example:8000/v1"), 1, ["10.1.2.3"]))).toEqual([true, false]);
  expect(marks(localProviderEgressEntry(def("http://gpu.corp.example:8000/v1"), 1, ["127.0.0.1"]))).toEqual([false, true]);
  expect(marks(localProviderEgressEntry(def("https://api.example.com/v1"), 1, ["93.184.215.14"]))).toEqual([false, false]);
  expect(marks(localProviderEgressEntry(def("https://api.example.com/v1"), 1, []))).toEqual([false, false]);
});

test("a local model server keeps its marks when its name cannot be looked up at a later start", () => {
  const { home: h } = home({ ...CORP, entries: [] });
  expect(inHome(h, `const d = { id: "a", ompProvider: "a", name: "A", engine: "vllm", baseUrl: "http://gpu.corp.example:8000/v1", zone: "internal", authKind: "none", models: [], enabled: true };
await lp.registerLocalProviderEgress([d], 1, at(["10.1.2.3"]));
await lp.registerLocalProviderEgress([d], 2, gone);
const e = wl.loadWhitelist().entries.find((x) => x.id === "lp_a");
console.log("RESULT " + JSON.stringify([e?.localAddress ?? false, e?.loopbackAddress ?? false]));`)).toEqual([true, false]);
});
