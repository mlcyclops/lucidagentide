// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/master_extensions_parity.test.ts - P-TUI.1 acceptance A4 (and the A7 extension rule): ONE list decides
// the master's extensions for the GUI master spawn and for `lucid tui`: omp_start.ts chatSession. For the same
// capability inputs the TUI's extensions are the GUI master's minus only the documented exclusions, and the
// extensions that need the GUI window follow the engine: a headless engine loads neither the browser nor the secret
// intake dialog, and each omission says why.

import { describe, expect, test } from "bun:test";
import { chatSession } from "../harness/launcher/omp_start.ts";
import { TUI_EXCLUDED, tuiMasterSession, type TuiMasterOpts } from "./master_extensions.ts";

const MATRIX: TuiMasterOpts[] = [];
for (const hasMain of [true, false]) for (const creator of [true, false]) for (const codeGraph of [true, false]) MATRIX.push({ hasMain, creator, codeGraph });
const CREATOR = ["design_extension", "drift_extension", "openfilm_extension", "img2threejs_extension"];

describe("A4: the TUI loads the GUI master's extensions, minus only the documented exclusions", () => {
  test("the documented exclusions are sandbox_grant, secret_intake and open_work (ADR-0868)", () => {
    expect(Object.keys(TUI_EXCLUDED).sort()).toEqual(["open_work_extension", "sandbox_grant_extension", "secret_intake_extension"]);
  });

  for (const caps of MATRIX) {
    test(`same inputs, same set: ${JSON.stringify(caps)}`, () => {
      const chat = chatSession({ codeGraph: caps.codeGraph });
      const tui = tuiMasterSession(caps);
      expect(tui.protects).toEqual(chat.protects);
      // chat order kept; every chat extension is either loaded or omitted with a reason, never dropped silently
      expect(tui.convenience).toEqual(chat.convenience.filter((n) => !tui.omitted.some((o) => o.name === n)));
      for (const o of tui.omitted) expect(o.reason.length).toBeGreaterThan(0);
      const want = new Set(chat.convenience.filter((n) => n in TUI_EXCLUDED || (!caps.hasMain && n === "browser_extension") || (!caps.creator && CREATOR.includes(n))));
      expect(new Set(tui.omitted.map((o) => o.name))).toEqual(want);
    });
  }

  test("the TUI on a GUI engine gets the browser; secret intake and sandbox grant are omitted with a tui reason", () => {
    const tui = tuiMasterSession({ hasMain: true, creator: true, codeGraph: true });
    expect(tui.convenience).toContain("browser_extension");
    expect(tui.protects).toContain("vault_redact_extension");
    for (const n of ["secret_intake_extension", "sandbox_grant_extension"]) {
      expect(tui.convenience).not.toContain(n);
      expect(tui.omitted.find((o) => o.name === n)?.reason).toMatch(/^tui: \S/);
    }
  });
});

describe("A7 (function level): a headless engine loads no GUI-window extension", () => {
  test("no browser, no secret intake; the browser's omission says headless", () => {
    const tui = tuiMasterSession({ hasMain: false, creator: true, codeGraph: true });
    expect(tui.convenience).not.toContain("browser_extension");
    expect(tui.convenience).not.toContain("secret_intake_extension");
    expect(tui.omitted.find((o) => o.name === "browser_extension")?.reason).toMatch(/headless/i);
    expect(tui.omitted.find((o) => o.name === "secret_intake_extension")?.reason).toMatch(/headless/i);
  });
});
