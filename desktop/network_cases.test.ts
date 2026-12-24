// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/network_cases.test.ts: P-POLICY.4 (ADR-0843), the network target rules.
//
// The rules are written as data in fixtures/policy_cases/network.json, so another implementation can read
// the same file. `cases`: one decision each. `hosts`: target to host, or null for no host. `stored_files`:
// the text of a store file (null: missing), what loading it gives, whether https://example.org/ asks when the
// other store file is `other`, and `posture`, the two switches in effect with both files (a web search is
// approved without asking only while allowWebSearch is on). `quiet`: everyday targets that do not ask with the
// default settings.
//
// The store files are read and written in a child process whose home is a temp folder.

import { afterAll, describe, expect, test } from "bun:test";
import { chmodSync, linkSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { applyEgressChoice, egressDecide, extractHost, type EgressStore } from "./egress_policy.ts";
import type { ManagedEgressPolicy } from "./managed_config.ts";
import { normalizeHost, type WhitelistContext, type WhitelistStore } from "./network_whitelist.ts";
import file from "./fixtures/policy_cases/network.json";

interface NetworkCase {
  id: string; url: string; whitelist: WhitelistStore | null; egress: EgressStore;
  managed: ManagedEgressPolicy | null; ctx?: WhitelistContext; verdict: string; via: string;
}
interface StoredCase {
  id: string; file: "whitelist" | "egress"; text: string | null; other: string | null;
  loaded: Record<string, unknown>; asks: boolean; posture: { allowAll: boolean; allowWebSearch: boolean };
}
const { cases, hosts, stored_files, quiet } = file as unknown as {
  cases: NetworkCase[]; hosts: Record<string, string | null>; stored_files: StoredCase[]; quiet: string[];
};

describe("network targets: decisions", () => {
  for (const c of cases) {
    test(`${c.id}: ${c.verdict}`, () => {
      const run = () => {
        const d = egressDecide({ url: c.url, whitelist: c.whitelist, egress: c.egress, managed: c.managed ?? undefined, ctx: c.ctx });
        return { verdict: d.verdict, via: d.via };
      };
      expect(run).not.toThrow();
      expect(run()).toEqual({ verdict: c.verdict, via: c.via } as ReturnType<typeof run>);
    });
  }
  test("everyday targets do not ask with the default settings", () => {
    const asks = quiet.filter((url) => egressDecide({ url, whitelist: null, egress: {} }).verdict !== "allow");
    expect(asks).toEqual([]);
  });
});

describe("network targets: one host function", () => {
  for (const [target, host] of Object.entries(hosts)) {
    test(`${JSON.stringify(target)} is ${host ?? "no host"}`, () => {
      expect({ egress: extractHost(target), whitelist: normalizeHost(target) }).toEqual({ egress: host, whitelist: host });
    });
  }
  test("a saved choice is stored under the host name", () => {
    expect(applyEgressChoice({}, "https://user@Example.com.:8443/x", "allow-site").allowHosts).toEqual(["example.com"]);
    expect(applyEgressChoice({}, "http://[2001:db8::1]:8080/", "ask-site").alwaysAskHosts).toEqual(["2001:db8::1"]);
  });
});

// ── store files ──────────────────────────────────────────────────────────────────────────────────────

const work = mkdtempSync(join(tmpdir(), "lucid-network-cases-"));
afterAll(() => rmSync(work, { recursive: true, force: true }));
const NAMES = { whitelist: "lucid-whitelist.json", egress: "lucid-egress.json" } as const;

/** A fresh home folder; returns its .omp folder. */
function freshHome(): { home: string; omp: string } {
  const home = mkdtempSync(join(work, "home-"));
  const omp = join(home, ".omp");
  mkdirSync(omp);
  writeFileSync(join(home, "managed.json"), "{}");
  return { home, omp };
}

/** Run `body` with the real modules (`wl`, `eg`) in a child whose home is `home`; it prints one JSON value. */
function inHome<T>(home: string, body: string): T {
  const code = `const wl = await import(${JSON.stringify(join(import.meta.dir, "network_whitelist.ts"))});
const eg = await import(${JSON.stringify(join(import.meta.dir, "egress_policy.ts"))});
const out = await (async () => { ${body} })();
console.log("RESULT " + JSON.stringify(out ?? null));`;
  const r = Bun.spawnSync([process.execPath, "-e", code], {
    cwd: home,
    env: { ...process.env, HOME: home, USERPROFILE: home, LUCID_MANAGED_CONFIG: join(home, "managed.json") },
  });
  const line = r.stdout.toString().split("\n").find((l) => l.startsWith("RESULT "));
  if (!line) throw new Error(`child failed (${r.exitCode}): ${r.stderr.toString().slice(0, 600)}`);
  return JSON.parse(line.slice(7)) as T;
}

interface Loaded { whitelist: Record<string, unknown>; egress: Record<string, unknown>; asks: boolean; posture: StoredCase["posture"] }
const LOAD = `const w = wl.loadWhitelist(); const g = eg.loadEgress() ?? {};
return { whitelist: { allowAll: w.posture.allowAll, allowWebSearch: w.posture.allowWebSearch, entries: w.entries.length },
  egress: { dangerMode: g.dangerMode ?? false, allowHosts: (g.allowHosts ?? []).length },
  asks: eg.egressDecide({ url: "https://example.org/", whitelist: w, egress: g }).verdict === "prompt",
  posture: eg.egressPosture() };`;

describe("network targets: store files", () => {
  for (const s of stored_files) {
    test(`${s.id}: ${s.asks ? "asks" : "does not ask"}`, () => {
      const { home, omp } = freshHome();
      if (s.text !== null) writeFileSync(join(omp, NAMES[s.file]), s.text);
      if (s.other !== null) writeFileSync(join(omp, NAMES[s.file === "whitelist" ? "egress" : "whitelist"]), s.other);
      const got = inHome<Loaded>(home, LOAD);
      expect({ loaded: got[s.file], asks: got.asks, posture: got.posture }).toEqual({ loaded: s.loaded, asks: s.asks, posture: s.posture });
    });
  }

  test("a path that is present but is not a readable file asks", () => {
    for (const name of [NAMES.whitelist, NAMES.egress]) {
      const { home, omp } = freshHome();
      mkdirSync(join(omp, name));
      expect([name, inHome<Loaded>(home, LOAD).asks]).toEqual([name, true]);
    }
  });

  test.skipIf(process.platform === "win32")("a store path that is a pipe asks at once", () => {
    for (const name of [NAMES.whitelist, NAMES.egress]) {
      const { home, omp } = freshHome();
      expect(Bun.spawnSync(["mkfifo", join(omp, name)]).exitCode).toBe(0);
      const started = Date.now();
      expect([name, inHome<Loaded>(home, LOAD).asks]).toEqual([name, true]);
      expect(Date.now() - started).toBeLessThan(5000);
    }
  });

  test("a store file over 4 MiB cannot be read", () => {
    for (const name of [NAMES.whitelist, NAMES.egress]) {
      const { home, omp } = freshHome();
      writeFileSync(join(omp, name), `{"version":1,"entries":[],"posture":{"allowAll":true,"allowWebSearch":true},"pad":"${"x".repeat(4 * 1024 * 1024)}"}`);
      expect([name, inHome<Loaded>(home, LOAD).asks]).toEqual([name, true]);
    }
  });

  const SAVE = {
    whitelist: `wl.updateWhitelist((s) => wl.upsertEntry(s, { id: "n1", kind: "domain", pattern: "example.com", zone: "external", scope: "always" }));`,
    egress: `eg.recordEgress("https://example.com/", "allow-site");`,
  };
  for (const kind of ["whitelist", "egress"] as const) {
    test(`${kind}: saving keeps a copy of a file that could not be read`, () => {
      const { home, omp } = freshHome();
      const before = '{"posture":{"allowAll":false';
      writeFileSync(join(omp, NAMES[kind]), before);
      inHome(home, SAVE[kind]);
      expect(readFileSync(join(omp, NAMES[kind]), "utf8")).toContain("example.com");
      const copies = readdirSync(omp).filter((n) => n.startsWith(NAMES[kind]) && n.includes(".bad"));
      expect(copies.map((n) => readFileSync(join(omp, n), "utf8"))).toEqual([before]);
    });

    test(`${kind}: saving a readable file leaves no copy and no temp file`, () => {
      const { home, omp } = freshHome();
      writeFileSync(join(omp, NAMES[kind]), "{}");
      inHome(home, SAVE[kind]);
      expect(readdirSync(omp)).toEqual([NAMES[kind]]);
    });

    test.skipIf(process.platform === "win32")(`${kind}: saving replaces the file whole, for the user only`, () => {
      const { home, omp } = freshHome();
      const path = join(omp, NAMES[kind]);
      writeFileSync(path, "{}");
      chmodSync(path, 0o644);
      linkSync(path, join(home, "old")); // a second name for the old file: a rename leaves its bytes alone
      inHome(home, SAVE[kind]);
      expect(readFileSync(path, "utf8")).toContain("example.com");
      expect(readFileSync(join(home, "old"), "utf8")).toBe("{}");
      expect(statSync(path).mode & 0o777).toBe(0o600);
    });
  }

  test("a choice that remembers nothing leaves an unreadable file as it is", () => {
    const { home, omp } = freshHome();
    const before = '{"alwaysAskHosts":["example.org"';
    writeFileSync(join(omp, NAMES.egress), before);
    inHome(home, `eg.recordEgress("https://example.com/", "allow-once"); eg.recordEgress("https://example.com/", "deny");`);
    expect(readFileSync(join(omp, NAMES.egress), "utf8")).toBe(before);
  });
});
