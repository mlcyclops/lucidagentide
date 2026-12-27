// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { analyze, GATE_DECIDERS, parseImports, rewrite } from "./parity_engine_boundary.ts";

test("type-only imports are told apart from value imports", () => {
  const got = parseImports(
    [
      'import type { A } from "./a.ts";',
      'import { type B, type C } from "./b.ts";',
      'import { type D, e } from "./d.ts";',
      "import {\n  f,\n} from '../harness/f.ts';",
      'export { g } from "./g.ts";',
      'import "./side.ts";',
      'const m = await import("./dyn.ts");',
    ].join("\n"),
  );
  expect(got).toEqual([
    { spec: "./a.ts", typeOnly: true },
    { spec: "./b.ts", typeOnly: true },
    { spec: "./d.ts", typeOnly: false },
    { spec: "../harness/f.ts", typeOnly: false },
    { spec: "./g.ts", typeOnly: false },
    { spec: "./side.ts", typeOnly: false },
    { spec: "./dyn.ts", typeOnly: false },
  ]);
});

test("the amendment rules sort a small tree", () => {
  const root = mkdtempSync(join(tmpdir(), "boundary-"));
  const put = (p: string, s: string) => {
    mkdirSync(dirname(join(root, p)), { recursive: true });
    writeFileSync(join(root, p), s);
  };
  put("harness/security/gate.ts", "export const decide = 1;");
  put("harness/wraps_gate.ts", 'import { decide } from "./security/gate.ts"; export const w = decide;');
  put("harness/pure.ts", "export const p = 1;");
  put("desktop/omp.ts", 'import { x } from "@oh-my-pi/pi-utils";');
  put("desktop/via.ts", 'import { w } from "../harness/wraps_gate.ts";');
  put("desktop/typed.ts", 'import type { decide } from "../harness/security/gate.ts"; import { p } from "../harness/pure.ts";');
  put("desktop/calls_omp.ts", 'import "./omp.ts";');
  put("desktop/x_routes.ts", 'import "./via.ts";');
  put("desktop/y_routes.ts", 'import "./typed.ts";');
  put("desktop/dev.ts", "");
  put("desktop/renderer/ui.ts", 'import "@oh-my-pi/pi-utils";');
  put("desktop/omp.test.ts", 'import "@oh-my-pi/pi-utils";');
  put("harness/scripts/demo.ts", 'import "../security/gate.ts";');
  put("harness/pure.test.ts", "");
  const a = analyze(root);
  // Harness sources are sorted by what they reach, the same list as the desktop modules; QA scripts and tests are not sources.
  expect(a.harness).toEqual(["harness/pure.ts", "harness/security/gate.ts", "harness/wraps_gate.ts"]);
  expect([...a.last.keys()].sort()).toEqual([
    "dev.ts",
    "harness/security/gate.ts",
    "harness/wraps_gate.ts",
    "omp.ts",
    "via.ts",
    "x_routes.ts",
  ]);
  expect(a.last.get("via.ts")).toBe("harness/security/gate.ts");
  expect(a.last.get("harness/wraps_gate.ts")).toBe("harness/security/gate.ts");
  // Only direct imports count for desktop modules: calling a module that moves last does not hold back the caller.
  expect(a.portable.sort()).toEqual(["calls_omp.ts", "typed.ts", "y_routes.ts"]);
  expect(a.callsLast).toEqual(["calls_omp.ts"]);
  expect(a.allowlist).toEqual(["harness/pure.ts"]);
});

test("docs/parity/modules.md agrees with desktop/ (bun tools/parity_engine_boundary.ts --write fixes it)", () => {
  const root = join(import.meta.dir, "..");
  const a = analyze(root);
  for (const n of Object.keys(GATE_DECIDERS)) expect([...a.modules, ...a.harness]).toContain(n.startsWith("harness/") ? n : `desktop/${n}`);
  // Rule (d): the scheduler suspends an agent automation whose trust label is not `trusted` (automations.ts
  // agentAutomationGate), so the module acts on a trust label and moves with the gate (review of #1012).
  expect(a.last.has("automations.ts")).toBe(true);
  // The same for a harness file whose imports do not show it: a derived fact's trust label comes from here.
  expect(a.last.has("harness/security/trust_propagation.ts")).toBe(true);
  const md = readFileSync(join(root, "docs/parity/modules.md"), "utf8");
  expect(rewrite(md, a) === md).toBe(true);
});
