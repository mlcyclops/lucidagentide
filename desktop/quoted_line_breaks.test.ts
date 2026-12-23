// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/quoted_line_breaks.test.ts: P-POLICY.2 (ADR-0841). A line break inside quoted text that a POSIX shell
// passes on as written is part of a word; everywhere else a line break separates commands.

import { describe, expect, test } from "bun:test";
import { classifyCommand, type ExecClass } from "./exec_policy.ts";
import cases from "./fixtures/policy_cases/quoted_line_breaks.json";

const classify: (command: string, shell?: "posix" | "windows") => ExecClass = classifyCommand;

describe("quoted_line_breaks.json: every command is rated as stated", () => {
  for (const c of cases as { id: string; command: string; shell: "posix" | "windows"; risk: string; tier: string; key?: string | null; alwaysPrompt: boolean }[]) {
    test(`${c.id} (${c.shell}): ${JSON.stringify(c.command)}`, () => {
      const r = classify(c.command, c.shell);
      const got = { risk: r.risk, tier: r.tier, alwaysPrompt: r.alwaysPrompt, ...("key" in c ? { key: r.key } : {}) };
      expect(got as unknown).toEqual({ risk: c.risk, tier: c.tier, alwaysPrompt: c.alwaysPrompt, ...("key" in c ? { key: c.key } : {}) });
    });
  }
});
