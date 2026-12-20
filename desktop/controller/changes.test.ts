// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/controller/changes.test.ts - P-REMOTECHG.1 (ADR-0799). The REAL controller routes and the REAL lane
// manager over the fake ACP agent (a real subprocess per lane), real git and a real worktree setup: one in-process
// spoke engine, driven as the spoke agent drives it with its controller token. What must hold:
//   - review answers the very LaneReviewResult the engine's own reader gives, in parts that join to the stated
//     size and sha256; another pairing's lane is the same 404; a stale snapshot is refused;
//   - a commit with no hook lands on the lane's review branch; a commit the repository's hooks would run parks as a
//     RemoteAsk and commits nothing until a decision: a deny commits nothing, an allow runs the hook, and the hook's
//     refusal becomes one Fix with AI turn on the lane;
//   - a lane without a review worktree is never staged or committed from here;
//   - worktree setup: a repository list this machine has not approved parks one ask, the first prompt waits for it,
//     an allow runs the commands and a deny runs none (the turn says so); an approved list runs without asking.

import { afterAll, afterEach, describe, expect, test } from "bun:test";
import { createHash, generateKeyPairSync } from "node:crypto";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { GateDecision } from "../../harness/security/gate.ts";
import { gitExe } from "../../harness/runs/sandbox_exec.ts";
import type { TelemetryEvent } from "../../harness/telemetry/events.ts";
import { FleetLaneManager } from "../fleet_lanes.ts";
import { realGitAiIo } from "../git_ai.ts";
import { readLaneReview } from "../lane_review.ts";
import type { SystemSnapshot } from "../system_profile.ts";
import { commandsHash, WorktreeSetupStore } from "../worktree_setup.ts";
import { ControllerChanges } from "./changes.ts";
import { ControllerLaneStore } from "./lane_store.ts";
import { handleController, type ControllerDeps } from "./routes.ts";
import { PairingStore, type Pairing } from "./store.ts";

const FAKE = join(import.meta.dir, "..", "..", "harness", "mcp", "testing", "fake_acp_agent.ts");
const TIMEOUT = 60_000;
const healthy: SystemSnapshot = { cpuModel: "t", cores: 8, speedMHz: 4000, cpuBusyPct: 10, memTotalMB: 16_000, memFreeMB: 12_000 };
const CLEAN: GateDecision = { block: false, reason: "clean", trustLabel: "trusted", findings: [], failClosed: false };
const ROOT = generateKeyPairSync("ec", { namedCurve: "prime256v1" }).publicKey.export({ type: "spki", format: "der" }).toString("base64url");

const temps: string[] = [];
const temp = (tag: string) => { const d = mkdtempSync(join(tmpdir(), `lucid-rchg-${tag}-`)); temps.push(d); return d; };
// A machine-wide git config (a global core.hooksPath above all) must not change which hooks a test repository has.
const saved = { GIT_CEILING_DIRECTORIES: process.env.GIT_CEILING_DIRECTORIES, GIT_CONFIG_GLOBAL: process.env.GIT_CONFIG_GLOBAL, GIT_CONFIG_NOSYSTEM: process.env.GIT_CONFIG_NOSYSTEM };
process.env.GIT_CEILING_DIRECTORIES = realpathSync.native(tmpdir());
process.env.GIT_CONFIG_GLOBAL = join(temp("gitcfg"), "empty.gitconfig");
writeFileSync(process.env.GIT_CONFIG_GLOBAL, "");
process.env.GIT_CONFIG_NOSYSTEM = "1";
const fleets: FleetLaneManager[] = [];
afterEach(() => { for (const f of fleets.splice(0)) f.stopAll(); });
afterAll(() => {
  for (const [k, v] of Object.entries(saved)) { if (v === undefined) delete process.env[k]; else process.env[k] = v; }
  for (const d of temps) { try { rmSync(d, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 }); } catch { /* still held */ } }
});

function git(dir: string, ...args: string[]): { ok: boolean; out: string } {
  const p = Bun.spawnSync([gitExe(), "-c", "safe.directory=*", "-C", dir, ...args], { stdout: "pipe", stderr: "pipe" });
  return { ok: p.exitCode === 0, out: p.stdout.toString().trim() };
}

function newRepo(): string {
  const repo = join(temp("repo"), "repo");
  mkdirSync(join(repo, "src"), { recursive: true });
  writeFileSync(join(repo, "src", "a.ts"), "export const a = 1;\n");
  expect(git(repo, "init", "-q").ok).toBe(true);
  git(repo, "config", "user.name", "t");
  git(repo, "config", "user.email", "t@t.invalid");
  git(repo, "config", "commit.gpgsign", "false");
  git(repo, "add", "-A");
  expect(git(repo, "commit", "-q", "-m", "init").ok).toBe(true);
  return realpathSync.native(repo);
}

async function until(cond: () => boolean | Promise<boolean>, what: string): Promise<void> {
  for (let i = 0; i < 400; i++) { if (await cond()) return; await Bun.sleep(25); }
  throw new Error(`timed out waiting for ${what}`);
}

type Json = { ok?: boolean; error?: string; data?: Record<string, unknown> };

/** One spoke engine: its own data root, lane manager, routes and the review and commit help (changes.ts). */
function engine(dataDir: string, opts: { partBytes?: number; draft?: string } = {}) {
  const events: TelemetryEvent[] = [];
  const fleet = new FleetLaneManager({ argv: () => ({ cmd: "bun", args: [FAKE] }), masterModel: () => "m", sample: async () => healthy, env: () => ({ LUCID_INTERJECT_TARGET: "lane-rchg" }) });
  fleets.push(fleet);
  const store = new PairingStore(join(dataDir, "controller-pairings.json"));
  const setupStore = new WorktreeSetupStore(join(dataDir, "worktree-setup.json"));
  const changes = new ControllerChanges({
    git: realGitAiIo.git, hookExists: realGitAiIo.hookExists,
    complete: async () => opts.draft ?? "",
    scan: async (text) => ({ block: text.includes("BLOCK-ME"), reason: "planted" }),
    laneCwd: async (id) => (await fleet.status()).lanes.find((l) => l.id === id)?.cwd ?? null,
    parkAsk: (laneId, a) => fleet.parkEngineAsk(laneId, a),
    setup: { store: setupStore, env: () => ({}), scan: async () => ({ block: false, reason: "" }) },
    ...(opts.partBytes ? { partBytes: opts.partBytes } : {}),
  });
  const deps: ControllerDeps = { store, lanes: new ControllerLaneStore(join(dataDir, "controller-lanes.json")), fleet, scan: async () => CLEAN, sink: (e) => events.push(e), changes };
  const call = async (path: string, pairing: Pairing | null, body?: unknown, query = "") => {
    const req = new Request(`http://127.0.0.1/api/controller/${path}${query}`, body === undefined ? {} : { method: "POST", body: JSON.stringify(body) });
    const res = await handleController(req, `/api/controller/${path}`, pairing, deps);
    const text = await res.text();
    return { status: res.status, json: (res.headers.get("content-type")?.includes("json") ? JSON.parse(text) : {}) as Json };
  };
  const pair = async (workspace: string, name: string, remote = true) => {
    const p = await call("pair", null, { name, workspace, ...(remote ? { approverRoot: ROOT, approvalHours: "1", offTask: "off" } : {}) });
    expect(p.status).toBe(200);
    return (await store.verify(String(p.json.data!.token)))!;
  };
  const spawn = async (pairing: Pairing) => {
    const s = await call("spawn", pairing, { name: "remote" });
    expect(s.status).toBe(200);
    return s.json.data!.lane as { id: string; reviewBranch?: string };
  };
  const cwdOf = async (laneId: string) => (await fleet.status()).lanes.find((l) => l.id === laneId)!.cwd;
  const status = async (pairing: Pairing, laneId: string) => (await call("commit-status", pairing, undefined, `?laneId=${laneId}`)).json.data!;
  const rulings = () => events.filter((e) => e.event === "controller_ruling" && e.backend === "remote-changes").map((e) => e.ruling);
  return { fleet, store, deps, setupStore, call, pair, spawn, cwdOf, status, rulings };
}

/** Read a review the way the spoke agent does: part 0, then every part of that snapshot; join and check. */
async function readParts(e: ReturnType<typeof engine>, pairing: Pairing, laneId: string): Promise<{ parts: number; result: unknown }> {
  const first = await e.call("review", pairing, undefined, `?laneId=${laneId}`);
  expect(first.status).toBe(200);
  const d = first.json.data!;
  const chunks = [Buffer.from(String(d.chunk), "base64")];
  for (let p = 1; p < Number(d.parts); p++) {
    const r = await e.call("review", pairing, undefined, `?laneId=${laneId}&snapshot=${String(d.snapshot)}&part=${p}`);
    expect([p, r.status]).toEqual([p, 200]);
    expect(r.json.data!.sha256).toBe(d.sha256);
    chunks.push(Buffer.from(String(r.json.data!.chunk), "base64"));
  }
  const bytes = Buffer.concat(chunks);
  expect(bytes.length).toBe(Number(d.size));
  expect(createHash("sha256").update(bytes).digest("hex")).toBe(String(d.sha256));
  return { parts: Number(d.parts), result: JSON.parse(bytes.toString("utf8")) };
}

describe("ADR-0799: review on the spoke", () => {
  test("parts join to exactly what the engine's own reader gives; another pairing's lane is 404; a stale snapshot is refused", async () => {
    const repo = newRepo();
    const e = engine(temp("data"), { partBytes: 256 });
    const pairing = await e.pair(repo, "spoke");
    const lane = await e.spawn(pairing);
    const cwd = await e.cwdOf(lane.id);
    writeFileSync(join(cwd, "src", "a.ts"), "export const a = 2;\n");
    writeFileSync(join(cwd, "src", "b.ts"), `${Array.from({ length: 40 }, (_, i) => `export const b${i} = ${i};`).join("\n")}\n`);

    const { parts, result } = await readParts(e, pairing, lane.id);
    expect(parts).toBeGreaterThan(1);
    expect(result).toEqual(await readLaneReview(cwd));
    expect((result as { ok: boolean }).ok).toBe(true);

    const other = await e.pair(repo, "other");
    expect((await e.call("review", other, undefined, `?laneId=${lane.id}`)).status).toBe(404);
    expect((await e.call("review", pairing, undefined, `?laneId=${lane.id}&snapshot=${"0".repeat(32)}&part=1`)).status).toBe(409);
    expect((await e.call("review", pairing, undefined, `?laneId=${lane.id}&part=1`)).status).toBe(400);
    expect((await e.call("review", pairing, undefined, `?laneId=${lane.id}&cwd=/`)).status).toBe(400);
  }, TIMEOUT);
});

describe("ADR-0799: commit help on the spoke", () => {
  test("no hook commits at once on the review branch; a hook parks the commit until a decision; the hook's refusal becomes one fix turn", async () => {
    const repo = newRepo();
    const e = engine(temp("data"), { draft: "Add b" });
    const pairing = await e.pair(repo, "spoke");
    const lane = await e.spawn(pairing);
    const cwd = await e.cwdOf(lane.id);
    writeFileSync(join(cwd, "src", "b.ts"), "export const b = 1;\n");

    // #885: commit-status is a read: it lists what the commit would take (changed and new files) and stages nothing.
    writeFileSync(join(cwd, "src", "a.ts"), "export const a = 2;\n");
    writeFileSync(join(cwd, "notes.txt"), "new file\n");
    const listed = await e.status(pairing, lane.id);
    expect([...(listed.files as string[])].sort()).toEqual(["notes.txt", "src/a.ts", "src/b.ts"]);
    expect(git(cwd, "diff", "--cached", "--name-only").out).toBe("");
    rmSync(join(cwd, "notes.txt"));
    git(cwd, "checkout", "--", "src/a.ts");
    const s = await e.status(pairing, lane.id);
    expect(s.files).toEqual(["src/b.ts"]); // everything the agent changed, as the commit would stage it
    expect(git(cwd, "diff", "--cached", "--name-only").out).toBe("");
    expect(s.hooks).toEqual([]);
    expect((await e.call("commit-draft", pairing, { laneId: lane.id })).json.data).toMatchObject({ message: "Add b" });
    const done = await e.call("commit", pairing, { laneId: lane.id, message: "Add b" });
    expect(done.status).toBe(200);
    expect(git(repo, "log", "-1", "--format=%s", `remote/${lane.id}`).out).toBe("Add b");
    expect(git(repo, "status", "--porcelain").out).toBe(""); // the user's own checkout is untouched

    // The repository gains a pre-commit hook (shared by every worktree of the repository).
    const hook = join(repo, ".git", "hooks", "pre-commit");
    mkdirSync(join(repo, ".git", "hooks"), { recursive: true });
    writeFileSync(hook, "#!/bin/sh\necho lint failed: src/c.ts\nexit 1\n", { mode: 0o755 });
    writeFileSync(join(cwd, "src", "c.ts"), "export const c = 1;\n");
    const head = git(repo, "rev-parse", `remote/${lane.id}`).out;

    const parked = await e.call("commit", pairing, { laneId: lane.id, message: "Add c" });
    expect(parked.status).toBe(202);
    const ask = e.fleet.pendingAsk(lane.id)!;
    expect(ask.id).toBe(String(parked.json.data!.waiting));
    expect(ask.kind).toBe("execute");
    expect(JSON.parse(ask.input)).toMatchObject({ command: "git commit", hooks: ["pre-commit"], message: "Add c", files: ["src/c.ts"] });
    expect((await e.call("status", pairing, undefined, `?laneId=${lane.id}`)).json.data!.running).toBe(true);
    expect((await e.call("prompt", pairing, { laneId: lane.id, text: "more" })).status).toBe(409);
    expect((await e.call("commit", pairing, { laneId: lane.id, message: "again" })).status).toBe(409);

    // A deny commits nothing.
    expect(e.fleet.answerAsk(lane.id, ask.id, false).ok).toBe(true);
    await until(async () => (await e.status(pairing, lane.id)).commit !== undefined && ((await e.status(pairing, lane.id)).commit as { waiting: unknown }).waiting === null, "the denied commit to settle");
    expect(((await e.status(pairing, lane.id)).commit as { last: { refused: string } }).last.refused).toBe("not-approved");
    expect(git(repo, "rev-parse", `remote/${lane.id}`).out).toBe(head);

    // An allow runs the hook; its refusal commits nothing and is kept for Fix with AI.
    const again = await e.call("commit", pairing, { laneId: lane.id, message: "Add c" });
    expect(again.status).toBe(202);
    expect(e.fleet.answerAsk(lane.id, String(again.json.data!.waiting), true).ok).toBe(true);
    await until(async () => ((await e.status(pairing, lane.id)).commit as { waiting: unknown }).waiting === null, "the allowed commit to settle");
    const after = await e.status(pairing, lane.id);
    expect((after.commit as { last: { refused: string } }).last.refused).toBe("hook");
    expect((after.failure as { output: string }).output).toContain("lint failed: src/c.ts");
    expect(git(repo, "rev-parse", `remote/${lane.id}`).out).toBe(head);

    const fix = await e.call("commit-fix", pairing, { laneId: lane.id });
    expect(fix.status).toBe(200);
    await until(() => e.fleet.laneTranscript(lane.id).some((t) => t.role === "user" && t.text.includes("lint failed: src/c.ts")), "the repair turn");
    await until(() => e.fleet.laneRunning(lane.id) !== true, "the repair turn to end");
    expect((await e.call("commit-fix", pairing, { laneId: lane.id })).status).toBe(409); // sent once; nothing left to fix

    expect(e.rulings()).toEqual(["commit_draft", "commit", "commit_parked", "commit_parked", "commit", "commit_fix"]);
  }, TIMEOUT);

  test("a draft the scan blocks reaches no model; a lane without a review worktree is never staged or committed from here", async () => {
    const repo = newRepo();
    const e = engine(temp("data"), { draft: "x" });
    const pairing = await e.pair(repo, "spoke");
    const lane = await e.spawn(pairing);
    writeFileSync(join(await e.cwdOf(lane.id), "src", "a.ts"), "// BLOCK-ME\n");
    const d = await e.call("commit-draft", pairing, { laneId: lane.id });
    expect([d.status, String(d.json.error)]).toEqual([409, expect.stringContaining("security scan")]);

    // A local pairing's lane works in the user's own checkout.
    const local = await e.pair(repo, "local", false);
    const own = await e.spawn(local);
    expect(await e.cwdOf(own.id)).toBe(local.workspace);
    writeFileSync(join(repo, "src", "z.ts"), "export const z = 1;\n");
    for (const [path, body, query] of [["commit-status", undefined, `?laneId=${own.id}`], ["commit-draft", { laneId: own.id }, ""], ["commit", { laneId: own.id, message: "m" }, ""], ["commit-fix", { laneId: own.id }, ""]] as const) {
      expect([path, (await e.call(path, local, body, query)).status]).toEqual([path, 409]);
    }
    expect(git(repo, "diff", "--cached", "--name-only").out).toBe(""); // nothing was staged in the user's checkout
  }, TIMEOUT);
});

describe("ADR-0799: worktree setup on the spoke", () => {
  const withSetup = (tag: string): string => {
    const repo = newRepo();
    mkdirSync(join(repo, ".lucid"));
    writeFileSync(join(repo, ".lucid", "worktree-setup.json"), JSON.stringify({ commands: [`git tag ${tag}`] }));
    return repo;
  };

  test("an unapproved list parks one ask; the first prompt waits; an allow runs it, then the turn", async () => {
    const repo = withSetup("setup-allowed");
    const e = engine(temp("data"));
    const pairing = await e.pair(repo, "spoke");
    const lane = await e.spawn(pairing);
    const ask = e.fleet.pendingAsk(lane.id)!;
    expect(ask).not.toBeNull();
    expect(JSON.parse(ask.input).commands).toEqual(["git tag setup-allowed"]);
    expect((await e.call("prompt", pairing, { laneId: lane.id, text: "go" })).status).toBe(202);
    expect((await e.call("prompt", pairing, { laneId: lane.id, text: "again" })).status).toBe(409);
    expect((await e.call("status", pairing, undefined, `?laneId=${lane.id}`)).json.data!.running).toBe(true);
    expect(e.fleet.laneTranscript(lane.id)).toEqual([]); // nothing ran yet
    expect(git(repo, "rev-parse", "-q", "--verify", "refs/tags/setup-allowed").ok).toBe(false);

    expect(e.fleet.answerAsk(lane.id, ask.id, true).ok).toBe(true);
    await until(() => e.fleet.laneTranscript(lane.id).some((t) => t.role === "assistant"), "the deferred turn");
    expect(git(repo, "rev-parse", "-q", "--verify", "refs/tags/setup-allowed").ok).toBe(true);
    expect(e.fleet.laneTranscript(lane.id)[0]!.text).not.toContain("[LUCID] The worktree setup");
    expect(e.rulings()).toEqual(["setup_approved"]);
  }, TIMEOUT);

  test("a deny runs no command and the turn says so; an approved list runs without asking", async () => {
    const repo = withSetup("setup-denied");
    const e = engine(temp("data"));
    const pairing = await e.pair(repo, "spoke");
    const lane = await e.spawn(pairing);
    expect((await e.call("prompt", pairing, { laneId: lane.id, text: "go" })).status).toBe(202);
    expect(e.fleet.answerAsk(lane.id, e.fleet.pendingAsk(lane.id)!.id, false).ok).toBe(true);
    await until(() => e.fleet.laneTranscript(lane.id).some((t) => t.role === "assistant"), "the deferred turn");
    expect(git(repo, "rev-parse", "-q", "--verify", "refs/tags/setup-denied").ok).toBe(false);
    expect(e.fleet.laneTranscript(lane.id)[0]!.text).toStartWith("[LUCID] The worktree setup commands were not approved");

    // This machine approved the exact list: it runs at once, nothing is asked.
    const approved = withSetup("setup-approved");
    e.setupStore.approve(approved, commandsHash(["git tag setup-approved"]), Date.now());
    const p2 = await e.pair(approved, "approved");
    const l2 = await e.spawn(p2);
    expect(e.fleet.pendingAsk(l2.id)).toBeNull();
    await until(() => git(approved, "rev-parse", "-q", "--verify", "refs/tags/setup-approved").ok, "the approved setup to run");
  }, TIMEOUT);
});
