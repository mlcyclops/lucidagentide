// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/policy_cases_more.test.ts: P-POLICY.2 (ADR-0841). Reads fixtures/policy_cases/commands_more.json, checks
// the program names a class carries for the managed denylist, and holds the word reader to what a real shell does.

import { describe, expect, test } from "bun:test";
import { readLine } from "./command_words.ts";
import { classifyCommand, classifyExecAsk, execFloor, execManagedDeny, execVerdict, type ExecStore, UNKNOWN_PROGRAM } from "./exec_policy.ts";
import first from "./fixtures/policy_cases/commands.json";
import cases from "./fixtures/policy_cases/commands_more.json";

/** Whether the time to read `unit` over and over grows with the length only: 65,000 characters take under 200 ms or, on a
 *  busy machine, less than 10 times as long as a quarter of them, read in turns. Quadratic work takes 16 times as long. */
function inProportion(unit: string, read: (text: string) => unknown): boolean {
  const time = (text: string) => { const t = performance.now(); read(text); return performance.now() - t; };
  const [part, whole] = [16_250, 65_000].map((n) => unit.repeat(Math.floor(n / unit.length))) as [string, string];
  let short = Infinity, long = Infinity;
  for (let i = 0; i < 5 && long >= 200; i++) { short = Math.min(short, time(part)); long = Math.min(long, time(whole)); }
  return long < 200 || long < 10 * short;
}

describe("commands_more.json: every command is rated as stated", () => {
  for (const c of cases.commands as { id: string; command: string; shell?: string; risk: string; tier: string; key?: string | null; alwaysPrompt: boolean }[]) {
    test(`${c.id}: ${JSON.stringify(c.command)}`, () => {
      const r = c.shell === "posix" || c.shell === "windows" ? classifyCommand(c.command, c.shell) : classifyCommand(c.command);
      const got = { risk: r.risk, tier: r.tier, alwaysPrompt: r.alwaysPrompt, ...("key" in c ? { key: r.key } : {}) };
      expect(got as unknown).toEqual({ risk: c.risk, tier: c.tier, alwaysPrompt: c.alwaysPrompt, ...("key" in c ? { key: c.key } : {}) });
    });
  }
});

test("a case that names no shell is rated the same for both kinds", () => {
  const all = [...cases.commands, ...first.commands] as { id: string; command: string; shell?: string }[];
  const differs = all.filter((c) => !c.shell && classifyCommand(c.command, "posix").tier !== classifyCommand(c.command, "windows").tier);
  expect(differs.map((c) => c.id)).toEqual([]);
});

describe("commands_more.json: asks that carry code", () => {
  for (const a of cases.asks as { id: string; toolCall: unknown; store: ExecStore; floor: boolean; class: string }[]) {
    test(a.id, () => {
      const isEval = execManagedDeny(a.toolCall, { denyPrograms: ["eval"] }) !== null;
      expect({ floor: execFloor(a.toolCall, a.store) !== null, isEval }).toEqual({ floor: a.floor, isEval: a.class === "eval" });
    });
  }
  test("only an allow on eval covers it, the dialog shows the code, and its programs are not known", () => {
    const ask = classifyExecAsk({ rawInput: { code: "1 + 1" } }, "eval")!;
    expect(ask.shown).toBe("1 + 1");
    expect(ask.cls.programs).toContain(UNKNOWN_PROGRAM);
    expect([execVerdict({ allowPrograms: ["npm", "bash"] }, ask.cls), execVerdict({ allowPrograms: ["eval"] }, ask.cls)]).toEqual(["prompt", "allow"]);
    const fatal = classifyExecAsk({ rawInput: { code: 'sh("rm -rf build")' } }, "eval")!;
    expect(execVerdict({ allowPrograms: ["eval"] }, fatal.cls)).toBe("prompt");
  });
  test("many launchers in one command are read in bounded time", () => {
    for (const unit of ["env -i bash -c '$(x)' ", "ssh bash -c a ", "|sh <<< xargs rm ", "$(curl  |sh sed  rm x ", "timeout 5 sh -c x ", "timeout 5 env -i git ", "timeout 5 rm --r ", "perl -e 'rm' ", "sed w/ ", "\\( ", "rg //a ", "git log -S ", "sed -e p ", "|bun -r ", "deno eval -c ", "python3 - <<E ", "python3 - <<E\n", "python3 - <<E\nE\n", "node --x v -e 'a' "]) {
      expect([unit, inProportion(unit, classifyCommand)]).toEqual([unit, true]);
    }
  });
  test("code is read in bounded time", () => {
    for (const unit of ["'", '"', "\\'", '"rm" ', "'a' ", "`;", "\n'ls'", "'a',", "'env','-i',", "'rm','x',"]) {
      expect([unit, inProportion(unit, (code) => classifyExecAsk({ rawInput: { code } }, "eval"))]).toEqual([unit, true]);
    }
  });
});

describe("the managed denylist sees the program even when no allow can be stored for it", () => {
  const denied = { dangerMode: true, denyPrograms: ["npm"] };
  for (const command of ["npm install x", "./npm install x", "FOO=1 npm install x", "env -i npm install x", "npm install $X", `npm install ${"a".repeat(70_000)}`]) {
    test(command.slice(0, 40), () => {
      const cls = classifyCommand(command);
      expect([execVerdict(denied, cls), execVerdict(denied, cls, { unattended: true })]).toEqual(["prompt", "block"]);
      expect(execManagedDeny({ kind: "execute", rawInput: { command } }, denied)).toContain("npm is denied");
    });
  }
});

// Each line is handed to a real shell that prints its words. Where the reader says a word is known, the two agree.
test.skipIf(process.platform === "win32")("known words are the words a POSIX shell passes", () => {
  const parts = ["a", "-x", " ", "  ", "'b c'", "'$X'", '"d e"', '"\\""', '"\\$X"', '"\\q"', '"e$"', "''", '""', "^", "%", "=", "HEAD~1", "@{0}", "{}", "#", "!", ",", ":", "\u00e9"];
  let seed = 11;
  const next = (n: number): number => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return (seed >> 8) % n; };
  const lines = Array.from({ length: 400 }, () => "x" + Array.from({ length: 1 + next(8) }, () => parts[next(parts.length)]).join(""));
  // A word that starts with "#" starts a comment, which the reader takes for text: more words, never fewer.
  const known = lines.map((l) => ({ line: l, read: readLine(l) })).filter(({ line, read }) =>
    !read.compound && !read.unclosed && !/\s#/.test(line) && read.cmds[0]!.words.every((w) => w.level < 2));
  expect(known.length).toBeGreaterThan(200);
  const script = known.map(({ line }) => `printf '%s\\n' ${line}; printf '\\001\\n'`).join("\n");
  const run = Bun.spawnSync(["sh", "-c", script], { env: { X: "expanded", LC_ALL: "C" } });
  const shell = run.stdout.toString().split("\u0001\n").slice(0, -1);
  expect(shell).toEqual(known.map(({ read }) => read.cmds[0]!.words.map((w) => `${w.text}\n`).join("")));
});
