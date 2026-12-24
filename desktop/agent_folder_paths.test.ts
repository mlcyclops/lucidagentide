// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { afterAll, describe, expect, test } from "bun:test";
import { chmodSync, existsSync, linkSync, readdirSync, utimesSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { tmpdir, uptime } from "node:os";
import { listProcesses } from "./leftover_reaper.ts";
import { join } from "node:path";
import { caseless, copyListedFile, setJournalAside, unreadJournal, FOLDER_JOURNAL_PATH, FolderChanges, makeStage, mountBelow, oldJournalNotice, pathSpellings, readFolderJournal, recoverFolderChange, rewriteAgentFiles, syncTree, unsafeFolder, walkTree, writeFolderJournal, samePathKey, STAGE_MARK, stageFor, within, type FolderJournal, type FolderLane, type FolderRunDeps, type FolderState, type JobLike } from "./agent_folder.ts";
import { realOf } from "./real_path.ts";

const WIN = process.platform === "win32";
const roots: string[] = [];
const tmp = (): string => { const d = realpathSync(mkdtempSync(join(tmpdir(), "lucid-folder-paths-"))); roots.push(d); return d; };
afterAll(() => { for (const d of roots) rmSync(d, { recursive: true, force: true }); });

describe("paths compare case-folded on Windows and macOS", () => {
  test("macOS and Windows fold case, Linux does not", () => {
    expect(caseless("darwin")).toBe(true);
    expect(caseless("win32")).toBe(true);
    expect(caseless("linux")).toBe(false);
  });
  test("a folder spelled in another case is the same folder on macOS", () => {
    const mac = caseless("darwin");
    expect(samePathKey("/Users/Me/App", mac)).toBe(samePathKey("/users/me/app", mac));
    expect(within("/Users/me/.OMP/x", "/Users/me/.omp", mac)).toBe(true);
    expect(within("/home/me/.OMP/x", "/home/me/.omp", caseless("linux"))).toBe(false);
  });
});

describe.skipIf(WIN)("the shared real path", () => {
  test("a link is resolved and the part that does not exist yet is appended", () => {
    const r = tmp();
    mkdirSync(join(r, "real"));
    symlinkSync(join(r, "real"), join(r, "link"), "dir");
    expect(realOf(join(r, "link", "new", "deeper"))).toBe(join(r, "real", "new", "deeper"));
  });
  test("a link that leads nowhere has no real path", () => {
    const r = tmp();
    symlinkSync(join(r, "gone"), join(r, "dangling"));
    expect(realOf(join(r, "dangling", "x"))).toBeNull();
  });
});

describe.skipIf(WIN)("a copy is built in a folder only its owner can open", () => {
  test("the stage folder starts at 0700 whatever the umask", async () => {
    const r = tmp();
    const old = process.umask(0);
    try { await makeStage(join(r, "a", "app.lucid-copying")); } finally { process.umask(old); }
    expect(statSync(join(r, "a", "app.lucid-copying")).mode & 0o777).toBe(0o700);
  });
});

describe.skipIf(WIN)("a move of a folder named through a link", () => {
  test("LUCID's state recorded under the linked spelling follows the folder", async () => {
    const r = tmp();
    mkdirSync(join(r, "work", "app"), { recursive: true });
    writeFileSync(join(r, "work", "app", "AGENTS.md"), `cd ${join(r, "via", "app")}\n`);
    symlinkSync(join(r, "work"), join(r, "via"), "dir");
    const from = join(r, "via", "app"), to = join(r, "moved", "app");
    let settings: FolderState = { workspace: from, recentWorkspaces: [from] };
    let jobs: JobLike[] = [{ target: { cwd: join(from, "sub") } }];
    const deps: FolderRunDeps = {
      git: () => "git",
      lanes: async () => [],
      main: { folder: () => r, busy: () => null, hold: (w) => w(), restart: () => {} },
      settings: { load: () => settings, save: (s) => { settings = s; } },
      jobs: { load: () => jobs, save: (j) => { jobs = j; } },
      sessions: async () => ({ moved: 0, failed: 0 }),
      ledger: () => 0,
      journal: { read: () => null, write: () => {} },
      audit: () => {},
    };
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: true }, deps);
    if (!res.ok) throw new Error(res.error);
    expect(existsSync(join(r, "work", "app"))).toBe(false);
    expect(settings.workspace).toBe(to);
    expect(settings.recentWorkspaces).toEqual([to]);
    expect(jobs[0]!.target.cwd).toBe(join(to, "sub"));
    expect(readFileSync(join(to, "AGENTS.md"), "utf8")).toBe(`cd ${to}\n`);
  });
});

/** The engine's edges in memory; `journal` records every write. */
function memDeps(o: { lanes?: () => Promise<FolderLane[]>; rename?: (a: string, b: string) => Promise<void>; onSave?: () => void } = {}): { deps: FolderRunDeps; writes: (FolderJournal | null)[]; state: { settings: FolderState } } {
  const writes: (FolderJournal | null)[] = [];
  const state = { settings: {} as FolderState };
  let journal: FolderJournal | null = null;
  const deps: FolderRunDeps = {
    git: () => "git",
    lanes: o.lanes ?? (async () => []),
    main: { folder: () => join(tmpdir(), "lucid-folder-paths-nowhere"), busy: () => null, hold: (w) => w(), restart: () => {} },
    settings: { load: () => state.settings, save: (s) => { o.onSave?.(); state.settings = s; } },
    jobs: { load: () => [], save: () => {} },
    sessions: async () => ({ moved: 0, failed: 0 }),
    ledger: () => 0,
    journal: { read: () => journal, write: (j) => { journal = j; writes.push(j); } },
    audit: () => {},
    ...(o.rename ? { rename: o.rename } : {}),
  };
  return { deps, writes, state };
}
const exdev = async (): Promise<void> => { throw Object.assign(new Error("EXDEV"), { code: "EXDEV" }); };
const agentAt = (r: string, name: string): string => { const d = join(r, name); mkdirSync(d, { recursive: true }); writeFileSync(join(d, "AGENTS.md"), "hello\n"); return d; };

describe("one folder change at a time in the whole app", () => {
  test("a second change on other folders waits while the first runs", async () => {
    const r = tmp();
    const a = agentAt(r, "a"), b = agentAt(r, "b");
    let release!: () => void;
    const gate = new Promise<void>((ok) => { release = ok; });
    const changes = new FolderChanges();
    const first = changes.run({ from: a, to: join(r, "a2"), mode: "copy", rewrite: false }, memDeps({ lanes: async () => { await gate; return []; } }).deps);
    const second = await changes.run({ from: b, to: join(r, "b2"), mode: "copy", rewrite: false }, memDeps().deps);
    release();
    expect(second).toEqual({ ok: false, error: "Another folder change is running. Wait for it to finish." });
    expect((await first).ok).toBe(true);
  });
});

describe("the journal names only a stage folder LUCID made", () => {
  test("a folder already where the stage goes is left alone and never journaled", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    const to = join(r, "new");
    mkdirSync(stageFor(to));
    writeFileSync(join(stageFor(to), "keep.txt"), "mine");
    const { deps, writes } = memDeps({ rename: exdev });
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: false }, deps);
    expect(res.ok).toBe(false);
    expect(readFileSync(join(stageFor(to), "keep.txt"), "utf8")).toBe("mine");
    expect(writes.some((j) => j?.phase === "copying")).toBe(false);
  });
  test("recovery removes a stage only when it carries this change's mark", async () => {
    const r = tmp();
    const to = join(r, "new");
    const stage = stageFor(to);
    mkdirSync(stage);
    writeFileSync(join(stage, "keep.txt"), "mine");
    const j: FolderJournal = { v: 1, from: join(r, "app"), to, mode: "copy", rewrite: false, phase: "copying", stage, id: "c1", at: 1 };
    const unmarked = memDeps();
    unmarked.deps.journal.write(j);
    await recoverFolderChange(unmarked.deps);
    expect(existsSync(join(stage, "keep.txt"))).toBe(true);
    writeFileSync(join(stage, STAGE_MARK), "c1");
    const marked = memDeps();
    marked.deps.journal.write(j);
    await recoverFolderChange(marked.deps);
    expect(existsSync(stage)).toBe(false);
  });
});

const posixUser = !WIN && process.getuid?.() !== 0;
describe.skipIf(!posixUser)("a copy that cannot be undone leaves the original in charge", () => {
  test("the journal is cleared, nothing points at the copy, and the user is told where it is", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    mkdirSync(join(r, "vol"));
    const to = join(r, "vol", "app");
    const { deps, writes, state } = memDeps({ rename: exdev, onSave: () => { chmodSync(join(r, "vol"), 0o555); chmodSync(to, 0o555); throw Object.assign(new Error("EACCES"), { code: "EACCES" }); } });
    try {
      const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: false }, deps);
      expect(res.ok).toBe(false);
      if (!res.ok) expect(res.error).toContain(to);
      expect(writes.at(-1)).toBeNull();
      expect(state.settings.workspace).toBeUndefined();
      expect(readFileSync(join(from, "AGENTS.md"), "utf8")).toBe("hello\n");
    } finally { chmodSync(join(r, "vol"), 0o755); if (existsSync(to)) chmodSync(to, 0o755); }
  });
});

describe.skipIf(WIN)("git worktree records are repaired only when each one is proven", () => {
  test("a record whose .git file does not name this repository keeps the repair from running", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    execFileSync("git", ["init", "-q", from]);
    const proven = join(r, "wt-ok"), other = join(r, "other");
    mkdirSync(proven); mkdirSync(other);
    for (const [name, wt, back] of [["ok", proven, join(from, ".git", "worktrees", "ok")], ["x", other, "/srv/elsewhere/.git/worktrees/x"]] as const) {
      mkdirSync(join(from, ".git", "worktrees", name), { recursive: true });
      writeFileSync(join(from, ".git", "worktrees", name, "gitdir"), `${join(wt, ".git")}\n`);
      writeFileSync(join(wt, ".git"), `gitdir: ${back}\n`);
    }
    const res = await new FolderChanges().run({ from, to: join(r, "moved"), mode: "move", rewrite: false }, memDeps().deps);
    if (!res.ok) throw new Error(res.error);
    expect(res.data.worktrees).toBe("kept");
    expect(readFileSync(join(other, ".git"), "utf8")).toBe("gitdir: /srv/elsewhere/.git/worktrees/x\n");
    expect(readFileSync(join(proven, ".git"), "utf8")).toBe(`gitdir: ${join(from, ".git", "worktrees", "ok")}\n`);
  });
});

describe.skipIf(WIN)("a folder that is itself a link is not moved", () => {
  test("the move is refused and names the real folder", async () => {
    const r = tmp();
    const real = agentAt(r, "real");
    symlinkSync(real, join(r, "link"), "dir");
    const res = await new FolderChanges().run({ from: join(r, "link"), to: join(r, "moved"), mode: "move", rewrite: false }, memDeps().deps);
    expect(res.ok).toBe(false);
    if (!res.ok) expect(res.error).toContain(real);
    expect(existsSync(join(real, "AGENTS.md"))).toBe(true);
  });
});

describe("a journal of an interrupted copy from an earlier version", () => {
  test("without an id nothing is deleted, the journal is cleared and the stage folder is named", async () => {
    const r = tmp();
    const to = join(r, "new");
    const stage = stageFor(to);
    mkdirSync(stage);
    writeFileSync(join(stage, "keep.txt"), "mine");
    const m = memDeps();
    m.deps.journal.write({ v: 1, from: join(r, "app"), to, mode: "copy", rewrite: false, phase: "copying", stage, at: 1 });
    const res = await recoverFolderChange(m.deps);
    expect(existsSync(join(stage, "keep.txt"))).toBe(true);
    expect(m.writes.at(-1)).toBeNull();
    expect(res?.done).toContain(stage);
  });
});

describe.skipIf(WIN)("worktree records that git would write through", () => {
  test("a record naming a folder with no .git keeps the repair from running", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    execFileSync("git", ["init", "-q", from]);
    const bare = join(r, "plain");
    mkdirSync(bare);
    mkdirSync(join(from, ".git", "worktrees", "x"), { recursive: true });
    writeFileSync(join(from, ".git", "worktrees", "x", "gitdir"), `${join(bare, ".git")}\n`);
    const res = await new FolderChanges().run({ from, to: join(r, "moved"), mode: "move", rewrite: false }, memDeps().deps);
    if (!res.ok) throw new Error(res.error);
    expect(res.data.worktrees).toBe("kept");
    expect(existsSync(join(bare, ".git"))).toBe(false);
  });
  test("a moved worktree whose repository lists another folder that does not point back is not repaired", async () => {
    const r = tmp();
    const repo = join(r, "repo"), other = join(r, "other");
    execFileSync("git", ["init", "-q", repo]);
    mkdirSync(other);
    const from = agentAt(r, "wt");
    writeFileSync(join(from, ".git"), `gitdir: ${join(repo, ".git", "worktrees", "wt")}\n`);
    for (const [name, gitFile] of [["wt", join(from, ".git")], ["x", join(other, ".git")]] as const) {
      mkdirSync(join(repo, ".git", "worktrees", name), { recursive: true });
      writeFileSync(join(repo, ".git", "worktrees", name, "gitdir"), `${gitFile}\n`);
      writeFileSync(join(repo, ".git", "worktrees", name, "HEAD"), "ref: refs/heads/main\n");
      writeFileSync(join(repo, ".git", "worktrees", name, "commondir"), "../..\n");
    }
    writeFileSync(join(other, ".git"), "gitdir: /srv/elsewhere/.git/worktrees/x\n");
    const res = await new FolderChanges().run({ from, to: join(r, "moved"), mode: "move", rewrite: false }, memDeps().deps);
    if (!res.ok) throw new Error(res.error);
    expect(res.data.worktrees).toBe("kept");
    expect(readFileSync(join(other, ".git"), "utf8")).toBe("gitdir: /srv/elsewhere/.git/worktrees/x\n");
  });
});

describe.skipIf(WIN)("the records git repairs are the ones proven", () => {
  test("a repository whose commondir names another repository is not repaired", async () => {
    const r = tmp();
    const from = agentAt(r, "app"), elsewhere = join(r, "elsewhere"), proven = join(r, "wt");
    for (const d of [from, elsewhere]) execFileSync("git", ["init", "-q", d]);
    mkdirSync(proven);
    mkdirSync(join(from, ".git", "worktrees", "wt"), { recursive: true });
    writeFileSync(join(from, ".git", "worktrees", "wt", "gitdir"), `${join(proven, ".git")}\n`);
    writeFileSync(join(proven, ".git"), `gitdir: ${join(from, ".git", "worktrees", "wt")}\n`);
    writeFileSync(join(from, ".git", "commondir"), `${join(elsewhere, ".git")}\n`);
    const res = await new FolderChanges().run({ from, to: join(r, "moved"), mode: "move", rewrite: false }, memDeps().deps);
    if (!res.ok) throw new Error(res.error);
    expect(res.data.worktrees).toBe("kept");
    expect(readFileSync(join(proven, ".git"), "utf8")).toBe(`gitdir: ${join(from, ".git", "worktrees", "wt")}\n`);
  });
});

describe.skipIf(WIN)("proven worktree records are repaired", () => {
  test("every record points back at the moved repository: git repairs them", async () => {
    const r = tmp();
    const from = agentAt(r, "app"), proven = join(r, "wt");
    execFileSync("git", ["init", "-q", from]);
    mkdirSync(proven);
    mkdirSync(join(from, ".git", "worktrees", "wt"), { recursive: true });
    writeFileSync(join(from, ".git", "worktrees", "wt", "gitdir"), `${join(proven, ".git")}\n`);
    writeFileSync(join(from, ".git", "worktrees", "wt", "HEAD"), "ref: refs/heads/main\n");
    writeFileSync(join(from, ".git", "worktrees", "wt", "commondir"), "../..\n");
    writeFileSync(join(proven, ".git"), `gitdir: ${join(from, ".git", "worktrees", "wt")}\n`);
    const to = join(r, "moved");
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: false }, memDeps().deps);
    if (!res.ok) throw new Error(res.error);
    expect(res.data.worktrees).toBe("repaired");
    expect(readFileSync(join(proven, ".git"), "utf8").trim()).toBe(`gitdir: ${join(to, ".git", "worktrees", "wt")}`);
  });
});

describe.skipIf(!posixUser)("a copy with read-only folders is removed whole when it is undone", () => {
  test("the copy goes and the old folder stays when the state cannot be saved", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    mkdirSync(join(from, "cache", "mod"), { recursive: true });
    writeFileSync(join(from, "cache", "mod", "a.txt"), "a");
    chmodSync(join(from, "cache", "mod"), 0o555);
    chmodSync(join(from, "cache"), 0o555);
    const to = join(r, "vol", "app");
    const { deps } = memDeps({ rename: exdev, onSave: () => { throw Object.assign(new Error("EACCES"), { code: "EACCES" }); } });
    try {
      const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: false }, deps);
      expect(res).toEqual({ ok: false, error: "LUCID could not save the Agent's new folder (EACCES), so the change was undone. Nothing changed." });
      expect(existsSync(to)).toBe(false);
      expect(existsSync(stageFor(to))).toBe(false);
      expect(readFileSync(join(from, "cache", "mod", "a.txt"), "utf8")).toBe("a");
    } finally { chmodSync(join(from, "cache"), 0o755); chmodSync(join(from, "cache", "mod"), 0o755); }
  });
});

describe.skipIf(WIN)("Point at from a folder that is a link to a moved folder", () => {
  test("a link whose target is gone can still be pointed elsewhere", async () => {
    const r = tmp();
    const moved = agentAt(r, "moved-by-hand");
    symlinkSync(join(r, "gone"), join(r, "app"), "dir");
    const res = await new FolderChanges().run({ from: join(r, "app"), to: moved, mode: "point", rewrite: false }, memDeps().deps);
    if (!res.ok) throw new Error(res.error);
    expect(res.data.path).toBe(moved);
  });
});

describe("the folders under /private that stand for /tmp", () => {
  const home = "/home/me", temp = "/home/me/t", clones = "/home/me/.omp/lucid-workspaces";
  test.skipIf(WIN)("a folder under /private/tmp is the user's, as one under /tmp is", () => {
    expect(unsafeFolder("/private/tmp/work", ["/private"], home, temp, clones)).toBeNull();
  });
  test("the rest of /private stays protected", () => {
    expect(unsafeFolder("/private/etc/work", ["/private"], home, temp, clones)).toBe("a folder LUCID or the system owns (/private)");
  });
});

describe.skipIf(WIN)("a linked home keeps the ~ spelling", () => {
  test("a ~ path in an instruction file follows a folder whose real path is under the real home", () => {
    const r = tmp();
    mkdirSync(join(r, "data", "me"), { recursive: true });
    symlinkSync(join(r, "data", "me"), join(r, "me"), "dir");
    const pairs = pathSpellings(join(r, "data", "me", "app"), join(r, "data", "me", "app2"), join(r, "me"), false);
    expect(pairs).toContainEqual({ find: "~/app", put: "~/app2" });
  });
  test("files and settings that name the folders through a link keep that spelling", async () => {
    const r = tmp();
    mkdirSync(join(r, "work", "app"), { recursive: true });
    symlinkSync(join(r, "work"), join(r, "via"), "dir");
    const from = join(r, "via", "app"), to = join(r, "via", "app2");
    writeFileSync(join(r, "work", "app", "AGENTS.md"), `cd ${from}\n`);
    const m = memDeps();
    m.state.settings = { workspace: from };
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: true }, m.deps);
    if (!res.ok) throw new Error(res.error);
    expect(readFileSync(join(r, "work", "app2", "AGENTS.md"), "utf8")).toBe(`cd ${to}\n`);
    expect(m.state.settings.workspace).toBe(to);
  });
});

describe.skipIf(WIN)("Main working through a link", () => {
  test("is stopped before its folder is moved", async () => {
    const r = tmp();
    const real = agentAt(join(r, "work"), "app");
    symlinkSync(join(r, "work"), join(r, "via"), "dir");
    let holds = 0;
    const m = memDeps();
    m.deps.main = { ...m.deps.main, folder: () => join(r, "via", "app"), hold: (w) => { holds++; return w(); } };
    const res = await new FolderChanges().run({ from: real, to: join(r, "moved"), mode: "move", rewrite: false }, m.deps);
    if (!res.ok) throw new Error(res.error);
    expect(holds).toBe(1);
  });
});

describe.skipIf(WIN)("the progress of a change names the folder as the user did", () => {
  test("the progress carries the spelling the change was asked with", async () => {
    const r = tmp();
    agentAt(join(r, "work"), "app");
    symlinkSync(join(r, "work"), join(r, "via"), "dir");
    let release!: () => void;
    const gate = new Promise<void>((ok) => { release = ok; });
    const changes = new FolderChanges();
    const run = changes.run({ from: join(r, "via", "app"), to: join(r, "copy"), mode: "copy", rewrite: false }, memDeps({ lanes: async () => { await gate; return []; } }).deps);
    const p = changes.progress()[0]!;
    release();
    await run;
    expect(p.typed).toBe(join(r, "via", "app"));
  });
});

describe("syncing a copy", () => {
  const fail = (code: string) => async (): Promise<void> => { throw Object.assign(new Error(code), { code }); };
  test("a folder sync the file system does not support is not a failure", async () => {
    for (const code of ["EINVAL", "ENOTSUP", "EBADF"]) await syncTree("/c", [{ rel: "d", kind: "dir", size: 0, atimeMs: 0, mtimeMs: 0 }], async (_p, dir) => { if (dir) await fail(code)(); }, "linux");
  });
  test("a file sync error is a failure", async () => {
    await expect(syncTree("/c", [{ rel: "f", kind: "file", size: 1, atimeMs: 0, mtimeMs: 0 }], async (_p, dir) => { if (!dir) await fail("EIO")(); }, "linux")).rejects.toThrow("EIO");
  });
});

describe("what start-up recovery says", () => {
  test("a finished move is told in plain words", async () => {
    const r = tmp();
    const to = agentAt(r, "moved");
    const m = memDeps();
    m.deps.journal.write({ v: 1, from: join(r, "app"), to, mode: "move", rewrite: false, phase: "committed", how: "copy", at: 1 });
    expect((await recoverFolderChange(m.deps))?.done).toBe("an interrupted change was finished: LUCID now uses the new folder");
  });
});

describe("a refused move by copy leaves no journal", () => {
  test("the journal is cleared when the copy stops before its stage exists", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    const to = join(r, "new");
    mkdirSync(stageFor(to));
    const m = memDeps({ rename: exdev });
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: false }, m.deps);
    expect(res.ok).toBe(false);
    expect(m.writes.at(-1)).toBeNull();
  });
});

describe.skipIf(WIN)("the journal file", () => {
  test("lives in the engine data root, never in ~/.omp", () => {
    expect(FOLDER_JOURNAL_PATH("/srv/lucid-data")).toBe(join("/srv/lucid-data", "folder-change.json"));
    expect(FOLDER_JOURNAL_PATH(null)).toBeNull();
  });
  test("a link or a pipe in its place is not read", () => {
    const r = tmp();
    const real = join(r, "real.json");
    writeFileSync(real, JSON.stringify({ v: 1, from: "/a", to: "/b", mode: "move", rewrite: false, phase: "commit", at: 1 }));
    symlinkSync(real, join(r, "j.json"));
    expect(readFolderJournal(join(r, "j.json"))).toBeNull();
    execFileSync("mkfifo", [join(r, "p.json")]);
    expect(readFolderJournal(join(r, "p.json"))).toBeNull();
  });
  test("writing it never follows a link at its temp name", () => {
    const r = tmp();
    const file = join(r, "j.json");
    writeFileSync(join(r, "other.txt"), "keep");
    symlinkSync(join(r, "other.txt"), `${file}.${process.pid}.tmp`);
    writeFolderJournal({ v: 1, from: "/a", to: "/b", mode: "move", rewrite: false, phase: "commit", at: 1 }, file);
    expect(readFileSync(join(r, "other.txt"), "utf8")).toBe("keep");
    expect(readFolderJournal(file)?.from).toBe("/a");
  });
  test("an old journal in ~/.omp is only named", () => {
    const r = tmp();
    expect(oldJournalNotice(r)).toBeNull();
    mkdirSync(join(r, ".omp"));
    writeFileSync(join(r, ".omp", "lucid-folder-change.json"), "{}");
    expect(oldJournalNotice(r)).toContain(join(r, ".omp", "lucid-folder-change.json"));
  });
});

describe.skipIf(WIN)("repointing a file", () => {
  test("a file of the user's at the temp name is never deleted", async () => {
    const r = tmp();
    const root = agentAt(r, "app");
    writeFileSync(join(root, "AGENTS.md"), `cd ${join(r, "old")}\n`);
    writeFileSync(join(root, `AGENTS.md.lucid-repoint-${process.pid}`), "mine");
    const res = await rewriteAgentFiles(root, join(r, "old"), root);
    expect(res.failed).toEqual(["AGENTS.md"]);
    expect(readFileSync(join(root, `AGENTS.md.lucid-repoint-${process.pid}`), "utf8")).toBe("mine");
  });
});

describe.skipIf(WIN)("a copy takes the file it listed", () => {
  test("a file swapped for a link after the listing is not copied", async () => {
    const r = tmp();
    writeFileSync(join(r, "a.txt"), "aaaa");
    writeFileSync(join(r, "secret.txt"), "ssss");
    const [e] = (await walkTree(r)).filter((x) => x.rel === "a.txt");
    rmSync(join(r, "a.txt"));
    symlinkSync(join(r, "secret.txt"), join(r, "a.txt"));
    mkdirSync(join(r, "out"));
    await expect(copyListedFile(join(r, "a.txt"), join(r, "out", "a.txt"), e!)).rejects.toThrow();
    expect(existsSync(join(r, "out", "a.txt"))).toBe(false);
  });
});

describe.skipIf(WIN)("a move by copy deletes only what is as it was", () => {
  test("a file changed with its size and time put back keeps the old folder", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    writeFileSync(join(from, "x.txt"), "1234");
    const to = join(r, "vol", "app");
    const { deps } = memDeps({ rename: exdev, onSave: () => { const t = statSync(join(from, "x.txt")); writeFileSync(join(from, "x.txt"), "abcd"); utimesSync(join(from, "x.txt"), t.atime, t.mtime); } });
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: false }, deps);
    if (!res.ok) throw new Error(res.error);
    expect(readFileSync(join(from, "x.txt"), "utf8")).toBe("abcd");
    expect(res.data.leftover).toContain("kept");
  });
});

describe.skipIf(WIN)("stored folders are judged by their real path", () => {
  test("Main's folder saved through a link follows a move named by the real path", async () => {
    const r = tmp();
    const real = agentAt(join(r, "work"), "app");
    symlinkSync(join(r, "work"), join(r, "via"), "dir");
    const m = memDeps();
    m.state.settings = { workspace: join(r, "via", "app") };
    const res = await new FolderChanges().run({ from: real, to: join(r, "work", "app2"), mode: "move", rewrite: false }, m.deps);
    if (!res.ok) throw new Error(res.error);
    expect(res.data.mainMoved).toBe(true);
    expect(m.state.settings.workspace).toBe(join(r, "work", "app2"));
  });
});

describe.skipIf(WIN)("a new name that leads to the old folder (not on Windows: making a link needs a right it does not give by default)", () => {
  test("recovery of a copy stops, names both folders and keeps the original's worktree records", async () => {
    const r = tmp();
    const from = agentAt(r, "app"), wt = join(r, "wt"), to = join(r, "copy");
    const rec = join(from, ".git", "worktrees", "wt");
    mkdirSync(rec, { recursive: true });
    mkdirSync(wt);
    writeFileSync(join(rec, "gitdir"), `${join(wt, ".git")}\n`);
    writeFileSync(join(wt, ".git"), `gitdir: ${rec}\n`);
    symlinkSync(from, to, "dir");
    const m = memDeps();
    m.deps.journal.write({ v: 1, from, to, mode: "copy", rewrite: false, phase: "committed", how: "copy", at: 1 });
    const done = (await recoverFolderChange(m.deps))?.done ?? "";
    expect(existsSync(join(rec, "gitdir"))).toBe(true);
    expect(done).toContain("are the same folder");
    expect(done).toContain(from);
    expect(done).toContain(to);
    expect(m.deps.journal.read()).toBeNull();
  });
  test("a chat whose folder is a link straight to the moved folder follows the move", async () => {
    const r = tmp();
    const from = agentAt(r, "app"), to = join(r, "app2"), link = join(r, "link");
    symlinkSync(from, link, "dir");
    const m = memDeps();
    const seen: (string | null)[] = [];
    m.deps.sessions = async (map) => { seen.push(map(link)); return { moved: 0, failed: 0 }; };
    m.deps.ledger = (map) => { seen.push(map(link)); return 0; };
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: false }, m.deps);
    if (!res.ok) throw new Error(res.error);
    expect(seen.slice(-2)).toEqual([to, to]);
  });
});

describe("syncing the new folders on the way", () => {
  test("every folder up to the first that existed is flushed", async () => {
    const seen: string[] = [];
    await syncTree("/v/a/b/new", [], async (p) => { seen.push(p); }, "linux", "/v");
    expect(seen).toEqual(["/v/a/b/new", "/v/a/b", "/v/a", "/v"]);
  });
});

describe.skipIf(WIN)("recovery looks at the stage without trusting it", () => {
  test("a stage that is a link to a marked folder is not touched", async () => {
    const r = tmp();
    const to = join(r, "new");
    mkdirSync(join(r, "elsewhere"));
    writeFileSync(join(r, "elsewhere", STAGE_MARK), "c1");
    writeFileSync(join(r, "elsewhere", "keep.txt"), "k");
    symlinkSync(join(r, "elsewhere"), stageFor(to), "dir");
    const m = memDeps();
    m.deps.journal.write({ v: 1, from: join(r, "app"), to, mode: "copy", rewrite: false, phase: "copying", stage: stageFor(to), id: "c1", at: 1 });
    await recoverFolderChange(m.deps);
    expect(readFileSync(join(r, "elsewhere", "keep.txt"), "utf8")).toBe("k");
  });
  test("a mark that is a pipe does not hold recovery", async () => {
    const r = tmp();
    const to = join(r, "new");
    mkdirSync(stageFor(to));
    execFileSync("mkfifo", [join(stageFor(to), STAGE_MARK)]);
    const m = memDeps();
    m.deps.journal.write({ v: 1, from: join(r, "app"), to, mode: "copy", rewrite: false, phase: "copying", stage: stageFor(to), id: "c1", at: 1 });
    const res = await recoverFolderChange(m.deps);
    expect(res?.done).toContain(stageFor(to));
  });
});

describe("a temp folder inside a protected folder of the home folder", () => {
  test("does not open that protected folder", () => {
    const home = "/home/me";
    expect(unsafeFolder("/home/me/.omp/x", [home, "/home/me/.omp"], home, "/home/me/.omp", "/home/me/.omp/lucid-workspaces")).not.toBeNull();
  });
});

describe("small cases", () => {
  test("an undone move by rename gives back the empty folder the user chose", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    const to = join(r, "empty");
    mkdirSync(to);
    const { deps } = memDeps({ onSave: () => { throw Object.assign(new Error("EACCES"), { code: "EACCES" }); } });
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: false }, deps);
    expect(res.ok).toBe(false);
    expect(statSync(to).isDirectory()).toBe(true);
    expect(existsSync(join(from, "AGENTS.md"))).toBe(true);
  });
  test("a folder holding a file with LUCID's mark name says why it cannot be copied", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    writeFileSync(join(from, STAGE_MARK), "mine");
    const res = await new FolderChanges().run({ from, to: join(r, "copy"), mode: "copy", rewrite: false }, memDeps().deps);
    expect(res.ok).toBe(false);
    if (!res.ok) expect(res.error).toContain(STAGE_MARK);
  });
});

describe("standard temp places and /private", () => {
  test("Windows' temp folder under AppData stays the temp folder; the rest of AppData does not", () => {
    const home = "/u/me", temp = "/u/me/AppData/Local/Temp", protect = [home, "/u/me/AppData", "/u/me/.omp"], clones = "/u/me/.omp/lucid-workspaces";
    expect(unsafeFolder("/u/me/AppData/Local/Temp/work", protect, home, temp, clones)).toBeNull();
    expect(unsafeFolder("/u/me/AppData/Roaming/x", protect, home, temp, clones)).not.toBeNull();
  });
  test("/private and /private/tmp themselves stay refused", () => {
    const home = "/home/me", temp = "/home/me/t", clones = "/home/me/.omp/lucid-workspaces";
    expect(unsafeFolder("/private", ["/private"], home, temp, clones)).not.toBeNull();
    expect(unsafeFolder("/private/tmp", ["/private"], home, temp, clones)).not.toBeNull();
  });
});

describe.skipIf(WIN)("hard links in a moved folder", () => {
  test("a file with two names is deleted whole by a move by copy", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    writeFileSync(join(from, "a.txt"), "x");
    linkSync(join(from, "a.txt"), join(from, "b.txt"));
    const to = join(r, "vol", "app");
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: false }, memDeps({ rename: exdev }).deps);
    if (!res.ok) throw new Error(res.error);
    expect(res.data.leftover).toBeUndefined();
    expect(existsSync(from)).toBe(false);
  });
});

describe("recovery says what is there", () => {
  test("a copy stopped after saving: the copy is named and the Agent keeps its folder", async () => {
    const r = tmp();
    const from = agentAt(r, "app"), to = agentAt(r, "copy");
    const m = memDeps();
    m.deps.journal.write({ v: 1, from, to, mode: "copy", rewrite: false, phase: "committed", how: "copy", at: 1 });
    const done = (await recoverFolderChange(m.deps))?.done ?? "";
    expect(done).toContain(to);
    expect(done).toContain(from);
  });
  test("a move stopped while deleting names the old folder that is still there", async () => {
    const r = tmp();
    const from = agentAt(r, "app"), to = agentAt(r, "moved");
    const m = memDeps();
    m.deps.journal.write({ v: 1, from, to, mode: "move", rewrite: false, phase: "committed", how: "copy", at: 1 });
    expect((await recoverFolderChange(m.deps))?.done).toContain(from);
  });
  test("a new folder that cannot be found keeps the journal and says so", async () => {
    const r = tmp();
    const m = memDeps();
    const j: FolderJournal = { v: 1, from: join(r, "app"), to: join(r, "gone"), mode: "move", rewrite: false, phase: "commit", how: "copy", at: 1 };
    m.deps.journal.write(j);
    const res = await recoverFolderChange(m.deps);
    expect(res?.done).toContain(join(r, "gone"));
    expect(m.writes.at(-1)).toMatchObject({ ...j, at: expect.any(Number) });
  });
  test("a copy stopped while saving drops the original's worktree records", async () => {
    const r = tmp();
    const from = agentAt(r, "app"), to = agentAt(r, "copy");
    mkdirSync(join(to, ".git", "worktrees", "wt"), { recursive: true });
    mkdirSync(join(r, "wt"));
    writeFileSync(join(r, "wt", ".git"), `gitdir: ${join(from, ".git", "worktrees", "wt")}\n`);
    writeFileSync(join(to, ".git", "worktrees", "wt", "gitdir"), `${join(r, "wt", ".git")}\n`);
    const m = memDeps();
    m.deps.journal.write({ v: 1, from, to, mode: "copy", rewrite: false, phase: "commit", how: "copy", at: 1 });
    await recoverFolderChange(m.deps);
    expect(existsSync(join(to, ".git", "worktrees"))).toBe(false);
  });
  test("a repoint file left by a stopped engine is removed", async () => {
    const r = tmp();
    const from = join(r, "app"), to = agentAt(r, "moved");
    writeFileSync(join(to, "AGENTS.md.lucid-repoint-999999"), "half");
    const m = memDeps();
    m.deps.alive = () => false;
    m.deps.journal.write({ v: 1, from, to, mode: "move", rewrite: true, phase: "committed", how: "rename", pid: 999999, at: Date.now() });
    await recoverFolderChange(m.deps);
    expect(existsSync(join(to, "AGENTS.md.lucid-repoint-999999"))).toBe(false);
  });
  test("a journal of an engine that still runs is left alone", async () => {
    const r = tmp();
    const to = join(r, "new");
    mkdirSync(stageFor(to));
    writeFileSync(join(stageFor(to), STAGE_MARK), "c1");
    const m = memDeps();
    m.deps.alive = () => true;
    m.deps.journal.write({ v: 1, from: join(r, "app"), to, mode: "copy", rewrite: false, phase: "copying", stage: stageFor(to), id: "c1", pid: 999999, at: Date.now() });
    expect((await recoverFolderChange(m.deps))?.done).toContain("left that change alone");
    expect(existsSync(stageFor(to))).toBe(true);
  });
});

describe("changes", () => {
  test("a change waits while an earlier change's journal is there", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    const m = memDeps();
    const j: FolderJournal = { v: 1, from: join(r, "x"), to: join(r, "y"), mode: "move", rewrite: false, phase: "commit", how: "rename", at: 1 };
    m.deps.journal.write(j);
    const res = await new FolderChanges().run({ from, to: join(r, "copy"), mode: "copy", rewrite: false }, m.deps);
    expect(res.ok).toBe(false);
    expect(m.writes.at(-1)).toEqual(j);
  });
  test.skipIf(WIN)("Main's folder saved as a link to the folder itself follows a move by rename", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    symlinkSync(from, join(r, "cur"), "dir");
    const m = memDeps();
    m.state.settings = { workspace: join(r, "cur") };
    const res = await new FolderChanges().run({ from, to: join(r, "moved"), mode: "move", rewrite: false }, m.deps);
    if (!res.ok) throw new Error(res.error);
    expect(m.state.settings.workspace).toBe(join(r, "moved"));
    expect(res.data.mainMoved).toBe(true);
  });
  test("a mount point below the folder is found in the mount table", () => {
    const table = "22 1 0:21 / / rw - ext4 /dev/a rw\n40 22 0:21 /data /srv/app/mnt\\040x rw - ext4 /dev/a rw\n41 22 0:30 / /srv/other rw - tmpfs t rw\n";
    expect(mountBelow("/srv/app", table)).toBe("/srv/app/mnt x");
    expect(mountBelow("/srv/ap", table)).toBeNull();
  });
  test("a temp folder that is a protected folder's top opens nothing", () => {
    expect(unsafeFolder("/etc/x", ["/home/me", "/etc"], "/home/me", "/etc", "/home/me/.omp/lucid-workspaces")).not.toBeNull();
  });
  test.skipIf(WIN)("a file newer than the copy is said to be only in the old folder", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    const { deps } = memDeps({ rename: exdev, onSave: () => { writeFileSync(join(from, "AGENTS.md"), "newer text"); } });
    const res = await new FolderChanges().run({ from, to: join(r, "vol", "app"), mode: "move", rewrite: false }, deps);
    if (!res.ok) throw new Error(res.error);
    expect(res.data.leftover).toContain(`only in ${from}`);
  });
  test("on Windows every file is flushed as it is copied, so the tree flush has nothing left", async () => {
    const seen: string[] = [];
    await syncTree("/c", [{ rel: "f", kind: "file", size: 1, atimeMs: 0, mtimeMs: 0 }], async (p) => { seen.push(p); }, "win32");
    expect(seen).toEqual([]);
  });
});

describe("a move stopped before its copy was journaled", () => {
  test("names a stage folder that is there", async () => {
    const r = tmp();
    const from = agentAt(r, "app"), to = join(r, "new");
    mkdirSync(stageFor(to));
    const m = memDeps();
    m.deps.journal.write({ v: 1, from, to, mode: "move", rewrite: false, phase: "renaming", at: 1 });
    expect((await recoverFolderChange(m.deps))?.done).toContain(stageFor(to));
    expect(existsSync(stageFor(to))).toBe(true);
  });
});

describe("an unfinished change whose new folder is gone", () => {
  test("Point at on that Agent settles it, and later changes run", async () => {
    const r = tmp();
    const from = agentAt(r, "app"), elsewhere = agentAt(r, "found");
    const m = memDeps();
    m.deps.journal.write({ v: 1, from, to: join(r, "gone"), mode: "move", rewrite: false, phase: "commit", how: "copy", at: 1 });
    const refused = await new FolderChanges().run({ from: elsewhere, to: join(r, "c"), mode: "copy", rewrite: false }, m.deps);
    expect(refused.ok).toBe(false);
    if (!refused.ok) expect(refused.error).toContain("Point at");
    const pointed = await new FolderChanges().run({ from, to: elsewhere, mode: "point", rewrite: false }, m.deps);
    expect(pointed.ok).toBe(true);
    const later = await new FolderChanges().run({ from: elsewhere, to: join(r, "c"), mode: "copy", rewrite: false }, m.deps);
    expect(later.ok).toBe(true);
  });
});

describe("the new folder is looked at before the old one goes", () => {
  test.skipIf(WIN)("a file missing at the new place stops the delete, keeps the old folder and says the new one is not whole", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    writeFileSync(join(from, "data.txt"), "only copy");
    const to = join(r, "vol", "app");
    const { deps } = memDeps({ rename: exdev, onSave: () => { rmSync(join(to, "data.txt")); } });
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: false }, deps);
    if (!res.ok) throw new Error(res.error);
    expect(readFileSync(join(from, "data.txt"), "utf8")).toBe("only copy");
    expect(res.data.leftover).toContain("not whole");
    expect(res.data.removedOld).toBe(false);
  });
});

describe("recovery", () => {
  test("a move stopped while renaming, with both folders there, names both", async () => {
    const r = tmp();
    const from = join(r, "app"), to = agentAt(r, "new");
    mkdirSync(join(from, ".vscode"), { recursive: true });
    const m = memDeps();
    m.deps.journal.write({ v: 1, from, to, mode: "move", rewrite: false, phase: "renaming", at: 1 });
    const done = (await recoverFolderChange(m.deps))?.done ?? "";
    expect(done).toContain(from);
    expect(done).toContain(to);
  });
  test("the journal says committed as soon as the state is saved", async () => {
    const r = tmp();
    const from = join(r, "app"), to = agentAt(r, "moved");
    const m = memDeps();
    m.deps.journal.write({ v: 1, from, to, mode: "move", rewrite: false, phase: "commit", how: "rename", at: 1 });
    await recoverFolderChange(m.deps);
    expect(m.writes.map((j) => j?.phase ?? "clear")).toEqual(["commit", "commit", "committed", "clear"]);
  });
});

describe("a repository that names its work folder by a full path", () => {
  test("is not copied, and the folder is named", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    mkdirSync(join(from, "sub", ".git"), { recursive: true });
    writeFileSync(join(from, "sub", ".git", "config"), `[core]\n\tbare = false\n\tworktree = ${join(from, "sub")}\n`);
    const res = await new FolderChanges().run({ from, to: join(r, "copy"), mode: "copy", rewrite: false }, memDeps().deps);
    expect(res.ok).toBe(false);
    if (!res.ok) expect(res.error).toContain(realpathSync.native(join(from, "sub")));
    expect(existsSync(join(r, "copy"))).toBe(false);
  });
});

describe("the owner of a journal", () => {
  test("a pid that now belongs to a process started at another time is not the owner", async () => {
    const r = tmp();
    const from = agentAt(r, "app"), to = agentAt(r, "moved");
    const m = memDeps();
    m.deps.journal.write({ v: 1, from, to, mode: "move", rewrite: false, phase: "committed", how: "copy", pid: process.ppid, pidStartedAt: 1, at: Date.now() });
    const res = await recoverFolderChange(m.deps);
    expect(res?.done).toContain("LUCID now uses the new folder");
  });
  test("when it cannot be told, nothing changes and the user is told what to do", async () => {
    const r = tmp();
    const from = agentAt(r, "app"), to = agentAt(r, "moved");
    const m = memDeps();
    m.deps.alive = () => null;
    const j: FolderJournal = { v: 1, from, to, mode: "move", rewrite: false, phase: "commit", how: "copy", pid: 999999, pidStartedAt: 5, at: Date.now() };
    m.deps.journal.write(j);
    const res = await recoverFolderChange(m.deps);
    expect(res?.done).toContain("Close other LUCID windows");
    expect(m.writes.at(-1)).toEqual(j);
  });
  test("a journal without a start time: the pid alone counts", async () => {
    const r = tmp();
    const m = memDeps();
    m.deps.journal.write({ v: 1, from: join(r, "a"), to: agentAt(r, "b"), mode: "move", rewrite: false, phase: "commit", how: "copy", pid: process.ppid, at: Date.now() });
    expect((await recoverFolderChange(m.deps))?.done).toContain("left that change alone");
  });
});

describe.skipIf(WIN)("a live engine is recognised by its pid and start time", () => {
  test("a running process with the recorded start time owns its journal", async () => {
    const child = Bun.spawn(["sleep", "30"]);
    try {
      await Bun.sleep(200);
      const row = (await listProcesses(process.platform, child.pid)).find((x) => x.pid === child.pid);
      expect(row?.startedAt).toBeNumber();
      const r = tmp();
      const m = memDeps();
      m.deps.journal.write({ v: 1, from: join(r, "a"), to: agentAt(r, "b"), mode: "move", rewrite: false, phase: "commit", how: "copy", pid: child.pid, pidStartedAt: row!.startedAt!, at: Date.now() });
      expect((await recoverFolderChange(m.deps))?.done).toContain("left that change alone");
    } finally { child.kill(); }
  });
  test("a move by copy whose copy cannot be flushed keeps the old folder and does not ask to delete it", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    const to = join(r, "vol", "app");
    const { deps } = memDeps({ rename: exdev, onSave: () => { rmSync(join(to, "AGENTS.md")); } });
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: false }, deps);
    if (!res.ok) throw new Error(res.error);
    expect(res.data.leftover).toContain("Keep the old folder");
    expect(res.data.leftover).not.toContain("delete it yourself");
  });
});

describe("a journal LUCID cannot read", () => {
  /** Deps whose journal file holds text of another version: read() gives null, but the file is there. */
  const strange = (r: string) => {
    const file = join(r, "folder-change.json");
    writeFileSync(file, JSON.stringify({ v: 2, phase: "landing", from: "/a", to: "/b" }));
    const m = memDeps();
    m.deps.journal = { read: () => readFolderJournal(file), write: (j) => writeFolderJournal(j, file), unread: () => unreadJournal(file), setAside: () => setJournalAside(file) };
    return { m, file };
  };
  test("is named at start and kept", async () => {
    const r = tmp();
    const { m, file } = strange(r);
    const res = await recoverFolderChange(m.deps);
    expect(res?.done).toContain("written by another version of LUCID");
    expect(res?.done).toContain(file);
    expect(readFileSync(file, "utf8")).toContain('"v":2');
  });
  test("refuses a copy or a move with that text, and is not overwritten", async () => {
    const r = tmp();
    const { m, file } = strange(r);
    const from = agentAt(r, "app");
    const res = await new FolderChanges().run({ from, to: join(r, "copy"), mode: "copy", rewrite: false }, m.deps);
    expect(res.ok).toBe(false);
    if (!res.ok) expect(res.error).toContain("written by another version of LUCID");
    expect(readFileSync(file, "utf8")).toContain('"v":2');
    expect(existsSync(join(r, "copy"))).toBe(false);
  });
  test("Point at is the way out: it runs and keeps the record beside the journal", async () => {
    const r = tmp();
    const { m, file } = strange(r);
    const from = join(r, "gone"), found = agentAt(r, "found");
    const res = await new FolderChanges().run({ from, to: found, mode: "point", rewrite: false }, m.deps);
    expect(res.ok).toBe(true);
    expect(existsSync(file)).toBe(false);
    expect(readdirSync(r).some((n) => n.startsWith("folder-change.json.unread-"))).toBe(true);
  });
});

describe("an unfinished change and Point at", () => {
  test("Point at the folder the Agent uses settles the record", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    const m = memDeps();
    m.deps.journal.write({ v: 1, from, to: join(r, "gone"), mode: "copy", rewrite: false, phase: "committed", how: "copy", at: 1 });
    const res = await new FolderChanges().run({ from, to: from, mode: "point", rewrite: false }, m.deps);
    expect(res.ok).toBe(true);
    expect(m.writes.at(-1)).toBeNull();
  });
  test("a Point at that is refused leaves the record", async () => {
    const r = tmp();
    const from = agentAt(r, "app"), other = agentAt(r, "other");
    const m = memDeps();
    m.deps.main = { ...m.deps.main, folder: () => from, busy: () => "a turn is running" };
    const j: FolderJournal = { v: 1, from, to: join(r, "gone"), mode: "copy", rewrite: false, phase: "committed", how: "copy", at: 1 };
    m.deps.journal.write(j);
    const res = await new FolderChanges().run({ from, to: other, mode: "point", rewrite: false }, m.deps);
    expect(res.ok).toBe(false);
    expect(m.writes.at(-1)).toEqual(j);
  });
  test("a change another LUCID still runs is not settled from here", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    const m = memDeps();
    m.deps.alive = () => true;
    const j: FolderJournal = { v: 1, from, to: join(r, "new"), mode: "move", rewrite: false, phase: "copying", pid: 999999, at: Date.now() };
    m.deps.journal.write(j);
    const res = await new FolderChanges().run({ from, to: from, mode: "point", rewrite: false }, m.deps);
    expect(res.ok).toBe(false);
    expect(m.writes.at(-1)).toEqual(j);
  });
});

describe("recovery and the copy's worktree records", () => {
  test("a worktree the user made in the copy keeps its record", async () => {
    const r = tmp();
    const from = agentAt(r, "app"), to = agentAt(r, "copy"), mine = join(r, "mine");
    mkdirSync(join(to, ".git", "worktrees", "orig"), { recursive: true });
    writeFileSync(join(to, ".git", "worktrees", "orig", "gitdir"), `${join(r, "orig-wt", ".git")}\n`);
    mkdirSync(join(r, "orig-wt"));
    writeFileSync(join(r, "orig-wt", ".git"), `gitdir: ${join(from, ".git", "worktrees", "orig")}\n`);
    mkdirSync(join(to, ".git", "worktrees", "mine"), { recursive: true });
    mkdirSync(mine);
    writeFileSync(join(to, ".git", "worktrees", "mine", "gitdir"), `${join(mine, ".git")}\n`);
    writeFileSync(join(mine, ".git"), `gitdir: ${join(to, ".git", "worktrees", "mine")}\n`);
    const m = memDeps();
    m.deps.journal.write({ v: 1, from, to, mode: "copy", rewrite: false, phase: "commit", how: "copy", at: 1 });
    await recoverFolderChange(m.deps);
    expect(existsSync(join(to, ".git", "worktrees", "mine"))).toBe(true);
    expect(existsSync(join(to, ".git", "worktrees", "orig"))).toBe(false);
  });
});

describe.skipIf(!posixUser)("a file LUCID cannot read", () => {
  test("is reported with its reason, not as changed", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    writeFileSync(join(from, "locked.txt"), "x");
    chmodSync(join(from, "locked.txt"), 0o000);
    try {
      const res = await new FolderChanges().run({ from, to: join(r, "copy"), mode: "copy", rewrite: false }, memDeps().deps);
      expect(res.ok).toBe(false);
      if (!res.ok) { expect(res.error).toContain("EACCES"); expect(res.error).not.toContain("changed while"); }
    } finally { chmodSync(join(from, "locked.txt"), 0o644); }
  });
});

describe("a move stopped while renaming with neither folder there", () => {
  test("keeps the journal and names both folders", async () => {
    const r = tmp();
    const m = memDeps();
    const j: FolderJournal = { v: 1, from: join(r, "a"), to: join(r, "b"), mode: "move", rewrite: false, phase: "renaming", at: 1 };
    m.deps.journal.write(j);
    const res = await recoverFolderChange(m.deps);
    expect(res?.done).toContain(join(r, "a"));
    expect(m.writes.at(-1)?.phase).toBe("renaming");
  });
});

describe("a journal from before this machine started", () => {
  test("has no running owner, even when its pid is taken", async () => {
    const r = tmp();
    const from = agentAt(r, "app"), to = agentAt(r, "moved");
    const m = memDeps();
    m.deps.alive = () => true;
    m.deps.journal.write({ v: 1, from, to, mode: "move", rewrite: false, phase: "committed", how: "copy", pid: 999999, at: Date.now() - (uptime() + 3600) * 1000 });
    expect((await recoverFolderChange(m.deps))?.done).toContain("LUCID now uses the new folder");
  });
});

describe("Point at when the owner cannot be told", () => {
  test("goes through and settles the record", async () => {
    const r = tmp();
    const from = agentAt(r, "app");
    const m = memDeps();
    m.deps.alive = () => null;
    m.deps.journal.write({ v: 1, from, to: join(r, "gone"), mode: "move", rewrite: false, phase: "commit", how: "copy", pid: 999999, pidStartedAt: 5, at: Date.now() });
    const res = await new FolderChanges().run({ from, to: from, mode: "point", rewrite: false }, m.deps);
    expect(res.ok).toBe(true);
    expect(m.writes.at(-1)).toBeNull();
  });
  test("a Point at the Agent's own folder that is gone does not settle the record", async () => {
    const r = tmp();
    const from = join(r, "gone-app");
    const m = memDeps();
    const j: FolderJournal = { v: 1, from, to: join(r, "lost"), mode: "move", rewrite: false, phase: "commit", how: "copy", at: Date.now() };
    m.deps.journal.write(j);
    const res = await new FolderChanges().run({ from, to: from, mode: "point", rewrite: false }, m.deps);
    expect(res.ok).toBe(false);
    expect(m.writes.at(-1)).toEqual(j);
  });
});

describe.skipIf(WIN)("a linked worktree inside the moved folder", () => {
  test("moves with it by copy: the old folder is not written to and goes, and the worktree works at the new place", async () => {
    const r = tmp();
    const from = join(r, "repo");
    mkdirSync(from);
    execFileSync("git", ["init", "-q", from]);
    writeFileSync(join(from, "a.txt"), "a");
    execFileSync("git", ["-C", from, "-c", "user.name=QA", "-c", "user.email=qa@example.com", "-c", "commit.gpgsign=false", "add", "-A"]);
    execFileSync("git", ["-C", from, "-c", "user.name=QA", "-c", "user.email=qa@example.com", "-c", "commit.gpgsign=false", "commit", "-qm", "init"]);
    execFileSync("git", ["-C", from, "worktree", "add", "-q", join(from, "wt")]);
    const to = join(r, "vol", "repo");
    const res = await new FolderChanges().run({ from, to, mode: "move", rewrite: false }, memDeps({ rename: exdev }).deps);
    if (!res.ok) throw new Error(res.error);
    expect(res.data.leftover).toBeUndefined();
    expect(existsSync(from)).toBe(false);
    expect(readFileSync(join(to, "wt", ".git"), "utf8").trim()).toBe(`gitdir: ${join(to, ".git", "worktrees", "wt")}`);
    expect(execFileSync("git", ["-C", join(to, "wt"), "status", "--porcelain"]).toString()).toBe("");
  });
});

describe("a journal with a start time", () => {
  test("is judged by its owner's start time, not by when the machine started", async () => {
    const r = tmp();
    const m = memDeps();
    m.deps.alive = () => true;
    m.deps.journal.write({ v: 1, from: join(r, "a"), to: agentAt(r, "b"), mode: "move", rewrite: false, phase: "commit", how: "copy", pid: 999999, pidStartedAt: 5, at: 1 });
    expect((await recoverFolderChange(m.deps))?.done).toContain("left that change alone");
  });
});

describe.skipIf(WIN)("a worktree record that names a place inside the moved folder", () => {
  const repoWithRecord = (r: string, recordGitFile: string) => {
    const from = join(r, "repo");
    mkdirSync(from);
    execFileSync("git", ["init", "-q", from]);
    mkdirSync(join(from, ".git", "worktrees", "x"), { recursive: true });
    writeFileSync(join(from, ".git", "worktrees", "x", "gitdir"), `${recordGitFile}\n`);
    return from;
  };
  test("through a link that leads outside, the outside .git is not written (same-volume move)", async () => {
    const r = tmp();
    const outside = join(r, "outside");
    mkdirSync(join(outside, "x"), { recursive: true });
    const from = repoWithRecord(r, join(r, "repo", "link", "x", ".git"));
    writeFileSync(join(outside, "x", ".git"), `gitdir: ${join(from, ".git", "worktrees", "x")}\n`);
    symlinkSync(outside, join(from, "link"), "dir");
    const res = await new FolderChanges().run({ from, to: join(r, "moved"), mode: "move", rewrite: false }, memDeps().deps);
    if (!res.ok) throw new Error(res.error);
    expect(readFileSync(join(outside, "x", ".git"), "utf8")).toBe(`gitdir: ${join(from, ".git", "worktrees", "x")}\n`);
  });
  test("a stale record never writes a submodule's .git (same-volume move)", async () => {
    const r = tmp();
    const from = repoWithRecord(r, join(r, "repo", "sub", ".git"));
    mkdirSync(join(from, "sub"));
    writeFileSync(join(from, "sub", ".git"), "gitdir: ../.git/modules/sub\n");
    const res = await new FolderChanges().run({ from, to: join(r, "moved"), mode: "move", rewrite: false }, memDeps().deps);
    if (!res.ok) throw new Error(res.error);
    expect(readFileSync(join(r, "moved", "sub", ".git"), "utf8")).toBe("gitdir: ../.git/modules/sub\n");
  });
});
