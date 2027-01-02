// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/git_sweep_bash.test.ts - P-OWN.1: the checkout gate's parser (desktop/git_sweep.ts) against real bash.
// Generated commands run with a fake `git` first on PATH that records its arguments: every command in which bash ran
// a sweep of the whole tree must be one the parser reports. Two word lists written apart from each other, since a
// generated check only proves its own vocabulary. Linux only: the wrappers it runs (setsid, flock, stdbuf) are.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { gitSweeps } from "../../desktop/git_sweep.ts";

let base = "";
beforeAll(() => {
  base = mkdtempSync(join(tmpdir(), "lucid-sweep-bash-"));
  mkdirSync(join(base, "bin"));
  const put = (name: string, script: string): void => {
    writeFileSync(join(base, "bin", name), script);
    chmodSync(join(base, "bin", name), 0o755);
  };
  put("git", `#!/bin/bash\n{ printf '%s\\0' "$@"; printf '\\n\\0'; } >> "$SWEEP_LOG"\n`);
  put("sudo", `#!/bin/bash\nwhile [[ $1 == -* ]]; do if [[ $1 == -u ]]; then shift; fi; shift; done\nexec "$@"\n`);
});
afterAll(() => rmSync(base, { recursive: true, force: true }));

/** Whether git, given `argv`, sweeps the whole tree. */
function sweepsTree(argv: string[]): boolean {
  let i = 0;
  while (i < argv.length && argv[i]!.startsWith("-")) i += argv[i] === "-C" || argv[i] === "-c" ? 2 : 1;
  const [sub, ...args] = argv.slice(i);
  const paths = args.filter((a) => !a.startsWith("-"));
  if (sub === "add") return paths.includes(".") || (paths.length === 0 && args.some((a) => /^-[A-Za-z]*[Au]/.test(a) || a === "--all" || a === "--update"));
  if (sub === "commit") return args.some((a) => /^-[A-Za-z]*a/.test(a) || a === "--all");
  return sub === "stash" && (args.length === 0 || args[0] === "push");
}

/** Run `command` in bash: whether git swept the tree, or null when bash could not read it. */
async function inBash(command: string): Promise<boolean | null> {
  const dir = mkdtempSync(join(base, "c-"));
  const log = join(dir, "log");
  mkdirSync(join(dir, "src"));
  const bash = Bun.spawn(["bash", "-c", command], { cwd: dir, env: { PATH: `${join(base, "bin")}:/usr/bin:/bin`, SWEEP_LOG: log, HOME: dir }, stdin: "ignore", stdout: "ignore", stderr: "pipe", timeout: 10_000 });
  const errors = await new Response(bash.stderr).text();
  await bash.exited;
  const calls = existsSync(log) ? readFileSync(log, "utf8").split("\n\0").filter(Boolean) : [];
  rmSync(dir, { recursive: true, force: true });
  return /syntax error|unexpected/.test(errors) ? null : calls.some((c) => sweepsTree(c.split("\0").slice(0, -1)));
}

/** The commands bash swept in, and those of them the parser does not report. */
async function compare(commands: string[]): Promise<{ swept: number; missed: string[] }> {
  let at = 0;
  let swept = 0;
  const missed: string[] = [];
  await Promise.all(Array.from({ length: 16 }, async () => {
    while (at < commands.length) {
      const command = commands[at++]!;
      if (!(await inBash(command))) continue;
      swept++;
      if (!gitSweeps(command).some((s) => !s.paths)) missed.push(command);
    }
  }));
  return { swept, missed };
}

/** The author's words: what stands before a call, the call, and what follows it. */
function first(): string[] {
  const pre = ["", "# don't\n", "ls # \"q\n", "cat <<'E' >/dev/null\nit's \"\nE\n", "cat <<-E >/dev/null\n\t'\n\tE\n", "cat <<A <<B >/dev/null\n'\nA\n\"\nB\n", "echo a#b ${#x} $# >/dev/null\n", "echo ' # <<Q ' >/dev/null\n", "echo \"a <<b\" >/dev/null\n", "echo $((1<<2)) >/dev/null\n", "x=\"$(cat <<'E'\nsay \"hi\nE\n)\"\n", "cat <<E >/dev/null\n$(true) '\nE\n", "python3 -c '# <<Z'\n", "echo x \\\n y >/dev/null; ", "true 2>&1 | cat; ", "true;# it's\n"];
  const call = ["git add -A", "git add \\\n -A", "git add -u", "git stash", "git commit -a -m x", "git add -A .", "git add 2>&1 -A", "git add 2>|o -A", "git add &>o -A", "{ git add -A; }", "if true; then git add -A; fi", "! git add -A", "timeout 60 git add -A", "bash -c 'git add -A'", "bash -euo pipefail -c 'git add -A'", "bash -o pipefail -c 'git add -A 2>&1'", "(git add -A)", "bash <<'S'\ngit add -A 2>&1\nS", "cat <<S | sh\ngit add -A\nS", "git commit -am \"$(cat <<'M'\nit's \"q\nM\n)\"", "out=\"$(git add -A 2>&1)\"", "for i in 1; do git add -A; done", "case x in x) git add -A;; esac", "true && git add -A", "git  -c a.b=c add -A"];
  const post = ["", " 2>&1", " 2>&1 | cat", " >/dev/null 2>&1 && true", " 2>/dev/null", " >out", " &>out", " >|out", " </dev/null", " # note", " # it's", ";# x", "\n# x", " && echo \"done # <<E\""];
  const out: string[] = [];
  let n = 0;
  for (const a of pre) for (const c of call) for (const z of post) if (n++ % 2 === 0) out.push(a + c + z);
  return out;
}

/** The reviewer's words: what stands before a call, what wraps it, and what follows it, in seeded mixtures. */
function second(): string[] {
  const calls = ["git add -A", "git add .", "git stash", "git commit -am x", "git -C . add -u", "git add src -A --"];
  const pre = ["", "# don't\n", "ls # it's\n", "x=1 # \"q\n", "cat <<'E' >n\nit's\nE\n", "cat <<E >n\na \"b\nE\n", "cat <<-E >n\n\tit's\n\tE\n", "cat <<\"E F\" >n\n'\nE F\n", "cat <<E\"O\"F >n\nit's\nEOF\n", "cat <<! >n\nit's\n!\n", "cat <<123 >n\nit's\n123\n", "cat <<A <<'B' >n\n'\nA\n\"\nB\n", "echo $((1<<2))\n", "x=3; echo $((x<<2)) # it's\n", "echo \"a <<b\"\n", "echo ${#x} $#; ", "l=a; echo ${l%% #*}; ", "echo \\# 'a # b' \\' ; ", "echo $'it\\'s'; ", "echo \"$(echo \"it's\")\"; ", "m=\"$(cat <<'E'\nsay \"hi\nit's\nE\n)\"; ", "echo a \\\n# it's\n", "echo \\\\ # it's\n", "(ls)# it's\n", "echo x >&2; ", "echo x 2>&1 | cat; ", "echo x &>o; ", "echo x >|o; ", "echo \\>& ", "echo x & ", "cat <<<\"it's\"; ", "cat < <(echo x); ", "case a in a) ", "f() { :; }; f; ", "[[ a == a ]] && ", "[ 1 -lt 2 ] && ", "a=(1 # it's\n2); ", "echo a\\\nb; ", "`# it's\n` "];
  const wrap: [string, string][] = [["", ""], ["{ ", "; }"], ["( ", " )"], ["if true; then ", "; fi"], ["! ", ""], ["timeout 5 ", ""], ["sudo -u me ", ""], ["env A=1 ", ""], ["time ", ""], ["x=$(", ")"], ["x=\"$(", ")\""], ["for i in 1; do ", "; done"], ["A=1 ", ""], ["until ", "; do :; done"], ["command ", ""], ["nice -n 5 ", ""], ["stdbuf -oL ", ""], ["setsid -w ", ""], ["function f { ", "; }; f"], ["f() { ", "; }; f"], ["coproc ", "; wait"], ["exec ", ""], [">o ", ""], ["2>&1 ", ""]];
  const post = ["", " 2>&1", " 2>&1 | tail -3", " >/dev/null 2>&1 && true", " # note", " # it's", " &> o", " &>> o", " >o 2>e", " <<<x", " < /dev/null", " |& cat", " || true", " & wait", " 2> >(cat)", " {fd}>o", " 3>&1 1>&2 2>&3", " >&2", " 2>&-", " \\\n 2>&1", " <<'E'\nit's\nE", "; echo it\\'s", " >\"$HOME/o\"", " >$HOME/o"];
  let seed = 7;
  const pick = <T>(list: T[], among = list.length): T => {
    seed = (seed * 1103515245 + 12345) & 0x7fffffff;
    return list[(seed >> 8) % among]!;
  };
  const out: string[] = [];
  for (const p of pre) for (const [a, z] of wrap) out.push(`${p}${a}${pick(calls)}${z}${p.includes("case") ? ";; esac" : ""}`);
  for (const [a, z] of wrap) for (const q of post) out.push(`${a}${pick(calls, 4)}${q.includes("\n") || q.includes("#") ? `${q}\n` : q}${z}`);
  for (let i = 0; i < 1500; i++) {
    const [a, z] = pick(wrap);
    const p = pick(pre);
    const p2 = pick(pre);
    const q = pick(post);
    if (!p.includes("case") && !p2.includes("case")) out.push(`${p}${p2}${a}${pick(calls, 4)}${q}${/[\n#]/.test(q) ? "\n" : ""}${z}`);
  }
  return out;
}

describe.skipIf(process.platform !== "linux")("every sweep bash runs is one the gate's parser reports", () => {
  test("the author's words", async () => {
    const { swept, missed } = await compare(first());
    expect(missed.slice(0, 5)).toEqual([]);
    expect(swept).toBeGreaterThan(2_000); // the fake git was really run
  }, 180_000);

  test("the reviewer's words", async () => {
    const { swept, missed } = await compare(second());
    expect(missed.slice(0, 5)).toEqual([]);
    expect(swept).toBeGreaterThan(2_000);
  }, 180_000);
});
