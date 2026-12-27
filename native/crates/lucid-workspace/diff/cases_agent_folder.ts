// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for the pure functions of desktop/agent_folder.ts. Its imports need the
// repository's packages (`bun install` at the root and in desktop/):
//   bun native/crates/lucid-workspace/diff/cases_agent_folder.ts

import { desktop, emit, rec } from "./lib.ts";

const af = await import(desktop("agent_folder"));

let seed = 806;
const next = (n: number) => { seed = (seed * 48271) % 2147483647; return seed % n; };
const pick = <T>(xs: T[]): T => xs[next(xs.length)]!;

const folders = [
  "/srv/app", "/srv/app/", "/app", "/", "/home/me/My App", "/home/me", "/home/me/apps/x", "C:\\work\\app", "C:/Work/App", "c:\\", "C:/",
  "\\\\FastNas\\Data\\app", "//nas/share", "D:\\agents\\app", "/srv/caf", "/srv/caf\u00e9", "/srv/\u0130x", "/srv/a(1)+[2]", "/srv/a b/c",
  " /srv/pad ", "relative/dir", "/srv//double///slash", "/srv/\u{1F600}/x",
];
const homes = ["/home/me", "C:\\Users\\me", "", "/"];

const keys = [];
const inside = [];
const rebased = [];
const spellings = [];
for (const win of [false, true]) {
  for (const p of folders) keys.push(rec({ p, win }, af.samePathKey(p, win)));
  for (let i = 0; i < 150; i++) {
    const a = pick(folders), b = pick(folders);
    const child = next(2) ? `${b}${pick(["/x", "\\x\\y", "2", ".old", ""])}` : a;
    inside.push(rec({ child, parent: b, win }, af.within(child, b, win)));
    rebased.push(rec({ p: child, from: b, to: a, win }, af.rebase(child, b, a, win)));
  }
  for (let i = 0; i < 80; i++) {
    const from = pick(folders), to = pick(folders), home = pick(homes);
    spellings.push(rec({ from, to, home, win }, af.pathSpellings(from, to, home, win)));
  }
}

const before = ["", " ", "a", "\u00e9", "7", "_", ".", "~", "}", "$", "%", "\\", "/", "//", "file://", "FILE://", "file:/", "\"", "(", "=", "-", "${HOME}"];
const after = ["", " ", "a", "\u00e9", "7", "_", "-", ".", ". x", ".old", "..", "/", "\\", "\"", ")", ":", ",", "2", "\n"];
const repoints = [];
for (let i = 0; i < 700; i++) {
  const win = next(2) === 0;
  const from = pick(folders), to = pick(folders), home = pick(homes);
  const all = af.pathSpellings(from, to, home, win);
  const finds = all.length ? all.map((s: { find: string }) => s.find) : [from];
  let text = "";
  for (let k = next(4) + 1; k > 0; k--) {
    let f: string = pick(finds);
    if (next(4) === 0) f = f.toUpperCase();
    text += pick(before) + f + pick(after) + pick(["", " ", "\r\n"]);
  }
  repoints.push(rec({ text, from, to, home, win }, af.repointText(text, all, win)));
}

const segments = ["AGENTS.md", "agents.MD", "CLAUDE.md", "SKILL.md", "handoff.md", ".cursorrules", ".mcp.json", "copilot-instructions.md", ".agents", ".Claude", ".omp", "skills", "Skills", "docs", "a.ts", "a.png", "noext", ".env", "x.JSON", "a.", "run.sh", "src"];
const agentFiles = [];
for (let i = 0; i < 400; i++) {
  const rel = Array.from({ length: 1 + next(3) }, () => pick(segments)).join("/");
  agentFiles.push(rec(rel, af.isAgentFile(rel)));
}

const kinds = ["dir", "file", "link"];
const tree = () => Array.from({ length: next(5) }, () => ({ rel: pick(["a", "b", "c", "d/e", "f", "g"]), kind: pick(kinds), size: next(3), atimeMs: 0, mtimeMs: 0 }))
  .filter((e, i, all) => all.findIndex((x) => x.rel === e.rel) === i);
const diffs = [];
for (let i = 0; i < 300; i++) {
  const a = tree(), b = next(3) === 0 ? a : tree();
  diffs.push(rec({ a, b }, af.treeDiff(a, b)));
}

const win = ["C:\\work\\app", "c:/work/app/sub", "C:\\work\\app2", "C:\\other", "D:\\new\\app", "D:/NEW/app", ""];
const some = <T>(f: () => T): T | undefined => (next(4) === 0 ? undefined : f());
const list = () => Array.from({ length: next(5) }, () => pick(win));
const states = [];
for (let i = 0; i < 250; i++) {
  const s = JSON.parse(JSON.stringify({
    workspace: some(() => pick(win)), recentWorkspaces: some(list), reportRepos: some(list),
    workspaceSetupAsked: some(() => Object.fromEntries(list().map((p) => [p, next(9)]))),
  }));
  const jobs = Array.from({ length: next(4) }, () => ({ target: { cwd: pick(win), ...(next(2) ? { laneId: "l" } : {}) } }));
  const mode = pick(["point", "copy", "move"]);
  const gone = next(2) === 0;
  const to = pick(["D:\\new\\app", "E:/x", "\\\\nas\\s\\app"]);
  states.push(rec({ s, jobs, to, mode, gone }, af.repointState(s, jobs, "C:\\work\\app", to, mode, gone, true)));
}

// Folders under names no machine has, so resolving links changes nothing. Paths with `..` are left out:
// the port normalizes them first (stricter than the original; its own test covers it).
const home = "/nxh/me", clones = "/nxh/me/.omp/lucid-workspaces";
const protect = [home, "/nxh/me/.omp", "/nxh/me/.lucid", "/nxu", "/nxv"];
const places = ["/", "/nxh", "/nxh/me", "/nxh/me/", "/nxh/me2", "/nxh/me/p", "/nxh/me/.omp", "/nxh/me/.omp/x", "/nxh/me/.omp/lucid-workspaces", "/nxh/me/.omp/lucid-workspaces/r", "/nxu", "/nxu/lib", "/nxu2", "/nxt", "/nxt/", "/nxt/w", "/nxh//me", "/nxv/x/.."];
const unsafe = places.map((p) => rec({ p, temp: "/nxt" }, af.unsafeFolder(p, protect, home, "/nxt", clones)));

emit("agent_folder", { keys, inside, rebased, spellings, repoints, agent_files: agentFiles, diffs, states, unsafe });
