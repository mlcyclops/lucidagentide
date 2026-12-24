// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/resolved_app.test.ts: the app looks a name up before it asks, and remembers "allow this site" for a site on
// the local network. The list files live in a temp home; each check runs in a child process that reads it.

import { afterAll, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { egressDecide } from "./egress_policy.ts";
import { approvalPrompt } from "./renderer/voice_approval.ts";

const work = mkdtempSync(join(tmpdir(), "lucid-resolved-app-"));
afterAll(() => rmSync(work, { recursive: true, force: true }));

const CORP = { version: 1, posture: { allowAll: false, allowWebSearch: true },
  entries: [{ id: "g", kind: "domain", pattern: "git.corp.example", zone: "external", scope: "always" }] };

/** Run `body` in a child whose home holds `whitelist`; `eg` is egress_policy.ts. Returns what it prints as RESULT. */
function inHome(whitelist: unknown, body: string, env: Record<string, string> = {}): unknown {
  const home = mkdtempSync(join(work, "home-"));
  mkdirSync(join(home, ".omp"));
  writeFileSync(join(home, ".omp", "lucid-whitelist.json"), JSON.stringify(whitelist));
  writeFileSync(join(home, "managed.json"), "{}");
  const clean = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(https?_proxy|no_proxy)$/i.test(k)));
  const r = Bun.spawnSync([process.execPath, "-e", `const eg = await import(${JSON.stringify(join(import.meta.dir, "egress_policy.ts"))});
const lookups = []; const resolve = async (h) => { lookups.push(h); return ["10.1.2.3"]; };
${body}`], { cwd: home, env: { ...clean, HOME: home, USERPROFILE: home, LUCID_MANAGED_CONFIG: join(home, "managed.json"), ...env } });
  const line = r.stdout.toString().split("\n").find((l) => l.startsWith("RESULT "));
  if (!line) throw new Error(r.stderr.toString());
  return JSON.parse(line.slice(7));
}

test("the ask path looks the name up and passes the addresses", () => {
  expect(inHome(CORP, `const d = await eg.egressDecisionResolved("https://git.corp.example/", {}, resolve);
const other = await eg.egressDecisionResolved("https://example.org/", {}, resolve);
console.log("RESULT " + JSON.stringify({ d, other: other.verdict, lookups }));`)).toEqual({
    d: { verdict: "prompt", via: "host", question: "git.corp.example is at 10.1.2.3 on your local network", remember: "local" },
    other: "prompt",
    lookups: ["git.corp.example"],
  });
});

test("a request a proxy from the environment carries is sent to that proxy by name, with no lookup", () => {
  expect(inHome(CORP, `const proxied = await eg.egressDecisionResolved("https://git.corp.example/", {}, resolve, { HTTPS_PROXY: "http://proxy.corp.example:3128" });
console.log("RESULT " + JSON.stringify({ proxied: proxied.verdict, lookups }));`)).toEqual({ proxied: "allow", lookups: [] });
});

test("allow this site on the local network is kept on the entry, and the site then opens", () => {
  expect(inHome(CORP, `eg.recordEgress("https://git.corp.example/", "allow-site", { remember: "local" });
eg.recordEgress("https://build.corp.example/", "allow-site", { remember: "local" });
const wl = (await import("node:fs")).readFileSync(process.env.HOME + "/.omp/lucid-whitelist.json", "utf8");
const marked = JSON.parse(wl).entries.filter((e) => e.localAddress).map((e) => e.pattern);
const a = await eg.egressDecisionResolved("https://git.corp.example/", {}, resolve);
const b = await eg.egressDecisionResolved("https://build.corp.example/", {}, resolve);
console.log("RESULT " + JSON.stringify({ marked, a: a.verdict, b: b.verdict }));`)).toEqual({ marked: ["git.corp.example", "build.corp.example"], a: "allow", b: "allow" });
});

test("a request LUCID sends without asking is refused at an address that would ask", () => {
  expect(inHome(CORP, `const c = await eg.checkedAddress("https://imgen.example.com/a.jpeg", { resolve });
const pub = await eg.checkedAddress("https://imgen.example.com/a.jpeg", { resolve: async () => ["93.184.215.14", "10.1.2.3"] });
const ok = await eg.checkedAddress("https://imgen.example.com/a.jpeg", { resolve: async () => ["93.184.215.14", "2606:4700::1111"] });
console.log("RESULT " + JSON.stringify({ c: [c.addresses, c.refused], pub: [pub.addresses, pub.refused], ok }));`)).toEqual({
    c: [null, "10.1.2.3"],
    pub: [null, "10.1.2.3"],
    ok: { addresses: ["93.184.215.14", "2606:4700::1111"], refused: null },
  });
});

test("an address typed as is is judged as itself", () => {
  expect(inHome(CORP, `const out = [];
for (const u of ["https://10.0.0.5/a.jpeg", "https://169.254.169.254/a.jpeg", "https://93.184.215.14/a.jpeg"]) { const r = await eg.checkedAddress(u, { resolve }); out.push([r.addresses, r.refused]); }
console.log("RESULT " + JSON.stringify({ out, lookups }));`)).toEqual({
    out: [[null, "10.0.0.5"], [null, "169.254.169.254"], [null, null]],
    lookups: [],
  });
});

test("an unspecified address is refused, also with Allow all websites on", () => {
  for (const a of ["0.0.0.0", "::"]) {
    expect(egressDecide({ url: "https://example.com/", addresses: [a], whitelist: null, egress: {} }).verdict).toBe("prompt");
  }
});

// The Electron main process runs the list code on Node (bundled with --target=node), so the lock wait must work there.
test.skipIf(!Bun.which("node"))("two Node processes that change the whitelist at once lose nothing", async () => {
  const home = mkdtempSync(join(work, "node-"));
  mkdirSync(join(home, ".omp"));
  writeFileSync(join(home, "managed.json"), "{}");
  const src = join(home, "w.ts");
  writeFileSync(src, `import { updateWhitelist, upsertEntry } from ${JSON.stringify(join(import.meta.dir, "network_whitelist.ts"))};
// A change that could not be saved is reported by the lock's "gave up" error; the writer tries it again, as a person would.
const again = (save: () => unknown): void => { for (;;) { try { save(); return; } catch (e) { if (!String(e).includes("gave up after")) throw e; } } };
for (let i = 0; i < 200; i++) again(() => updateWhitelist((s) => upsertEntry(s, { id: process.argv[2] + i, kind: "domain", pattern: process.argv[2] + i + ".example.org", zone: "external", scope: "always" })));`);
  const built = await Bun.build({ entrypoints: [src], target: "node", outdir: home });
  expect(built.success).toBe(true);
  const env = { ...process.env, HOME: home, USERPROFILE: home, LUCID_MANAGED_CONFIG: join(home, "managed.json") };
  const runs = ["a", "b"].map((who) => Bun.spawn(["node", join(home, "w.js"), who], { cwd: home, env, stderr: "pipe" }));
  const ended = await Promise.all(runs.map(async (p) => ({ said: (await new Response(p.stderr).text()).trim().split("\n").slice(0, 6).join(" | "), code: await p.exited })));
  expect(ended).toEqual([{ said: "", code: 0 }, { said: "", code: 0 }]); // a writer that ends early says why
  const entries = (await Bun.file(join(home, ".omp", "lucid-whitelist.json")).json() as { entries: unknown[] }).entries;
  expect(entries.length).toBe(400);
}, 60_000);

test("the spoken question for a site on the local network says so", () => {
  const said = approvalPrompt({ tool: "browser", egress: true, url: "https://git.corp.example/", reason: "git.corp.example is at 10.1.2.3 on your local network" });
  expect(said).toContain("on your local network");
});
