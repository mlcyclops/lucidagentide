// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/policy_cases.test.ts: P-POLICY.2 (ADR-0841). Reads the shared case files in fixtures/policy_cases
// (see the README there) and checks that the command classifier and the ask helpers rate every case as stated.

import { describe, expect, test } from "bun:test";
import { classifyCommand, execFloor, execManagedDeny, type ExecClass, type ExecStore, type RiskTier } from "./exec_policy.ts";
import cases from "./fixtures/policy_cases/commands.json";
import forms from "./fixtures/policy_cases/always_prompt_forms.json";
import ordinary from "./fixtures/policy_cases/ordinary_commands.json";

interface CommandCase { id: string; command: string; shell?: "posix" | "windows"; risk: string; tier: string; key?: string | null; alwaysPrompt: boolean }
interface AskCase { id: string; toolCall: unknown; requestTools?: string[]; store: ExecStore; floor: boolean; class: string }

const classify: (command: string, shell?: "posix" | "windows") => ExecClass = classifyCommand;

describe("commands.json: every command is rated as stated", () => {
  for (const c of cases.commands as CommandCase[]) {
    test(`${c.id}: ${JSON.stringify(c.command)}`, () => {
      const r = classify(c.command, c.shell);
      const got = { risk: r.risk, tier: r.tier, alwaysPrompt: r.alwaysPrompt, ...("key" in c ? { key: r.key } : {}) };
      expect(got as unknown).toEqual({ risk: c.risk, tier: c.tier, alwaysPrompt: c.alwaysPrompt, ...("key" in c ? { key: c.key } : {}) });
    });
  }
});

describe("commands.json: every ask is classed by its command when it carries one", () => {
  for (const a of cases.asks as AskCase[]) {
    test(a.id, () => {
      const tools = a.requestTools ?? [];
      // The eval class is the only one whose program is "eval", so a policy that denies it names the class.
      const isEval = execManagedDeny(a.toolCall, { denyPrograms: ["eval"] }, ...tools) !== null;
      expect({ floor: execFloor(a.toolCall, a.store, ...tools) !== null, isEval }).toEqual({ floor: a.floor, isEval: a.class === "eval" });
    });
  }
});

describe("always_prompt_forms.json: the T4 commands stay T4 wherever they stand", () => {
  for (const frame of forms.frames) {
    test(JSON.stringify(frame), () => {
      const at = frame.indexOf("{}");
      const lines = forms.commands.map((c) => frame.slice(0, at) + c + frame.slice(at + 2));
      expect(lines.filter((l) => { const r = classify(l); return r.tier !== "T4" || !r.alwaysPrompt; })).toEqual([]);
    });
  }
});

describe("ordinary_commands.json: everyday commands", () => {
  test("the list holds at least 200 different commands", () => {
    expect(new Set(ordinary.map((o) => o.command)).size).toBeGreaterThanOrEqual(200);
  });
  test("a command that ran without asking still does, unless the entry gives a reason", () => {
    const asks = ordinary.filter((o) => o.before.risk === "safe" && !("reason" in o) && classify(o.command).risk !== "safe");
    expect(asks.map((o) => o.command)).toEqual([]);
  });
  test("an entry with a reason does ask", () => {
    const quiet = ordinary.filter((o) => "reason" in o && classify(o.command).risk === "safe");
    expect(quiet.map((o) => o.command)).toEqual([]);
  });
});

describe("a program named by path has its own key", () => {
  test("an allow on the bare name covers only the bare name and the system folders", () => {
    const tiers = (list: string[]): RiskTier[] => list.map((c) => classify(c).tier);
    expect(tiers(["/usr/bin/npm install x", "npm install x"])).toEqual(["T2", "T2"]);
    for (const [bare, path] of [["npm install x", "./npm install x"], ["make build", "/tmp/make build"], ["sort -o out a", "./sort -o out a"]] as const) {
      expect([path, classify(path).key === classify(bare).key]).toEqual([path, false]);
    }
  });
});

describe("a long command is rated in bounded time", () => {
  const LIMIT = 64 * 1024;
  const units = ["|sh", "x|env ", "|& ", "rm x ", "rm -", "a -r ", "git ", "git clean ", "sed s/a/b/ ", '"', "'", "\\", "\\\"", "$(", "`", "(", "{ ", "<(", "bash -c ", "eval ", "env -u ", "X=1 ", "| bash -c '", "powershell /enc ", "rd/s", "\n", "\nls", ";", "> /dev/", "-", "a"];
  const fill = (unit: string, size: number): string => ("x " + unit.repeat(Math.ceil(size / unit.length))).slice(0, size - 1) + "x";
  /** The best of three runs, so a busy machine does not decide the result. */
  const ms = (cmd: string): number => {
    let best = Infinity;
    for (let i = 0; i < 3 && best >= 200; i++) { const t = performance.now(); classify(cmd); best = Math.min(best, performance.now() - t); }
    return best;
  };
  for (const unit of units) {
    // Growing sizes, stopping at the first slow one, so a slow classifier fails here instead of hanging.
    test(`${JSON.stringify(unit)} repeated, from 1 KB to 120 KB`, () => {
      const slow = [1_000, 2_000, 4_000, 8_000, 16_000, 32_000, LIMIT, 120_000].find((size) => ms(fill(unit, size)) >= 200);
      expect(slow).toBeUndefined();
    }, 60_000);
  }
  test("over 64 KiB always asks and stores nothing; at 64 KiB the command is still read", () => {
    const at = "echo " + "a".repeat(LIMIT - 5);
    expect(classify(at)).toMatchObject({ risk: "safe", tier: "T0", key: "echo" });
    expect(classify(at + "a")).toMatchObject({ risk: "risky", tier: "T4", key: null, alwaysPrompt: true });
  });
  test("the size is counted in UTF-8 bytes", () => {
    expect(classify("echo '" + "\u00e9".repeat(LIMIT / 2) + "'")).toMatchObject({ tier: "T4", alwaysPrompt: true });
  });
});
