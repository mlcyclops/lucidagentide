// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/resolved_cases.test.ts: a name is judged together with the addresses it stands for.
//
// The rules are data in fixtures/policy_cases/resolved.json, so another implementation can read the same file.
// `egressDecide` takes the addresses the name resolved to; an empty list means no lookup was made (an address
// typed as is). The list files are read and written in child processes whose home is a temp folder.

import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { egressDecide, type EgressStore } from "./egress_policy.ts";
import type { ManagedEgressPolicy } from "./managed_config.ts";
import * as whitelistModule from "./network_whitelist.ts";
import { sanitizeStore, type WhitelistStore } from "./network_whitelist.ts";
import file from "./fixtures/policy_cases/resolved.json";
import network from "./fixtures/policy_cases/network.json";

interface ResolvedCase {
  id: string; url: string; addresses: string[]; whitelist: WhitelistStore | null; egress: EgressStore;
  managed: ManagedEgressPolicy | null; verdict: string; question?: string;
}
const { cases, public_addresses } = file as unknown as { cases: ResolvedCase[]; public_addresses: string[] };
const { quiet } = network as unknown as { quiet: string[] };

type Decide = (input: Parameters<typeof egressDecide>[0] & { addresses?: string[] }) => ReturnType<typeof egressDecide> & { question?: string };
const decide = egressDecide as unknown as Decide;

describe("resolved addresses: decisions", () => {
  for (const c of cases) {
    test(`${c.id}: ${c.verdict}`, () => {
      const d = decide({ url: c.url, addresses: c.addresses, whitelist: c.whitelist, egress: c.egress, managed: c.managed ?? undefined });
      expect(d.verdict).toBe(c.verdict as "allow" | "prompt");
      if (c.question) expect(d.question).toBe(c.question);
    });
  }

  test("everyday targets do not ask when their names resolve to public addresses", () => {
    const asks = quiet.filter((url) => decide({ url, addresses: public_addresses, whitelist: null, egress: {} }).verdict !== "allow");
    expect(asks).toEqual([]);
  });

  test("an answer to allow a site on the local network is kept on its entry", () => {
    const raw = { version: 1, posture: { allowAll: false, allowWebSearch: true },
      entries: [{ id: "g", kind: "domain", pattern: "git.corp.example", zone: "internal", scope: "always", localAddress: true }] };
    expect((sanitizeStore(raw).entries[0] as unknown as { localAddress?: boolean }).localAddress).toBe(true);
  });
});

// ── list files ──────────────────────────────────────────────────────────────────────────────────────

const work = mkdtempSync(join(tmpdir(), "lucid-resolved-cases-"));
afterAll(() => rmSync(work, { recursive: true, force: true }));

function freshHome(): { home: string; omp: string } {
  const home = mkdtempSync(join(work, "home-"));
  const omp = join(home, ".omp");
  mkdirSync(omp);
  writeFileSync(join(home, "managed.json"), "{}");
  return { home, omp };
}

const childEnv = (home: string) => ({ ...process.env, HOME: home, USERPROFILE: home, LUCID_MANAGED_CONFIG: join(home, "managed.json") });
const modules = `const wl = await import(${JSON.stringify(join(import.meta.dir, "network_whitelist.ts"))});
const eg = await import(${JSON.stringify(join(import.meta.dir, "egress_policy.ts"))});`;

describe("resolved addresses: list files", () => {
  for (const [name, posture] of [["allowAll", { allowAll: "yes", allowWebSearch: true }], ["allowWebSearch", { allowAll: false, allowWebSearch: 1 }]] as const) {
    test(`a posture with ${name} of the wrong type cannot be read`, () => {
      const { home, omp } = freshHome();
      writeFileSync(join(omp, "lucid-whitelist.json"), JSON.stringify({ version: 1, entries: [], posture }));
      const r = Bun.spawnSync([process.execPath, "-e", `${modules}
const w = wl.loadWhitelist(); console.log("RESULT " + JSON.stringify({ unreadable: !!w.unreadable, asks: eg.egressDecide({ url: "https://example.org/", whitelist: w, egress: {} }).verdict === "prompt" }));`], { cwd: home, env: childEnv(home) });
      const line = r.stdout.toString().split("\n").find((l) => l.startsWith("RESULT "));
      expect(line && JSON.parse(line.slice(7))).toEqual({ unreadable: true, asks: true });
    });
  }

  test("two processes that change the same lists at once lose nothing", async () => {
    const { home, omp } = freshHome();
    const writer = (who: string) => Bun.spawn([process.execPath, "-e", `${modules}
// A change that could not be saved is reported (false, or the lock's "gave up" error); the writer tries it again, as
// a person would. Any other error ends the writer.
const again = (save) => { for (;;) { try { if (save() !== false) return; } catch (e) { if (!String(e).includes("gave up after")) throw e; } } };
for (let i = 0; i < 200; i++) {
  again(() => eg.recordEgress("https://" + ${JSON.stringify(who)} + "-" + i + ".example.com/", "allow-site"));
  if (typeof wl.updateWhitelist === "function") again(() => wl.updateWhitelist((s) => wl.upsertEntry(s, { id: ${JSON.stringify(who)} + "-" + i, kind: "domain", pattern: ${JSON.stringify(who)} + "-" + i + ".example.org", zone: "external", scope: "always" })));
}`], { cwd: home, env: childEnv(home), stderr: "pipe" });
    const runs = [writer("a"), writer("b")];
    const ended = await Promise.all(runs.map(async (p) => ({ said: (await new Response(p.stderr).text()).trim().split("\n").slice(0, 6).join(" | "), code: await p.exited })));
    expect(ended).toEqual([{ said: "", code: 0 }, { said: "", code: 0 }]); // a writer that ends early says why
    const egress = JSON.parse(readFileSync(join(omp, "lucid-egress.json"), "utf8")) as { allowHosts: string[] };
    expect(new Set(egress.allowHosts).size).toBe(400);
    expect("updateWhitelist" in whitelistModule).toBe(true);
    const entries = (JSON.parse(readFileSync(join(omp, "lucid-whitelist.json"), "utf8")) as { entries: unknown[] }).entries;
    expect(entries.length).toBe(400);
  }, 120_000);
});
