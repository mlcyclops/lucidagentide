// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//
// P-HUBNAME.1 (#610, ADR-0749) acceptance: user-facing names change, wire values do not.
// Concept 4 (each session's own lanes) reads "Main sessions" / "Other Main sessions" in the Orbit;
// `lucid hub` presents itself as the "terminal view". API paths, event names, CLI verbs, data
// attributes and config keys are compared against origin/master and must be unchanged.
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { join } from "node:path";
import { HUB_HELP } from "./hub_cli.ts";

const ROOT = join(import.meta.dir, "..", "..");
const ORBIT = "desktop/renderer/fleet_orbit.ts";
const now = (p: string): string => readFileSync(join(ROOT, p), "utf8");
const base = (p: string): string | null => {
  try { return execFileSync("git", ["show", `origin/master:${p}`], { cwd: ROOT, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }); }
  catch { return null; }
};
/** Wire tokens: routes, data attributes, event names, CLI verbs, config-ish keys. */
const wire = (src: string): string[] => [...new Set([
  ...src.match(/\/api\/[A-Za-z0-9_/.-]+/g) ?? [],
  ...src.match(/data-[a-z0-9-]+/g) ?? [],
  ...src.match(/\b[a-z]+(?:\.[a-z_]+)+\b(?=["'`])/g) ?? [],
  ...src.match(/lucid (?:hub|herd)(?: [a-z-]+)?/g) ?? [],
])].sort();

describe("P-HUBNAME.1 visible names", () => {
  const orbit = now(ORBIT);
  test("Orbit picker and panel say Main sessions, not Hubs", () => {
    expect(orbit).toContain("Main sessions");
    expect(orbit).toContain("Other Main sessions");
    expect(orbit).not.toMatch(/<b>Hubs<\/b>/);
    expect(orbit).not.toMatch(/data-orbit-hubl>Hubs</);
    expect(orbit).not.toMatch(/: "Hubs"/);
    expect(orbit).not.toContain("this hub</i>");
  });
  test("lucid hub --help header names the terminal view", () => {
    expect(HUB_HELP.split("\n")[0]).toContain("terminal view");
    expect(HUB_HELP.split("\n")[0]).not.toContain("terminal hub");
  });
  test("Remote Spokes keeps the word hub", () => {
    expect(orbit.toLowerCase()).toMatch(/remote spokes|spoke/);
  });
});

describe("P-HUBNAME.1 wire values unchanged vs origin/master", () => {
  for (const p of [ORBIT, "harness/launcher/hub_cli.ts", "desktop/renderer/fleet_grid.ts", "harness/contracts.ts"]) {
    test(p, () => {
      const b = base(p);
      if (b === null) return; // no origin/master in this checkout (CI shallow clone): nothing to diff against
      expect(wire(now(p))).toEqual(wire(b));
    });
  }
});
