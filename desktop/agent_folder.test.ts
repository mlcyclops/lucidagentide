// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/agent_folder.test.ts - P-AGENT.FOLDER1 (ADR-0806): changing a right-rail Agent's folder. Pins the path
// spellings an instruction file may hold and the segment boundary (app is not app2 or app.old), which files count as
// the Agent's own, the refusals (same folder, a folder with files, inside itself, protected folders), copy / move /
// point on real folders (old folder kept or gone, every agent file repointed, README and node_modules untouched),
// git: a moved repo's linked worktree still works and a copy drops the original's worktree records, and the state that
// follows (Main, recents, schedules) for each mode.

import { afterEach, describe, expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  agentFiles, applyFolderChange, checkFolderChange, isAgentFile, pathSpellings, repointState, repointText, unsafeFolder, within,
  type FolderChangeRequest,
} from "./agent_folder.ts";

const roots: string[] = [];
afterEach(() => { for (const r of roots.splice(0)) rmSync(r, { recursive: true, force: true }); });
const tmp = (): string => { const r = mkdtempSync(join(tmpdir(), "lucid-agent-folder-")); roots.push(r); return r; };
const put = (root: string, rel: string, text: string | Buffer): void => {
  const abs = join(root, ...rel.split("/"));
  mkdirSync(join(abs, ".."), { recursive: true });
  writeFileSync(abs, text);
};
const read = (root: string, rel: string): string => readFileSync(join(root, ...rel.split("/")), "utf8");
const git = (cwd: string, ...args: string[]): string => execFileSync("git", args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
const deps = { git: () => "git" };
const fwd = (p: string): string => p.replace(/\\/g, "/");

describe("path spellings and the segment boundary", () => {
  const s = pathSpellings("C:\\work\\app", "D:\\agents\\app", "C:\\Users\\me", true);

  test("native, forward-slash and JSON-escaped spellings each become the same spelling of the new folder", () => {
    const text = ["cd C:\\work\\app\\src", "See C:/work/app/docs.", "{\"cwd\": \"C:\\\\work\\\\app\"}", "file:///C:/work/app/README.md"].join("\n");
    expect(repointText(text, s, true)).toBe(["cd D:\\agents\\app\\src", "See D:/agents/app/docs.", "{\"cwd\": \"D:\\\\agents\\\\app\"}", "file:///D:/agents/app/README.md"].join("\n"));
  });
  test("a sibling that only starts with the same name is never touched", () => {
    const text = "C:/work/app2 and C:\\work\\app.old and C:/work/app-legacy stay; C:/work/app. moves.";
    expect(repointText(text, s, true)).toBe("C:/work/app2 and C:\\work\\app.old and C:/work/app-legacy stay; D:/agents/app. moves.");
  });
  test("Windows paths match in any case; the replacement keeps the new folder's own spelling", () => {
    expect(repointText("c:\\WORK\\App\\x", s, true)).toBe("D:\\agents\\app\\x");
  });
  test("a home-relative ~ spelling and a %20 file URL follow too", () => {
    const h = pathSpellings("/home/me/My App", "/home/me/apps/My App", "/home/me", false);
    expect(repointText("open ~/My App/notes and file:///home/me/My%20App/a.md", h, false)).toBe("open ~/apps/My App/notes and file:///home/me/apps/My%20App/a.md");
  });
  test("POSIX paths are case-sensitive", () => {
    const p = pathSpellings("/srv/app", "/srv/new", "/home/me", false);
    expect(repointText("/srv/app/x /SRV/app/x", p, false)).toBe("/srv/new/x /SRV/app/x");
  });
});

describe("which files are the Agent's own", () => {
  test("instruction files anywhere, and text files under the agent settings folders", () => {
    for (const rel of ["AGENTS.md", "docs/CLAUDE.md", "pkg/GEMINI.md", ".agents/skills/x/SKILL.md", ".agents/skills/x/scripts/run.mjs", ".claude/settings.json", ".mcp.json", "skills/deploy/notes.txt", "HANDOFF.md"]) {
      expect(isAgentFile(rel)).toBe(true);
    }
    for (const rel of ["README.md", "src/index.ts", "docs/guide.md", ".agents/skills/x/logo.png", "package.json"]) expect(isAgentFile(rel)).toBe(false);
  });
  test("dependencies, build output and git internals are never walked", () => {
    const r = tmp();
    for (const rel of ["AGENTS.md", "node_modules/x/AGENTS.md", ".git/AGENTS.md", "dist/CLAUDE.md", ".agents/skills/a/SKILL.md"]) put(r, rel, "x");
    expect(agentFiles(r)).toEqual([".agents/skills/a/SKILL.md", "AGENTS.md"]);
  });
});

describe("refusals", () => {
  const base = (over: Partial<FolderChangeRequest>): FolderChangeRequest => ({ from: "", to: "", mode: "copy", rewrite: true, ...over });
  test("the same folder, a relative path, a missing point target, a folder with files, inside itself", () => {
    const r = tmp();
    const from = join(r, "app");
    put(from, "AGENTS.md", "x");
    put(r, "full/file.txt", "x");
    expect(checkFolderChange(base({ from, to: `${from}/` }))).toMatch(/already/);
    expect(checkFolderChange(base({ from, to: "relative/dir" }))).toMatch(/full folder path/);
    expect(checkFolderChange(base({ from, to: join(r, "nope"), mode: "point" }))).toMatch(/does not exist/);
    expect(checkFolderChange(base({ from, to: join(r, "full") }))).toMatch(/already has files/);
    expect(checkFolderChange(base({ from, to: join(from, "sub") }))).toMatch(/inside/);
    expect(checkFolderChange(base({ from: join(r, "gone"), to: join(r, "new") }))).toMatch(/not there any more/);
    expect(checkFolderChange(base({ from, to: join(r, "new") }))).toBeNull();
    mkdirSync(join(r, "empty"));
    expect(checkFolderChange(base({ from, to: join(r, "empty"), mode: "move" }))).toBeNull();
  });
  test("a drive root, the home folder itself and LUCID's own data are refused; the home folder's children are not", () => {
    const home = "/home/me";
    const protect = [home, "/home/me/.omp", "/usr"];
    expect(unsafeFolder("/", protect, home, "/tmp")).toMatch(/root/);
    expect(unsafeFolder("/home/me", protect, home, "/tmp")).toMatch(/home folder/);
    expect(unsafeFolder("/home/me/.omp/x", protect, home, "/tmp")).toMatch(/LUCID or the system/);
    expect(unsafeFolder("/usr/lib/app", protect, home, "/tmp")).toMatch(/LUCID or the system/);
    expect(unsafeFolder("/home/me/projects/app", protect, home, "/tmp")).toBeNull();
    expect(unsafeFolder("/tmp", protect, home, "/tmp")).toMatch(/temp/);
    expect(unsafeFolder("/tmp/work/app", protect, home, "/tmp")).toBeNull();
  });
});

/** A folder whose instruction files name it in several spellings, plus files that must not change. */
function seedAgent(root: string): string {
  const from = join(root, "work", "app");
  const f = fwd(from), b = f.replace(/\//g, "\\");
  put(from, "AGENTS.md", `Work in ${f} only.\r\nScripts: ${b}\\scripts\r\nNot ${f}2.\r\n`);
  put(from, ".agents/skills/build/SKILL.md", `Run node ${f}/tools/build.mjs`);
  put(from, ".mcp.json", JSON.stringify({ servers: { fs: { args: [b] } } }));
  put(from, "README.md", `Repo at ${f}`);
  put(from, "node_modules/pkg/AGENTS.md", `vendored ${f}`);
  put(from, "assets/logo.bin", Buffer.from([0, 1, 2, 3, 0, 255]));
  return from;
}

describe("copy, move and point on real folders", () => {
  test("copy: everything lands, the copy's agent files name the copy, the original and non-agent files are unchanged", () => {
    const r = tmp();
    const from = seedAgent(r);
    const to = join(r, "copies", "app-copy");
    const before = read(from, "AGENTS.md");
    const res = applyFolderChange({ from, to, mode: "copy", rewrite: true }, deps);
    expect(res.files.sort()).toEqual([".agents/skills/build/SKILL.md", ".mcp.json", "AGENTS.md"]);
    expect(read(to, "AGENTS.md")).toBe(`Work in ${fwd(to)} only.\r\nScripts: ${fwd(to).replace(/\//g, "\\")}\\scripts\r\nNot ${fwd(from)}2.\r\n`);
    expect(JSON.parse(read(to, ".mcp.json")).servers.fs.args[0]).toBe(fwd(to).replace(/\//g, "\\"));
    expect(read(to, "README.md")).toBe(`Repo at ${fwd(from)}`);
    expect(read(to, "node_modules/pkg/AGENTS.md")).toBe(`vendored ${fwd(from)}`);
    expect(readFileSync(join(to, "assets", "logo.bin"))).toEqual(Buffer.from([0, 1, 2, 3, 0, 255]));
    expect(read(from, "AGENTS.md")).toBe(before);
    expect(res.removedOld).toBe(false);
  });
  test("move: the old folder is gone and the new one holds everything, repointed", () => {
    const r = tmp();
    const from = seedAgent(r);
    const to = join(r, "moved", "app");
    const res = applyFolderChange({ from, to, mode: "move", rewrite: true }, deps);
    expect(existsSync(from)).toBe(false);
    expect(res.removedOld).toBe(true);
    expect(read(to, ".agents/skills/build/SKILL.md")).toBe(`Run node ${fwd(to)}/tools/build.mjs`);
    expect(readdirSync(to).sort()).toEqual([".agents", ".mcp.json", "AGENTS.md", "README.md", "assets", "node_modules"]);
  });
  test("move into an empty folder the user made", () => {
    const r = tmp();
    const from = seedAgent(r);
    const to = join(r, "empty");
    mkdirSync(to);
    applyFolderChange({ from, to, mode: "move", rewrite: false }, deps);
    expect(existsSync(join(to, "AGENTS.md"))).toBe(true);
    expect(read(to, "AGENTS.md")).toContain(fwd(from)); // rewrite off: the files keep their text
  });
  test("point: nothing moves; the chosen folder's agent files are repointed", () => {
    const r = tmp();
    const from = join(r, "old-place", "app");
    const to = join(r, "new-place", "app");
    put(to, "CLAUDE.md", `Root: ${fwd(from)}/src`);
    const res = applyFolderChange({ from, to, mode: "point", rewrite: true }, deps);
    expect(res.files).toEqual(["CLAUDE.md"]);
    expect(read(to, "CLAUDE.md")).toBe(`Root: ${fwd(to)}/src`);
  });
});

describe("git", () => {
  test("a moved repository's linked worktree still finds it; a copy drops the original's worktree records", () => {
    const r = tmp();
    const repo = join(r, "repo");
    mkdirSync(repo);
    git(repo, "init", "-q", "-b", "main");
    put(repo, "AGENTS.md", "x");
    git(repo, "-c", "user.email=t@t", "-c", "user.name=t", "add", "-A");
    git(repo, "-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "init");
    const wt = join(r, "repo.lucid-worktrees", "lane1");
    git(repo, "worktree", "add", "-q", "-b", "lane1", wt);

    const copy = join(r, "repo-copy");
    const c = applyFolderChange({ from: repo, to: copy, mode: "copy", rewrite: true }, deps);
    expect(c.worktrees).toBe("dropped");
    expect(git(copy, "worktree", "list").split("\n")).toHaveLength(1);
    expect(git(wt, "rev-parse", "--abbrev-ref", "HEAD")).toBe("lane1"); // the original's worktree is untouched

    const moved = join(r, "moved", "repo");
    const m = applyFolderChange({ from: repo, to: moved, mode: "move", rewrite: true }, deps);
    expect(m.worktrees).toBe("repaired");
    // Compared as real paths: a CI temp folder may be spelled with an 8.3 short name (RUNNER~1) that git expands.
    const real = (p: string): string => fwd(realpathSync.native(p)).toLowerCase();
    expect(real(git(wt, "rev-parse", "--git-common-dir"))).toBe(real(join(moved, ".git")));
    expect(git(moved, "worktree", "list")).toContain("lane1");
  });
});

describe("LUCID state that follows", () => {
  const s = { workspace: "C:\\work\\app", recentWorkspaces: ["C:\\work\\app", "C:\\other", "D:\\new\\app"], reportRepos: ["c:/work/app/sub"], workspaceSetupAsked: { "C:\\work\\app": 5 } };
  const jobs = [{ id: "a", target: { cwd: "C:\\work\\app" } }, { id: "b", target: { cwd: "C:\\other" } }, { id: "c", target: { cwd: "C:\\work\\app\\pkg" } }];

  test("move: Main, the recents (deduplicated), report repos, setup marks and schedules all follow", () => {
    const r = repointState(s, jobs, "C:\\work\\app", "D:\\new\\app", "move", true);
    expect(r.mainMoved).toBe(true);
    expect(fwd(r.settings.workspace!)).toBe("D:/new/app");
    expect(r.settings.recentWorkspaces!.map(fwd)).toEqual(["D:/new/app", "C:/other"]);
    expect(r.settings.reportRepos!.map(fwd)).toEqual(["D:/new/app/sub"]);
    expect(Object.keys(r.settings.workspaceSetupAsked!).map(fwd)).toEqual(["D:/new/app"]);
    expect(r.jobsMoved).toBe(2);
    expect(r.jobs.map((j) => fwd(j.target.cwd))).toEqual(["D:/new/app", "C:/other", "D:/new/app/pkg"]);
  });
  test("point while the old folder is still there: schedules follow, Main and the recents stay", () => {
    const r = repointState(s, jobs, "C:\\work\\app", "D:\\new\\app", "point", false);
    expect(r.mainMoved).toBe(false);
    expect(r.settings.workspace).toBe("C:\\work\\app");
    expect(r.settings.recentWorkspaces).toEqual(s.recentWorkspaces);
    expect(r.jobsMoved).toBe(2);
  });
  test("point away from a folder that is gone: Main follows too", () => {
    expect(repointState(s, jobs, "C:\\work\\app", "D:\\new\\app", "point", true).mainMoved).toBe(true);
  });
  test("copy changes nothing: the original Agent keeps its state", () => {
    const r = repointState(s, jobs, "C:\\work\\app", "D:\\new\\app", "copy", false);
    expect(r.settings).toBe(s);
    expect(r.jobsMoved).toBe(0);
  });
  test("within() is case-insensitive on Windows and respects the segment", () => {
    expect(within("C:\\Work\\App\\x", "c:/work/app", true)).toBe(true);
    expect(within("C:\\work\\app2", "C:\\work\\app", true)).toBe(false);
  });
});
