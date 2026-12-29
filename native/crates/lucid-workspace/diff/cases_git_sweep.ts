// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/git_sweep.ts:
//   bun native/crates/lucid-workspace/diff/cases_git_sweep.ts

import { desktop, emit, rec } from "./lib.ts";

const gs = await import(desktop("git_sweep"));

let seed = 395;
const next = (n: number) => { seed = (seed * 48271) % 2147483647; return seed % n; };
const pick = <T>(xs: T[]): T => xs[next(xs.length)]!;

// Words and separators random command lines are built from.
const words = [
  "git", "GIT", "/usr/bin/git", "git.exe", "Git.EXE", "C:\\x\\git.exe", "\"C:\\Program Files\\Git\\bin\\git.exe\"", "gitk", "my/git",
  "add", "commit", "stash", "status", "push", "save", "pop", "list", "-A", "-u", "--all", "--update", "--no-ignore-removal", "-am", "-a",
  "-qa", "-vA", "-m", "--message", "--", ".", "./", ":/", ":/.", ":(top)", "src/*.ts", "a?b", "[x]", "src/a.ts", "x y", "'a b'", "\"a;b\"",
  "-C", "-Csub", "-c", "k=v", "--git-dir", "--work-tree=.", "--no-pager", "dir", "\"\"",
  "env", "command", "builtin", "exec", "nohup", "time", "nice", "-n", "5", "-v", "-V", "-p", "-i", "-S", "-iS", "--split-string=git add -A",
  "--unset", "--chdir", "A=1", "_b=2", "1C=3", "-", "\"git add -A\"", "\"/x/git\"", "\"git.exe\"", "\"agit\"", "\\", "\\;", "\"", "'", "$", "\\$",
  "\"\\\"q\"", "caf\u00e9", "\u{1F600}", "a\u00a0b", "G\u0130T", "\u00a0git\u00a0",
];
const seps = [" ", " ", " ", " ", " ", "  ", "\t", "\r", "\n", " && ", " || ", " | ", "; ", " & ", "(", ")", "`", "", "\u00a0", "\ufeff"];

const parses = [];
const commands = new Set<string>();
const prefixes = ["", "git ", "git add ", "git commit ", "git stash ", "git stash push ", "env ", "env -S ", "command ", "nice ", "git -C "];
while (commands.size < 4000) {
  let c = pick(prefixes);
  for (let k = next(7); k >= 0; k--) c += pick(words) + pick(seps);
  if (c.includes("\\\n")) continue; // a continued line is read by the shell's rules in the Rust port
  commands.add(c);
}
for (const c of commands) parses.push(rec(c, gs.gitSweeps(c)));

const owners = [
  { id: "master", name: "Hub" }, { id: "lane-a", name: "Alpha" }, { id: "lane-b", name: "Bravo" },
  { id: "lane-c", name: "Alpha" }, { id: "lane-d", name: "\uff21" }, { id: "lane-e", name: "\u{10000}" }, null,
];
const names = ["a.ts", "b b.ts", "B.ts", "z/y.ts", "\uff21", "\u{10000}", "n\u00a0b", "q\ufeffr", "", "u/1", "u/2", "u/10"];
const decisions = [];
const sweeps = gs.gitSweeps("git add -A; git stash");
for (let i = 0; i < 300; i++) {
  const dirty = Array.from({ length: next(30) }, () => ({ path: pick(names) + (next(2) ? String(next(20)) : ""), owner: pick(owners) }));
  const some = next(10) === 0 ? [] : sweeps;
  const me = pick(owners.slice(0, 3));
  decisions.push(rec({ me, dirty, sweeps: some.length }, gs.sweepDecision({ sweeps: some, me, dirty }).reason ?? null));
}

emit("git_sweep", { parses, decisions });
