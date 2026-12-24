// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/network_store.test.ts: P-POLICY.4 (ADR-0843), limits of the host function and the rules for writing the
// two network store files. Each store test runs the real modules in a child process whose home is a temp folder.

import { afterAll, describe, expect, test } from "bun:test";
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { egressDecide } from "./egress_policy.ts";
import { normalizeHost, parseHostEntry } from "./network_whitelist.ts";

describe("host function limits", () => {
  test("an authority longer than 1024 characters has no host; a long path or query does not matter", () => {
    const user = (n: number) => `${"u".repeat(n - "@example.com".length)}@example.com`;
    for (const scheme of ["", "https://", "https:///", "HTTP:/"]) {
      expect([scheme, normalizeHost(scheme + user(1024))]).toEqual([scheme, "example.com"]);
      expect([scheme, normalizeHost(scheme + user(1025))]).toEqual([scheme, null]);
    }
    expect(normalizeHost(`https://example.com/${"a".repeat(50_000)}?q=${"b".repeat(50_000)}`)).toBe("example.com");
    expect(normalizeHost(`example.com?q=${"b".repeat(50_000)}`)).toBe("example.com");
  });

  test("long input is read in one pass", () => {
    const n = 100_000;
    const inputs = [`https://a${".".repeat(n)}b/`, `${".".repeat(n)}:x`, `${".".repeat(n)}:1x`, `${"a.".repeat(n)}::g`, `${"1:".repeat(n)}g`, `${"a.".repeat(n)}:/x`, `https:${"a.".repeat(n)}`];
    const start = performance.now();
    for (const t of inputs) { expect(normalizeHost(t)).toBeNull(); parseHostEntry(t); }
    expect(performance.now() - start).toBeLessThan(500);
  });

  test("a target with a backslash has no host and asks", () => {
    for (const url of ["https://example.com\\", "https://example.com\\@example.org/", "example.com\\docs", "https:\\\\example.com"]) {
      expect([url, normalizeHost(url)]).toEqual([url, null]);
      expect(egressDecide({ url, whitelist: null, egress: { dangerMode: true } }).verdict).toBe("prompt");
    }
  });

  test("the documented metadata addresses ask, and an exact entry allows one", () => {
    for (const url of ["http://169.254.170.23/v1/credentials", "http://[fd00:ec2::23]/v1/credentials", "http://[fd20:ce::254]/", "http://[fd00:c1::a9fe:a9fe]/opc/v2/instance/"]) {
      expect([url, egressDecide({ url, whitelist: null, egress: {} }).verdict]).toEqual([url, "prompt"]);
      expect(egressDecide({ url, whitelist: null, egress: { dangerMode: true } }).verdict).toBe("prompt");
      expect(egressDecide({ url, whitelist: null, egress: { allowHosts: [normalizeHost(url)!] } }).verdict).toBe("allow");
    }
  });
});

const work = mkdtempSync(join(tmpdir(), "lucid-network-store-"));
afterAll(() => rmSync(work, { recursive: true, force: true }));
const NAMES = { whitelist: "lucid-whitelist.json", egress: "lucid-egress.json" } as const;
const SAVE = {
  whitelist: `try { wl.updateWhitelist((s) => wl.upsertEntry(s, { id: "n1", kind: "domain", pattern: "example.com", zone: "external", scope: "always" })); } catch { /* a change that cannot be saved is reported to the caller */ }`,
  egress: `eg.recordEgress("https://example.com/", "allow-site");`,
};
const ASKS = (url: string) => `return eg.egressDecisionDetailed(${JSON.stringify(url)}).verdict === "prompt";`;

function freshHome(): { home: string; omp: string } {
  const home = mkdtempSync(join(work, "home-"));
  const omp = join(home, ".omp");
  mkdirSync(omp);
  writeFileSync(join(home, "managed.json"), "{}");
  return { home, omp };
}

/** Run `body` with the real modules in a child whose home is `home`: the JSON value it returns, and its log. */
function inHome(home: string, body: string): { out: unknown; log: string } {
  const at = (f: string) => JSON.stringify(join(import.meta.dir, f));
  const code = `const wl = await import(${at("network_whitelist.ts")}); const eg = await import(${at("egress_policy.ts")});
const lp = await import(${at("local_providers_runtime.ts")}); const fs = await import("node:fs");
const out = await (async () => { ${body} })(); console.log("RESULT " + JSON.stringify(out ?? null));`;
  const r = Bun.spawnSync([process.execPath, "-e", code], { cwd: home, env: { ...process.env, HOME: home, USERPROFILE: home, LUCID_MANAGED_CONFIG: join(home, "managed.json") } });
  const log = r.stderr.toString();
  const line = r.stdout.toString().split("\n").find((l) => l.startsWith("RESULT "));
  if (!line) throw new Error(`child failed (${r.exitCode}): ${log.slice(0, 600)}`);
  return { out: JSON.parse(line.slice(7)), log };
}
const copies = (omp: string, name: string) => readdirSync(omp).filter((n) => n.startsWith(name) && n.endsWith(".bad")).map((n) => readFileSync(join(omp, n), "utf8"));

describe.skipIf(process.platform === "win32")("store files that are links", () => {
  for (const kind of ["whitelist", "egress"] as const) {
    const name = NAMES[kind];
    for (const how of ["absolute", "relative"] as const) {
      test(`${kind}: a save keeps a link (${how}) and writes its target`, () => {
        const { home, omp } = freshHome();
        mkdirSync(join(home, "dot"));
        writeFileSync(join(home, "dot", name), "{}");
        symlinkSync(how === "absolute" ? join(home, "dot", name) : join("..", "dot", name), join(omp, name));
        inHome(home, SAVE[kind]);
        expect(lstatSync(join(omp, name)).isSymbolicLink()).toBe(true);
        expect(readFileSync(join(home, "dot", name), "utf8")).toContain("example.com");
        expect(readdirSync(join(home, "dot"))).toEqual([name]);
      });
    }

    test(`${kind}: a link to a missing file: the target is written when its folder exists`, () => {
      const { home, omp } = freshHome();
      mkdirSync(join(home, "real", "omp"), { recursive: true });
      mkdirSync(join(home, "real", "dot"));
      // The .omp folder is itself a link, and the file is reached through a second link.
      rmSync(omp, { recursive: true });
      symlinkSync(join(home, "real", "omp"), omp);
      symlinkSync(join("..", "dot", "first"), join(omp, name));
      symlinkSync("last.json", join(home, "real", "dot", "first"));
      inHome(home, SAVE[kind]);
      expect(lstatSync(join(omp, name)).isSymbolicLink()).toBe(true);
      expect(readFileSync(join(home, "real", "dot", "last.json"), "utf8")).toContain("example.com");
      expect(copies(omp, name)).toEqual([]); // there was no old text to keep
    });

    test(`${kind}: a link into a missing folder stays as it is and keeps asking`, () => {
      const { home, omp } = freshHome();
      symlinkSync(join(home, "gone", name), join(omp, name));
      inHome(home, SAVE[kind]);
      expect(lstatSync(join(omp, name)).isSymbolicLink()).toBe(true);
      expect(existsSync(join(home, "gone"))).toBe(false);
      expect(inHome(home, ASKS("https://example.org/")).out).toBe(true);
    });

    for (const present of [false, true]) {
      test(`${kind}: a link through .. of a linked folder is written where the system finds it (${present ? "file" : "no file"} there)`, () => {
        const { home, omp } = freshHome();
        mkdirSync(join(home, "real", "deep"), { recursive: true });
        symlinkSync(join(home, "real", "deep"), join(omp, "ln"));
        symlinkSync("ln/../x.json", join(omp, name)); // the system reads real/x.json
        writeFileSync(join(omp, "x.json"), "another file");
        if (present) writeFileSync(join(home, "real", "x.json"), "{}");
        inHome(home, SAVE[kind]);
        expect(readFileSync(join(omp, "x.json"), "utf8")).toBe("another file");
        expect(lstatSync(join(omp, name)).isSymbolicLink()).toBe(true);
        expect(readFileSync(join(home, "real", "x.json"), "utf8")).toContain("example.com");
      });
    }
  }
});

describe("store files that could not be read", () => {
  test.skipIf(process.platform === "win32")("a file that can be read again before the write is still copied", () => {
    for (const kind of ["whitelist", "egress"] as const) {
      const { home, omp } = freshHome();
      const file = join(omp, NAMES[kind]);
      const before = '{"alwaysAskHosts":["example.org"],"entries":[]}';
      writeFileSync(file, before, { mode: 0o000 });
      const change = kind === "egress"
        ? `const s = eg.applyEgressChoice(eg.loadEgress(), "https://example.com/", "allow-site"); fs.chmodSync(${JSON.stringify(file)}, 0o600); wl.writeStoreFile(${JSON.stringify(file)}, s);`
        : `const s = [(w) => wl.setPosture(w, {}), (w) => wl.removeEntry(w, "x"), (w) => wl.upsertEntry(w, { id: "n1", kind: "domain", pattern: "example.com", zone: "external", scope: "always" })].reduce((w, f) => f(w), wl.loadWhitelist()); fs.chmodSync(${JSON.stringify(file)}, 0o600); wl.writeStoreFile(${JSON.stringify(file)}, { ...wl.sanitizeStore(s), unreadable: s.unreadable });`;
      inHome(home, change);
      expect(readFileSync(file, "utf8")).toContain("example.com");
      expect(readFileSync(file, "utf8")).not.toContain("unreadable");
      expect(copies(omp, NAMES[kind])).toEqual([before]);
    }
  });

  test("an egress file whose lists are not lists is copied before it is replaced", () => {
    const { home, omp } = freshHome();
    const before = '{"alwaysAskHosts":"example.org"}';
    writeFileSync(join(omp, NAMES.egress), before);
    inHome(home, SAVE.egress);
    expect(copies(omp, NAMES.egress)).toEqual([before]);
  });

  test("allowing one site on an unreadable egress file turns allow-all off, so every other site asks", () => {
    const { home, omp } = freshHome();
    writeFileSync(join(omp, NAMES.egress), '{"alwaysAskHosts":["example.org"],');
    const { log } = inHome(home, SAVE.egress);
    expect(log).toContain("asks until");
    expect(inHome(home, `return ["example.com", "example.org", "example.net"].map((h) => eg.egressDecisionDetailed("https://" + h + "/").verdict);`).out).toEqual(["allow", "prompt", "prompt"]);
    expect(inHome(home, `return wl.loadWhitelist().posture;`).out).toEqual({ allowAll: false, allowWebSearch: true });
    inHome(home, `wl.updateWhitelist((s) => wl.setPosture(s, { allowAll: true }));`);
    expect(inHome(home, ASKS("https://example.net/")).out).toBe(false);
  });

  test("allowing everything on an unreadable egress file is saved for that one site; on a readable file it is saved as asked", () => {
    const { home, omp } = freshHome();
    writeFileSync(join(omp, NAMES.egress), '{"alwaysAskHosts":["example.org"],');
    const DANGER = `eg.recordEgress("https://example.com/", "danger");`;
    const ANSWERS = `return ["example.com", "example.org", "example.net"].map((h) => eg.egressDecisionDetailed("https://" + h + "/").verdict);`;
    const { log } = inHome(home, DANGER);
    expect(log).toContain("asks until");
    expect(JSON.parse(readFileSync(join(omp, NAMES.egress), "utf8"))).toEqual({ dangerMode: false, allowHosts: ["example.com"], alwaysAskHosts: [] });
    expect(inHome(home, ANSWERS).out).toEqual(["allow", "prompt", "prompt"]);
    inHome(home, DANGER); // the file is readable now
    expect(inHome(home, ANSWERS).out).toEqual(["allow", "allow", "allow"]);
  });

  test("a site choice on a readable egress file leaves the whitelist file alone", () => {
    const { home, omp } = freshHome();
    writeFileSync(join(omp, NAMES.egress), "{}");
    inHome(home, SAVE.egress);
    expect(readdirSync(omp)).toEqual([NAMES.egress]);
  });

  test("registering local providers never writes over an unreadable whitelist, and logs once", () => {
    const { home, omp } = freshHome();
    const before = '{"posture":{"allowAll":true';
    writeFileSync(join(omp, NAMES.whitelist), before);
    const REGISTER = `const d = { id: "a", ompProvider: "a", name: "A", engine: "vllm", baseUrl: "http://127.0.0.1:8000/v1", zone: "internal", authKind: "none", models: [], enabled: true }; return [await lp.registerLocalProviderEgress([d], 1), await lp.registerLocalProviderEgress([d], 1)];`;
    const r = inHome(home, REGISTER);
    expect(r.out).toEqual([0, 0]);
    expect(r.log.split("\n").filter((l) => l.includes(NAMES.whitelist))).toHaveLength(1);
    expect(readdirSync(omp)).toEqual([NAMES.whitelist]);
    expect(readFileSync(join(omp, NAMES.whitelist), "utf8")).toBe(before);
    writeFileSync(join(omp, NAMES.whitelist), "{}");
    expect(inHome(home, REGISTER).out).toEqual([1, 1]);
  });

  test("registering local providers leaves a whitelist with an entry it cannot use as it is, and Settings names the entry", () => {
    const { home, omp } = freshHome();
    const before = JSON.stringify({ version: 1, posture: { allowAll: false, allowWebSearch: true },
      entries: [{ id: "w1", kind: "domain", pattern: "example.org", zone: "external", scope: "projct", project: "/a" }] });
    writeFileSync(join(omp, NAMES.whitelist), before);
    const REGISTER = `const d = { id: "a", ompProvider: "a", name: "A", engine: "vllm", baseUrl: "http://127.0.0.1:8000/v1", zone: "internal", authKind: "none", models: [], enabled: true }; return [await lp.registerLocalProviderEgress([d], 1), eg.networkListProblems()];`;
    const r = inHome(home, REGISTER);
    expect(r.out).toEqual([0, ['The whitelist entry "example.org" cannot be read, so it is not used.']]);
    expect(readFileSync(join(omp, NAMES.whitelist), "utf8")).toBe(before);
  });

  test("a site choice on an unreadable egress file keeps the old whitelist text when an entry was left out", () => {
    const { home, omp } = freshHome();
    const before = JSON.stringify({ version: 1, posture: { allowAll: true, allowWebSearch: true },
      entries: [{ id: "w1", kind: "domain", pattern: "example.org", zone: "external", scope: "projct", project: "/a" }] });
    writeFileSync(join(omp, NAMES.whitelist), before);
    writeFileSync(join(omp, NAMES.egress), "{");
    inHome(home, SAVE.egress);
    const copies = readdirSync(omp).filter((n) => n.startsWith(`${NAMES.whitelist}.`) && n.endsWith(".bad"));
    expect(copies.map((n) => readFileSync(join(omp, n), "utf8"))).toEqual([before]);
  });

  test("an always-ask entry that cannot be read is named", () => {
    const { home, omp } = freshHome();
    writeFileSync(join(omp, NAMES.egress), JSON.stringify({ allowHosts: [], alwaysAskHosts: ["example.com", "https://*.example.org"] }));
    expect(inHome(home, `return [eg.networkListProblems(), eg.unreadableNetworkFiles().length];`).out)
      .toEqual([['The always-ask entry "https://*.example.org" cannot be read.'], 1]);
  });

  test("the files that could not be read are named", () => {
    const { home, omp } = freshHome();
    const LIST = `return eg.unreadableNetworkFiles();`;
    expect(inHome(home, LIST).out).toEqual([]);
    writeFileSync(join(omp, NAMES.egress), "{");
    expect(inHome(home, LIST).out).toEqual([join(omp, NAMES.egress)]);
    writeFileSync(join(omp, NAMES.whitelist), "");
    expect(inHome(home, LIST).out).toEqual([join(omp, NAMES.whitelist), join(omp, NAMES.egress)]);
  });
});
