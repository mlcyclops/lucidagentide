// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/git_broker.test.ts - P-SANDBOX.17 (ADR-0399): the host git broker's policy. Host git runs with the
// user's full reach, so each test here is a way the contained agent could turn it into a confused deputy.

import { describe, expect, test } from "bun:test";
import { bashLine, brokerEnv, brokerScope, findRepo, forcedConfig, isEngineWorktree, planGitCall, pushUpstreamCalls, refusedConfigKey, refusedGitCall, runBrokeredGit, worktreeRecord } from "./git_broker.ts";
import { gitSweeps } from "./git_sweep.ts";

const WS = "C:\\Users\\U\\ws";
const plan = (argv: string[], cwd = WS) => planGitCall(argv, cwd, WS);
const refused = (argv: string[], cwd = WS) => { const r = plan(argv, cwd); return r.ok ? null : r.reason; };

describe("subcommands", () => {
  test("only built-in allowlisted subcommands run: no aliases, external git-* commands or global options", () => {
    expect(plan(["status"]).ok).toBe(true);
    expect(refused(["st"])).toContain("not one of the git subcommands");
    expect(refused(["lfs", "install"])).toContain("not one of the git subcommands");
    expect(refused(["submodule", "update"])).toContain("not one of the git subcommands");
    expect(refused(["-c", "core.fsmonitor=calc", "status"])).toContain("global options");
    expect(refused(["-C", "C:\\other", "status"])).toContain("global options");
    expect(plan(["--version"]).ok).toBe(true);
  });
});

describe("options that make git run a program", () => {
  test.each([
    [["rebase", "-x", "calc", "main"]], [["rebase", "-ix", "calc", "main"]], [["rebase", "--exec=calc", "main"]],
    [["grep", "-Ocalc", "x"]], [["grep", "--open-files-in-pager=calc", "x"]],
    [["clone", "-c", "core.fsmonitor=calc", "https://h/r"]], [["clone", "--config=core.fsmonitor=calc", "https://h/r"]],
    [["clone", "-u", "calc", "https://h/r"]], [["fetch", "--upload-pack=calc", "origin"]], [["push", "--receive-pack=calc", "origin"]],
    [["clone", "--template=t", "https://h/r"]], [["pull", "--recurse-submodules"]],
  ])("%j is refused", (argv) => {
    expect(refused(argv)).not.toBeNull();
  });
  test("the same letters stay usable where they are harmless", () => {
    expect(plan(["commit", "-am", "x"]).ok).toBe(true);
    expect(plan(["log", "-x"]).ok).toBe(true); // not rebase
    expect(plan(["push", "-u", "origin", "main"]).ok).toBe(true);
  });
});

describe("paths stay inside the workspace", () => {
  test.each([
    [["diff", "--no-index", "C:\\Users\\U\\.ssh\\id_rsa", "a.txt"]],
    [["commit", "-F", "..\\..\\secret.txt"]],
    [["log", "--output=C:\\Users\\U\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs\\Startup\\x.bat"]],
    [["format-patch", "-o", "..\\out", "HEAD~1"]],
    [["apply", "\\\\server\\share\\p.patch"]],
    [["diff", "--no-index", "D:secret", "a"]],
    [["clone", "https://h/r", "C:\\elsewhere"]],
  ])("%j is refused", (argv) => {
    expect(refused(argv)).toContain("outside the workspace");
  });
  test("paths, refs, URLs and messages inside the workspace pass", () => {
    expect(plan(["add", "src\\a.ts", "docs/b.md"]).ok).toBe(true);
    expect(plan(["diff", "origin/main..HEAD", "--", "src"]).ok).toBe(true);
    expect(plan(["show", "HEAD:../x"], `${WS}\\src`).ok).toBe(true); // an object path, still inside
    expect(plan(["commit", "-m", "move C:\\temp handling"]).ok).toBe(true);
    expect(plan(["clone", "https://github.com/o/r.git", "vendor\\r"]).ok).toBe(true);
    expect(refused(["add", ".."], `${WS}\\sub`)).toBeNull();
    expect(refused(["add", ".."])).toContain("outside the workspace");
  });
});

describe("P-SANDBOX.21 (ADR-0826 amendment 2): a held lane's git is confined to its own folder", () => {
  const LANE = "D:\\lanes\\lane-1"; // outside the main workspace WS
  const folders: Record<string, string> = { "lane-1": LANE, "lane-2": `${WS}\\sub` };
  const laneFolder = (id: string) => { const folder = folders[id]; return folder ? { folder, worktree: null } : null; };
  // The plan as dev.ts runs it: the scope picks the workspace, then the broker plans inside it.
  const laneCall = (laneId: string | null, argv: string[], cwd: string, target = laneId ?? "master") => {
    const scope = brokerScope({ laneId, target, cwd }, laneFolder, WS);
    if (!scope.ok) return scope.reason;
    const r = planGitCall(argv, cwd, scope.workspace);
    return r.ok ? null : r.reason;
  };

  test("(a) a lane outside the main workspace runs git in its own folder", () => {
    expect(brokerScope({ laneId: "lane-1", target: "lane-1", cwd: `${LANE}\\pkg` }, laneFolder, WS)).toEqual({ ok: true, workspace: LANE, worktree: null });
    expect(laneCall("lane-1", ["status"], LANE)).toBeNull();
    expect(laneCall("lane-1", ["add", "src\\a.ts"], `${LANE}\\pkg`)).toBeNull();
    // Confined to the main workspace (the behavior this replaces), the same call was refused.
    expect(refused(["add", `${LANE}\\pkg\\src\\a.ts`])).toContain("outside the workspace");
  });

  test("(b) a lane that sends a cwd inside the main workspace, outside its folder, is refused", () => {
    expect(laneCall("lane-1", ["reset", "--hard"], `${WS}\\repo`)).toBe(`the working directory ${WS}\\repo is outside this agent's folder ${LANE}`);
    expect(laneCall("lane-1", ["status"], WS)).toContain("outside this agent's folder");
    expect(laneCall("lane-1", ["status"], `${LANE}\\..\\..\\Users\\U\\ws`)).toContain("outside this agent's folder");
    // A path argument out of its folder into the main workspace is refused too.
    expect(laneCall("lane-1", ["add", `${WS}\\repo\\x.ts`], LANE)).toContain("outside the workspace");
    // A lane whose folder is inside the main workspace still cannot reach the rest of it.
    expect(laneCall("lane-2", ["clean", "-fd"], WS)).toContain("outside this agent's folder");
  });

  test("a lane this engine does not run gets no folder; the main session keeps the main workspace", () => {
    expect(laneCall("lane-9", ["status"], LANE)).toContain('agent "lane-9" is not running in this engine');
    expect(brokerScope({ laneId: null, target: "master", cwd: `${WS}\\repo` }, laneFolder, WS)).toEqual({ ok: true, workspace: WS, worktree: null });
    expect(refusedGitCall(["push"], "why")).toEqual({ code: 128, stdout: new Uint8Array(), stderr: "lucid-git: refused: why\n", refused: "why", sub: "push" });
  });

  // Amendment 3: a lane that came by the engine's agent token (it skipped its channel) would have been scoped to the
  // main workspace. A call that names a lane this engine runs, without that lane's channel, runs nowhere.
  test("a call with the agent token that names a running lane is refused, never run in the main workspace", () => {
    expect(laneCall(null, ["reset", "--hard"], `${WS}\\repo`, "lane-2")).toBe('agent "lane-2" runs git over its own channel to LUCID; this call came without it, and LUCID does not run it in the main workspace');
    expect(laneCall(null, ["status"], LANE, "lane-1")).toContain("runs git over its own channel");
    // The main session (and a shim that names nobody) keeps the main workspace.
    expect(laneCall(null, ["status"], `${WS}\\repo`, "master")).toBeNull();
    expect(laneCall(null, ["status"], `${WS}\\repo`, "unknown")).toBeNull();
  });
});

describe("P-SANDBOX.21 (ADR-0826 amendment 3): a lane's git in the worktree the engine created for it", () => {
  const REPO = "C:\\Users\\U\\repo";
  const TOP = "C:\\Users\\U\\repo.lucid-worktrees\\fix-a1b2c3";
  const wt = worktreeRecord(REPO, TOP);
  const real: Record<string, "dir" | "file" | "reparse"> = {
    [`${TOP}\\.git`]: "file", [`${REPO}\\.git`]: "dir", [`${REPO}\\.git\\worktrees`]: "dir", [`${REPO}\\.git\\worktrees\\fix-a1b2c3`]: "dir",
  };
  // What `git worktree add` writes, with forward slashes.
  const io = (gitfile: string, kinds = real) => ({ kind: (p: string) => kinds[p] ?? null, read: (p: string) => (p === `${TOP}\\.git` ? gitfile : null) });
  const made = "gitdir: C:/Users/U/repo/.git/worktrees/fix-a1b2c3\n";

  test("the recorded worktree's gitfile is accepted, and git runs on the recorded directories", () => {
    expect(wt).toEqual({ top: TOP, gitDir: `${REPO}\\.git\\worktrees\\fix-a1b2c3`, commonDir: `${REPO}\\.git` });
    expect(findRepo(`${TOP}\\src`, TOP, io(made), wt)).toEqual({ top: TOP, gitDir: wt.gitDir, commonDir: wt.commonDir });
    // The lane's folder can be a subfolder the user picked inside the repo: the worktree's top is above it.
    expect(findRepo(`${TOP}\\pkg\\a`, `${TOP}\\pkg`, io(made), wt)).toEqual({ top: TOP, gitDir: wt.gitDir, commonDir: wt.commonDir });
    const env = brokerEnv({}, { gitDir: wt.gitDir, commonDir: wt.commonDir, workTree: TOP, proxyUrl: null });
    expect([env.GIT_DIR, env.GIT_COMMON_DIR, env.GIT_WORK_TREE]).toEqual([wt.gitDir, wt.commonDir, TOP]);
  });

  test("a gitfile the lane rewrote to point anywhere else is refused, and never followed", () => {
    for (const forged of ["gitdir: C:/Users/U/secret/.git\n", "gitdir: C:/Users/U/repo/.git\n", "gitdir: ../../repo/.git/worktrees/other\n"]) {
      const r = findRepo(TOP, TOP, io(forged), wt);
      expect(r).toEqual({ refuse: expect.stringContaining(`not to ${wt.gitDir}, the git directory of the worktree LUCID created for this agent; LUCID never follows a gitfile anywhere else`) });
    }
    expect(findRepo(TOP, TOP, io("ref: nothing"), wt)).toEqual({ refuse: `${TOP}\\.git does not name a git directory` });
  });

  test("a gitfile anywhere but the recorded worktree, or with no record, is refused by name; so is a linked repository folder", () => {
    const other = "C:\\Users\\U\\repo.lucid-worktrees\\other-d4e5f6";
    expect(findRepo(other, other, { kind: (p) => (p === `${other}\\.git` ? "file" : null), read: () => made }, wt)).toEqual({ refuse: expect.stringContaining(`${other} is not the worktree LUCID created for this agent`) });
    expect(findRepo(TOP, TOP, io(made))).toEqual({ refuse: expect.stringContaining("is a gitfile (a linked worktree or a submodule)") });
    expect(findRepo(TOP, TOP, io(made, { ...real, [`${REPO}\\.git\\worktrees`]: "reparse" }), wt)).toEqual({ refuse: `${REPO}\\.git\\worktrees is a link; LUCID runs git on this worktree only through real directories` });
    const pruned = Object.fromEntries(Object.entries(real).filter(([p]) => p !== wt.gitDir));
    expect(findRepo(TOP, TOP, io(made, pruned), wt)).toEqual({ refuse: `${wt.gitDir} is missing, so the worktree LUCID created for this agent is no longer registered in its repository` });
  });

  test("a held lane's record from disk counts only when it is one the engine makes", () => {
    expect(isEngineWorktree(wt)).toBe(true);
    expect(isEngineWorktree({ ...wt, gitDir: "C:\\Users\\U\\secret\\.git" })).toBe(false);
    expect(isEngineWorktree({ ...wt, commonDir: "C:\\Users\\U\\secret" })).toBe(false);
    expect(isEngineWorktree(null)).toBe(false);
  });
});

describe("what holds the repo config", () => {
  test("config writers that execute nothing run unheld; everything else is held", () => {
    const held = (argv: string[]) => { const r = plan(argv); if (!r.ok) throw new Error(r.reason); return r.plan.held; };
    expect(held(["status"])).toBe(true);
    expect(held(["push", "origin"])).toBe(true);
    expect(held(["config", "user.email", "a@b"])).toBe(false);
    expect(held(["branch", "-d", "old"])).toBe(false);
    expect(held(["remote", "add", "origin", "https://h/r"])).toBe(false);
    expect(held(["remote", "show", "origin"])).toBe(true);
    expect(refused(["remote", "add", "-f", "o", "https://h/r"])).toContain("remote add -f");
    expect(refused(["config", "--global", "user.name", "x"])).toContain("--global");
    expect(refused(["config", "--file=C:\\x", "a.b", "c"])).not.toBeNull();
  });
});

describe("the line the checkout gate reads for a brokered call", () => {
  test("every argument stays the one word it was", () => {
    const kinds = (...args: string[]) => gitSweeps(bashLine(["git", ...args])).map((s) => s.kind);
    expect(kinds("commit", "-m", "#12", "-a")).toEqual(["commit-all"]);
    expect(kinds("commit", "-m", "it's", "-a")).toEqual(["commit-all"]);
    expect(kinds("commit", "-m", "a;b>c", "-a")).toEqual(["commit-all"]);
    expect(kinds("commit", "-m", "<<E", "-a")).toEqual(["commit-all"]);
    expect(gitSweeps(bashLine(["git", "add", "-u", "src\\a b.ts", "c>d"]))[0]!.paths).toEqual(["src\\a b.ts", "c>d"]);
  });

  test("is the line a brokered call hands the gate", async () => {
    // The broker runs on Windows only; the gate is asked before anything Windows-only happens.
    const platform = Object.getOwnPropertyDescriptor(process, "platform")!;
    Object.defineProperty(process, "platform", { ...platform, value: "win32" });
    const lines: string[] = [];
    try {
      const r = await runBrokeredGit({ args: ["commit", "-m", "it's", "-a"], cwd: WS }, { workspace: WS, gitExe: null, proxyUrl: null, sweepGate: async (line) => { lines.push(line); return "stop here"; } });
      expect(r.stderr).toContain("stop here");
    } finally { Object.defineProperty(process, "platform", platform); }
    expect(lines).toEqual([bashLine(["git", "commit", "-m", "it's", "-a"])]);
  });
});

describe("tracking is set after the held window", () => {
  test("push -u is stripped and needs its remote named", () => {
    const r = plan(["push", "-u", "origin", "feature"]);
    expect(r.ok && r.plan.args).toEqual(["origin", "feature"]);
    expect(r.ok && r.plan.pushUpstream).toEqual({ remote: "origin", refs: ["feature"] });
    expect(refused(["push", "-u"])).toContain("remote named");
    expect(refused(["push", "-fu", "origin"])).toContain("on its own");
  });
  test("pushUpstreamCalls maps HEAD, src:dst, forced and full refs to the local branch", () => {
    expect(pushUpstreamCalls({ remote: "origin", refs: [] }, "feat")).toEqual([["branch", "--set-upstream-to=origin/feat", "feat"]]);
    expect(pushUpstreamCalls({ remote: "origin", refs: ["HEAD", "+a:b", "refs/heads/c", ":gone"] }, "feat")).toEqual([
      ["branch", "--set-upstream-to=origin/feat", "feat"], ["branch", "--set-upstream-to=origin/b", "a"], ["branch", "--set-upstream-to=origin/c", "c"],
    ]);
  });
  test("checkout/switch: create, --track and a bare name are recognized; --track is rewritten to a create", () => {
    const t = (argv: string[]) => { const r = plan(argv); if (!r.ok) throw new Error(r.reason); return { args: r.plan.args, track: r.plan.track }; };
    expect(t(["checkout", "-b", "x", "origin/x"]).track).toMatchObject({ branch: "x", start: "origin/x", explicit: false });
    expect(t(["checkout", "--track", "origin/foo"])).toMatchObject({ args: ["-b", "foo", "origin/foo"], track: { branch: "foo", explicit: true } });
    expect(t(["switch", "feature"]).track).toMatchObject({ guess: "feature", branch: null });
    expect(t(["switch", "-c", "y", "--no-track", "origin/y"]).track).toMatchObject({ none: true });
  });
});

describe("repo config allowlist", () => {
  test("a freshly cloned repo's config is allowed", () => {
    expect(refusedConfigKey(["core.repositoryformatversion", "core.filemode", "core.bare", "core.logallrefupdates", "core.symlinks", "core.ignorecase",
      "remote.origin.url", "remote.origin.fetch", "branch.master.remote", "branch.master.merge", "remote.my.fork.url"])).toBeNull();
  });
  test.each(["core.fsmonitor", "core.hooksPath", "core.pager", "core.editor", "core.sshCommand", "credential.helper", "credential.https://h.helper",
    "filter.lfs.clean", "diff.x.textconv", "diff.external", "merge.x.driver", "include.path", "includeIf.gitdir:x.path", "alias.st",
    "remote.origin.uploadpack", "core.worktree", "extensions.worktreeconfig", "lfs.customtransfer.x.path", "submodule.x.update", "http.proxy"])(
    "%s is refused", (key) => { expect(refusedConfigKey(["core.bare", key])).toBe(key); });
});

describe("forced overrides and environment", () => {
  test("every call turns hooks and fsmonitor off, allows only https, and never recurses into submodules", () => {
    const c = forcedConfig({ hooksDir: "C:\\t\\nohooks", proxyUrl: null }).join(" ");
    for (const want of ["core.hooksPath=C:\\t\\nohooks", "core.fsmonitor=false", "protocol.allow=never", "protocol.https.allow=always", "submodule.recurse=false", "gc.autoDetach=false"]) expect(c).toContain(want);
    expect(forcedConfig({ hooksDir: "h", proxyUrl: "http://127.0.0.1:9" }).join(" ")).toContain("http.proxy=http://127.0.0.1:9");
  });
  test("the engine's GIT_* and proxy variables never reach host git; editors are no-ops", () => {
    const env = brokerEnv({ Path: "C:\\x", GIT_DIR: "C:\\evil", git_config_parameters: "'core.fsmonitor=calc'", HTTPS_PROXY: "http://evil", NO_PROXY: "*" }, { gitDir: `${WS}\\.git`, workTree: WS, proxyUrl: null });
    expect(env.GIT_DIR).toBe(`${WS}\\.git`);
    expect(env.GIT_COMMON_DIR).toBe(`${WS}\\.git`);
    expect(Object.keys(env).some((k) => /config_parameters|https_proxy|no_proxy/i.test(k))).toBe(false);
    expect(env.GIT_EDITOR).toBe(":");
    expect(env.Path).toBe("C:\\x");
  });
});

describe("findRepo", () => {
  const kinds = (m: Record<string, "dir" | "file" | "reparse">) => ({ kind: (p: string) => m[p] ?? null });
  test("walks up to the repo, but never above the workspace", () => {
    expect(findRepo(`${WS}\\src\\a`, WS, kinds({ [`${WS}\\.git`]: "dir" }))).toEqual({ top: WS, gitDir: `${WS}\\.git`, commonDir: `${WS}\\.git` });
    expect(findRepo(`${WS}\\src`, WS, kinds({ "C:\\Users\\U\\.git": "dir" }))).toBeNull();
  });
  test("a gitfile, a linked .git, or a commondir redirect is refused", () => {
    expect(findRepo(WS, WS, kinds({ [`${WS}\\.git`]: "file" }))).toHaveProperty("refuse");
    expect(findRepo(WS, WS, kinds({ [`${WS}\\.git`]: "reparse" }))).toHaveProperty("refuse");
    expect(findRepo(WS, WS, kinds({ [`${WS}\\.git`]: "dir", [`${WS}\\.git\\commondir`]: "file" }))).toHaveProperty("refuse");
  });
});
