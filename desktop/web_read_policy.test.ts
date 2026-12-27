// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/web_read_policy.test.ts - P-EGRESS.3 (ADR-0864): the rule for a web address, with the user's real files in a
// home folder of its own (a child process: the policy modules fix their paths when they load), and the queue of
// questions.

import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { WebTarget } from "../harness/omp/web_targets.ts";
import { parseWebTargets, WebReads, type WebRule } from "./web_read_policy.ts";

const ROOT = mkdtempSync(join(tmpdir(), "lucid-web-rule-"));
afterAll(() => { rmSync(ROOT, { recursive: true, force: true, maxRetries: 5 }); });

/** Runs the gate on GATE_INPUT. The pages are not real: what counts is whether the gate would open them. */
const GATE_RUN = `
globalThis.fetch = async () => new Response("page");
const { webReadGate } = await import("../harness/omp/web_read_gate.ts");
const { paths, dialog } = JSON.parse(process.env.GATE_INPUT);
const ctx = dialog === null ? undefined : { hasUI: true, ui: { confirm: async () => dialog } };
const out = {};
for (const path of paths) out[path] = (await webReadGate("read", { path }, ctx, {}))?.reason ?? "opened";
console.log("RESULT" + JSON.stringify(out));`;

/** What the gate says without an engine (an editor, the terminal, a built agent), for `paths` given to `read`. With
 *  `app`, the settings the desktop app keeps in its own folder (ADR-0837), `settings` is only the old copy in ~/.omp. */
function gateHere(name: string, settings: object, whitelist: object, paths: string[], dialog?: boolean, app?: object): Record<string, string> {
  const home = join(ROOT, name), file = join(home, ".omp", "lucid-gui.json");
  const appData = process.platform === "win32" ? join(home, "a") : process.platform === "darwin" ? join(home, "Library", "Application Support") : join(home, ".config");
  if (app) {
    mkdirSync(join(appData, "lucidagentide-desktop"), { recursive: true });
    writeFileSync(join(appData, "lucidagentide-desktop", "lucid-gui.json"), JSON.stringify(app));
  }
  mkdirSync(join(home, ".omp"), { recursive: true });
  writeFileSync(file, JSON.stringify(settings));
  writeFileSync(join(home, ".omp", "lucid-whitelist.json"), JSON.stringify(whitelist));
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(LUCID_|PI_|OMP_)/i.test(k)));
  const r = Bun.spawnSync([process.execPath, "-e", GATE_RUN], { cwd: import.meta.dir, env: { ...env, GATE_INPUT: JSON.stringify({ paths, dialog: dialog ?? null }), HOME: home, USERPROFILE: home, APPDATA: join(home, "a"), LOCALAPPDATA: join(home, "l"), XDG_CONFIG_HOME: join(home, ".config"), ...(app ? {} : { LUCID_GUI_SETTINGS_FILE: file }) } });
  const line = r.stdout.toString().split("\n").find((l) => l.startsWith("RESULT"));
  if (!line) throw new Error(r.stderr.toString().slice(-2000));
  return JSON.parse(line.slice(6));
}
const STRICT = { version: 1, entries: [], posture: { allowAll: false, allowWebSearch: true } };
const OPEN = { version: 1, entries: [], posture: { allowAll: true, allowWebSearch: true } };

describe("the rule", () => {
  test("only listed sites: the rest needs a person, and without one it is a block", () => {
    const paths = ["https://example.com/a"];
    expect(gateHere("strict", {}, STRICT, paths)["https://example.com/a"]).toContain("nobody allowed it");
    expect(gateHere("strict", {}, STRICT, paths, false)["https://example.com/a"]).toContain("nobody allowed it");
    expect(gateHere("strict", {}, STRICT, paths, true)["https://example.com/a"]).toBe("opened");
  }, 30_000);

  test("the default setting opens an ordinary site and asks about a foreign one", () => {
    const out = gateHere("open", {}, OPEN, ["https://example.com/a", "https://example.ru/a"]);
    expect(out["https://example.com/a"]).toBe("opened");
    expect(out["https://example.ru/a"]).toContain("nobody allowed it");
  }, 30_000);

  test("CUI lockdown: nothing public, whatever the user allowed before, and this machine only with :raw", () => {
    const publicOnes = ["https://example.com/a", "www.example.com", "pr://7", "https://localhost@example.com/:raw"];
    const out = gateHere("cui", { asksageOnly: true }, OPEN, [...publicOnes, "http://localhost:8080/a", "http://localhost:8080/a:raw"], true);
    for (const p of publicOnes) expect([p, out[p]]).toEqual([p, expect.stringContaining("CUI lockdown is on")]);
    expect(out["http://localhost:8080/a"]).toContain("with :raw at the end");
    expect(out["http://localhost:8080/a:raw"]).toBe("opened");
  }, 30_000);

  test("without an engine the lockdown is read from the app's settings, not from the old copy in ~/.omp", () => {
    const paths = ["https://example.com/a"];
    expect(gateHere("moved", {}, OPEN, paths, true, { asksageOnly: true })[paths[0]!]).toContain("CUI lockdown is on");
    expect(gateHere("moved-off", { asksageOnly: true }, OPEN, paths, true, {})[paths[0]!]).toBe("opened");
  }, 30_000);
});

describe("the queue of questions", () => {
  const t = (url: string): WebTarget => ({ url, direct: false, reader: true });
  const decision = { verdict: "prompt", via: "host" } as const;
  const asks = (): WebRule => ({ verdict: "ask", decision });

  test("one question at a time, and what the first answer settled is not asked again", async () => {
    const reads = new WebReads(), asked: string[] = [];
    let site = false, open = 0;
    const rule = (): WebRule => (site ? { verdict: "allow", decision } : asks());
    const ask = async (x: WebTarget) => { asked.push(x.url); expect(++open).toBe(1); await Promise.resolve(); open--; site = true; return true; };
    const all = await Promise.all(["https://a.test/1", "https://a.test/2", "https://a.test/3"].map((u) => reads.decide([t(u)], rule, ask)));
    expect(all.every((a) => a.allow)).toBe(true);
    expect(asked).toEqual(["https://a.test/1"]);
  });

  test("a no stops the call, and neither it nor a failure blocks the next question", async () => {
    const reads = new WebReads();
    expect(await reads.decide([t("https://a.test"), t("https://b.test")], asks, async (x) => x.url !== "https://b.test")).toMatchObject({ allow: false });
    await expect(reads.decide([t("https://b.test")], asks, () => Promise.reject(new Error("lost")))).rejects.toThrow("lost");
    expect(await reads.decide([t("https://b.test")], asks, async () => true)).toMatchObject({ allow: true });
  });

  test("an allowed address stays allowed for the turn, a blocked one never is", async () => {
    const reads = new WebReads();
    let asked = 0;
    const ask = async () => { asked++; return true; };
    await reads.decide([t("https://a.test/1")], asks, ask);
    await reads.decide([t("https://a.test/1")], asks, ask);
    expect(asked).toBe(1);
    expect(await reads.decide([t("https://a.test/1")], () => ({ verdict: "block", reason: "lockdown" }), ask)).toEqual({ allow: false, reason: "lockdown" });
    reads.clear();
    await reads.decide([t("https://a.test/1")], asks, ask);
    expect(asked).toBe(2);
  });

  test("a call given up while it waits is not asked about", async () => {
    expect(await new WebReads().decide([t("https://a.test")], asks, async () => true, AbortSignal.abort())).toMatchObject({ allow: false });
  });
});

test("a request body that names no address is refused", () => {
  for (const raw of [undefined, [], [{}], ["https://a.test"], [{ url: 1 }], Array(101).fill({ url: "https://a.test" })]) expect(parseWebTargets(raw)).toBeNull();
  expect(parseWebTargets([{ url: "https://a.test", direct: "yes" }])).toEqual([{ url: "https://a.test", direct: false, reader: false }]);
});
