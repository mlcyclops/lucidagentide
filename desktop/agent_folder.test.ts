// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/agent_folder.test.ts - P-AGENT.FOLDER1 (ADR-0806): changing a right-rail Agent's folder. Pins the path
// spellings an instruction file may hold (UNC both ways, POSIX look-alikes, any script) and the segment boundary, which
// files count as the Agent's own and how they are rewritten (BOM, mode, a file that cannot be written), the refusals,
// copy / move / point on real folders through the engine's runner (a move across volumes, a stop mid-copy, a failed
// state write that undoes the disk change, Main's own folder, busy lanes and Main, one change per folder), git (a
// moved repository and a moved linked worktree are repaired, a copy drops the original's records, a linked worktree is
// never copied), the state that follows (Main, recents, schedules without their laneId, chats, the lane ledger) and
// the start-up recovery of an interrupted change. Paths are passed with an explicit platform, so it runs on any OS.

import { afterAll, afterEach, beforeEach, describe, expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, renameSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import {
  agentFiles, checkFolderChange, FolderChanges, isAgentFile, LINKED_WORKTREE_COPY, pathSpellings, readFolderJournal, rebase, recoverFolderChange,
  repointState, repointText, rewriteAgentFiles, STAGE_MARK, stageFor, STOPPED_MSG, treeDiff, unsafeFolder, within, writeFolderJournal,
  type FolderChangeRequest, type FolderJournal, type FolderLane, type FolderProgress, type FolderRunDeps, type FolderState, type TreeEntry,
} from "./agent_folder.ts";
import { __resetSessionIndex, __setSessionIndexStore, archiveRootFor, listSessions, rekeySessions } from "./sessions.ts";
import { readLaneLedger, relocateLaneLedger } from "./timeline.ts";
import { lstatSync, symlinkSync } from "node:fs";
import { dirname, parse } from "node:path";

const WIN = process.platform === "win32";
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
const fwd = (p: string): string => p.replace(/\\/g, "/");
const errno = (code: string): Error => Object.assign(new Error(code), { code });

interface Job { id: string; target: { cwd: string; name: string; laneId?: string } }
interface Fake {
  settings: FolderState; jobs: Job[]; journal: FolderJournal | null; phases: string[];
  audits: { ok: boolean; reason: string }[]; maps: ((cwd: string) => string | null)[]; holds: number; restarts: number;
}
interface FakeOpts {
  lanes?: () => Promise<readonly FolderLane[]>;
  busy?: string;
  failSettings?: boolean;
  failJobs?: boolean;
  rename?: (a: string, b: string) => Promise<void>;
  onJournal?: (j: FolderJournal | null) => void;
  onSessions?: () => void;
}
/** The engine's edges, in memory: settings, jobs, journal and audit are plain values; Main works in settings.workspace. */
function fakeDeps(o: FakeOpts = {}): { deps: FolderRunDeps<FolderState, Job>; s: Fake } {
  const s: Fake = { settings: {}, jobs: [], journal: null, phases: [], audits: [], maps: [], holds: 0, restarts: 0 };
  const deps: FolderRunDeps<FolderState, Job> = {
    git: () => "git",
    lanes: o.lanes ?? (async () => []),
    main: {
      folder: () => s.settings.workspace ?? join(tmpdir(), "lucid-agent-folder-nowhere"),
      busy: () => o.busy ?? null,
      hold: async <T>(work: () => Promise<T>): Promise<T> => { s.holds++; return work(); },
      restart: () => { s.restarts++; },
    },
    settings: { load: () => s.settings, save: (next) => { if (o.failSettings) throw errno("EACCES"); s.settings = next; } },
    jobs: { load: () => s.jobs, save: (next) => { if (o.failJobs) throw errno("ENOSPC"); s.jobs = next; } },
    sessions: async (map) => { s.maps.push(map); o.onSessions?.(); return { moved: 0, failed: 0 }; },
    ledger: () => 0,
    journal: { read: () => s.journal, write: (j) => { s.journal = j; s.phases.push(j?.phase ?? "clear"); o.onJournal?.(j); } },
    audit: (e) => { s.audits.push(e); },
    ...(o.rename ? { rename: o.rename } : {}),
  };
  return { deps, s };
}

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
  test("a UNC folder keeps its leading double separator, from UNC to a drive and back", () => {
    const toDrive = pathSpellings("\\\\FastNas\\Data\\app", "D:\\agents\\app", "C:\\Users\\me", true);
    expect(repointText("cd \\\\FastNas\\Data\\app\\src; //FastNas/Data/app/docs; {\"p\":\"\\\\\\\\FastNas\\\\Data\\\\app\"}", toDrive, true))
      .toBe("cd D:\\agents\\app\\src; D:/agents/app/docs; {\"p\":\"D:\\\\agents\\\\app\"}");
    const toUnc = pathSpellings("D:\\agents\\app", "\\\\FastNas\\Data\\app", "C:\\Users\\me", true);
    expect(repointText("cd D:\\agents\\app\\src and D:/agents/app/docs", toUnc, true)).toBe("cd \\\\FastNas\\Data\\app\\src and //FastNas/Data/app/docs");
  });
  test("a shallow POSIX folder is not rewritten inside ./app, ../app, ~/app, ${HOME}/app or %X%/app; file:///app is", () => {
    const p = pathSpellings("/app", "/srv/new", "/home/me", false);
    expect(repointText("cd /app/x; ./app/y ../app/z ~/app ${HOME}/app %X%/app; file:///app/a", p, false))
      .toBe("cd /srv/new/x; ./app/y ../app/z ~/app ${HOME}/app %X%/app; file:///srv/new/a");
  });
  test("the segment boundary holds in any script: /srv/caf is not /srv/café", () => {
    const p = pathSpellings("/srv/caf", "/srv/new", "/home/me", false);
    expect(repointText("/srv/café and /srv/caf/x and /srv/caf.", p, false)).toBe("/srv/café and /srv/new/x and /srv/new.");
  });
});

describe("the Agent's own files", () => {
  test("instruction files anywhere, and text files under the agent settings folders", () => {
    for (const rel of ["AGENTS.md", "docs/CLAUDE.md", "pkg/GEMINI.md", ".agents/skills/x/SKILL.md", ".agents/skills/x/scripts/run.mjs", ".claude/settings.json", ".mcp.json", "skills/deploy/notes.txt", "HANDOFF.md"]) {
      expect(isAgentFile(rel)).toBe(true);
    }
    for (const rel of ["README.md", "src/index.ts", "docs/guide.md", ".agents/skills/x/logo.png", "package.json"]) expect(isAgentFile(rel)).toBe(false);
  });
  test("dependencies, build output and git internals are never walked", async () => {
    const r = tmp();
    for (const rel of ["AGENTS.md", "node_modules/x/AGENTS.md", ".git/AGENTS.md", "dist/CLAUDE.md", ".agents/skills/a/SKILL.md"]) put(r, rel, "x");
    expect(await agentFiles(r)).toEqual([".agents/skills/a/SKILL.md", "AGENTS.md"]);
  });
  test("a UTF-8 BOM, the line endings and the executable bit survive a rewrite", async () => {
    const r = tmp();
    put(r, "AGENTS.md", Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from("Work in /old/app\r\n")]));
    put(r, "skills/run/run.sh", "#!/bin/sh\ncd /old/app\n");
    if (!WIN) chmodSync(join(r, "skills", "run", "run.sh"), 0o755);
    const res = await rewriteAgentFiles(r, "/old/app", "/new/app", "/home/me", false);
    expect(res).toEqual({ changed: ["AGENTS.md", "skills/run/run.sh"], failed: [] });
    const bytes = readFileSync(join(r, "AGENTS.md"));
    expect([...bytes.subarray(0, 3)]).toEqual([0xef, 0xbb, 0xbf]);
    expect(bytes.subarray(3).toString("utf8")).toBe("Work in /new/app\r\n");
    if (!WIN) expect(statSync(join(r, "skills", "run", "run.sh")).mode & 0o777).toBe(0o755);
  });
  test("a file that cannot be written is reported and left as it was; the others are still repointed", async () => {
    const r = tmp();
    put(r, "AGENTS.md", "in /old/app");
    put(r, "CLAUDE.md", "in /old/app");
    mkdirSync(join(r, `CLAUDE.md.lucid-repoint-${process.pid}`)); // its temp name is taken: the write fails
    expect(await rewriteAgentFiles(r, "/old/app", "/new/app", "/home/me", false)).toEqual({ changed: ["AGENTS.md"], failed: ["CLAUDE.md"] });
    expect(read(r, "CLAUDE.md")).toBe("in /old/app");
    expect(read(r, "AGENTS.md")).toBe("in /new/app");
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
  test("a drive root, a folder holding the home folder, the home folder itself and LUCID's own data are refused", () => {
    const home = "/home/me", clones = "/home/me/.omp/lucid-workspaces";
    const protect = [home, "/home/me/.omp", "/usr"];
    expect(unsafeFolder("/", protect, home, "/tmp", clones)).toMatch(/root/);
    expect(unsafeFolder("/home", protect, home, "/tmp", clones)).toMatch(/holds your home folder/);
    expect(unsafeFolder("/home/me", protect, home, "/tmp", clones)).toMatch(/home folder itself/);
    expect(unsafeFolder("/home/me/.omp/x", protect, home, "/tmp", clones)).toMatch(/LUCID or the system/);
    expect(unsafeFolder("/usr/lib/app", protect, home, "/tmp", clones)).toMatch(/LUCID or the system/);
    expect(unsafeFolder("/tmp", protect, home, "/tmp", clones)).toMatch(/temp/);
  });
  test("the home folder's children, the temp folder's and LUCID's own clones are the user's", () => {
    const home = "/home/me", clones = "/home/me/.omp/lucid-workspaces";
    const protect = [home, "/home/me/.omp", "/usr"];
    expect(unsafeFolder("/home/me/projects/app", protect, home, "/tmp", clones)).toBeNull();
    expect(unsafeFolder("/tmp/work/app", protect, home, "/tmp", clones)).toBeNull();
    expect(unsafeFolder("/home/me/.omp/lucid-workspaces/repo", protect, home, "/tmp", clones)).toBeNull();
    expect(unsafeFolder("/home/me/.omp/lucid-workspaces", protect, home, "/tmp", clones)).toMatch(/LUCID or the system/);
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
const exdev = async (): Promise<void> => { throw errno("EXDEV"); };

describe("copy, move and point on real folders", () => {
  test("copy: everything lands, the copy's agent files name the copy, the original and non-agent files are unchanged", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const to = join(r, "copies", "app-copy");
    const before = read(from, "AGENTS.md");
    const { deps, s } = fakeDeps();
    const res = await new FolderChanges().run({ from, to, mode: "copy", rewrite: true }, deps);
    if (!res.ok) throw new Error(res.error);
    expect(res.data.files.sort()).toEqual([".agents/skills/build/SKILL.md", ".mcp.json", "AGENTS.md"]);
    expect(read(to, "AGENTS.md")).toBe(`Work in ${fwd(to)} only.\r\nScripts: ${fwd(to).replace(/\//g, "\\")}\\scripts\r\nNot ${fwd(from)}2.\r\n`);
    expect(JSON.parse(read(to, ".mcp.json")).servers.fs.args[0]).toBe(fwd(to).replace(/\//g, "\\"));
    expect(read(to, "README.md")).toBe(`Repo at ${fwd(from)}`);
    expect(read(to, "node_modules/pkg/AGENTS.md")).toBe(`vendored ${fwd(from)}`);
    expect(readFileSync(join(to, "assets", "logo.bin"))).toEqual(Buffer.from([0, 1, 2, 3, 0, 255]));
    expect(read(from, "AGENTS.md")).toBe(before);
    expect(res.data.removedOld).toBe(false);
    expect(existsSync(stageFor(to))).toBe(false);
    expect(s.journal).toBeNull();
    expect(s.phases).toEqual(["copying", "commit", "committed", "clear"]);
    expect(s.audits).toEqual([expect.objectContaining({ ok: true })]);
  });
  test("move on one volume: one rename, the old folder is gone and the new one holds everything, repointed", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const to = join(r, "moved", "app");
    const { deps, s } = fakeDeps();
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: true }, deps);
    if (!res.ok) throw new Error(res.error);
    expect(existsSync(from)).toBe(false);
    expect(res.data.removedOld).toBe(true);
    expect(read(to, ".agents/skills/build/SKILL.md")).toBe(`Run node ${fwd(to)}/tools/build.mjs`);
    expect(readdirSync(to).sort()).toEqual([".agents", ".mcp.json", "AGENTS.md", "README.md", "assets", "node_modules"]);
    expect(s.phases).toEqual(["renaming", "commit", "committed", "clear"]);
  });
  test("move across volumes: copied, every entry checked, progress reported, then the old folder is deleted last", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const to = join(r, "other-volume", "app");
    const changes = new FolderChanges();
    let seen: FolderProgress | undefined;
    let oldThereAtSave = false;
    const { deps } = fakeDeps({ rename: exdev, onSessions: () => { seen = changes.progress()[0]; oldThereAtSave = existsSync(from); } });
    const res = await changes.run({ from, to, mode: "move", rewrite: true }, deps);
    if (!res.ok) throw new Error(res.error);
    expect(seen).toMatchObject({ phase: "saving", cancellable: false, totalFiles: 6 });
    expect(seen!.files).toBe(seen!.totalFiles);
    expect(seen!.bytes).toBe(seen!.totalBytes);
    expect(oldThereAtSave).toBe(true); // the state is written before anything is deleted
    expect(existsSync(from)).toBe(false);
    expect(res.data.removedOld).toBe(true);
    expect(readFileSync(join(to, "assets", "logo.bin"))).toEqual(Buffer.from([0, 1, 2, 3, 0, 255]));
    expect(read(to, "AGENTS.md")).toContain(`Work in ${fwd(to)} only.`);
    expect(changes.progress()).toEqual([]);
  });
  test("Stop as the copy starts: the folders made for it are removed; the old folder and the state are untouched", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const to = join(r, "deep", "er", "app");
    const changes = new FolderChanges();
    const { deps, s } = fakeDeps({ rename: exdev, onJournal: (j) => { if (j?.phase === "copying") expect(changes.cancel(from)).toBe(true); } });
    s.settings = { workspace: from };
    s.jobs = [{ id: "a", target: { cwd: from, name: "A" } }];
    const res = await changes.run({ from, to, mode: "move", rewrite: true }, deps);
    expect(res).toEqual({ ok: false, error: STOPPED_MSG });
    expect(read(from, "README.md")).toBe(`Repo at ${fwd(from)}`);
    expect(existsSync(join(r, "deep"))).toBe(false);
    expect(s.settings).toEqual({ workspace: from });
    expect(s.jobs[0]!.target.cwd).toBe(from);
    expect(s.journal).toBeNull();
  });
  test("a state write that fails undoes the move: the folder is back, nothing is half written", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const to = join(r, "new", "app");
    const { deps, s } = fakeDeps({ failSettings: true });
    s.settings = { workspace: join(r, "elsewhere"), recentWorkspaces: [from] };
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: true }, deps);
    expect(res.ok).toBe(false);
    if (!res.ok) expect(res.error).toMatch(/undone\. Nothing changed/);
    expect(read(from, "AGENTS.md")).toContain(`Work in ${fwd(from)} only.`);
    expect(existsSync(join(r, "new"))).toBe(false);
    expect(s.settings.recentWorkspaces).toEqual([from]);
    expect(s.journal).toBeNull();
  });
  test("a jobs write that fails after a copy puts the settings back and removes the copy", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const to = join(r, "new", "app");
    const { deps, s } = fakeDeps({ rename: exdev, failJobs: true });
    const before: FolderState = { workspace: join(r, "elsewhere"), recentWorkspaces: [from] };
    s.settings = before;
    s.jobs = [{ id: "a", target: { cwd: from, name: "A" } }];
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: true }, deps);
    expect(res.ok).toBe(false);
    expect(s.settings).toBe(before);
    expect(existsSync(to)).toBe(false);
    expect(existsSync(join(from, "AGENTS.md"))).toBe(true);
  });
  test("an instruction file that cannot be rewritten never undoes the move; it is reported", async () => {
    const r = tmp();
    const from = seedAgent(r);
    mkdirSync(join(from, `AGENTS.md.lucid-repoint-${process.pid}`)); // moves with the folder and blocks AGENTS.md's write
    const to = join(r, "moved", "app");
    const { deps } = fakeDeps();
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: true }, deps);
    if (!res.ok) throw new Error(res.error);
    expect(res.data.unchanged).toEqual(["AGENTS.md"]);
    expect(res.data.files.sort()).toEqual([".agents/skills/build/SKILL.md", ".mcp.json"]);
    expect(existsSync(from)).toBe(false);
  });
  test("move into an empty folder the user made", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const to = join(r, "empty");
    mkdirSync(to);
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: false }, fakeDeps().deps);
    expect(res.ok).toBe(true);
    expect(read(to, "AGENTS.md")).toContain(fwd(from)); // rewrite off: the files keep their text
  });
  test("point: nothing moves; the chosen folder's agent files are repointed", async () => {
    const r = tmp();
    const from = join(r, "old-place", "app");
    const to = join(r, "new-place", "app");
    put(to, "CLAUDE.md", `Root: ${fwd(from)}/src`);
    const { deps, s } = fakeDeps();
    const res = await new FolderChanges().run({ from, to, mode: "point", rewrite: true }, deps);
    if (!res.ok) throw new Error(res.error);
    expect(res.data.files).toEqual(["CLAUDE.md"]);
    expect(read(to, "CLAUDE.md")).toBe(`Root: ${fwd(to)}/src`);
    expect(s.phases).toEqual([]); // nothing on disk to journal
  });
});

describe("agents in the folder", () => {
  test("moving Main's own folder stops Main first (hold) and restarts it in the new folder", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const to = join(r, "moved", "app");
    const { deps, s } = fakeDeps();
    s.settings = { workspace: from };
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: true }, deps);
    if (!res.ok) throw new Error(res.error);
    expect(s.holds).toBe(1);
    expect(res.data.mainMoved).toBe(true);
    expect(s.restarts).toBe(1);
    expect(fwd(s.settings.workspace!)).toBe(fwd(to));
  });
  test("a busy Main refuses any change of its folder, a point included", async () => {
    const r = tmp();
    const from = seedAgent(r);
    mkdirSync(join(r, "other"));
    const { deps, s } = fakeDeps({ busy: "a turn is running" });
    s.settings = { workspace: from };
    for (const mode of ["point", "copy", "move"] as const) {
      const res = await new FolderChanges().run({ from, to: join(r, mode === "point" ? "other" : `to-${mode}`), mode, rewrite: true }, deps);
      expect(res).toEqual({ ok: false, error: "Main is working in this folder (a turn is running). Try again when it is done." });
    }
    expect(s.holds).toBe(0);
    expect(existsSync(join(from, "AGENTS.md"))).toBe(true);
  });
  test("a move needs the folder's Fleet lanes stopped, its worktree lanes included", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const { deps } = fakeDeps({ lanes: async () => [{ name: "L1", cwd: join(`${from}.lucid-worktrees`, "l1"), status: "idle" }] });
    const res = await new FolderChanges().run({ from, to: join(r, "moved"), mode: "move", rewrite: true }, deps);
    expect(res).toEqual({ ok: false, error: "Stop the Fleet lane in this folder first (L1), then move it." });
  });
  test("one change at a time", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const changes = new FolderChanges();
    const gate = Promise.withResolvers<readonly FolderLane[]>();
    const first = changes.run({ from, to: join(r, "a"), mode: "copy", rewrite: true }, fakeDeps({ lanes: () => gate.promise }).deps);
    const second = await changes.run({ from, to: join(r, "b"), mode: "copy", rewrite: true }, fakeDeps().deps);
    expect(second).toEqual({ ok: false, error: "Another folder change is running. Wait for it to finish." });
    gate.resolve([]);
    expect((await first).ok).toBe(true);
  });
});

describe("git", () => {
  test("a moved repository's linked worktree still finds it; a copy drops the original's worktree records", async () => {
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
    const c = await new FolderChanges().run({ from: repo, to: copy, mode: "copy", rewrite: true }, fakeDeps().deps);
    if (!c.ok) throw new Error(c.error);
    expect(c.data.worktrees).toBe("dropped");
    expect(git(copy, "worktree", "list").split("\n")).toHaveLength(1);
    expect(git(wt, "rev-parse", "--abbrev-ref", "HEAD")).toBe("lane1"); // the original's worktree is untouched

    const moved = join(r, "moved", "repo");
    const m = await new FolderChanges().run({ from: repo, to: moved, mode: "move", rewrite: true }, fakeDeps().deps);
    if (!m.ok) throw new Error(m.error);
    expect(m.data.worktrees).toBe("repaired");
    // Compared as real paths: a CI temp folder may be spelled with an 8.3 short name (RUNNER~1) that git expands.
    const real = (p: string): string => fwd(realpathSync.native(p)).toLowerCase();
    expect(real(git(wt, "rev-parse", "--git-common-dir"))).toBe(real(join(moved, ".git")));
    expect(git(moved, "worktree", "list")).toContain("lane1");
  });
  test("a linked worktree is never copied; a moved one is repaired so its repository finds it", async () => {
    const r = tmp();
    const repo = join(r, "repo");
    mkdirSync(repo);
    git(repo, "init", "-q", "-b", "main");
    put(repo, "AGENTS.md", "x");
    git(repo, "-c", "user.email=t@t", "-c", "user.name=t", "add", "-A");
    git(repo, "-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "init");
    const wt = join(r, "wt");
    git(repo, "worktree", "add", "-q", "-b", "side", wt);
    expect(checkFolderChange({ from: wt, to: join(r, "wt-copy"), mode: "copy", rewrite: true })).toBe(LINKED_WORKTREE_COPY);

    const moved = join(r, "moved-wt");
    const m = await new FolderChanges().run({ from: wt, to: moved, mode: "move", rewrite: true }, fakeDeps().deps);
    if (!m.ok) throw new Error(m.error);
    expect(m.data.worktrees).toBe("repaired");
    expect(git(moved, "rev-parse", "--abbrev-ref", "HEAD")).toBe("side");
    const listed = git(repo, "worktree", "list", "--porcelain").split("\n").filter((l) => l.startsWith("worktree ")).map((l) => fwd(realpathSync.native(l.slice(9))).toLowerCase());
    expect(listed).toContain(fwd(realpathSync.native(moved)).toLowerCase());
  });
});

describe("LUCID state that follows", () => {
  const s = { workspace: "C:\\work\\app", recentWorkspaces: ["C:\\work\\app", "C:\\other", "D:\\new\\app"], reportRepos: ["c:/work/app/sub"], workspaceSetupAsked: { "C:\\work\\app": 5 } };
  const jobs: Job[] = [{ id: "a", target: { cwd: "C:\\work\\app", name: "A", laneId: "lane-1" } }, { id: "b", target: { cwd: "C:\\other", name: "B", laneId: "lane-2" } }, { id: "c", target: { cwd: "C:\\work\\app\\pkg", name: "C" } }];

  test("move: Main, the recents (deduplicated), report repos, setup marks and schedules all follow; schedules drop their laneId", () => {
    const r = repointState(s, jobs, "C:\\work\\app", "D:\\new\\app", "move", true, true);
    expect(r.mainMoved).toBe(true);
    expect(fwd(r.settings.workspace!)).toBe("D:/new/app");
    expect(r.settings.recentWorkspaces!.map(fwd)).toEqual(["D:/new/app", "C:/other"]);
    expect(r.settings.reportRepos!.map(fwd)).toEqual(["D:/new/app/sub"]);
    expect(Object.keys(r.settings.workspaceSetupAsked!).map(fwd)).toEqual(["D:/new/app"]);
    expect(r.jobsMoved).toBe(2);
    expect(r.jobs.map((j) => fwd(j.target.cwd))).toEqual(["D:/new/app", "C:/other", "D:/new/app/pkg"]);
    expect(r.jobs.map((j) => j.target.laneId)).toEqual([undefined, "lane-2", undefined]);
    expect(r.jobs[0]!.target.name).toBe("A");
  });
  test("point while the old folder is still there: schedules follow, Main and the recents stay", () => {
    const r = repointState(s, jobs, "C:\\work\\app", "D:\\new\\app", "point", false, true);
    expect(r.mainMoved).toBe(false);
    expect(r.settings.workspace).toBe("C:\\work\\app");
    expect(r.settings.recentWorkspaces).toEqual(s.recentWorkspaces);
    expect(r.jobsMoved).toBe(2);
  });
  test("point away from a folder that is gone: Main follows too", () => {
    expect(repointState(s, jobs, "C:\\work\\app", "D:\\new\\app", "point", true, true).mainMoved).toBe(true);
  });
  test("copy changes nothing: the original Agent keeps its state", () => {
    const r = repointState(s, jobs, "C:\\work\\app", "D:\\new\\app", "copy", false, true);
    expect(r.settings).toBe(s);
    expect(r.jobsMoved).toBe(0);
  });
  test("within() is case-insensitive on Windows and respects the segment; rebase keeps the new folder's separator", () => {
    expect(within("C:\\Work\\App\\x", "c:/work/app", true)).toBe(true);
    expect(within("C:\\work\\app2", "C:\\work\\app", true)).toBe(false);
    expect(within("/srv/App/x", "/srv/app", false)).toBe(false);
    expect(rebase("C:\\work\\app\\a\\b", "C:\\work\\app", "\\\\nas\\share\\app", true)).toBe("\\\\nas\\share\\app\\a\\b");
    expect(rebase("/srv/app/a", "/srv/app", "/opt/app", false)).toBe("/opt/app/a");
  });
  test("a move hands the chats and the lane ledger a map from the old folder to the new one", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const to = join(r, "moved", "app");
    const { deps, s: f } = fakeDeps();
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: false }, deps);
    expect(res.ok).toBe(true);
    // The first pass only reads each chat's folder while the old folder is there; the second moves.
    expect(f.maps).toHaveLength(2);
    expect(f.maps[0]!(join(from, "pkg"))).toBeNull();
    expect(fwd(f.maps[1]!(join(from, "pkg"))!)).toBe(fwd(join(to, "pkg")));
    expect(f.maps[1]!(join(r, "elsewhere"))).toBeNull();
  });
});

describe("chats and the lane ledger follow the folder", () => {
  beforeEach(() => { __setSessionIndexStore(null); __resetSessionIndex(); });
  afterEach(() => { __resetSessionIndex(); }); // closes the folder watchers before the temp folders are removed
  afterAll(() => { __setSessionIndexStore(undefined); __resetSessionIndex(); });
  const ln = (o: unknown): string => JSON.stringify(o);
  const chat = (id: string, cwd: string): string => [
    ln({ type: "title", title: "                " }),
    ln({ type: "session", version: 3, id, cwd }),
    ln({ type: "message", message: { role: "user", content: [{ type: "text", text: `ask ${id}` }] } }),
    ln({ type: "message", message: { role: "assistant", usage: { input: 1, output: 1 }, model: "anthropic/m", content: [{ type: "text", text: "ok" }] } }),
  ].join("\n");
  const OLD = "/proj/app", NEW = "/elsewhere/app";
  const map = (cwd: string): string | null => (within(cwd, OLD, false) ? rebase(cwd, OLD, NEW, false) : null);
  const dirName = (cwd: string): string => `enc-${fwd(cwd).replace(/\//g, "-")}`;

  test("sessions (and archived ones) are re-keyed to the new folder: listed there, same file name, time and artifacts", async () => {
    const root = join(tmp(), "sessions");
    put(root, `${dirName(OLD)}/a.jsonl`, chat("a", OLD));
    put(root, `${dirName(OLD)}/a/artifact.log`, "log");
    put(root, `${dirName(`${OLD}/pkg`)}/p.jsonl`, chat("p", `${OLD}/pkg`));
    put(root, `${dirName("/other")}/b.jsonl`, chat("b", "/other"));
    put(archiveRootFor(root), `${dirName(OLD)}/c.jsonl`, chat("c", OLD));
    const t = 1_700_000_000;
    utimesSync(join(root, dirName(OLD), "a.jsonl"), t, t);

    expect(await rekeySessions(map, dirName, root)).toEqual({ moved: 3, failed: 0 });
    const a = join(root, dirName(NEW), "a.jsonl");
    const lines = readFileSync(a, "utf8").split("\n");
    expect(JSON.parse(lines[1]!)).toEqual({ type: "session", version: 3, id: "a", cwd: NEW });
    expect(lines[0]).toBe(chat("a", OLD).split("\n")[0]!);
    expect(Math.round(statSync(a).mtimeMs / 1000)).toBe(t);
    expect(read(root, `${dirName(NEW)}/a/artifact.log`)).toBe("log");
    expect(existsSync(join(root, dirName(OLD), "a.jsonl"))).toBe(false);
    expect(JSON.parse(read(root, `${dirName(`${NEW}/pkg`)}/p.jsonl`).split("\n")[1]!).cwd).toBe(`${NEW}/pkg`);
    expect(read(root, `${dirName("/other")}/b.jsonl`)).toBe(chat("b", "/other"));
    expect(existsSync(join(archiveRootFor(root), dirName(NEW), "c.jsonl"))).toBe(true);
    expect((await listSessions(NEW, root)).sessions.map((x) => x.id)).toEqual(["a"]);
    expect((await listSessions(OLD, root)).sessions).toEqual([]);
  });
  test("a name already taken in the new folder is never replaced", async () => {
    const root = join(tmp(), "sessions");
    put(root, `${dirName(OLD)}/a.jsonl`, chat("a", OLD));
    put(root, `${dirName(NEW)}/a.jsonl`, chat("other", NEW));
    expect(await rekeySessions(map, dirName, root)).toEqual({ moved: 0, failed: 1 });
    expect(JSON.parse(read(root, `${dirName(NEW)}/a.jsonl`).split("\n")[1]!).id).toBe("other");
    expect(existsSync(join(root, dirName(OLD), "a.jsonl"))).toBe(true);
  });
  test("each lane session in the folder gets one relocate line naming the new folder; others none", () => {
    const path = join(tmp(), "lanes.jsonl");
    writeFileSync(path, [
      ln({ at: 1, laneId: "l1", name: "Lane A", cwd: OLD, sessionId: "s1", event: "spawn", model: "m" }),
      ln({ at: 2, laneId: "l1", name: "Lane A", cwd: OLD, sessionId: "s1", event: "respawn" }),
      ln({ at: 3, laneId: "l2", name: "Lane B", cwd: "/other", sessionId: "s2", event: "spawn" }),
    ].join("\n") + "\n");
    expect(relocateLaneLedger(map, path, 10)).toBe(1);
    const rows = readLaneLedger(path);
    expect(rows).toHaveLength(4);
    expect(rows[3]).toEqual({ at: 10, laneId: "l1", name: "Lane A", cwd: NEW, sessionId: "s1", event: "relocate", model: "m" });
  });
});

describe("an interrupted change is finished or undone at the next start", () => {
  test("a copy in progress: its marked stage folder is removed; a stage path not named for the new folder never is", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const to = join(r, "copy");
    const stage = stageFor(to);
    put(stage, "AGENTS.md", "half");
    put(stage, STAGE_MARK, "c1");
    const { deps, s } = fakeDeps();
    s.journal = { v: 1, from, to, mode: "copy", rewrite: true, phase: "copying", stage, id: "c1", at: 0 };
    expect((await recoverFolderChange(deps))?.done).toMatch(/copy was removed/);
    expect(existsSync(stage)).toBe(false);
    expect(s.journal).toBeNull();

    const precious = join(r, "precious");
    put(precious, "keep.txt", "mine");
    s.journal = { v: 1, from, to, mode: "copy", rewrite: true, phase: "copying", stage: precious, id: "c1", at: 0 };
    await recoverFolderChange(deps);
    expect(read(precious, "keep.txt")).toBe("mine");
  });
  test("a move whose rename happened before the kill gets its state and paths written", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const to = join(r, "moved");
    const { deps, s } = fakeDeps();
    s.settings = { workspace: from };
    s.jobs = [{ id: "a", target: { cwd: from, name: "A", laneId: "l1" } }];
    renameSync(from, to); // the rename the killed engine made
    s.journal = { v: 1, from, to, mode: "move", rewrite: true, phase: "renaming", at: 0 };
    const done = await recoverFolderChange(deps);
    expect(done?.mainMoved).toBe(true);
    expect(fwd(s.settings.workspace!)).toBe(fwd(to));
    expect(fwd(s.jobs[0]!.target.cwd)).toBe(fwd(to));
    expect(s.jobs[0]!.target.laneId).toBeUndefined();
    expect(read(to, "AGENTS.md")).toContain(`Work in ${fwd(to)} only.`);
    expect(s.restarts).toBe(1);
    expect(s.journal).toBeNull();
  });
  test("a move killed before its rename changes nothing", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const { deps, s } = fakeDeps();
    s.settings = { workspace: from };
    s.journal = { v: 1, from, to: join(r, "never"), mode: "move", rewrite: true, phase: "renaming", at: 0 };
    await recoverFolderChange(deps);
    expect(s.settings).toEqual({ workspace: from });
    expect(s.journal).toBeNull();
  });
  test("the journal round-trips through its file and a malformed one is ignored", () => {
    const file = join(tmp(), "j.json");
    const j: FolderJournal = { v: 1, from: join(tmpdir(), "a"), to: join(tmpdir(), "b"), mode: "move", rewrite: true, phase: "commit", how: "copy", at: 5 };
    writeFolderJournal(j, file);
    expect(readFolderJournal(file)).toEqual(j);
    writeFileSync(file, JSON.stringify({ ...j, from: "relative" }));
    expect(readFolderJournal(file)).toBeNull();
    writeFolderJournal(null, file);
    expect(existsSync(file)).toBe(false);
  });
});

describe("the copy check", () => {
  const e = (rel: string, kind: TreeEntry["kind"], size = 0): TreeEntry => ({ rel, kind, size, atimeMs: 0, mtimeMs: 0 });
  test("names the first entry that is missing, of another kind or another size, or an extra one", () => {
    const a = [e("d", "dir"), e("d/x", "file", 3), e("l", "link")];
    expect(treeDiff(a, a)).toBeNull();
    expect(treeDiff(a, [e("d", "dir"), e("l", "link")])).toBe("d/x is missing");
    expect(treeDiff(a, [e("d", "dir"), e("d/x", "file", 2), e("l", "link")])).toBe("d/x has 2 of 3 bytes");
    expect(treeDiff(a, [e("d", "dir"), e("d/x", "file", 3), e("l", "file")])).toBe("l is a file, not a link");
    expect(treeDiff(a, [...a, e("y", "file", 1)])).toMatch(/1 entries the original does not/);
  });
  test("the stage folder sits beside the new folder", () => {
    expect(basename(stageFor(join(tmpdir(), "app")))).toBe("app.lucid-copying");
  });
});

// Real paths: every check judges where a path leads, not its text. Links need no privilege only off Windows.
describe.skipIf(WIN)("checks judge the real path", () => {
  /** A home with a protected folder, a link to it from a user folder, and a temp and clones root of its own. */
  function linkedHome(): { r: string; home: string; omp: string; link: string; temp: string; clones: string } {
    const r = realpathSync(tmp());
    const home = join(r, "home"), omp = join(home, ".omp"), temp = join(r, "systmp"), clones = join(r, "clones");
    for (const d of [omp, join(home, "projects"), temp, clones]) mkdirSync(d, { recursive: true });
    const link = join(home, "projects", "app");
    symlinkSync(omp, link, "dir");
    return { r, home, omp, link, temp, clones };
  }

  test("a link in a user folder that leads to a protected folder is that protected folder", () => {
    const h = linkedHome();
    const protect = [h.home, h.omp];
    expect(unsafeFolder(join(h.home, "projects", "plain"), protect, h.home, h.temp, h.clones)).toBeNull();
    expect(unsafeFolder(h.link, protect, h.home, h.temp, h.clones)).toBe(`a folder LUCID or the system owns (${h.omp})`);
    expect(unsafeFolder(join(h.link, "new"), protect, h.home, h.temp, h.clones)).toBe(`a folder LUCID or the system owns (${h.omp})`);
  });
  test("a new folder reached through a link into the old folder is inside it", () => {
    const r = tmp();
    const from = seedAgent(r);
    const link = join(r, "shortcut");
    symlinkSync(from, link, "dir");
    expect(checkFolderChange({ from, to: join(link, "copy"), mode: "copy", rewrite: true })).toBe("The new folder cannot be inside the folder it is copied from.");
  });
  test("a Fleet lane working through a link to the folder holds a move", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const link = join(r, "shortcut");
    symlinkSync(from, link, "dir");
    const { deps } = fakeDeps({ lanes: async () => [{ name: "L1", cwd: link, status: "idle" }] });
    const res = await new FolderChanges().run({ from, to: join(r, "moved"), mode: "move", rewrite: true }, deps);
    expect(res).toEqual({ ok: false, error: "Stop the Fleet lane in this folder first (L1), then move it." });
    expect(existsSync(join(from, "AGENTS.md"))).toBe(true);
  });
  test("a move of a folder that is itself a link is refused and names the real folder", async () => {
    const r = tmp();
    const real = seedAgent(r);
    const from = join(r, "shortcut");
    symlinkSync(real, from, "dir");
    const to = join(r, "moved", "app");
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: false }, fakeDeps().deps);
    expect(res).toEqual({ ok: false, error: `${from} is a link to ${real}. Move ${real} itself, or choose Copy or Point at.` });
    expect(existsSync(real)).toBe(true);
    expect(existsSync(to)).toBe(false);
  });
  test("a move by copy removes the folder it checked, even when a parent on the way is swapped for a link", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const other = join(r, "other");
    put(other, "app/keep.txt", "keep");
    const to = join(r, "other-volume", "app");
    const swap = (): void => { renameSync(join(r, "work"), join(r, "work-aside")); symlinkSync(other, join(r, "work"), "dir"); };
    const { deps } = fakeDeps({ rename: exdev, onJournal: (j) => { if (j?.phase === "committed") swap(); } });
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: false }, deps);
    if (!res.ok) throw new Error(res.error);
    expect(existsSync(join(other, "app", "keep.txt"))).toBe(true);
  });
  test("Main working through a link to the folder holds a copy", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const link = join(r, "shortcut");
    symlinkSync(from, link, "dir");
    const { deps, s } = fakeDeps({ busy: "a turn is running" });
    s.settings = { workspace: link };
    const res = await new FolderChanges().run({ from, to: join(r, "copy"), mode: "copy", rewrite: true }, deps);
    expect(res).toEqual({ ok: false, error: "Main is working in this folder (a turn is running). Try again when it is done." });
  });
});

describe("the temp-folder exemption needs a real temp folder", () => {
  const home = join(tmpdir(), "lucid-agent-folder-home", "me");
  const protect = [home, join(home, ".omp")];
  const clones = join(tmpdir(), "lucid-agent-folder-clones");
  test("a temp folder at the root does not exempt a protected folder", () => {
    expect(unsafeFolder(join(home, ".omp"), protect, home, join(tmpdir(), "lucid-agent-folder-t"), clones)).not.toBeNull();
    expect(unsafeFolder(join(home, ".omp"), protect, home, parse(home).root, clones)).not.toBeNull();
  });
  test("a temp folder that holds the home folder does not exempt it", () => {
    expect(unsafeFolder(join(home, ".omp"), protect, home, dirname(home), clones)).not.toBeNull();
    expect(unsafeFolder(home, protect, home, dirname(home), clones)).toBe("your home folder itself");
  });
});

// Permission bits do not apply to the owner on Windows, nor to root.
const posixUser = !WIN && process.getuid?.() !== 0;

describe.skipIf(!posixUser)("an error reading the disk is not an empty place", () => {
  test("a new folder whose parent cannot be read is refused, not taken as missing", () => {
    const r = tmp();
    const from = seedAgent(r);
    const locked = join(r, "locked");
    mkdirSync(locked);
    chmodSync(locked, 0o000);
    try {
      expect(checkFolderChange({ from, to: join(locked, "copy"), mode: "copy", rewrite: true })).not.toBeNull();
    } finally { chmodSync(locked, 0o755); }
  });
  test("a folder whose .git cannot be read is refused for a copy, not taken as no repository", () => {
    const r = tmp();
    const from = seedAgent(r);
    put(from, ".git", "gitdir: /srv/repo/.git/worktrees/app\n");
    chmodSync(from, 0o600);
    try {
      expect(checkFolderChange({ from, to: join(r, "copy"), mode: "copy", rewrite: true })).not.toBeNull();
    } finally { chmodSync(from, 0o755); }
  });
});

describe.skipIf(WIN)("a copy keeps modes", () => {
  test("each folder and file keeps its mode, the top folder included; a link stays a link", async () => {
    const r = tmp();
    const from = seedAgent(r);
    put(from, "private/key.txt", "k");
    chmodSync(join(from, "private", "key.txt"), 0o600);
    chmodSync(join(from, "private"), 0o700);
    chmodSync(join(from, "assets"), 0o750);
    symlinkSync(join(r, "elsewhere"), join(from, "out"));
    chmodSync(from, 0o700);
    const to = join(r, "copy");
    const res = await new FolderChanges().run({ from, to, mode: "copy", rewrite: true }, fakeDeps().deps);
    if (!res.ok) throw new Error(res.error);
    const mode = (p: string): number => statSync(p).mode & 0o777;
    expect(mode(join(to, "private", "key.txt"))).toBe(0o600);
    expect(mode(join(to, "private"))).toBe(0o700);
    expect(mode(join(to, "assets"))).toBe(0o750);
    expect(mode(to)).toBe(0o700);
    expect(lstatSync(join(to, "out")).isSymbolicLink()).toBe(true);
  });
});

describe("a move by copy removes only what it checked", () => {
  test("a file written into the old folder after the check keeps the old folder, and the user is told", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const to = join(r, "other-volume", "app");
    const { deps } = fakeDeps({ rename: exdev, onJournal: (j) => { if (j?.phase === "committed") put(from, "late.txt", "new"); } });
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: true }, deps);
    if (!res.ok) throw new Error(res.error);
    expect(existsSync(join(from, "late.txt"))).toBe(true);
    expect(res.data.removedOld).toBe(false);
    expect(res.data.leftover).toMatch(/kept/);
  });
  test("a file changed in the old folder after the check keeps the old folder", async () => {
    const r = tmp();
    const from = seedAgent(r);
    const to = join(r, "other-volume", "app");
    const { deps } = fakeDeps({ rename: exdev, onJournal: (j) => { if (j?.phase === "committed") put(from, "README.md", "edited after the copy"); } });
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: true }, deps);
    if (!res.ok) throw new Error(res.error);
    expect(existsSync(join(from, "README.md"))).toBe(true);
    expect(res.data.removedOld).toBe(false);
  });
});
