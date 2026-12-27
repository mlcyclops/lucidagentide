// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/master_extensions_parity.test.ts - P-TUI.1 acceptance A4 (and the A7 extension rule): ONE list decides
// the master's extensions for the GUI master spawn and for `lucid tui`. For the same capability inputs the TUI's
// extension set is the GUI master's set minus only the documented exclusion (sandbox_grant: it changes the GUI
// master's sandbox). Extensions that need the GUI window follow the engine: a headless engine loads neither the
// browser nor the secret intake dialog, on either surface, and each omission says why.

import { describe, expect, test } from "bun:test";
import { masterExtensionArgs, TUI_EXCLUDED, type ExtId, type MasterExtOpts } from "./master_extensions.ts";

const GATE = "/repo/harness/omp/security_extension.ts";
const asset = (file: string): string => `/repo/harness/omp/${file}`;
const base = (over: Partial<MasterExtOpts>): MasterExtOpts => ({ gate: GATE, surface: "gui", hasMain: true, creator: true, codeGraphAgent: true, asset, exists: () => true, ...over });

/** Every combination of the capability inputs. */
const MATRIX: Pick<MasterExtOpts, "hasMain" | "creator" | "codeGraphAgent">[] = [];
for (const hasMain of [true, false]) for (const creator of [true, false]) for (const codeGraphAgent of [true, false]) MATRIX.push({ hasMain, creator, codeGraphAgent });

/** The `-e` paths of an argv, asserting it is nothing but well-formed `-e <path>` pairs. */
function extPaths(args: string[]): string[] {
  expect(args.length % 2).toBe(0);
  const out: string[] = [];
  for (let i = 0; i < args.length; i += 2) { expect(args[i]).toBe("-e"); out.push(args[i + 1]!); }
  return out;
}

describe("A4: the TUI loads the GUI master's extensions, minus only the documented exclusions", () => {
  test("the documented exclusions are sandbox_grant and secret_intake (spec Lead Ruling 2, ADR-0868)", () => {
    expect([...TUI_EXCLUDED]).toEqual(["sandbox_grant", "secret_intake"]);
  });

  for (const caps of MATRIX) {
    test(`same inputs, same set: ${JSON.stringify(caps)}`, () => {
      const gui = masterExtensionArgs(base({ ...caps, surface: "gui" }));
      const tui = masterExtensionArgs(base({ ...caps, surface: "tui" }));
      const want = gui.ids.filter((id) => !TUI_EXCLUDED.includes(id));
      expect([...tui.ids].sort()).toEqual([...want].sort());
      // ids and args agree, gate first, every path one the asset resolver gave
      for (const plan of [gui, tui]) {
        const paths = extPaths(plan.args);
        expect(paths.length).toBe(plan.ids.length);
        expect(plan.ids[0]).toBe("gate");
        expect(paths[0]).toBe(GATE);
        expect(new Set(paths).size).toBe(paths.length);
      }
      // the excluded ones are named with a reason, never dropped silently
      for (const id of TUI_EXCLUDED) if (gui.ids.includes(id)) expect(tui.omitted.some((o) => o.id === id && o.reason.length > 0)).toBe(true);
    });
  }

  test("the GUI master with every capability on carries the whole engine-backed set", () => {
    const gui = masterExtensionArgs(base({ surface: "gui" }));
    const core: ExtId[] = ["gate", "mcp_result_gate", "knowledge", "fleet", "interject", "checkin", "browser", "secret_intake", "sandbox_grant", "vault_redact", "codegraph", "design", "drift", "openfilm", "img2threejs"];
    for (const id of core) expect(gui.ids).toContain(id);
  });

  test("the TUI on a GUI engine gets the browser; secret intake and sandbox grant are omitted with a tui reason", () => {
    const tui = masterExtensionArgs(base({ surface: "tui", hasMain: true }));
    expect(tui.ids).toContain("browser");
    expect(tui.ids).toContain("vault_redact");
    for (const id of ["secret_intake", "sandbox_grant"] as const) {
      expect(tui.ids).not.toContain(id);
      expect(tui.omitted.find((o) => o.id === id)?.reason).toMatch(/^tui: \S/);
    }
  });

  test("a missing extension file is omitted on both surfaces with a reason; the gate path is always first", () => {
    const exists = (p: string): boolean => !p.endsWith("knowledge_extension.ts");
    for (const surface of ["gui", "tui"] as const) {
      const plan = masterExtensionArgs(base({ surface, exists }));
      expect(plan.ids).not.toContain("knowledge");
      expect(plan.omitted.find((o) => o.id === "knowledge")?.reason).toMatch(/missing/i);
      expect(plan.args.slice(0, 2)).toEqual(["-e", GATE]);
    }
  });
});

describe("A7 (function level): a headless engine loads no GUI-window extension", () => {
  for (const surface of ["gui", "tui"] as const) {
    test(`${surface}: no browser, no secret intake, each omission says headless`, () => {
      const plan = masterExtensionArgs(base({ surface, hasMain: false }));
      expect(plan.ids).not.toContain("browser");
      expect(plan.ids).not.toContain("secret_intake");
      const paths = extPaths(plan.args);
      expect(paths.some((p) => p.endsWith("browser_extension.ts"))).toBe(false);
      expect(paths.some((p) => p.endsWith("secret_intake_extension.ts"))).toBe(false);
      for (const id of ["browser", "secret_intake"] as const) expect(plan.omitted.find((o) => o.id === id)?.reason).toMatch(/headless/i);
    });
  }
});
